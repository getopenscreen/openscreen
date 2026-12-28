//! Pure-Rust, zero-Tokio Agent Client Protocol (ACP) client crate powering
//! OpenScreen's unified Chat harness across Windows, macOS, and Linux.
//!
//! # Modules
//! - [`protocol`]: JSON-RPC 2.0 ACP wire types, permission scope classifier,
//!   OAuth/quota error classifier, and C-ABI-friendly normalized [`AcpEvent`] stream.
//! - [`harnesses`]: Built-in harness catalog (`OpenCode`, `ClaudeCode`, `Codex`,
//!   `Antigravity`, `DeepSeekHarness`, `Custom`), enriched cross-platform PATH
//!   detection, Node/adapter diagnostics, sandbox awareness, isolated
//!   OpenCode + `fal.ai` configuration, ACP Registry parser, and first-turn
//!   OpenScreen context injection.
//! - [`client`]: Stdio child process lifecycle with cross-platform process-tree
//!   termination (Win32 Job Objects / Unix process groups), streaming JSON-RPC
//!   I/O, cancellation, interactive permission responses, and secret redaction.

pub mod client;
pub mod harnesses;
pub mod protocol;

pub use client::AcpClientHandle;
pub use harnesses::{
    build_enriched_search_paths, build_first_turn_context_header, build_openscreen_system_prompt,
    compose_prompt_text, detect_all_harnesses, detect_custom_harness, detect_harness_with_env,
    detect_sandbox_kind, detect_sandbox_kind_from_env, fetch_acp_registry_json, is_http_404_error,
    opencode_managed_install_spec, parse_checksum_manifest_for_asset, parse_registry_json,
    prepare_opencode_fal_config, resolve_binary_in_paths, resolve_checksum_from_spec,
    verify_sha256_hex, AcpLaunchSpec, DetectionSource, FalModelSpec, HarnessDetectionReport,
    HarnessDetectionStatus, HarnessId, HarnessMetadata, LaunchEnv, ManagedInstallSpec,
    OpenCodeFalConfig, ProjectContextSummary, RegistryAgentSpec, SandboxKind, SearchEnv,
    SecretString, TargetOs, ACP_REGISTRY_URL, FAL_LLM_DEFAULT_MODELS, FAL_OPENROUTER_BASE_URL,
};
pub use protocol::{
    classify_agent_error, classify_permission_scope, parse_incoming_message,
    parse_initialize_result, parse_permission_request, parse_session_new_result,
    parse_session_update, AcpErrorKind, AcpEvent, AuthMethodInfo, CancelSessionParams,
    ClientCapabilities, ClientInfo, FsCapabilities, IncomingMessage, InitializeParams,
    InitializeResult, JsonRpcError, JsonRpcId, JsonRpcNotification, JsonRpcRequest,
    JsonRpcResponse, LoadSessionParams, McpEnvVar, McpHttpHeader, McpServerSpec, ModeOption,
    ModelOption, NewSessionParams, PermissionOption, PermissionOptionKind, PermissionResponse,
    PermissionScope, PlanEntry, PromptContentBlock, PromptParams, SessionNewResult,
    SetSessionModeParams, SetSessionModelParams, ACP_PROTOCOL_VERSION, CLIENT_NAME, CLIENT_TITLE,
};
