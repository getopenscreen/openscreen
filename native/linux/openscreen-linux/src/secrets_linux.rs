//! Linux Secret Service (`org.freedesktop.secrets` via pure-Rust `zbus`) vault,
//! restricted-permission local fallback, Audio/TTS/HeyGen provider configuration,
//! and Electron `safeStorage` migration assistant.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use openscreen_core::secrets::{
    migrate_electron_safestorage, AudioConfig, LlmConfig, McpSettings, MigrationReport,
    NativeSafeStorageDecryptor, NativeVaultBackend, SafeStorageHandoffPayload, SecretStore,
    SecretString,
};
use serde::{Deserialize, Serialize};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const TTS_PROVIDER_SECRET_PREFIX: &str = "openscreen.tts.";
pub const HEYGEN_SECRET_ACCOUNT: &str = "openscreen.tts.heygen";
pub const LEGACY_HEYGEN_SECRET_ACCOUNT: &str = "openscreen.avatar.heygen";
pub const LINUX_MEDIA_PROVIDERS_FILE: &str = "media-providers.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TtsProviderKind {
    #[default]
    None,
    Gemini,
    ElevenLabs,
    OpenAiTts,
    LocalKokoro,
    LocalPiper,
}

impl TtsProviderKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Gemini => "gemini",
            Self::ElevenLabs => "elevenlabs",
            Self::OpenAiTts => "openai-tts",
            Self::LocalKokoro => "kokoro",
            Self::LocalPiper => "piper",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Disabled",
            Self::Gemini => "Gemini TTS",
            Self::ElevenLabs => "ElevenLabs TTS",
            Self::OpenAiTts => "OpenAI TTS",
            Self::LocalKokoro => "Local Kokoro (offline)",
            Self::LocalPiper => "Local Piper (offline)",
        }
    }

    pub fn secret_account(self) -> Option<String> {
        match self {
            Self::None | Self::LocalKokoro | Self::LocalPiper => None,
            Self::Gemini => Some(format!("{TTS_PROVIDER_SECRET_PREFIX}gemini")),
            Self::ElevenLabs => Some(format!("{TTS_PROVIDER_SECRET_PREFIX}elevenlabs")),
            Self::OpenAiTts => Some(format!("{TTS_PROVIDER_SECRET_PREFIX}openai")),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProvidersConfig {
    #[serde(default)]
    pub tts_provider: TtsProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_voice_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piper_model_path: Option<PathBuf>,
    #[serde(default)]
    pub heygen_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heygen_avatar_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heygen_voice_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretVaultMode {
    FreedesktopDbus,
    LocalFallbackFile(PathBuf),
}

/// Linux `SecretStore` backed by D-Bus `org.freedesktop.secrets` (GNOME Keyring / KWallet
/// Secret Service) with an automatic `0600` XDG-config fallback for headless/non-keyring sessions.
#[derive(Clone)]
pub struct LinuxSecretServiceStore {
    service_name: String,
    fallback_path: PathBuf,
    cache: Arc<Mutex<HashMap<String, SecretString>>>,
    mode: Arc<Mutex<SecretVaultMode>>,
}

impl LinuxSecretServiceStore {
    pub fn open_default() -> Self {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir)
            .join("openscreen");
        Self::new("openscreen", base.join("secrets.fallback.json"))
    }

    pub fn new(service_name: impl Into<String>, fallback_path: PathBuf) -> Self {
        let mut cache = HashMap::new();
        if let Ok(raw) = fs::read_to_string(&fallback_path) {
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(&raw) {
                for (k, v) in parsed {
                    cache.insert(k, SecretString::new(v));
                }
            }
        }
        let mode = if probe_secret_service_bus() {
            SecretVaultMode::FreedesktopDbus
        } else {
            SecretVaultMode::LocalFallbackFile(fallback_path.clone())
        };
        Self {
            service_name: service_name.into(),
            fallback_path,
            cache: Arc::new(Mutex::new(cache)),
            mode: Arc::new(Mutex::new(mode)),
        }
    }

    pub fn vault_mode(&self) -> SecretVaultMode {
        self.mode.lock().expect("vault mode mutex").clone()
    }

    fn persist_fallback_map(&self, map: &HashMap<String, SecretString>) -> Result<()> {
        if let Some(parent) = self.fallback_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let plain: HashMap<&str, &str> = map
            .iter()
            .map(|(k, v)| (k.as_str(), v.expose()))
            .collect();
        let json = serde_json::to_string_pretty(&plain)?;
        fs::write(&self.fallback_path, json)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.fallback_path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    fn get_secret_exact(&self, account: &str) -> Result<Option<SecretString>> {
        if matches!(self.vault_mode(), SecretVaultMode::FreedesktopDbus) {
            if let Ok(Some(val)) = self.dbus_get(account) {
                return Ok(Some(SecretString::new(val)));
            }
        }
        Ok(self
            .cache
            .lock()
            .expect("secret cache mutex")
            .get(account)
            .cloned())
    }

    fn dbus_get(&self, account: &str) -> Result<Option<String>> {
        let conn = Connection::session()?;
        let proxy = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
        )?;
        let (_out, session): (OwnedValue, OwnedObjectPath) =
            proxy.call("OpenSession", &("plain", Value::from("")))?;

        let mut attrs = HashMap::new();
        attrs.insert("application", self.service_name.as_str());
        attrs.insert("account", account);
        let (unlocked, _locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            proxy.call("SearchItems", &(attrs,))?;
        let Some(item_path) = unlocked.into_iter().next() else {
            return Ok(None);
        };
        let secrets: HashMap<OwnedObjectPath, (OwnedObjectPath, Vec<u8>, Vec<u8>, String)> =
            proxy.call("GetSecrets", &(vec![item_path.clone()], session))?;
        let Some((_, _, value_bytes, _)) = secrets.get(&item_path) else {
            return Ok(None);
        };
        let s = String::from_utf8(value_bytes.clone())
            .context("Secret Service returned non-UTF-8 secret")?;
        Ok(Some(s))
    }

    fn dbus_set(&self, account: &str, value: &str) -> Result<()> {
        let conn = Connection::session()?;
        let service = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
        )?;
        let (_out, session): (OwnedValue, OwnedObjectPath) =
            service.call("OpenSession", &("plain", Value::from("")))?;

        let collection = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/aliases/default",
            "org.freedesktop.Secret.Collection",
        )?;

        let mut attrs = HashMap::new();
        attrs.insert("application", self.service_name.as_str());
        attrs.insert("account", account);
        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        props.insert("org.freedesktop.Secret.Item.Label", Value::from(account));
        props.insert(
            "org.freedesktop.Secret.Item.Attributes",
            Value::from(attrs),
        );

        let secret_tuple = (
            session,
            Vec::<u8>::new(),
            value.as_bytes().to_vec(),
            "text/plain",
        );
        let (_item, _prompt): (OwnedObjectPath, OwnedObjectPath) =
            collection.call("CreateItem", &(props, secret_tuple, true))?;
        Ok(())
    }

    fn dbus_delete(&self, account: &str) -> Result<()> {
        let conn = Connection::session()?;
        let service = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
        )?;
        let mut attrs = HashMap::new();
        attrs.insert("application", self.service_name.as_str());
        attrs.insert("account", account);
        let (unlocked, _locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            service.call("SearchItems", &(attrs,))?;
        for item_path in unlocked {
            let item = zbus::blocking::Proxy::new(
                &conn,
                "org.freedesktop.secrets",
                item_path,
                "org.freedesktop.Secret.Item",
            )?;
            let _: OwnedObjectPath = item.call("Delete", &())?;
        }
        Ok(())
    }
}

fn probe_secret_service_bus() -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&conn) else {
        return false;
    };
    dbus.name_has_owner("org.freedesktop.secrets".try_into().expect("valid bus name"))
        .unwrap_or(false)
}

