//! JSON-RPC 2.0 Agent Client Protocol (ACP) wire types, permission scope
//! classification, OAuth/quota error classification, and normalized UI events.

use std::fmt;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::harnesses::HarnessId;

/// ACP wire protocol version supported by OpenScreen.
pub const ACP_PROTOCOL_VERSION: u32 = 1;
/// Client identifier advertised in `initialize.clientInfo.name`.
pub const CLIENT_NAME: &str = "openscreen";
/// Human-friendly client title advertised in `initialize.clientInfo.title`.
pub const CLIENT_TITLE: &str = "OpenScreen";

// ---------------------------------------------------------------------------
// JSON-RPC 2.0 wire primitives
// ---------------------------------------------------------------------------

/// JSON-RPC 2.0 request/response identifier (integer or string).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    Number(i64),
    String(String),
}

impl JsonRpcId {
    /// Canonical map key preserving distinction between numeric and string IDs.
    pub fn map_key(&self) -> String {
        match self {
            Self::Number(n) => format!("n:{n}"),
            Self::String(s) => format!("s:{s}"),
        }
    }
}

impl fmt::Display for JsonRpcId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::String(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: JsonRpcId,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcRequest {
    pub fn new(id: JsonRpcId, method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcNotification {
    pub fn new(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON-RPC error {}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: JsonRpcId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    pub fn ok(id: JsonRpcId, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: JsonRpcId, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }
}

/// Discriminated JSON-RPC 2.0 frame received on an agent's stdout stream.
#[derive(Debug, Clone)]
pub enum IncomingMessage {
    Response(JsonRpcResponse),
    Request(JsonRpcRequest),
    Notification(JsonRpcNotification),
}

/// Parse one line-delimited JSON-RPC 2.0 frame from an ACP agent.
pub fn parse_incoming_message(line: &str) -> Result<IncomingMessage> {
    let val: Value = serde_json::from_str(line.trim())
        .map_err(|err| anyhow!("invalid JSON-RPC frame: {err}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| anyhow!("JSON-RPC frame must be an object"))?;

    let has_method = obj.get("method").and_then(Value::as_str).is_some();
    let has_id = obj.get("id").is_some_and(|v| !v.is_null());

    if has_method && has_id {
        let req: JsonRpcRequest = serde_json::from_value(val)?;
        Ok(IncomingMessage::Request(req))
    } else if has_method {
        let notif: JsonRpcNotification = serde_json::from_value(val)?;
        Ok(IncomingMessage::Notification(notif))
    } else if has_id {
        let resp: JsonRpcResponse = serde_json::from_value(val)?;
        Ok(IncomingMessage::Response(resp))
    } else {
        Err(anyhow!(
            "JSON-RPC frame missing both `method` and non-null `id`"
        ))
    }
}

// ---------------------------------------------------------------------------
// Client -> Agent request payloads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsCapabilities {
    pub read_text_file: bool,
    pub write_text_file: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    pub fs: FsCapabilities,
    pub terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub client_capabilities: ClientCapabilities,
    pub client_info: ClientInfo,
}

impl InitializeParams {
    /// OpenScreen default handshake: explicitly disables client filesystem and
    /// terminal capabilities so the agent operates exclusively via MCP.
    pub fn openscreen(version: impl Into<String>) -> Self {
        Self {
            protocol_version: ACP_PROTOCOL_VERSION,
            client_capabilities: ClientCapabilities {
                fs: FsCapabilities {
                    read_text_file: false,
                    write_text_file: false,
                },
                terminal: false,
            },
            client_info: ClientInfo {
                name: CLIENT_NAME.to_string(),
                title: Some(CLIENT_TITLE.to_string()),
                version: version.into(),
            },
        }
    }
}

fn is_sensitive_header_or_env_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("authorization")
        || lower.contains("api-key")
        || lower.contains("api_key")
        || lower.contains("apikey")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.ends_with("_key")
}

/// HTTP header entry attached to an HTTP MCP server specification.
/// Sensitive values (such as `Authorization`) are redacted in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHttpHeader {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for McpHttpHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let display_val = if is_sensitive_header_or_env_name(&self.name) {
            "[REDACTED]"
        } else {
            &self.value
        };
        f.debug_struct("McpHttpHeader")
            .field("name", &self.name)
            .field("value", &display_val)
            .finish()
    }
}

/// Environment variable entry attached to a stdio MCP server specification.
/// Sensitive values are redacted in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpEnvVar {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for McpEnvVar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let display_val = if is_sensitive_header_or_env_name(&self.name) {
            "[REDACTED]"
        } else {
            &self.value
        };
        f.debug_struct("McpEnvVar")
            .field("name", &self.name)
            .field("value", &display_val)
            .finish()
    }
}

/// MCP server connection entry forwarded inside ACP `session/new` and `session/load`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum McpServerSpec {
    Http {
        name: String,
        url: String,
        #[serde(default)]
        headers: Vec<McpHttpHeader>,
    },
    Stdio {
        name: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<McpEnvVar>,
    },
}

impl McpServerSpec {
    /// Construct the standard loopback HTTP specification for OpenScreen's Live MCP server.
    pub fn openscreen_http(url: impl Into<String>, bearer_token: impl Into<String>) -> Self {
        Self::Http {
            name: CLIENT_NAME.to_string(),
            url: url.into(),
            headers: vec![McpHttpHeader {
                name: "Authorization".to_string(),
                value: format!("Bearer {}", bearer_token.into()),
            }],
        }
    }

