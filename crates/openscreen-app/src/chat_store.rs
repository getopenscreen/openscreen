//! Persistent multi-session AI chat history, token-budget compaction, and
//! dynamic LLM model listing.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_reduces_history, compaction_split_index,
    estimate_history_tokens, get_provider_definition, ChatMessage, ChatRole,
};
use openscreen_core::store::next_unique_id;

const DEFAULT_BUDGET_TOKENS: usize = 16_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionRecord {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatSessionsDisk {
    pub active_session_id: String,
    #[serde(default)]
    pub sessions: Vec<ChatSessionRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionStore {
    pub active_session_id: String,
    pub sessions: Vec<ChatSessionRecord>,
    /// Project these conversations belong to. Names the file, so it is not saved in it.
    #[serde(skip)]
    project_id: String,
}

/// `<projectId>.chat.json`. Project files come from anywhere, so their id must not
/// be able to name another folder.
pub fn project_chat_path(config_dir: &Path, project_id: &str) -> PathBuf {
    let safe = |c: char| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' };
    let name: String = project_id.trim().chars().map(safe).collect();
    config_dir.join(format!("{name}.chat.json"))
}

impl Default for ChatSessionStore {
    fn default() -> Self {
        let first = Self::new_blank_record(1);
        let id = first.id.clone();
        Self {
            active_session_id: id,
            sessions: vec![first],
            project_id: String::new(),
        }
    }
}

impl ChatSessionStore {
    fn new_blank_record(index: usize) -> ChatSessionRecord {
        ChatSessionRecord {
            id: next_unique_id("chat"),
            title: format!("Session {index}"),
            updated_at: "2026-12-12T00:00:00Z".to_owned(),
            messages: Vec::new(),
        }
    }

    pub fn load(config_dir: &Path, project_id: &str) -> Self {
        let path = project_chat_path(config_dir, project_id);
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(disk) = serde_json::from_str::<ChatSessionsDisk>(&raw) {
                if !disk.sessions.is_empty() {
                    let active = if disk
                        .sessions
                        .iter()
                        .any(|s| s.id == disk.active_session_id)
                    {
                        disk.active_session_id
                    } else {
                        disk.sessions[0].id.clone()
                    };
                    return Self {
                        active_session_id: active,
                        sessions: disk.sessions,
                        project_id: project_id.to_owned(),
                    };
                }
            }
        }
        Self { project_id: project_id.to_owned(), ..Self::default() }
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn with_project(mut self, project_id: &str) -> Self {
        self.project_id = project_id.to_owned();
        self
    }

    pub fn save(&self, config_dir: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(config_dir)?;
        let disk = ChatSessionsDisk {
            active_session_id: self.active_session_id.clone(),
            sessions: self.sessions.clone(),
        };
        let path = project_chat_path(config_dir, &self.project_id);
        openscreen_core::store::write_file_atomic(&path, &serde_json::to_vec_pretty(&disk)?)
    }

    pub fn active_session(&self) -> &ChatSessionRecord {
        self.sessions
            .iter()
            .find(|s| s.id == self.active_session_id)
            .unwrap_or(&self.sessions[0])
    }

    pub fn active_session_mut(&mut self) -> &mut ChatSessionRecord {
        let target = self.active_session_id.clone();
        if let Some(pos) = self.sessions.iter().position(|s| s.id == target) {
            &mut self.sessions[pos]
        } else {
            &mut self.sessions[0]
        }
    }

    pub fn create_session(&mut self) -> &ChatSessionRecord {
        let idx = self.sessions.len() + 1;
        let rec = Self::new_blank_record(idx);
        self.active_session_id = rec.id.clone();
        self.sessions.push(rec);
        self.active_session()
    }

    pub fn select_session(&mut self, id: &str) -> bool {
        if self.sessions.iter().any(|s| s.id == id) {
            self.active_session_id = id.to_owned();
            true
        } else {
            false
        }
    }

    pub fn delete_session(&mut self, id: &str) -> bool {
        if self.sessions.len() <= 1 {
            if let Some(only) = self.sessions.first_mut() {
                only.messages.clear();
                only.title = "Session 1".to_owned();
            }
            return true;
        }
        let before = self.sessions.len();
        self.sessions.retain(|s| s.id != id);
        if self.sessions.len() < before {
            if !self
                .sessions
                .iter()
                .any(|s| s.id == self.active_session_id)
            {
                self.active_session_id = self.sessions[0].id.clone();
            }
            true
        } else {
            false
        }
    }

    pub fn push_message(&mut self, role: ChatRole, content: impl Into<String>) {
        let text = content.into();
        let sess = self.active_session_mut();
        if sess.messages.is_empty() && role == ChatRole::User {
            let preview: String = text.chars().take(24).collect();
            if !preview.trim().is_empty() {
                sess.title = preview.trim().to_owned();
            }
        }
        sess.messages.push(ChatMessage {
            id: next_unique_id("msg"),
            role,
            content: text,
            created_at: "2026-12-12T00:00:00Z".to_owned(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });
    }

    pub fn active_token_count(&self) -> usize {
        estimate_history_tokens(&self.active_session().messages)
    }

    pub fn active_budget_label(&self) -> String {
        let snap = budget_snapshot(&self.active_session().messages, DEFAULT_BUDGET_TOKENS);
        format!("~{} tok", snap.used_tokens)
    }

    /// Compact older turns into a single bounded summary entry when beneficial.
    /// Returns `(reduced, before_tokens, after_tokens)`.
    pub fn compact_active_session(&mut self) -> (bool, usize, usize) {
        let before = self.active_token_count();
        let sess = self.active_session_mut();
        let Some(split_idx) = compaction_split_index(&sess.messages) else {
            return (false, before, before);
        };
        let older = &sess.messages[..split_idx];
        let mut bullets = Vec::new();
        for m in older.iter().take(12) {
            let role = match m.role {
                ChatRole::User => "User",
                ChatRole::Assistant => "Assistant",
                ChatRole::Tool => "Tool",
                ChatRole::System => "System",
            };
            let snippet: String = m.content.chars().take(72).collect();
            bullets.push(format!("- {role}: {}", snippet.replace('\n', " ")));
        }
        let summary = format!(
            "[Compacted {} earlier turns]\n{}",
            older.len(),
            bullets.join("\n")
        );
        let compacted = apply_compaction(
            &sess.messages,
            split_idx,
            summary,
            "2026-12-12T00:00:00Z".to_owned(),
        );
        if compaction_reduces_history(&sess.messages, &compacted) {
            let after = estimate_history_tokens(&compacted);
            sess.messages = compacted;
            (true, before, after)
        } else {
            (false, before, before)
        }
    }
}

pub fn curated_models_for_provider(provider_id: &str) -> Vec<String> {
    match provider_id {
        "google" => vec![
            "gemini-3-flash-preview".to_owned(),
            "gemini-2.5-flash".to_owned(),
            "gemini-2.5-pro".to_owned(),
        ],
        "openai" => vec![
            "gpt-4o".to_owned(),
            "gpt-4o-mini".to_owned(),
            "o3-mini".to_owned(),
        ],
        "anthropic" => vec![
            "claude-haiku-4-5".to_owned(),
            "claude-sonnet-4-5".to_owned(),
            "claude-opus-4-1".to_owned(),
        ],
        "mistral" => vec![
            "mistral-large-latest".to_owned(),
            "mistral-small-latest".to_owned(),
        ],
        "openrouter" => vec![
            "openai/gpt-4o-mini".to_owned(),
            "anthropic/claude-3.5-sonnet".to_owned(),
            "google/gemini-2.5-flash".to_owned(),
        ],
        "fal" => crate::settings_store::FAL_LLM_DEFAULT_MODELS
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        _ => get_provider_definition(provider_id)
            .map(|d| vec![d.default_model.to_owned()])
            .unwrap_or_else(|| vec!["default-model".to_owned()]),
    }
}

/// Filter and prioritize live OpenRouter `/api/v1/models` JSON for `fal.ai` and `openrouter`:
/// keeps active tool-capable text chat models, excludes `:batch` / `:free` / `~` aliases / `-image`
/// models, sorts flagship latest models first, and returns up to 60 models.
pub fn filter_and_sort_openrouter_models(val: &serde_json::Value) -> Vec<String> {
    const FLAGSHIP_ORDER: &[&str] = &[
        "google/gemini-4-hydrogen",
        "google/gemini-4-neon",
        "google/gemini-4-carbon",
        "google/gemini-3.8-flash",
        "anthropic/claude-opus-5.5",
        "anthropic/claude-sonnet-5.5",
        "anthropic/claude-haiku-5.5",
        "openai/gpt-5.6-sol",
        "openai/gpt-5.6-luna",
        "openai/gpt-5.5",
        "deepseek/deepseek-v4.1-flash",
    ];
    let Some(arr) = val.get("data").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut candidates: Vec<(usize, usize, i64, String)> = Vec::new();
    for item in arr {
        let Some(id) = item
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let lower = id.to_ascii_lowercase();
        if lower.contains(":batch")
            || lower.contains(":free")
            || id.contains('~')
            || lower.contains("-image")
            || lower.ends_with("/image")
        {
            continue;
        }
        if let Some(mods) = item
            .pointer("/architecture/output_modalities")
            .and_then(|v| v.as_array())
        {
            if !mods.iter().any(|m| m.as_str() == Some("text")) {
                continue;
            }
        }
        if let Some(params) = item.get("supported_parameters").and_then(|v| v.as_array()) {
            if !params.iter().any(|p| p.as_str() == Some("tools")) {
                continue;
            }
        }
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let created = item.get("created").and_then(|v| v.as_i64()).unwrap_or(0);
        if let Some(pos) = FLAGSHIP_ORDER.iter().position(|&f| f == id) {
            candidates.push((0, pos, created, id.to_owned()));
        } else {
            candidates.push((1, usize::MAX, created, id.to_owned()));
        }
    }
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    candidates.into_iter().take(60).map(|(_, _, _, id)| id).collect()
}

/// Query `/models` over HTTPS when possible and fall back cleanly to curated models.
pub fn list_provider_models(
    provider_id: &str,
    base_url_override: Option<&str>,
    api_key: Option<&str>,
) -> Vec<String> {
    let mut models = curated_models_for_provider(provider_id);
    if matches!(provider_id, "fal" | "openrouter") {
        if let Ok((200..=299, bytes)) = crate::settings_store::http_request_bytes(
            "GET",
            "https://openrouter.ai/api/v1/models",
            &[],
            None,
            std::time::Duration::from_secs(10),
        ) {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                let fetched = filter_and_sort_openrouter_models(&val);
                if !fetched.is_empty() {
                    return fetched;
                }
            }
        }
        return models;
    }

    if let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(def) = get_provider_definition(provider_id) {
            let base = base_url_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(def.base_url);
            if let Some(base_url) = base {
                let endpoint = format!("{}/models", base_url.trim_end_matches('/'));
                let hdrs = if provider_id == "anthropic" {
                    vec![
                        ("x-api-key".to_owned(), key.to_owned()),
                        ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
                    ]
                } else if base_url.contains("fal.run") {
                    vec![("Authorization".to_owned(), format!("Key {key}"))]
                } else {
                    vec![("Authorization".to_owned(), format!("Bearer {key}"))]
                };
                let hdr_refs: Vec<(&str, &str)> =
                    hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                if let Ok((200..=299, bytes)) = crate::settings_store::http_request_bytes(
                    "GET",
                    &endpoint,
                    &hdr_refs,
                    None,
                    std::time::Duration::from_secs(8),
                ) {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
                            let fetched: Vec<String> = arr
                                .iter()
                                .filter_map(|item| item.get("id").and_then(|v| v.as_str()))
                                .map(ToOwned::to_owned)
                                .take(60)
                                .collect();
                            if !fetched.is_empty() {
                                models = fetched;
                            }
                        }
                    }
                }
            }
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round19_openrouter_catalog_filters_and_prioritizes_flagships() {
        let mut items = vec![
            serde_json::json!({
                "id": "openai/gpt-5.5",
                "created": 1760000000,
                "supported_parameters": ["tools", "temperature"],
                "architecture": { "output_modalities": ["text"] }
            }),
            serde_json::json!({
                "id": "google/gemini-4-hydrogen",
                "created": 1765000000,
                "supported_parameters": ["tools", "reasoning"],
                "architecture": { "output_modalities": ["text"] }
            }),
            serde_json::json!({
                "id": "anthropic/claude-opus-5.5",
                "created": 1764000000,
                "supported_parameters": ["tools"],
                "architecture": { "output_modalities": ["text"] }
            }),
            serde_json::json!({
                "id": "google/gemini-4-neon:free",
                "created": 1766000000,
                "supported_parameters": ["tools"]
            }),
            serde_json::json!({
                "id": "openai/gpt-5.5:batch",
                "created": 1766000000,
                "supported_parameters": ["tools"]
            }),
            serde_json::json!({
                "id": "internal~alias-model",
                "created": 1766000000,
                "supported_parameters": ["tools"]
            }),
            serde_json::json!({
                "id": "google/gemini-3-image",
                "created": 1766000000,
                "supported_parameters": ["tools"]
            }),
            serde_json::json!({
                "id": "legacy/no-tools-model",
                "created": 1766000000,
                "supported_parameters": ["temperature"]
            }),
            serde_json::json!({
                "id": "vision/image-only-out",
                "created": 1766000000,
                "supported_parameters": ["tools"],
                "architecture": { "output_modalities": ["image"] }
            }),
        ];
        for i in 0..70 {
            items.push(serde_json::json!({
                "id": format!("vendor/model-{i:02}"),
                "created": 1700000000 + i,
                "supported_parameters": ["tools"],
                "architecture": { "output_modalities": ["text"] }
            }));
        }
        let payload = serde_json::json!({ "data": items });
        let out = filter_and_sort_openrouter_models(&payload);
        assert_eq!(out.len(), 60, "catalog must cap cleanly at 60 models");
        assert_eq!(out[0], "google/gemini-4-hydrogen");
        assert_eq!(out[1], "anthropic/claude-opus-5.5");
        assert_eq!(out[2], "openai/gpt-5.5");
        assert_eq!(out[3], "vendor/model-69", "newest non-flagship sorted first");
        assert!(!out.iter().any(|m| m.contains(":free") || m.contains(":batch") || m.contains('~') || m.contains("-image")));
        assert!(!out.iter().any(|m| m == "legacy/no-tools-model" || m == "vision/image-only-out"));
    }

    #[test]
    fn chat_sessions_persist_and_compaction_reduces_tokens() {
        let dir = std::env::temp_dir().join(format!("os_chat_{}", next_unique_id("c")));
        let mut store = ChatSessionStore::load(&dir, "proj_a");
        for i in 0..8 {
            store.push_message(
                ChatRole::User,
                format!("Turn {i}: Please zoom in closely on the editor window and add a highlight around click {i} with generous padding."),
            );
            store.push_message(
                ChatRole::Assistant,
                format!("Turn {i}: Added zoom range and updated padding cleanly for step {i} with full scene sync."),
            );
        }
        let before = store.active_token_count();
        let (reduced, b2, after) = store.compact_active_session();
        assert!(reduced, "expected compaction reduction from {b2} to {after}");
        assert!(after < before);

        let second_id = store.create_session().id.clone();
        store.push_message(ChatRole::User, "Hello second session");
        store.save(&dir).unwrap();

        let reloaded = ChatSessionStore::load(&dir, "proj_a");
        assert_eq!(reloaded.sessions.len(), 2);
        assert_eq!(reloaded.active_session_id, second_id);

        // Another project starts empty, and an id cannot leave the folder.
        let other = ChatSessionStore::load(&dir, "proj_b");
        assert!(other.sessions.iter().all(|s| s.messages.is_empty()));
        assert_eq!(project_chat_path(&dir, "../x").parent(), Some(dir.as_path()));
        crate::recordings_store::delete_project_chat_file(&dir, "proj_a");
        assert_eq!(ChatSessionStore::load(&dir, "proj_a").sessions.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