impl SecretStore for LinuxSecretServiceStore {
    fn backend(&self) -> NativeVaultBackend {
        NativeVaultBackend::LinuxSecretService
    }

    fn get_secret(&self, account: &str) -> Result<Option<SecretString>> {
        if let Some(val) = self.get_secret_exact(account)? {
            return Ok(Some(val));
        }
        if account == HEYGEN_SECRET_ACCOUNT {
            return self.get_secret_exact(LEGACY_HEYGEN_SECRET_ACCOUNT);
        }
        Ok(None)
    }

    fn set_secret(&self, account: &str, value: &SecretString) -> Result<()> {
        if value.is_empty() {
            return self.delete_secret(account);
        }
        if matches!(self.vault_mode(), SecretVaultMode::FreedesktopDbus)
            && self.dbus_set(account, value.expose()).is_ok()
        {
            let mut guard = self.cache.lock().expect("secret cache mutex");
            guard.insert(account.to_string(), value.clone());
            return Ok(());
        }
        let mut guard = self.cache.lock().expect("secret cache mutex");
        guard.insert(account.to_string(), value.clone());
        self.persist_fallback_map(&guard)
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        let dbus_err = if matches!(self.vault_mode(), SecretVaultMode::FreedesktopDbus) {
            self.dbus_delete(account).err()
        } else {
            None
        };
        let mut guard = self.cache.lock().expect("secret cache mutex");
        guard.remove(account);
        let fallback_res = self.persist_fallback_map(&guard);
        if let Some(err) = dbus_err {
            return Err(err);
        }
        fallback_res
    }

    fn list_accounts(&self) -> Result<Vec<String>> {
        let mut keys: Vec<String> = self
            .cache
            .lock()
            .expect("secret cache mutex")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        Ok(keys)
    }
}

/// Complete Linux Preferences persistence model (LLM + MCP + Audio/STT + TTS/HeyGen).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinuxPreferencesBundle {
    pub llm_config: Option<LlmConfig>,
    pub mcp_settings: McpSettings,
    pub audio_config: AudioConfig,
    pub media_providers: MediaProvidersConfig,
}