    /// Collect sensitive token/secret values embedded in this spec so the client
    /// can redact them from stderr and diagnostics.
    pub fn secret_values(&self) -> Vec<String> {
        let mut secrets = Vec::new();
        match self {
            Self::Http { headers, .. } => {
                for h in headers {
                    if is_sensitive_header_or_env_name(&h.name) && !h.value.is_empty() {
                        secrets.push(h.value.clone());
                        if let Some(stripped) = h
                            .value
                            .strip_prefix("Bearer ")
                            .or_else(|| h.value.strip_prefix("bearer "))
                            .or_else(|| h.value.strip_prefix("Key "))
                        {
                            if !stripped.is_empty() {
                                secrets.push(stripped.to_string());
                            }
                        }
                    }
                }
            }
            Self::Stdio { env, .. } => {
                for e in env {
                    if is_sensitive_header_or_env_name(&e.name) && !e.value.is_empty() {
                        secrets.push(e.value.clone());
                    }
                }
            }
        }
        secrets
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionParams {
    pub cwd: String,
    pub mcp_servers: Vec<McpServerSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadSessionParams {
    pub session_id: String,
    pub cwd: String,
    pub mcp_servers: Vec<McpServerSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PromptContentBlock {
    Text {
        text: String,
    },
    ResourceLink {
        uri: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptParams {
    pub session_id: String,
    pub prompt: Vec<PromptContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSessionModelParams {
    pub session_id: String,
    pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSessionModeParams {
    pub session_id: String,
    pub mode_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelSessionParams {
    pub session_id: String,
}

// ---------------------------------------------------------------------------
// Agent metadata & capability responses
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Normalized result of ACP `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: u32,
    pub agent_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    pub supports_system_prompt: bool,
    pub supports_load_session: bool,
    pub supports_http_mcp: bool,
    pub models: Vec<ModelOption>,
    pub modes: Vec<ModeOption>,
    pub auth_methods: Vec<AuthMethodInfo>,
}

/// Normalized result of ACP `session/new`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNewResult {
    pub session_id: String,
    pub models: Vec<ModelOption>,
    pub modes: Vec<ModeOption>,
}

fn str_field<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn bool_field(obj: &Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(b) = obj.get(*key).and_then(Value::as_bool) {
            return Some(b);
        }
    }
    None
}

fn parse_models(val: Option<&Value>) -> Vec<ModelOption> {
    let Some(val) = val else {
        return Vec::new();
    };
    let arr = val
        .as_array()
        .or_else(|| val.get("availableModels").and_then(Value::as_array))
        .or_else(|| val.get("available_models").and_then(Value::as_array))
        .or_else(|| val.get("models").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if let Some(id_str) = item.as_str() {
                return Some(ModelOption {
                    id: id_str.to_string(),
                    name: id_str.to_string(),
                    description: None,
                });
            }
            let id = str_field(item, &["modelId", "model_id", "id"])?;
            let name = str_field(item, &["name", "title", "label"]).unwrap_or(id);
            let description = str_field(item, &["description"]).map(str::to_string);
            Some(ModelOption {
                id: id.to_string(),
                name: name.to_string(),
                description,
            })
        })
        .collect()
}

fn parse_modes(val: Option<&Value>) -> Vec<ModeOption> {
    let Some(val) = val else {
        return Vec::new();
    };
    let arr = val
        .as_array()
        .or_else(|| val.get("availableModes").and_then(Value::as_array))
        .or_else(|| val.get("available_modes").and_then(Value::as_array))
        .or_else(|| val.get("modes").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if let Some(id_str) = item.as_str() {
                return Some(ModeOption {
                    id: id_str.to_string(),
                    name: id_str.to_string(),
                    description: None,
                });
            }
            let id = str_field(item, &["id", "modeId", "mode_id"])?;
            let name = str_field(item, &["name", "title", "label"]).unwrap_or(id);
            let description = str_field(item, &["description"]).map(str::to_string);
            Some(ModeOption {
                id: id.to_string(),
                name: name.to_string(),
                description,
            })
        })
        .collect()
}

fn parse_config_options_models_and_modes(
    val: Option<&Value>,
) -> (Vec<ModelOption>, Vec<ModeOption>) {
    let Some(items) = val.and_then(Value::as_array) else {
        return (Vec::new(), Vec::new());
    };
    let mut models = Vec::new();
    let mut modes = Vec::new();
    for entry in items {
        let category = str_field(entry, &["category", "id", "name"])
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(opts) = entry.get("options").and_then(Value::as_array) else {
            continue;
        };
        if category == "model" {
            for opt in opts {
                if let Some(id) = str_field(opt, &["value", "modelId", "model_id", "id"]) {
                    let name = str_field(opt, &["name", "label", "title"]).unwrap_or(id);
                    let description = str_field(opt, &["description"]).map(str::to_string);
                    models.push(ModelOption {
                        id: id.to_string(),
                        name: name.to_string(),
                        description,
                    });
                }
            }
        } else if category == "mode" {
            for opt in opts {
                if let Some(id) = str_field(opt, &["value", "modeId", "mode_id", "id"]) {
                    let name = str_field(opt, &["name", "label", "title"]).unwrap_or(id);
                    let description = str_field(opt, &["description"]).map(str::to_string);
                    modes.push(ModeOption {
                        id: id.to_string(),
                        name: name.to_string(),
                        description,
                    });
                }
            }
        }
    }
    (models, modes)
}

fn parse_auth_methods(val: Option<&Value>) -> Vec<AuthMethodInfo> {
    let Some(items) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = str_field(item, &["id", "method", "type"])?;
            let name = str_field(item, &["name", "title", "label"]).unwrap_or(id);
            let description = str_field(item, &["description"]).map(str::to_string);
            Some(AuthMethodInfo {
                id: id.to_string(),
                name: name.to_string(),
                description,
            })
        })
        .collect()
}

/// Parse an ACP `initialize` JSON-RPC result across known harness schema variants.
pub fn parse_initialize_result(result: &Value) -> InitializeResult {
    let protocol_version = result
        .get("protocolVersion")
        .or_else(|| result.get("protocol_version"))
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(ACP_PROTOCOL_VERSION);

    let agent_info = result
        .get("agentInfo")
        .or_else(|| result.get("agent_info"))
        .or_else(|| result.get("serverInfo"))
        .unwrap_or(&Value::Null);
    let agent_name = str_field(agent_info, &["title", "name"])
        .or_else(|| str_field(result, &["agentName", "name"]))
        .unwrap_or("ACP Agent")
        .to_string();
    let agent_version = str_field(agent_info, &["version"])
        .or_else(|| str_field(result, &["agentVersion", "version"]))
        .map(str::to_string);

    let caps = result
        .get("agentCapabilities")
        .or_else(|| result.get("agent_capabilities"))
        .or_else(|| result.get("capabilities"))
        .unwrap_or(&Value::Null);

    let prompt_caps = caps
        .get("promptCapabilities")
        .or_else(|| caps.get("prompt_capabilities"))
        .unwrap_or(&Value::Null);
    let session_caps = caps
        .get("sessionCapabilities")
        .or_else(|| caps.get("session_capabilities"))
        .unwrap_or(&Value::Null);
    let mcp_caps = caps
        .get("mcpCapabilities")
        .or_else(|| caps.get("mcp_capabilities"))
        .unwrap_or(&Value::Null);

    let supports_system_prompt = bool_field(
        prompt_caps,
        &["systemPrompt", "system_prompt", "supportsSystemPrompt"],
    )
    .or_else(|| {
        bool_field(
            caps,
            &["systemPrompt", "system_prompt", "supportsSystemPrompt"],
        )
    })
    .or_else(|| bool_field(result, &["supportsSystemPrompt", "supports_system_prompt"]))
    .unwrap_or(false);

    let supports_load_session = bool_field(caps, &["loadSession", "load_session"])
        .or_else(|| {
            bool_field(
                session_caps,
                &["load", "loadSession", "load_session", "resume"],
            )
        })
        .or_else(|| bool_field(result, &["loadSession", "supportsLoadSession"]))
        .or_else(|| session_caps.get("resume").map(|v| v.is_object()))
        .unwrap_or(false);

    let supports_http_mcp = bool_field(mcp_caps, &["http", "streamableHttp"])
        .or_else(|| bool_field(caps, &["httpMcp"]))
        .unwrap_or(true);

    let (cfg_models, cfg_modes) = parse_config_options_models_and_modes(
        result
            .get("configOptions")
            .or_else(|| result.get("config_options")),
    );
    let mut models = parse_models(result.get("models"));
    if models.is_empty() {
        models = cfg_models;
    }
    let mut modes = parse_modes(result.get("modes"));
    if modes.is_empty() {
        modes = cfg_modes;
    }
    let auth_methods = parse_auth_methods(
        result
            .get("authMethods")
            .or_else(|| result.get("auth_methods")),
    );

    InitializeResult {
        protocol_version,
        agent_name,
        agent_version,
        supports_system_prompt,
        supports_load_session,
        supports_http_mcp,
        models,
        modes,
        auth_methods,
    }
}

/// Parse an ACP `session/new` JSON-RPC result.
pub fn parse_session_new_result(result: &Value) -> Result<SessionNewResult> {
    let session_id = str_field(result, &["sessionId", "session_id", "id"])
        .ok_or_else(|| anyhow!("ACP `session/new` response missing `sessionId`"))?
        .to_string();
    let (cfg_models, cfg_modes) = parse_config_options_models_and_modes(
        result
            .get("configOptions")
            .or_else(|| result.get("config_options")),
    );
    let mut models = parse_models(result.get("models"));
    if models.is_empty() {
        models = cfg_models;
    }
    let mut modes = parse_modes(result.get("modes"));
    if modes.is_empty() {
        modes = cfg_modes;
    }
    Ok(SessionNewResult {
        session_id,
        models,
        modes,
    })
}

// ---------------------------------------------------------------------------
// Permission classification & interactive approval types
// ---------------------------------------------------------------------------

/// Risk & ownership classification of every tool call or permission prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionScope {
    /// Read-only OpenScreen MCP inspection tool (e.g. `getProjectSummary`, `listSkills`).
    OpenScreenMcpRead,
    /// OpenScreen MCP editing tool (e.g. `addZoom`, `editNarration`, `setEditorSettings`).
    OpenScreenMcpMutation,
    /// Paid `fal.ai` / cloud media generation tool (e.g. `generateNarration` with
    /// `allowPaid`, `generateAvatarClip`, `generateAvatarTimeline`, `insertTranscriptSpeech`).
    OpenScreenPaidMedia,
    /// Any non-OpenScreen tool (shell/bash/terminal, filesystem read/write, network,
    /// third-party MCP servers) — flagged prominently in UI as out-of-scope.
    ExternalLocalAction,
}

impl PermissionScope {
    pub fn is_openscreen(self) -> bool {
        !matches!(self, Self::ExternalLocalAction)
    }

    pub fn is_external(self) -> bool {
        matches!(self, Self::ExternalLocalAction)
    }

    pub fn is_paid(self) -> bool {
        matches!(self, Self::OpenScreenPaidMedia)
    }
}

const OPENSCREEN_READ_TOOLS: &[&str] = &[
    "listProjects",
    "getProjectSummary",
    "getCurrentDocument",
    "getEditorSettings",
    "validateDocument",
    "buildScene",
    "readCheckpoint",
    "getEffect",
    "checkShaderEffect",
    "getAudioProviders",
    "getAvatarStatus",
    "getNarration",
    "reviewNarration",
    "getCaptionSettings",
    "getCaptions",
    "getCaptionTranslationUnits",
    "getTranscript",
    "getTranscriptWords",
    "getFrames",
    "getContactSheet",
    "getBeforeAfter",
    "getCursorTrack",
    "getAudioReport",
    "listStylePresets",
    "listSources",
    "listSkills",
    "getSkill",
];

const OPENSCREEN_MUTATION_TOOLS: &[&str] = &[
    "createProject",
    "importRecording",
    "importMedia",
    "removeMedia",
    "setPointerTrack",
    "startRecording",
    "stopRecording",
    "waitForRecording",
    "createCheckpoint",
    "restoreCheckpoint",
    "setProjectInfo",
    "setEditorSettings",
    "setAspectRatio",
    "applyStylePreset",
    "addTrim",
    "addTrims",
    "setTrim",
    "removeTrim",
    "setClipRange",
    "moveClip",
    "insertClip",
    "duplicateClip",
    "removeClip",
    "replaceTimeline",
    "addZoom",
    "addZooms",
    "addAutoZooms",
    "setZoom",
    "moveZoom",
    "addSpeed",
    "setSpeed",
    "removeModifier",
    "addAnnotation",
    "setAnnotation",
    "moveAnnotation",
    "addLayoutChange",
    "setLayoutPreset",
    "moveLayoutBoundary",
    "setLayoutRegion",
    "removeLayoutRegion",
    "addAudio",
    "setAudio",
    "exportAudio",
    "addEffect",
    "setEffect",
    "setEffectDefinition",
    "updateCaptions",
    "setCaptionSettings",
    "putCaptionTranslation",
    "removeCaptionTranslation",
    "setVocabulary",
    "setWordText",
    "removeWords",
    "transcribe",
    "exportCaptions",
    "setAudioSettings",
    "configureAvatar",
    "ensureAvatarIdleLoop",
    "switchClipCameraSource",
    "editNarration",
    "transcribeFile",
    "transcribeClip",
    "exportVideo",
];

const OPENSCREEN_PAID_MEDIA_TOOLS: &[&str] = &[
    "generateAvatarClip",
    "generateAvatarTimeline",
    "insertTranscriptSpeech",
    "generateTranscriptVoice",
];

enum ParsedToolNamespace<'a> {
    OpenScreen(&'a str),
    OtherNamespace,
    Unprefixed(&'a str),
}

fn parse_tool_namespace(raw_name: &str) -> ParsedToolNamespace<'_> {
    let trimmed = raw_name.trim();
    // 1. Standard MCP prefix: `mcp__<server>__<tool>`
    if let Some(rest) = trimmed
        .strip_prefix("mcp__")
        .or_else(|| trimmed.strip_prefix("MCP__"))
    {
        if let Some((server, tool)) = rest.split_once("__") {
            if server.eq_ignore_ascii_case("openscreen") {
                return ParsedToolNamespace::OpenScreen(tool);
            }
            return ParsedToolNamespace::OtherNamespace;
        }
        return ParsedToolNamespace::OtherNamespace;
    }

    // 2. `<server>__<tool>`, `<server>/<tool>`, `<server>:<tool>`, or `<server>.<tool>`
    for sep in ["__", "/", ":", "."] {
        if let Some((server, tool)) = trimmed.split_once(sep) {
            if server.eq_ignore_ascii_case("openscreen") {
                return ParsedToolNamespace::OpenScreen(tool);
            }
            // Any other explicit namespace (e.g. `github/create_issue`, `fs:write_file`)
            // belongs to an external server or local subsystem.
            if !server.is_empty() && !tool.is_empty() {
                return ParsedToolNamespace::OtherNamespace;
            }
        }
    }

    ParsedToolNamespace::Unprefixed(trimmed)
}

fn looks_like_read_tool(bare_name: &str) -> bool {
    let lower = bare_name.to_ascii_lowercase();
    lower.starts_with("get")
        || lower.starts_with("list")
        || lower.starts_with("read")
        || lower.starts_with("review")
        || lower.starts_with("check")
        || lower.starts_with("validate")
}

fn allow_paid_is_explicitly_false(raw_input: Option<&Value>) -> bool {
    let Some(input) = raw_input else {
        return false;
    };
    input
        .get("allowPaid")
        .or_else(|| input.get("allow_paid"))
        .and_then(Value::as_bool)
        == Some(false)
}

/// Unwrap generic MCP dispatch wrappers such as Antigravity's `call_mcp_tool`
/// (`rawInput: { ServerName: "openscreen", ToolName: "addZooms", Arguments: {...} }`).
fn unwrap_mcp_wrapper<'a>(
    tool_name: &'a str,
    raw_input: Option<&'a Value>,
) -> Option<(&'a str, &'a str, Option<&'a Value>)> {
    let bare = tool_name
        .trim()
        .rsplit(['/', ':', '.'])
        .next()
        .unwrap_or(tool_name.trim());
    if !bare.eq_ignore_ascii_case("call_mcp_tool") {
        return None;
    }
    let input = raw_input?;
    let server = str_field(input, &["ServerName", "serverName", "server_name", "server"])?;
    let inner_tool = str_field(input, &["ToolName", "toolName", "tool_name", "tool"])?;
    let inner_args = input
        .get("Arguments")
        .or_else(|| input.get("arguments"))
        .or_else(|| input.get("args"));
    Some((server, inner_tool, inner_args))
}

/// Classify an ACP tool call or permission request into a [`PermissionScope`].
///
/// Recognizes bare OpenScreen MCP tool names, namespaced forms
/// (`mcp__openscreen__<tool>`, `openscreen/<tool>`, `openscreen:<tool>`,
/// `openscreen.<tool>`, `openscreen__<tool>`), and Antigravity's `call_mcp_tool`
/// wrapper (`{ ServerName: "openscreen", ToolName: "<tool>", Arguments: ... }`).
/// Any tool belonging to another MCP server or local runtime (`bash`, `write_file`,
/// `terminal`, etc.) is strictly classified as [`PermissionScope::ExternalLocalAction`].
pub fn classify_permission_scope(tool_name: &str, raw_input: Option<&Value>) -> PermissionScope {
    let (explicit_openscreen, bare, effective_input) =
        if let Some((server, inner_tool, inner_args)) = unwrap_mcp_wrapper(tool_name, raw_input) {
            if !server.eq_ignore_ascii_case("openscreen") {
                return PermissionScope::ExternalLocalAction;
            }
            (true, inner_tool, inner_args)
        } else {
            match parse_tool_namespace(tool_name) {
                ParsedToolNamespace::OtherNamespace => return PermissionScope::ExternalLocalAction,
                ParsedToolNamespace::OpenScreen(tool) => (true, tool, raw_input),
                ParsedToolNamespace::Unprefixed(tool) => (false, tool, raw_input),
            }
        };

    if bare.eq_ignore_ascii_case("generateNarration") {
        if allow_paid_is_explicitly_false(effective_input) {
            return PermissionScope::OpenScreenMcpMutation;
        }
        return PermissionScope::OpenScreenPaidMedia;
    }

    if OPENSCREEN_PAID_MEDIA_TOOLS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(bare))
    {
        return PermissionScope::OpenScreenPaidMedia;
    }

    if OPENSCREEN_READ_TOOLS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(bare))
    {
        return PermissionScope::OpenScreenMcpRead;
    }

    if OPENSCREEN_MUTATION_TOOLS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(bare))
    {
        return PermissionScope::OpenScreenMcpMutation;
    }

    // Forward-compatibility: unknown tools explicitly namespaced to `openscreen`
    // remain classified as OpenScreen rather than external local actions.
    if explicit_openscreen {
        if looks_like_read_tool(bare) {
            return PermissionScope::OpenScreenMcpRead;
        }
        return PermissionScope::OpenScreenMcpMutation;
    }

    PermissionScope::ExternalLocalAction
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionOptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    Other(String),
}

impl PermissionOptionKind {
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow_once" | "allowonce" | "allow" => Self::AllowOnce,
            "allow_always" | "allowalways" | "always" => Self::AllowAlways,
            "reject_once" | "rejectonce" | "reject" | "deny" | "deny_once" => Self::RejectOnce,
            "reject_always" | "rejectalways" | "deny_always" => Self::RejectAlways,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn is_allow(&self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }

    pub fn is_reject(&self) -> bool {
        matches!(self, Self::RejectOnce | Self::RejectAlways)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: PermissionOptionKind,
}

/// UI reply sent back to a pending agent `session/request_permission` prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionResponse {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    pub allow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcpErrorKind {
    AuthRequired,
    QuotaExceeded,
    RateLimited,
    ProcessSpawnFailed,
    ProcessExited,
    ProtocolError,
    Timeout,
    Cancelled,
    Unknown,
}

// ---------------------------------------------------------------------------
// Normalized UI event stream (C-ABI / Win32 / GTK4 / macOS JSON-ready)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AcpEvent {
    #[serde(rename_all = "camelCase")]
    Initialized {
        agent_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_version: Option<String>,
        supports_system_prompt: bool,
        supports_load_session: bool,
        models: Vec<ModelOption>,
        modes: Vec<ModeOption>,
        auth_methods: Vec<AuthMethodInfo>,
    },
    #[serde(rename_all = "camelCase")]
    SessionReady { session_id: String, resumed: bool },
    #[serde(rename_all = "camelCase")]
    TextDelta { text: String },
    #[serde(rename_all = "camelCase")]
    ThoughtDelta { text: String },
    #[serde(rename_all = "camelCase")]
    ToolCallStart {
        id: String,
        name: String,
        title: String,
        scope: PermissionScope,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args_summary: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ToolCallUpdate {
        id: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result_summary: Option<String>,
        is_error: bool,
    },
    #[serde(rename_all = "camelCase")]
    PermissionRequest {
        request_id: String,
        tool_name: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        scope: PermissionScope,
        options: Vec<PermissionOption>,
    },
    #[serde(rename_all = "camelCase")]
    PlanUpdate { entries: Vec<PlanEntry> },
    #[serde(rename_all = "camelCase")]
    TurnComplete { stop_reason: String },
    #[serde(rename_all = "camelCase")]
    AuthRequired {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness_id: Option<String>,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        login_command: Option<String>,
        auth_methods: Vec<AuthMethodInfo>,
        suggest_fal_fallback: bool,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        code: AcpErrorKind,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remediation: Option<String>,
        suggest_fal_fallback: bool,
    },
}

// ---------------------------------------------------------------------------
// Resilient `session/update` & `session/request_permission` parsers
// ---------------------------------------------------------------------------

fn truncate_summary(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn summarize_json_value(val: &Value, max_chars: usize) -> Option<String> {
    if val.is_null() {
        return None;
    }
    if let Some(s) = val.as_str() {
        if s.trim().is_empty() {
            return None;
        }
        return Some(truncate_summary(s, max_chars));
    }
    if let Some(arr) = val.as_array() {
        // Extract text from ACP content block arrays when present.
        let joined: Vec<&str> = arr
            .iter()
            .filter_map(|item| {
                item.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        item.get("content")
                            .and_then(|c| c.get("text"))
                            .and_then(Value::as_str)
                    })
                    .or_else(|| item.as_str())
            })
            .collect();
        if !joined.is_empty() {
            return Some(truncate_summary(&joined.join("\n"), max_chars));
        }
    }
    let serialized = serde_json::to_string(val).ok()?;
    if serialized == "{}" || serialized == "[]" {
        return None;
    }
    Some(truncate_summary(&serialized, max_chars))
}

fn extract_chunk_text(update: &Value) -> Option<String> {
    if let Some(content) = update.get("content") {
        if let Some(s) = content.as_str() {
            return Some(s.to_string());
        }
        if let Some(s) = content.get("text").and_then(Value::as_str) {
            return Some(s.to_string());
        }
        if let Some(arr) = content.as_array() {
            let mut buf = String::new();
            for item in arr {
                if let Some(s) = item.get("text").and_then(Value::as_str) {
                    buf.push_str(s);
                } else if let Some(s) = item.as_str() {
                    buf.push_str(s);
                }
            }
            if !buf.is_empty() {
                return Some(buf);
            }
        }
    }
    if let Some(s) = update
        .get("text")
        .or_else(|| update.get("delta"))
        .and_then(Value::as_str)
    {
        return Some(s.to_string());
    }
    None
}

/// Parse an ACP `session/update` notification payload into a normalized [`AcpEvent`].
///
/// Accepts both nested `{ "sessionId": ..., "update": { "sessionUpdate": ... } }`
/// and flat `{ "sessionUpdate": ... }` encodings in camelCase or snake_case.
/// Unknown or informational update types gracefully return `None`.
pub fn parse_session_update(params: &Value) -> Option<AcpEvent> {
    let update = params
        .get("update")
        .filter(|v| v.is_object())
        .unwrap_or(params);

    let kind_raw = str_field(update, &["sessionUpdate", "session_update", "type", "kind"])?;
    let kind_norm = kind_raw.to_ascii_lowercase().replace('-', "_");

    match kind_norm.as_str() {
        "agent_message_chunk" | "agentmessagechunk" | "text_delta" | "textdelta" => {
            let text = extract_chunk_text(update)?;
            if text.is_empty() {
                return None;
            }
            Some(AcpEvent::TextDelta { text })
        }
        "agent_thought_chunk" | "agentthoughtchunk" | "thought_delta" | "thoughtdelta" => {
            let text = extract_chunk_text(update)?;
            if text.is_empty() {
                return None;
            }
            Some(AcpEvent::ThoughtDelta { text })
        }
        "tool_call" | "toolcall" => {
            let id = str_field(update, &["toolCallId", "tool_call_id", "id"])
                .unwrap_or("tool-call")
                .to_string();
            let raw_name = str_field(update, &["name", "toolName", "tool_name", "title", "kind"])
                .unwrap_or("unknown_tool");
            let raw_input = update
                .get("rawInput")
                .or_else(|| update.get("raw_input"))
                .or_else(|| update.get("input"))
                .or_else(|| update.get("arguments"));
            let scope = classify_permission_scope(raw_name, raw_input);
            let (name, args_for_summary) =
                if let Some((server, inner_tool, inner_args)) = unwrap_mcp_wrapper(raw_name, raw_input)
                {
                    let display = if server.eq_ignore_ascii_case("openscreen") {
                        inner_tool.to_string()
                    } else {
                        format!("{server}/{inner_tool}")
                    };
                    (display, inner_args.or(raw_input))
                } else {
                    (raw_name.to_string(), raw_input)
                };
            let title = str_field(update, &["title", "name", "toolName", "tool_name"])
                .unwrap_or(&name)
                .to_string();
            let args_summary = args_for_summary.and_then(|v| summarize_json_value(v, 240));
            Some(AcpEvent::ToolCallStart {
                id,
                name,
                title,
                scope,
                args_summary,
            })
        }
        "tool_call_update" | "toolcallupdate" => {
            let id = str_field(update, &["toolCallId", "tool_call_id", "id"])
                .unwrap_or("tool-call")
                .to_string();
            let status = str_field(update, &["status", "state"])
                .unwrap_or("in_progress")
                .to_string();
            let raw_output = update
                .get("rawOutput")
                .or_else(|| update.get("raw_output"))
                .or_else(|| update.get("output"))
                .or_else(|| update.get("result"))
                .or_else(|| update.get("content"));
            let result_summary = raw_output.and_then(|v| summarize_json_value(v, 320));
            let is_error = bool_field(update, &["isError", "is_error"]).unwrap_or_else(|| {
                let s = status.to_ascii_lowercase();
                s == "failed" || s == "error" || s == "rejected"
            });
            Some(AcpEvent::ToolCallUpdate {
                id,
                status,
                result_summary,
                is_error,
            })
        }
        "plan" | "plan_update" | "planupdate" => {
            let entries_arr = update.get("entries").and_then(Value::as_array)?;
            let entries: Vec<PlanEntry> = entries_arr
                .iter()
                .filter_map(|entry| {
                    let content = str_field(entry, &["content", "title", "text"])?.to_string();
                    let priority = str_field(entry, &["priority"]).map(str::to_string);
                    let status = str_field(entry, &["status"])
                        .unwrap_or("pending")
                        .to_string();
                    Some(PlanEntry {
                        content,
                        priority,
                        status,
                    })
                })
                .collect();
            Some(AcpEvent::PlanUpdate { entries })
        }
        _ => None,
    }
}

/// Parse an agent-initiated `session/request_permission` JSON-RPC request into
/// a normalized [`AcpEvent::PermissionRequest`] and its parsed [`PermissionOption`] list.
pub fn parse_permission_request(
    rpc_id: &JsonRpcId,
    params: &Value,
) -> (AcpEvent, Vec<PermissionOption>) {
    let tool_call = params
        .get("toolCall")
        .or_else(|| params.get("tool_call"))
        .unwrap_or(&Value::Null);

    let raw_tool_name = str_field(tool_call, &["name", "toolName", "tool_name"])
        .or_else(|| str_field(params, &["toolName", "tool_name", "name"]))
        .or_else(|| str_field(tool_call, &["title", "kind"]))
        .or_else(|| str_field(params, &["title", "kind"]))
        .unwrap_or("unknown_tool");

    let raw_input = tool_call
        .get("rawInput")
        .or_else(|| tool_call.get("raw_input"))
        .or_else(|| tool_call.get("input"))
        .or_else(|| params.get("rawInput"))
        .or_else(|| params.get("raw_input"))
        .or_else(|| params.get("input"));

    let scope = classify_permission_scope(raw_tool_name, raw_input);

    let (tool_name, desc_value) = if let Some((server, inner_tool, inner_args)) =
        unwrap_mcp_wrapper(raw_tool_name, raw_input)
    {
        let display = if server.eq_ignore_ascii_case("openscreen") {
            inner_tool.to_string()
        } else {
            format!("{server}/{inner_tool}")
        };
        (display, inner_args.or(raw_input))
    } else {
        (raw_tool_name.to_string(), raw_input)
    };

    let title = str_field(tool_call, &["title", "name"])
        .or_else(|| str_field(params, &["title", "name"]))
        .unwrap_or(&tool_name)
        .to_string();

    let description = str_field(params, &["description", "message"])
        .or_else(|| str_field(tool_call, &["description"]))
        .map(str::to_string)
        .or_else(|| desc_value.and_then(|v| summarize_json_value(v, 240)));

    let options: Vec<PermissionOption> = params
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|opt| {
                    let option_id = str_field(opt, &["optionId", "option_id", "id"])?.to_string();
                    let name = str_field(opt, &["name", "label", "title"])
                        .unwrap_or(&option_id)
                        .to_string();
                    let kind_raw = str_field(opt, &["kind", "type"]).unwrap_or("allow_once");
                    Some(PermissionOption {
                        option_id,
                        name,
                        kind: PermissionOptionKind::from_wire(kind_raw),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let event = AcpEvent::PermissionRequest {
        request_id: rpc_id.to_string(),
        tool_name,
        title,
        description,
        scope,
        options: options.clone(),
    };
    (event, options)
}

// ---------------------------------------------------------------------------
// OAuth / Quota / Auth error classifier
// ---------------------------------------------------------------------------

/// Classify an agent JSON-RPC or turn error into an actionable [`AcpEvent`],
/// returning official CLI login remediation and `suggest_fal_fallback: true`
/// for authentication, quota, and rate-limit failures.
pub fn classify_agent_error(
    harness_id: Option<HarnessId>,
    rpc_code: Option<i64>,
    message: &str,
    data: Option<&Value>,
    auth_methods: &[AuthMethodInfo],
) -> AcpEvent {
    let data_text = data
        .map(|v| {
            if let Some(s) = v.as_str() {
                s.to_string()
            } else {
                v.to_string()
            }
        })
        .unwrap_or_default();
    let combined = format!("{message} {data_text}").to_ascii_lowercase();

    let login_command = harness_id
        .and_then(HarnessId::official_login_command)
        .map(str::to_string);
    let harness_str = harness_id.map(|h| h.as_str().to_string());

    // 1. Cancellation check
    if rpc_code == Some(-32800)
        || combined.contains("request cancelled")
        || combined.contains("request canceled")
        || combined.trim() == "cancelled"
        || combined.trim() == "canceled"
    {
        return AcpEvent::Error {
            code: AcpErrorKind::Cancelled,
            message: message.to_string(),
            remediation: None,
            suggest_fal_fallback: false,
        };
    }

    // 2. Authentication / OAuth failure check
    let has_auth_keyword = combined.contains("auth_required")
        || combined.contains("authentication required")
        || combined.contains("authentication failed")
        || combined.contains("not logged in")
        || combined.contains("not authenticated")
        || combined.contains("unauthenticated")
        || combined.contains("unauthorized")
        || combined.contains("invalid api key")
        || combined.contains("incorrect api key")
        || combined.contains("invalid_api_key")
        || combined.contains("api key not valid")
        || combined.contains("missing api key")
        || combined.contains("expired token")
        || combined.contains("please login")
        || combined.contains("please log in")
        || combined.contains("sign in required")
        || combined.contains("login required")
        || combined.contains("http 401")
        || combined.contains("status 401")
        || combined.contains("401 ")
        || combined.contains(" 401")
        || combined.contains("http 403")
        || combined.contains("status 403")
        || combined.contains("403 forbidden");

    let is_acp_auth_code = rpc_code == Some(-32000)
        && (has_auth_keyword
            || combined.contains("auth")
            || data
                .and_then(|d| d.get("code"))
                .and_then(Value::as_str)
                .is_some_and(|c| c.eq_ignore_ascii_case("auth_required")));

    if is_acp_auth_code || has_auth_keyword {
        return AcpEvent::AuthRequired {
            harness_id: harness_str,
            message: message.to_string(),
            login_command,
            auth_methods: auth_methods.to_vec(),
            suggest_fal_fallback: true,
        };
    }

    // 3. Quota / Extra Usage / Rate limit check
    let is_quota = combined.contains("quota")
        || combined.contains("extra usage")
        || combined.contains("credit balance")
        || combined.contains("insufficient_quota")
        || combined.contains("usage limit")
        || combined.contains("out of credits")
        || combined.contains("billing limit")
        || combined.contains("spending limit");
    let is_rate_limit = combined.contains("429")
        || combined.contains("rate limit")
        || combined.contains("rate_limit")
        || combined.contains("too many requests");

    if is_quota || is_rate_limit {
        let code = if is_quota {
            AcpErrorKind::QuotaExceeded
        } else {
            AcpErrorKind::RateLimited
        };
        let remediation = match login_command {
            Some(cmd) => format!(
                "Check your plan quota or switch to OpenCode with your fal.ai key (or re-authenticate via `{cmd}`)."
            ),
            None => "Check your provider quota/billing or switch to OpenCode with your fal.ai key."
                .to_string(),
        };
        return AcpEvent::Error {
            code,
            message: message.to_string(),
            remediation: Some(remediation),
            suggest_fal_fallback: true,
        };
    }

    // 4. Generic protocol/runtime error
    AcpEvent::Error {
        code: AcpErrorKind::ProtocolError,
        message: message.to_string(),
        remediation: None,
        suggest_fal_fallback: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn initialize_params_disables_fs_and_terminal() {
        let params = InitializeParams::openscreen("3.0.0-rc.12");
        let val = serde_json::to_value(&params).unwrap();
        assert_eq!(val["protocolVersion"], 1);
        assert_eq!(val["clientCapabilities"]["fs"]["readTextFile"], false);
        assert_eq!(val["clientCapabilities"]["fs"]["writeTextFile"], false);
        assert_eq!(val["clientCapabilities"]["terminal"], false);
        assert_eq!(val["clientInfo"]["name"], "openscreen");
        assert_eq!(val["clientInfo"]["title"], "OpenScreen");
        assert_eq!(val["clientInfo"]["version"], "3.0.0-rc.12");
    }

    #[test]
    fn mcp_server_spec_redacts_bearer_in_debug() {
        let spec = McpServerSpec::openscreen_http("http://127.0.0.1:4321/mcp", "tok_super_secret");
        let dbg = format!("{spec:?}");
        assert!(!dbg.contains("tok_super_secret"));
        assert!(dbg.contains("[REDACTED]"));

        // Wire JSON preserves the exact Authorization header.
        let wire = serde_json::to_value(&spec).unwrap();
        assert_eq!(wire["type"], "http");
        assert_eq!(wire["name"], "openscreen");
        assert_eq!(wire["url"], "http://127.0.0.1:4321/mcp");
        assert_eq!(wire["headers"][0]["name"], "Authorization");
        assert_eq!(wire["headers"][0]["value"], "Bearer tok_super_secret");
    }

    #[test]
    fn permission_scope_classifies_openscreen_paid_and_external_tools() {
        // Read-only OpenScreen tools
        assert_eq!(
            classify_permission_scope("getProjectSummary", None),
            PermissionScope::OpenScreenMcpRead
        );
        assert_eq!(
            classify_permission_scope("mcp__openscreen__listSkills", None),
            PermissionScope::OpenScreenMcpRead
        );
        assert_eq!(
            classify_permission_scope("openscreen/getSkill", None),
            PermissionScope::OpenScreenMcpRead
        );

        // Mutating OpenScreen tools
        assert_eq!(
            classify_permission_scope("addZoom", None),
            PermissionScope::OpenScreenMcpMutation
        );
        assert_eq!(
            classify_permission_scope("mcp__openscreen__editNarration", None),
            PermissionScope::OpenScreenMcpMutation
        );
        assert_eq!(
            classify_permission_scope("openscreen:setEditorSettings", None),
            PermissionScope::OpenScreenMcpMutation
        );
        // generateNarration cached-only (allowPaid: false) -> mutation, NOT paid
        let cached_args = json!({ "reviewId": "r1", "allowPaid": false });
        assert_eq!(
            classify_permission_scope("mcp__openscreen__generateNarration", Some(&cached_args)),
            PermissionScope::OpenScreenMcpMutation
        );

        // Paid fal.ai media tools
        let paid_args = json!({ "reviewId": "r1", "allowPaid": true });
        assert_eq!(
            classify_permission_scope("mcp__openscreen__generateNarration", Some(&paid_args)),
            PermissionScope::OpenScreenPaidMedia
        );
        // generateNarration with omitted args conservatively flags PaidMedia
        assert_eq!(
            classify_permission_scope("generateNarration", None),
            PermissionScope::OpenScreenPaidMedia
        );
        assert_eq!(
            classify_permission_scope("generateAvatarClip", None),
            PermissionScope::OpenScreenPaidMedia
        );
        assert_eq!(
            classify_permission_scope("mcp__openscreen__generateAvatarTimeline", None),
            PermissionScope::OpenScreenPaidMedia
        );
        assert_eq!(
            classify_permission_scope("insertTranscriptSpeech", None),
            PermissionScope::OpenScreenPaidMedia
        );

        // External / out-of-scope actions
        assert_eq!(
            classify_permission_scope("bash", None),
            PermissionScope::ExternalLocalAction
        );
        assert_eq!(
            classify_permission_scope("write_file", None),
            PermissionScope::ExternalLocalAction
        );
        assert_eq!(
            classify_permission_scope("mcp__github__create_issue", None),
            PermissionScope::ExternalLocalAction
        );
        assert_eq!(
            classify_permission_scope("mcp__filesystem__addZoom", None),
            PermissionScope::ExternalLocalAction
        );
    }

    #[test]
    fn parse_session_update_handles_nested_and_flat_variants() {
        let nested_text = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Hello " }
            }
        });
        assert_eq!(
            parse_session_update(&nested_text),
            Some(AcpEvent::TextDelta {
                text: "Hello ".to_string()
            })
        );

        let flat_thought = json!({
            "session_update": "agentThoughtChunk",
            "text": "Planning zooms"
        });
        assert_eq!(
            parse_session_update(&flat_thought),
            Some(AcpEvent::ThoughtDelta {
                text: "Planning zooms".to_string()
            })
        );

        let tool_start = json!({
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc_1",
                "name": "mcp__openscreen__addZoom",
                "title": "Add zoom region",
                "rawInput": { "startMs": 1000, "endMs": 2500, "depth": 3 }
            }
        });
        match parse_session_update(&tool_start) {
            Some(AcpEvent::ToolCallStart {
                id,
                name,
                scope,
                args_summary,
                ..
            }) => {
                assert_eq!(id, "tc_1");
                assert_eq!(name, "mcp__openscreen__addZoom");
                assert_eq!(scope, PermissionScope::OpenScreenMcpMutation);
                assert!(args_summary.unwrap().contains("2500"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let plan = json!({
            "update": {
                "sessionUpdate": "plan",
                "entries": [
                    { "content": "Inspect project", "priority": "high", "status": "completed" },
                    { "content": "Add zooms", "status": "in_progress" }
                ]
            }
        });
        match parse_session_update(&plan) {
            Some(AcpEvent::PlanUpdate { entries }) => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].status, "completed");
                assert_eq!(entries[1].content, "Add zooms");
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Unknown update type does not error.
        let unknown = json!({ "update": { "sessionUpdate": "future_vendor_hint", "x": 1 } });
        assert_eq!(parse_session_update(&unknown), None);
    }

    #[test]
    fn classify_agent_error_handles_auth_and_quota_with_remediation() {
        let auth = classify_agent_error(
            Some(HarnessId::ClaudeCode),
            Some(-32000),
            "Authentication required: auth_required",
            Some(&json!({ "code": "auth_required" })),
            &[AuthMethodInfo {
                id: "oauth".into(),
                name: "Claude Login".into(),
                description: None,
            }],
        );
        match auth {
            AcpEvent::AuthRequired {
                harness_id,
                login_command,
                suggest_fal_fallback,
                auth_methods,
                ..
            } => {
                assert_eq!(harness_id.as_deref(), Some("claude-code"));
                assert_eq!(login_command.as_deref(), Some("claude login"));
                assert!(suggest_fal_fallback);
                assert_eq!(auth_methods.len(), 1);
            }
            other => panic!("expected AuthRequired, got {other:?}"),
        }

        let quota = classify_agent_error(
            Some(HarnessId::Codex),
            Some(-32001),
            "HTTP 429: credit balance / extra usage quota exceeded",
            None,
            &[],
        );
        match quota {
            AcpEvent::Error {
                code,
                remediation,
                suggest_fal_fallback,
                ..
            } => {
                assert_eq!(code, AcpErrorKind::QuotaExceeded);
                assert!(suggest_fal_fallback);
                assert!(remediation.unwrap().contains("codex login"));
            }
            other => panic!("expected QuotaExceeded Error, got {other:?}"),
        }
    }

    #[test]
    fn acp_event_serializes_with_camel_case_kind_tag() {
        let ev = AcpEvent::TurnComplete {
            stop_reason: "end_turn".to_string(),
        };
        let val = serde_json::to_value(&ev).unwrap();
        assert_eq!(val["kind"], "turnComplete");
        assert_eq!(val["stopReason"], "end_turn");
    }

    #[test]
    fn parse_session_new_and_permission_request_variants() {
        let new_res = parse_session_new_result(&json!({
            "sessionId": "s-42",
            "models": {
                "availableModels": [
                    { "modelId": "fal/google/gemini-4-hydrogen", "name": "Gemini 4 Hydrogen" }
                ]
            },
            "modes": {
                "availableModes": [
                    { "id": "edit", "name": "Edit" }
                ]
            }
        }))
        .unwrap();
        assert_eq!(new_res.session_id, "s-42");
        assert_eq!(new_res.models.len(), 1);
        assert_eq!(new_res.modes.len(), 1);

        let (perm_ev, opts) = parse_permission_request(
            &JsonRpcId::String("req-9".into()),
            &json!({
                "toolCall": {
                    "name": "mcp__openscreen__generateNarration",
                    "title": "Generate paid voice",
                    "rawInput": { "reviewId": "r1", "allowPaid": true }
                },
                "options": [
                    { "optionId": "allow_once", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "reject_once", "name": "Reject", "kind": "reject_once" }
                ]
            }),
        );
        assert_eq!(opts.len(), 2);
        assert!(opts[0].kind.is_allow());
        assert!(opts[1].kind.is_reject());
        assert!(matches!(
            perm_ev,
            AcpEvent::PermissionRequest {
                scope: PermissionScope::OpenScreenPaidMedia,
                ..
            }
        ));
    }

    #[test]
    fn real_wire_agy_call_mcp_tool_unwraps_openscreen_vs_external_and_paid() {
        // Real Antigravity ACP Server 1.6.4 `tool_call` & `permissionRequest` wire format:
        let read_ev = parse_session_update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call_1",
            "name": "call_mcp_tool",
            "title": "MCP Tool getCurrentDocument",
            "rawInput": {
                "ServerName": "openscreen",
                "ToolName": "getCurrentDocument",
                "Arguments": {}
            }
        }))
        .expect("tool_call event");
        assert!(matches!(
            read_ev,
            AcpEvent::ToolCallStart {
                ref name,
                scope: PermissionScope::OpenScreenMcpRead,
                ..
            } if name == "getCurrentDocument"
        ));

        let (mut_ev, _) = parse_permission_request(
            &JsonRpcId::Number(2),
            &json!({
                "toolCall": {
                    "name": "call_mcp_tool",
                    "title": "MCP Tool addZooms",
                    "rawInput": {
                        "ServerName": "openscreen",
                        "ToolName": "addZooms",
                        "Arguments": { "zooms": [{ "startSec": 0.5, "endSec": 2.0, "depth": 2 }] }
                    }
                },
                "options": [
                    { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "deny", "name": "Deny", "kind": "reject_once" }
                ]
            }),
        );
        assert!(matches!(
            mut_ev,
            AcpEvent::PermissionRequest {
                ref tool_name,
                scope: PermissionScope::OpenScreenMcpMutation,
                ..
            } if tool_name == "addZooms"
        ));

        // Paid media inside `call_mcp_tool` wrapper must still classify as OpenScreenPaidMedia
        let (paid_ev, _) = parse_permission_request(
            &JsonRpcId::Number(3),
            &json!({
                "toolCall": {
                    "name": "call_mcp_tool",
                    "rawInput": {
                        "ServerName": "openscreen",
                        "ToolName": "generateNarration",
                        "Arguments": { "reviewId": "r1", "allowPaid": true }
                    }
                },
                "options": []
            }),
        );
        assert!(matches!(
            paid_ev,
            AcpEvent::PermissionRequest {
                ref tool_name,
                scope: PermissionScope::OpenScreenPaidMedia,
                ..
            } if tool_name == "generateNarration"
        ));

        // External MCP server inside `call_mcp_tool` stays ExternalLocalAction
        let (ext_ev, _) = parse_permission_request(
            &JsonRpcId::Number(4),
            &json!({
                "toolCall": {
                    "name": "call_mcp_tool",
                    "rawInput": {
                        "ServerName": "github",
                        "ToolName": "create_issue",
                        "Arguments": {}
                    }
                },
                "options": []
            }),
        );
        assert!(matches!(
            ext_ev,
            AcpEvent::PermissionRequest {
                ref tool_name,
                scope: PermissionScope::ExternalLocalAction,
                ..
            } if tool_name == "github/create_issue"
        ));
    }

    #[test]
    fn real_wire_opencode_config_options_and_incorrect_api_key_error() {
        // Real OpenCode 1.19.3 `session/new` response using `configOptions`:
        let res = parse_session_new_result(&json!({
            "sessionId": "ses_123",
            "configOptions": [
                {
                    "id": "model",
                    "name": "Model",
                    "category": "model",
                    "type": "select",
                    "currentValue": "opencode/big-pickle",
                    "options": [
                        { "value": "openai/gpt-5.4-mini", "name": "OpenAI/GPT-5.4 Mini" },
                        { "value": "fal/google/gemini-4-hydrogen", "name": "Gemini 4 Hydrogen" }
                    ]
                },
                {
                    "id": "mode",
                    "name": "Mode",
                    "category": "mode",
                    "type": "select",
                    "currentValue": "build",
                    "options": [
                        { "value": "build", "name": "build", "description": "Default agent" },
                        { "value": "plan", "name": "plan", "description": "Read-only plan mode" }
                    ]
                }
            ]
        }))
        .unwrap();
        assert_eq!(res.session_id, "ses_123");
        assert_eq!(res.models.len(), 2);
        assert_eq!(res.models[0].id, "openai/gpt-5.4-mini");
        assert_eq!(res.modes.len(), 2);
        assert_eq!(res.modes[1].id, "plan");

        // Real OpenCode 1.19.3 OpenAI bad-key error:
        let ev = classify_agent_error(
            Some(HarnessId::OpenCode),
            Some(-32603),
            "Internal error: Incorrect API key provided: sk-****.",
            Some(&json!({ "service": "session", "errorName": "APIError" })),
            &[],
        );
        assert!(matches!(
            ev,
            AcpEvent::AuthRequired {
                suggest_fal_fallback: true,
                ..
            }
        ));
    }
}