impl LinuxPreferencesBundle {
    pub fn load_from_dir(dir: &Path) -> Self {
        let read_json = |name: &str| -> Option<String> {
            fs::read_to_string(dir.join(name)).ok()
        };
        let llm_config = read_json(openscreen_core::secrets::LLM_CONFIG_FILE)
            .and_then(|s| serde_json::from_str(&s).ok());
        let mcp_settings = read_json(openscreen_core::secrets::MCP_SETTINGS_FILE)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let audio_config = read_json(openscreen_core::secrets::AUDIO_CONFIG_FILE)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let media_providers = read_json(LINUX_MEDIA_PROVIDERS_FILE)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            llm_config,
            mcp_settings,
            audio_config,
            media_providers,
        }
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;
        if let Some(llm) = &self.llm_config {
            fs::write(
                dir.join(openscreen_core::secrets::LLM_CONFIG_FILE),
                serde_json::to_string_pretty(llm)?,
            )?;
        }
        fs::write(
            dir.join(openscreen_core::secrets::MCP_SETTINGS_FILE),
            serde_json::to_string_pretty(&self.mcp_settings)?,
        )?;
        fs::write(
            dir.join(openscreen_core::secrets::AUDIO_CONFIG_FILE),
            serde_json::to_string_pretty(&self.audio_config)?,
        )?;
        fs::write(
            dir.join(LINUX_MEDIA_PROVIDERS_FILE),
            serde_json::to_string_pretty(&self.media_providers)?,
        )?;
        Ok(())
    }

    /// Run Electron `safeStorage` migration assistant into the Linux vault and apply
    /// any migrated configs into this bundle.
    pub fn run_safestorage_migration(
        &mut self,
        electron_user_data: &Path,
        handoff: Option<&SafeStorageHandoffPayload>,
        vault: &dyn SecretStore,
        dry_run: bool,
    ) -> Result<MigrationReport> {
        let report = migrate_electron_safestorage(
            electron_user_data,
            handoff,
            &NativeSafeStorageDecryptor,
            vault,
            dry_run,
        )?;
        if !dry_run {
            if let Some(cfg) = &report.llm_config {
                self.llm_config = Some(cfg.clone());
            }
            if let Some(mcp) = &report.mcp_settings {
                self.mcp_settings = mcp.clone();
            }
            if let Some(audio) = &report.audio_config {
                self.audio_config = audio.clone();
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::secrets::{llm_secret_account, MigrationStatus};
    use openscreen_core::store::next_unique_id;

    #[test]
    fn linux_secret_store_fallback_and_tts_heygen_roundtrip() {
        let dir = std::env::temp_dir().join(format!("os_linux_sec_{}", next_unique_id("t")));
        let store = LinuxSecretServiceStore::new("openscreen-test", dir.join("vault.json"));
        assert_eq!(store.backend(), NativeVaultBackend::LinuxSecretService);

        let key = SecretString::new("sk-eleven-secret-123456");
        let tts_account = TtsProviderKind::ElevenLabs.secret_account().unwrap();
        store.set_secret(&tts_account, &key).unwrap();
        store
            .set_secret(HEYGEN_SECRET_ACCOUNT, &SecretString::new("hg-key-9999"))
            .unwrap();

        assert_eq!(
            store.get_secret(&tts_account).unwrap().unwrap().expose(),
            "sk-eleven-secret-123456"
        );
        assert_eq!(
            store
                .get_secret(HEYGEN_SECRET_ACCOUNT)
                .unwrap()
                .unwrap()
                .masked_preview(),
            "hg-k…9999"
        );

        let mut bundle = LinuxPreferencesBundle::default();
        bundle.media_providers.tts_provider = TtsProviderKind::ElevenLabs;
        bundle.media_providers.heygen_enabled = true;
        bundle.media_providers.heygen_avatar_id = Some("avatar_pro_1".into());
        bundle.save_to_dir(&dir).unwrap();

        let reloaded = LinuxPreferencesBundle::load_from_dir(&dir);
        assert_eq!(
            reloaded.media_providers.tts_provider,
            TtsProviderKind::ElevenLabs
        );
        assert_eq!(
            reloaded.media_providers.heygen_avatar_id.as_deref(),
            Some("avatar_pro_1")
        );

        // Migration handoff test
        let handoff = SafeStorageHandoffPayload {
            version: 1,
            source_platform: Some("linux".into()),
            llm_config: Some(LlmConfig {
                provider: "anthropic".into(),
                model: "claude-haiku-4-5".into(),
                base_url: None,
                reasoning_effort: Some("medium".into()),
                allow_agent_edits: Some(true),
            }),
            llm_credentials: HashMap::from([(
                "anthropic".into(),
                openscreen_core::secrets::ElectronCredentialRow::Plain("sk-ant-handoff".into()),
            )]),
            mcp_settings: None,
            mcp_token: Some("mcp-tok-linux".into()),
            audio_config: None,
        };
        let report = bundle
            .run_safestorage_migration(&dir, Some(&handoff), &store, false)
            .unwrap();
        assert_eq!(report.status, MigrationStatus::Migrated);
        assert_eq!(
            store
                .get_secret(&llm_secret_account("anthropic"))
                .unwrap()
                .unwrap()
                .expose(),
            "sk-ant-handoff"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
