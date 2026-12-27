//! Windows native ACP Harness Wizard, Settings, and Chat Panel state & pure event reducer.
//!
//! Strictly platform-portable (zero `windows` crate dependency) so every wizard transition,
//! badge classification, event reduction, permission scope distinction, auth/quota remediation,
//! and session persistence roundtrip can be unit-tested deterministically.

use std::path::Path;

use openscreen_acp::{
    AcpErrorKind, AcpEvent, DetectionSource, HarnessDetectionStatus, HarnessId, ModeOption,
    ModelOption, PermissionOption, PermissionOptionKind, PermissionScope, PlanEntry,
    ProjectContextSummary, RegistryAgentSpec, SandboxKind, TargetOs,
};
use openscreen_app::acp_runtime::{
    detect_harnesses_for_app, load_acp_config, parse_harness_id, save_acp_config,
    AcpConnectOutcome, AcpConnectRequest, AcpDetectionSnapshot, AcpHarnessConfig,
    HarnessCatalogEntry, ACP_CONFIG_FILE,
};
use openscreen_app::chat_store::{
    build_resume_history_summary, ChatSessionRecord, PersistedChatEntry,
};
use openscreen_core::ai::{ChatMessage, ChatRole};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::next_unique_id;

/// Visual tone for granular per-harness readiness badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpBadgeKind {
    Ready,
    MissingAdapter,
    NotInstalled,
    SandboxBlocked,
}

/// Visual tone for inline diagnostic / status / error banners in ACP Wizard & Chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpBannerTone {
    Info,
    Success,
    Warning,
    Error,
}

/// Classified harness badge & diagnostic copy for UI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpBadgeInfo {
    pub kind: AcpBadgeKind,
    pub label: String,
    pub detail: String,
    pub install_steps: Vec<String>,
    pub supports_managed_install: bool,
    pub suggest_external_mcp_http: bool,
}

/// Classify a [`HarnessDetectionStatus`] into a UI badge kind, label, and diagnostic details.
pub fn classify_harness_badge(status: &HarnessDetectionStatus, fr: bool) -> AcpBadgeInfo {
    match status {
        HarnessDetectionStatus::Ready {
            resolved_path,
            source,
            ..
        } => {
            let label = match source {
                DetectionSource::ManagedInstall => {
                    if fr {
                        "Prêt (géré)"
                    } else {
                        "Ready (managed)"
                    }
                }
                DetectionSource::NpxAdapter => {
                    if fr {
                        "Prêt (npx)"
                    } else {
                        "Ready (npx)"
                    }
                }
                DetectionSource::NativeBinary | DetectionSource::CustomPath => {
                    if fr {
                        "Prêt"
                    } else {
                        "Ready"
                    }
                }
            };
            AcpBadgeInfo {
                kind: AcpBadgeKind::Ready,
                label: label.to_string(),
                detail: resolved_path.display().to_string(),
                install_steps: Vec::new(),
                supports_managed_install: false,
                suggest_external_mcp_http: false,
            }
        }
        HarnessDetectionStatus::MissingAdapter {
            missing_detail,
            install_hint,
            ..
        } => AcpBadgeInfo {
            kind: AcpBadgeKind::MissingAdapter,
            label: if fr {
                "Adaptateur manquant".to_string()
            } else {
                "Missing adapter".to_string()
            },
            detail: missing_detail.clone(),
            install_steps: vec![install_hint.clone()],
            supports_managed_install: false,
            suggest_external_mcp_http: false,
        },
        HarnessDetectionStatus::NotInstalled {
            install_steps_for_os,
            supports_managed_download,
        } => AcpBadgeInfo {
            kind: AcpBadgeKind::NotInstalled,
            label: if fr {
                "Non installé".to_string()
            } else {
                "Not installed".to_string()
            },
            detail: install_steps_for_os
                .first()
                .cloned()
                .unwrap_or_else(|| {
                    if fr {
                        "Non détecté sur cet ordinateur.".to_string()
                    } else {
                        "Not detected on this machine.".to_string()
                    }
                }),
            install_steps: install_steps_for_os.clone(),
            supports_managed_install: *supports_managed_download,
            suggest_external_mcp_http: false,
        },
        HarnessDetectionStatus::SandboxBlocked {
            reason,
            suggest_external_mcp_http,
        } => AcpBadgeInfo {
            kind: AcpBadgeKind::SandboxBlocked,
            label: if fr {
                "Bloqué (sandbox)".to_string()
            } else {
                "Sandbox blocked".to_string()
            },
            detail: reason.clone(),
            install_steps: Vec::new(),
            supports_managed_install: false,
            suggest_external_mcp_http: *suggest_external_mcp_http,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AcpConnectionPhase {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpToolCallStatus {
    Running,
    Done,
    Failed,
}

impl AcpToolCallStatus {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn label(self, fr: bool) -> &'static str {
        match self {
            Self::Running => {
                if fr {
                    "En cours"
                } else {
                    "Running"
                }
            }
            Self::Done => {
                if fr {
                    "Terminé"
                } else {
                    "Done"
                }
            }
            Self::Failed => {
                if fr {
                    "Échec"
                } else {
                    "Failed"
                }
            }
        }
    }

    pub fn from_wire(status: &str, is_error: bool) -> Self {
        let lower = status.trim().to_ascii_lowercase();
        if is_error || matches!(lower.as_str(), "failed" | "error" | "rejected" | "denied") {
            Self::Failed
        } else if matches!(
            lower.as_str(),
            "completed" | "done" | "success" | "succeeded" | "ok"
        ) {
            Self::Done
        } else {
            Self::Running
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpToolCallItem {
    pub id: String,
    pub name: String,
    pub title: String,
    pub scope: PermissionScope,
    pub status: AcpToolCallStatus,
    pub args_summary: Option<String>,
    pub result_summary: Option<String>,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpChatItem {
    UserMessage {
        text: String,
        checkpoint_idx: Option<usize>,
    },
    AssistantTurn {
        text: String,
        thought: String,
        thought_expanded: bool,
        tool_calls: Vec<AcpToolCallItem>,
        streaming: bool,
    },
    SystemNotice {
        text: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpPendingPermission {
    pub request_id: String,
    pub tool_name: String,
    pub title: String,
    pub description: Option<String>,
    pub scope: PermissionScope,
    pub options: Vec<PermissionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpAuthBanner {
    pub harness_id: Option<String>,
    pub title: String,
    pub message: String,
    pub login_command: Option<String>,
    pub suggest_fal_fallback: bool,
    pub is_quota: bool,
}

/// Side-effect signal returned by [`AcpUiState::apply_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpReduceEffect {
    None,
    Updated,
    TurnFinalized { error: Option<String> },
}

/// Load `<config_dir>/acp-config.json`, defaulting `allow_openscreen_edits` to `true`
/// when no config file exists yet so live editing works out of the box.
pub fn load_acp_config_for_ui(config_dir: &Path) -> AcpHarnessConfig {
    let path = config_dir.join(ACP_CONFIG_FILE);
    if path.is_file() {
        load_acp_config(config_dir)
    } else {
        AcpHarnessConfig {
            allow_openscreen_edits: true,
            ..AcpHarnessConfig::default()
        }
    }
}

/// Parse a space-separated argument string (supporting simple double/single quotes)
/// for the Custom ACP harness args field.
pub fn parse_custom_args_line(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Format a 1-click Live MCP HTTP connection snippet for sandboxed environments
/// where host ACP CLIs cannot be spawned directly.
pub fn format_live_mcp_snippet(harness_id: &str, mcp_url: &str, token: &str) -> String {
    let effective_url = if mcp_url.trim().is_empty() {
        "http://127.0.0.1:47291/mcp"
    } else {
        mcp_url.trim()
    };
    let effective_tok = if token.trim().is_empty() {
        "<OPENSCREEN_MCP_TOKEN>"
    } else {
        token.trim()
    };
    match parse_harness_id(harness_id) {
        Some(HarnessId::ClaudeCode) => {
            openscreen_app::mcp_runtime::claude_code_command(effective_url, effective_tok)
        }
        Some(HarnessId::Codex) => openscreen_app::mcp_runtime::codex_command(effective_url),
        _ => format!(
            "URL: {effective_url} | Header: Authorization: Bearer {effective_tok}"
        ),
    }
}

/// Pick the best ACP permission `option_id` matching `allow` from agent-advertised options.
pub fn choose_permission_option_id(options: &[PermissionOption], allow: bool) -> Option<String> {
    if allow {
        options
            .iter()
            .find(|o| matches!(o.kind, PermissionOptionKind::AllowOnce))
            .or_else(|| {
                options
                    .iter()
                    .find(|o| matches!(o.kind, PermissionOptionKind::AllowAlways))
            })
            .or_else(|| options.iter().find(|o| o.kind.is_allow()))
            .map(|o| o.option_id.clone())
    } else {
        options
            .iter()
            .find(|o| matches!(o.kind, PermissionOptionKind::RejectOnce))
            .or_else(|| {
                options
                    .iter()
                    .find(|o| matches!(o.kind, PermissionOptionKind::RejectAlways))
            })
            .or_else(|| options.iter().find(|o| o.kind.is_reject()))
            .map(|o| o.option_id.clone())
    }
}

/// Classify whether an ACP error requires surfacing the auth/quota remediation banner
/// with official login command + 1-click Switch to OpenCode + fal.ai shortcut.
/// Returns `(should_show_banner, is_quota_or_rate_limit)`.
pub fn error_looks_like_auth_or_quota(
    code: AcpErrorKind,
    message: &str,
    suggest_fal_fallback: bool,
) -> (bool, bool) {
    if matches!(code, AcpErrorKind::Cancelled) {
        return (false, false);
    }
    let lower = message.to_ascii_lowercase();
    let is_quota = matches!(
        code,
        AcpErrorKind::QuotaExceeded | AcpErrorKind::RateLimited
    ) || lower.contains("429")
        || lower.contains("quota")
        || lower.contains("extra usage")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("credit balance")
        || lower.contains("insufficient_quota")
        || lower.contains("usage limit")
        || lower.contains("too many requests");
    let is_auth = matches!(code, AcpErrorKind::AuthRequired)
        || lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("unauthenticated")
        || lower.contains("auth_required")
        || lower.contains("not logged in")
        || lower.contains("login required")
        || lower.contains("invalid api key")
        || lower.contains("missing api key");
    (suggest_fal_fallback || is_auth || is_quota, is_quota)
}

/// Extract a copyable shell command from an install hint / step string.
pub fn extract_copyable_command(steps: &[String]) -> Option<String> {
    for step in steps {
        let trimmed = step.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Prefer command after `:` when formatted like "Install Claude Code: irm ..."
        if let Some((_, rhs)) = trimmed.split_once(": ") {
            let cmd = rhs.trim();
            if !cmd.is_empty() {
                return Some(cmd.to_string());
            }
        }
        // Prefer backticked command if present
        if let Some(start) = trimmed.find('`') {
            if let Some(end) = trimmed[start + 1..].find('`') {
                let cmd = trimmed[start + 1..start + 1 + end].trim();
                if !cmd.is_empty() {
                    return Some(cmd.to_string());
                }
            }
        }
    }
    steps
        .first()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Build an offline default [`AcpDetectionSnapshot`] covering all built-in harnesses + Custom
/// so initial state always renders every harness card before/without touching the filesystem.
pub fn default_detection_snapshot(has_fal_key: bool) -> AcpDetectionSnapshot {
    let os = TargetOs::current();
    let mut harnesses = Vec::with_capacity(HarnessId::ALL_BUILTIN.len() + 1);
    for &id in HarnessId::ALL_BUILTIN {
        let meta = id.metadata(os);
        harnesses.push(HarnessCatalogEntry {
            id: id.as_str().to_string(),
            label: meta.display_name.to_string(),
            tagline: meta.tagline.to_string(),
            status: HarnessDetectionStatus::NotInstalled {
                install_steps_for_os: meta.install_steps.clone(),
                supports_managed_download: meta.supports_managed_download,
            },
            supports_fal_option: meta.supports_fal_direct,
            supports_managed_install: meta.supports_managed_download,
            login_command: meta.official_login_command.map(str::to_string),
            install_commands: meta.install_steps,
        });
    }
    let custom_meta = HarnessId::Custom.metadata(os);
    harnesses.push(HarnessCatalogEntry {
        id: HarnessId::Custom.as_str().to_string(),
        label: custom_meta.display_name.to_string(),
        tagline: custom_meta.tagline.to_string(),
        status: HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: custom_meta.install_steps.clone(),
            supports_managed_download: false,
        },
        supports_fal_option: false,
        supports_managed_install: false,
        login_command: None,
        install_commands: custom_meta.install_steps,
    });
    AcpDetectionSnapshot {
        sandbox_kind: SandboxKind::None,
        has_fal_key,
        harnesses,
    }
}

/// Complete ACP Harness Wizard, Settings, and Chat Panel UI state held on `EditorPilotState`.
#[derive(Debug, Clone)]
pub struct AcpUiState {
    pub config: AcpHarnessConfig,
    pub selected_harness_id: String,
    pub detection: AcpDetectionSnapshot,
    pub custom_command_draft: String,
    pub custom_args_draft: String,
    pub registry_open: bool,
    pub registry_loading: bool,
    pub registry_error: Option<String>,
    pub registry_agents: Vec<RegistryAgentSpec>,
    pub installing_opencode: bool,
    pub install_status: Option<String>,
    pub install_error: Option<String>,
    pub phase: AcpConnectionPhase,
    pub active_harness_id: Option<String>,
    pub active_agent_name: Option<String>,
    pub active_agent_version: Option<String>,
    pub active_session_id: Option<String>,
    pub active_mcp_url: Option<String>,
    pub connection_error: Option<String>,
    pub wizard_override: bool,
    pub available_models: Vec<ModelOption>,
    pub available_modes: Vec<ModeOption>,
    pub active_model_id: Option<String>,
    pub active_mode_id: Option<String>,
    pub items: Vec<AcpChatItem>,
    pub streaming: bool,
    pub pending_permissions: Vec<AcpPendingPermission>,
    pub active_plan: Vec<PlanEntry>,
    pub auth_banner: Option<AcpAuthBanner>,
    pub status_message: Option<String>,
}

impl Default for AcpUiState {
    fn default() -> Self {
        Self {
            config: AcpHarnessConfig {
                allow_openscreen_edits: true,
                ..AcpHarnessConfig::default()
            },
            selected_harness_id: HarnessId::OpenCode.as_str().to_string(),
            detection: default_detection_snapshot(false),
            custom_command_draft: String::new(),
            custom_args_draft: String::new(),
            registry_open: false,
            registry_loading: false,
            registry_error: None,
            registry_agents: Vec::new(),
            installing_opencode: false,
            install_status: None,
            install_error: None,
            phase: AcpConnectionPhase::Disconnected,
            active_harness_id: None,
            active_agent_name: None,
            active_agent_version: None,
            active_session_id: None,
            active_mcp_url: None,
            connection_error: None,
            wizard_override: false,
            available_models: Vec::new(),
            available_modes: Vec::new(),
            active_model_id: None,
            active_mode_id: None,
            items: Vec::new(),
            streaming: false,
            pending_permissions: Vec::new(),
            active_plan: Vec::new(),
            auth_banner: None,
            status_message: None,
        }
    }
}

impl AcpUiState {
    /// Load persisted `acp-config.json` and probe available harnesses on the host.
    pub fn hydrate(&mut self, config_dir: &Path, has_fal_key: bool) {
        let cfg = load_acp_config_for_ui(config_dir);
        self.apply_loaded_config(cfg);
        self.detection = detect_harnesses_for_app(config_dir, has_fal_key);
    }

    pub fn apply_loaded_config(&mut self, cfg: AcpHarnessConfig) {
        self.selected_harness_id = cfg
            .harness_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| HarnessId::OpenCode.as_str().to_string());
        self.custom_command_draft = cfg.custom_command.clone().unwrap_or_default();
        self.custom_args_draft = cfg.custom_args.join(" ");
        self.active_model_id = cfg.model_id.clone();
        self.active_mode_id = cfg.mode_id.clone();
        self.config = cfg;
    }

    pub fn persist_config(&self, config_dir: &Path) -> anyhow::Result<()> {
        save_acp_config(config_dir, &self.config)
    }

    /// True when the Chat panel should render the inline ACP Harness Setup Wizard.
    pub fn should_show_wizard(&self) -> bool {
        self.wizard_override
            || self.config.harness_id.is_none()
            || self.phase != AcpConnectionPhase::Connected
    }

    /// True when connected or when a configured harness is detected as `Ready`.
    pub fn is_ready_or_connected(&self) -> bool {
        if self.phase == AcpConnectionPhase::Connected {
            return true;
        }
        let Some(ref hid) = self.config.harness_id else {
            return false;
        };
        self.harness_entry(hid)
            .is_some_and(|e| matches!(e.status, HarnessDetectionStatus::Ready { .. }))
    }

    pub fn harness_entry(&self, harness_id: &str) -> Option<&HarnessCatalogEntry> {
        let target = parse_harness_id(harness_id);
        self.detection.harnesses.iter().find(|h| {
            h.id.eq_ignore_ascii_case(harness_id)
                || (target.is_some() && parse_harness_id(&h.id) == target)
        })
    }

    pub fn selected_entry(&self) -> Option<&HarnessCatalogEntry> {
        self.harness_entry(&self.selected_harness_id)
            .or_else(|| self.detection.harnesses.first())
    }

    pub fn selected_is_ready(&self) -> bool {
        self.selected_entry()
            .is_some_and(|e| matches!(e.status, HarnessDetectionStatus::Ready { .. }))
    }

    pub fn select_harness(&mut self, harness_id: &str) {
        let canonical = parse_harness_id(harness_id)
            .map(|h| h.as_str().to_string())
            .unwrap_or_else(|| harness_id.trim().to_string());
        self.selected_harness_id = canonical;
        self.connection_error = None;
    }

    pub fn sync_custom_draft_to_config(&mut self) {
        let cmd = self.custom_command_draft.trim();
        self.config.custom_command = (!cmd.is_empty()).then(|| cmd.to_string());
        self.config.custom_args = parse_custom_args_line(&self.custom_args_draft);
    }

    pub fn apply_registry_agent(&mut self, idx: usize) -> Option<String> {
        let spec = self.registry_agents.get(idx)?.clone();
        self.custom_command_draft = spec.command.clone();
        self.custom_args_draft = spec.args.join(" ");
        self.sync_custom_draft_to_config();
        self.selected_harness_id = HarnessId::Custom.as_str().to_string();
        self.config.harness_id = Some(HarnessId::Custom.as_str().to_string());
        self.registry_open = false;
        self.connection_error = None;
        Some(spec.name)
    }

    /// Friendly display label for the currently connected (or selected) harness.
    pub fn active_harness_label(&self) -> String {
        if let Some(ref name) = self.active_agent_name {
            if !name.trim().is_empty() {
                return name.clone();
            }
        }
        let raw = self
            .active_harness_id
            .as_deref()
            .or(self.config.harness_id.as_deref())
            .unwrap_or(&self.selected_harness_id);
        parse_harness_id(raw)
            .map(|h| h.display_name().to_string())
            .unwrap_or_else(|| raw.to_string())
    }

    /// Display label for the active model selector pill.
    pub fn active_model_label(&self) -> Option<String> {
        if let Some(ref mid) = self.active_model_id {
            if let Some(opt) = self.available_models.iter().find(|m| &m.id == mid) {
                return Some(opt.name.clone());
            }
            if !mid.trim().is_empty() {
                return Some(mid.clone());
            }
        }
        self.available_models.first().map(|m| m.name.clone())
    }

    /// Display label for the active mode selector pill.
    pub fn active_mode_label(&self) -> Option<String> {
        if let Some(ref mid) = self.active_mode_id {
            if let Some(opt) = self.available_modes.iter().find(|m| &m.id == mid) {
                return Some(opt.name.clone());
            }
            if !mid.trim().is_empty() {
                return Some(mid.clone());
            }
        }
        self.available_modes.first().map(|m| m.name.clone())
    }

    /// Official login command for the active or selected harness.
    pub fn official_login_command_for(&self, harness_id: Option<&str>) -> Option<String> {
        harness_id
            .or(self.active_harness_id.as_deref())
            .or(self.config.harness_id.as_deref())
            .or(Some(self.selected_harness_id.as_str()))
            .and_then(parse_harness_id)
            .and_then(HarnessId::official_login_command)
            .map(str::to_string)
    }

    /// Build a [`ProjectContextSummary`] from the active `AxcutDocument`.
    pub fn build_project_context(&self, doc: &AxcutDocument) -> ProjectContextSummary {
        let duration_sec = doc
            .timeline
            .clips
            .iter()
            .map(|c| c.timeline_end_sec)
            .fold(0.0_f64, f64::max);
        let track_count = 1 + usize::from(!doc.audio_tracks.is_empty());
        let mut ctx = ProjectContextSummary::new(
            if doc.project.title.trim().is_empty() {
                "Untitled Project"
            } else {
                doc.project.title.trim()
            },
            duration_sec,
            doc.timeline.clips.len(),
            track_count,
            self.config.allow_openscreen_edits,
        );
        ctx.has_transcript = doc.transcript.as_ref().is_some_and(|t| !t.words.is_empty())
            || doc.transcripts.iter().any(|t| !t.words.is_empty());
        ctx
    }

    /// Build an [`AcpConnectRequest`] for the currently selected harness and active session.
    pub fn build_connect_request(
        &mut self,
        doc: &AxcutDocument,
        active_session: &ChatSessionRecord,
        fal_api_key: Option<String>,
        cwd: Option<std::path::PathBuf>,
    ) -> AcpConnectRequest {
        self.sync_custom_draft_to_config();
        let target_harness = self.selected_harness_id.clone();
        self.config.harness_id = Some(target_harness.clone());
        let resume_session_id = active_session
            .acp_session_id
            .clone()
            .filter(|_| active_session.harness_id.as_deref() == Some(target_harness.as_str()));
        AcpConnectRequest {
            harness_id: Some(target_harness),
            use_fal_with_opencode: self.config.use_fal_with_opencode,
            fal_api_key,
            model_id: self.config.model_id.clone(),
            mode_id: self.config.mode_id.clone(),
            custom_command: self.config.custom_command.clone(),
            custom_args: self.config.custom_args.clone(),
            extra_env: Default::default(),
            cwd,
            resume_session_id,
            project_context: Some(self.build_project_context(doc)),
            allow_openscreen_edits: self.config.allow_openscreen_edits,
        }
    }

    /// Apply a successful [`AcpConnectOutcome`] returned from `AcpChatController::connect`.
    pub fn apply_connect_outcome(&mut self, harness_id: String, outcome: AcpConnectOutcome) {
        self.phase = AcpConnectionPhase::Connected;
        self.wizard_override = false;
        self.connection_error = None;
        self.auth_banner = None;
        self.active_harness_id = Some(harness_id.clone());
        self.config.harness_id = Some(harness_id);
        self.active_agent_name = Some(outcome.agent_name);
        self.active_agent_version = outcome.agent_version;
        self.active_session_id = Some(outcome.session_id);
        self.active_mcp_url = Some(outcome.mcp_url);
        self.available_models = outcome.models;
        self.available_modes = outcome.modes;
        if self
            .active_model_id
            .as_deref()
            .is_none_or(|mid| !self.available_models.is_empty() && !self.available_models.iter().any(|m| m.id == mid))
        {
            self.active_model_id = self.available_models.first().map(|m| m.id.clone());
        }
        if self
            .active_mode_id
            .as_deref()
            .is_none_or(|mid| !self.available_modes.is_empty() && !self.available_modes.iter().any(|m| m.id == mid))
        {
            self.active_mode_id = self.available_modes.first().map(|m| m.id.clone());
        }
        self.status_message = Some(format!(
            "Connected to {}",
            self.active_harness_label()
        ));
    }

    /// Apply a failed `AcpChatController::connect` error, surfacing auth/quota remediation
    /// when applicable.
    pub fn apply_connect_error(&mut self, harness_id: &str, err: String) {
        self.phase = AcpConnectionPhase::Error;
        self.streaming = false;
        self.connection_error = Some(err.clone());
        let (show_banner, is_quota) =
            error_looks_like_auth_or_quota(AcpErrorKind::Unknown, &err, false);
        if show_banner {
            self.auth_banner = Some(AcpAuthBanner {
                harness_id: Some(harness_id.to_string()),
                title: if is_quota {
                    "Quota or rate limit reached".to_string()
                } else {
                    "Authentication required".to_string()
                },
                message: err,
                login_command: self.official_login_command_for(Some(harness_id)),
                suggest_fal_fallback: true,
                is_quota,
            });
        }
    }

    /// Reset connection state after `AcpChatController::disconnect()`.
    pub fn mark_disconnected(&mut self, open_wizard: bool) {
        self.phase = AcpConnectionPhase::Disconnected;
        self.streaming = false;
        self.active_session_id = None;
        self.active_mcp_url = None;
        self.active_agent_name = None;
        self.active_agent_version = None;
        self.pending_permissions.clear();
        self.active_plan.clear();
        for item in &mut self.items {
            if let AcpChatItem::AssistantTurn { streaming, .. } = item {
                *streaming = false;
            }
        }
        if open_wizard {
            self.wizard_override = true;
        }
    }

    /// Record an outgoing user prompt turn and open a streaming assistant placeholder.
    /// Returns the index of the newly pushed user item (for per-turn checkpoint mapping).
    pub fn begin_user_turn(&mut self, prompt: String, checkpoint_idx: Option<usize>) -> usize {
        self.auth_banner = None;
        self.pending_permissions.clear();
        let idx = self.items.len();
        self.items.push(AcpChatItem::UserMessage {
            text: prompt,
            checkpoint_idx,
        });
        self.items.push(AcpChatItem::AssistantTurn {
            text: String::new(),
            thought: String::new(),
            thought_expanded: false,
            tool_calls: Vec::new(),
            streaming: true,
        });
        self.streaming = true;
        idx
    }

    /// Toggle expand/collapse on the collapsible *Thinking* section of item `idx`.
    pub fn toggle_thought(&mut self, idx: usize) -> bool {
        if let Some(AcpChatItem::AssistantTurn {
            thought_expanded,
            thought,
            ..
        }) = self.items.get_mut(idx)
        {
            if !thought.is_empty() {
                *thought_expanded = !*thought_expanded;
                return true;
            }
        }
        false
    }

    /// Remove and return a pending permission request by `request_id`.
    pub fn take_pending_permission(&mut self, request_id: &str) -> Option<AcpPendingPermission> {
        let pos = self
            .pending_permissions
            .iter()
            .position(|p| p.request_id == request_id)?;
        Some(self.pending_permissions.remove(pos))
    }

    fn ensure_streaming_assistant_turn(&mut self) -> &mut AcpChatItem {
        let needs_new = !matches!(
            self.items.last(),
            Some(AcpChatItem::AssistantTurn {
                streaming: true,
                ..
            })
        );
        if needs_new {
            self.items.push(AcpChatItem::AssistantTurn {
                text: String::new(),
                thought: String::new(),
                thought_expanded: false,
                tool_calls: Vec::new(),
                streaming: true,
            });
        }
        self.items.last_mut().expect("assistant turn just pushed")
    }

    fn finalize_streaming_turns(&mut self, cancelled: bool) {
        self.streaming = false;
        for item in &mut self.items {
            if let AcpChatItem::AssistantTurn {
                streaming,
                tool_calls,
                ..
            } = item
            {
                if *streaming {
                    *streaming = false;
                    if !cancelled {
                        for tc in tool_calls {
                            if tc.status == AcpToolCallStatus::Running {
                                tc.status = AcpToolCallStatus::Done;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Pure deterministic ACP event reducer mapping every [`AcpEvent`] onto UI state.
    pub fn apply_event(&mut self, ev: AcpEvent) -> AcpReduceEffect {
        match ev {
            AcpEvent::Initialized {
                agent_name,
                agent_version,
                models,
                modes,
                ..
            } => {
                self.active_agent_name = Some(agent_name);
                self.active_agent_version = agent_version;
                if !models.is_empty() {
                    self.available_models = models;
                    if self.active_model_id.is_none() {
                        self.active_model_id = self.available_models.first().map(|m| m.id.clone());
                    }
                }
                if !modes.is_empty() {
                    self.available_modes = modes;
                    if self.active_mode_id.is_none() {
                        self.active_mode_id = self.available_modes.first().map(|m| m.id.clone());
                    }
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::SessionReady { session_id, .. } => {
                self.active_session_id = Some(session_id);
                self.phase = AcpConnectionPhase::Connected;
                self.wizard_override = false;
                self.connection_error = None;
                AcpReduceEffect::Updated
            }
            AcpEvent::TextDelta { text } => {
                if text.is_empty() {
                    return AcpReduceEffect::None;
                }
                self.streaming = true;
                if let AcpChatItem::AssistantTurn { text: buf, .. } =
                    self.ensure_streaming_assistant_turn()
                {
                    buf.push_str(&text);
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::ThoughtDelta { text } => {
                if text.is_empty() {
                    return AcpReduceEffect::None;
                }
                self.streaming = true;
                if let AcpChatItem::AssistantTurn { thought, .. } =
                    self.ensure_streaming_assistant_turn()
                {
                    thought.push_str(&text);
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::ToolCallStart {
                id,
                name,
                title,
                scope,
                args_summary,
            } => {
                self.streaming = true;
                if let AcpChatItem::AssistantTurn { tool_calls, .. } =
                    self.ensure_streaming_assistant_turn()
                {
                    if let Some(existing) = tool_calls.iter_mut().find(|t| t.id == id) {
                        existing.name = name;
                        existing.title = title;
                        existing.scope = scope;
                        if args_summary.is_some() {
                            existing.args_summary = args_summary;
                        }
                        existing.status = AcpToolCallStatus::Running;
                    } else {
                        tool_calls.push(AcpToolCallItem {
                            id,
                            name,
                            title,
                            scope,
                            status: AcpToolCallStatus::Running,
                            args_summary,
                            result_summary: None,
                            is_error: false,
                        });
                    }
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::ToolCallUpdate {
                id,
                status,
                result_summary,
                is_error,
            } => {
                let parsed_status = AcpToolCallStatus::from_wire(&status, is_error);
                let mut found = false;
                for item in self.items.iter_mut().rev() {
                    if let AcpChatItem::AssistantTurn { tool_calls, .. } = item {
                        if let Some(tc) = tool_calls.iter_mut().find(|t| t.id == id) {
                            tc.status = parsed_status;
                            tc.is_error = is_error || parsed_status == AcpToolCallStatus::Failed;
                            if result_summary.is_some() {
                                tc.result_summary = result_summary.clone();
                            }
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    if let AcpChatItem::AssistantTurn { tool_calls, .. } =
                        self.ensure_streaming_assistant_turn()
                    {
                        tool_calls.push(AcpToolCallItem {
                            id: id.clone(),
                            name: id.clone(),
                            title: id,
                            scope: PermissionScope::ExternalLocalAction,
                            status: parsed_status,
                            args_summary: None,
                            result_summary,
                            is_error: is_error || parsed_status == AcpToolCallStatus::Failed,
                        });
                    }
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::PermissionRequest {
                request_id,
                tool_name,
                title,
                description,
                scope,
                options,
            } => {
                if !self
                    .pending_permissions
                    .iter()
                    .any(|p| p.request_id == request_id)
                {
                    self.pending_permissions.push(AcpPendingPermission {
                        request_id,
                        tool_name,
                        title,
                        description,
                        scope,
                        options,
                    });
                }
                AcpReduceEffect::Updated
            }
            AcpEvent::PlanUpdate { entries } => {
                self.active_plan = entries;
                AcpReduceEffect::Updated
            }
            AcpEvent::AuthRequired {
                harness_id,
                message,
                login_command,
                suggest_fal_fallback,
                ..
            } => {
                self.finalize_streaming_turns(true);
                self.pending_permissions.clear();
                let resolved_cmd = login_command
                    .or_else(|| self.official_login_command_for(harness_id.as_deref()));
                self.auth_banner = Some(AcpAuthBanner {
                    harness_id: harness_id.or_else(|| self.active_harness_id.clone()),
                    title: "Sign-in required".to_string(),
                    message: message.clone(),
                    login_command: resolved_cmd,
                    suggest_fal_fallback: suggest_fal_fallback || true,
                    is_quota: false,
                });
                AcpReduceEffect::TurnFinalized {
                    error: Some(message),
                }
            }
            AcpEvent::TurnComplete { stop_reason } => {
                let cancelled = stop_reason.eq_ignore_ascii_case("cancelled")
                    || stop_reason.eq_ignore_ascii_case("canceled");
                self.finalize_streaming_turns(cancelled);
                self.pending_permissions.clear();
                // Drop completely empty streaming assistant placeholder if cancelled with no output
                if matches!(
                    self.items.last(),
                    Some(AcpChatItem::AssistantTurn {
                        text,
                        thought,
                        tool_calls,
                        ..
                    }) if text.trim().is_empty() && thought.trim().is_empty() && tool_calls.is_empty()
                ) {
                    self.items.pop();
                }
                AcpReduceEffect::TurnFinalized { error: None }
            }
            AcpEvent::Error {
                code,
                message,
                remediation,
                suggest_fal_fallback,
            } => {
                let cancelled = code == AcpErrorKind::Cancelled;
                self.finalize_streaming_turns(cancelled);
                self.pending_permissions.clear();
                // Drop completely empty placeholder turn so the notice sits cleanly below user prompt
                if matches!(
                    self.items.last(),
                    Some(AcpChatItem::AssistantTurn {
                        text,
                        thought,
                        tool_calls,
                        ..
                    }) if text.trim().is_empty() && thought.trim().is_empty() && tool_calls.is_empty()
                ) {
                    self.items.pop();
                }

                let (show_banner, is_quota) =
                    error_looks_like_auth_or_quota(code, &message, suggest_fal_fallback);
                if show_banner {
                    let banner_msg = match remediation.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(rem) => format!("{message} — {rem}"),
                        None => message.clone(),
                    };
                    self.auth_banner = Some(AcpAuthBanner {
                        harness_id: self.active_harness_id.clone(),
                        title: if is_quota {
                            "Quota or rate limit reached".to_string()
                        } else {
                            "Sign-in required".to_string()
                        },
                        message: banner_msg,
                        login_command: self.official_login_command_for(None),
                        suggest_fal_fallback: true,
                        is_quota,
                    });
                }

                if cancelled {
                    self.items.push(AcpChatItem::SystemNotice {
                        text: "Turn cancelled.".to_string(),
                        is_error: false,
                    });
                    AcpReduceEffect::TurnFinalized { error: None }
                } else {
                    self.items.push(AcpChatItem::SystemNotice {
                        text: message.clone(),
                        is_error: true,
                    });
                    AcpReduceEffect::TurnFinalized {
                        error: Some(message),
                    }
                }
            }
        }
    }

    /// Persist ACP metadata (`harness_id`, `acp_session_id`, `model_id`), structured
    /// `PersistedChatEntry` items, and plain-text messages into a [`ChatSessionRecord`].
    pub fn sync_to_session_record(&self, session: &mut ChatSessionRecord, now_iso: &str) {
        session.updated_at = now_iso.to_string();
        if let Some(hid) = self
            .active_harness_id
            .clone()
            .or_else(|| self.config.harness_id.clone())
        {
            session.harness_id = Some(hid);
        }
        if let Some(sid) = self.active_session_id.clone() {
            session.acp_session_id = Some(sid);
        }
        if let Some(mid) = self
            .active_model_id
            .clone()
            .or_else(|| self.config.model_id.clone())
        {
            session.model_id = Some(mid);
        }

        session.ui_entries.clear();
        session.messages.clear();

        let mut set_title_from_first_user = false;
        for item in &self.items {
            match item {
                AcpChatItem::UserMessage { text, .. } => {
                    if !set_title_from_first_user && !text.trim().is_empty() {
                        let preview: String = text.trim().chars().take(28).collect();
                        if !preview.is_empty() {
                            session.title = preview;
                        }
                        set_title_from_first_user = true;
                    }
                    session.push_ui_entry(PersistedChatEntry::text(
                        ChatRole::User,
                        text,
                        Some(now_iso.to_string()),
                    ));
                    session.messages.push(ChatMessage {
                        id: next_unique_id("msg"),
                        role: ChatRole::User,
                        content: text.clone(),
                        created_at: now_iso.to_string(),
                        tool_calls: Vec::new(),
                        tool_call_id: None,
                    });
                }
                AcpChatItem::AssistantTurn {
                    text,
                    thought,
                    thought_expanded,
                    tool_calls,
                    ..
                } => {
                    if !thought.trim().is_empty() {
                        session.push_ui_entry(PersistedChatEntry::thinking(
                            thought,
                            !*thought_expanded,
                        ));
                    }
                    for tc in tool_calls {
                        session.push_ui_entry(PersistedChatEntry::tool_call(
                            tc.id.clone(),
                            tc.name.clone(),
                            tc.title.clone(),
                            tc.scope,
                            tc.status.as_wire(),
                            tc.args_summary.as_deref(),
                            tc.result_summary.as_deref(),
                            tc.is_error,
                        ));
                    }
                    if !text.trim().is_empty() {
                        session.push_ui_entry(PersistedChatEntry::text(
                            ChatRole::Assistant,
                            text,
                            Some(now_iso.to_string()),
                        ));
                        session.messages.push(ChatMessage {
                            id: next_unique_id("msg"),
                            role: ChatRole::Assistant,
                            content: text.clone(),
                            created_at: now_iso.to_string(),
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                        });
                    }
                }
                AcpChatItem::SystemNotice { text, is_error } => {
                    if *is_error && !text.trim().is_empty() {
                        session.push_ui_entry(PersistedChatEntry::text(
                            ChatRole::System,
                            text,
                            Some(now_iso.to_string()),
                        ));
                    }
                }
            }
        }
    }

    /// Reconstruct structured ACP chat items from a persisted [`ChatSessionRecord`],
    /// supporting both ACP `ui_entries` and backwards-compatible legacy `messages`.
    pub fn hydrate_from_session_record(&mut self, session: &ChatSessionRecord) {
        self.items.clear();
        self.streaming = false;
        self.pending_permissions.clear();
        self.active_plan.clear();
        self.auth_banner = None;

        if !session.ui_entries.is_empty() {
            for entry in &session.ui_entries {
                match entry {
                    PersistedChatEntry::Text {
                        role: ChatRole::User,
                        text,
                        ..
                    } => {
                        self.items.push(AcpChatItem::UserMessage {
                            text: text.clone(),
                            checkpoint_idx: None,
                        });
                    }
                    PersistedChatEntry::Thinking { summary, collapsed } => {
                        if let Some(AcpChatItem::AssistantTurn {
                            thought,
                            thought_expanded,
                            ..
                        }) = self.items.last_mut()
                        {
                            if !thought.is_empty() {
                                thought.push('\n');
                            }
                            thought.push_str(summary);
                            *thought_expanded = !*collapsed;
                        } else {
                            self.items.push(AcpChatItem::AssistantTurn {
                                text: String::new(),
                                thought: summary.clone(),
                                thought_expanded: !*collapsed,
                                tool_calls: Vec::new(),
                                streaming: false,
                            });
                        }
                    }
                    PersistedChatEntry::ToolCall {
                        id,
                        name,
                        title,
                        scope,
                        status,
                        args_summary,
                        result_summary,
                        is_error,
                    } => {
                        let tc = AcpToolCallItem {
                            id: id.clone(),
                            name: name.clone(),
                            title: title.clone(),
                            scope: *scope,
                            status: AcpToolCallStatus::from_wire(status, *is_error),
                            args_summary: args_summary.clone(),
                            result_summary: result_summary.clone(),
                            is_error: *is_error,
                        };
                        if let Some(AcpChatItem::AssistantTurn { tool_calls, .. }) =
                            self.items.last_mut()
                        {
                            tool_calls.push(tc);
                        } else {
                            self.items.push(AcpChatItem::AssistantTurn {
                                text: String::new(),
                                thought: String::new(),
                                thought_expanded: false,
                                tool_calls: vec![tc],
                                streaming: false,
                            });
                        }
                    }
                    PersistedChatEntry::Text {
                        role: ChatRole::Assistant,
                        text,
                        ..
                    } => {
                        if let Some(AcpChatItem::AssistantTurn { text: buf, .. }) =
                            self.items.last_mut()
                        {
                            if !buf.is_empty() {
                                buf.push('\n');
                            }
                            buf.push_str(text);
                        } else {
                            self.items.push(AcpChatItem::AssistantTurn {
                                text: text.clone(),
                                thought: String::new(),
                                thought_expanded: false,
                                tool_calls: Vec::new(),
                                streaming: false,
                            });
                        }
                    }
                    PersistedChatEntry::Text {
                        role: ChatRole::System | ChatRole::Tool,
                        text,
                        ..
                    } => {
                        self.items.push(AcpChatItem::SystemNotice {
                            text: text.clone(),
                            is_error: false,
                        });
                    }
                }
            }
        } else {
            for msg in &session.messages {
                match msg.role {
                    ChatRole::User => self.items.push(AcpChatItem::UserMessage {
                        text: msg.content.clone(),
                        checkpoint_idx: None,
                    }),
                    ChatRole::Assistant => self.items.push(AcpChatItem::AssistantTurn {
                        text: msg.content.clone(),
                        thought: String::new(),
                        thought_expanded: false,
                        tool_calls: Vec::new(),
                        streaming: false,
                    }),
                    ChatRole::Tool | ChatRole::System => {
                        self.items.push(AcpChatItem::SystemNotice {
                            text: msg.content.clone(),
                            is_error: false,
                        });
                    }
                }
            }
        }
    }

    /// Build a compact plain-text resume summary for first-turn prompt continuity
    /// whenever the current ACP session is fresh (not resumed via `session/load`).
    pub fn build_resume_summary(&self, session: &ChatSessionRecord) -> Option<String> {
        build_resume_history_summary(session, 8)
    }

    /// Extract plain-text body for copying item `idx` to the clipboard.
    pub fn copyable_text_at(&self, idx: usize) -> Option<String> {
        match self.items.get(idx)? {
            AcpChatItem::UserMessage { text, .. } => Some(text.clone()),
            AcpChatItem::AssistantTurn { text, .. } if !text.is_empty() => Some(text.clone()),
            AcpChatItem::SystemNotice { text, .. } => Some(text.clone()),
            _ => None,
        }
    }
}

/// Vertical metrics for pinned ACP chat chrome (shared SSOT between layout solver and tests).
pub const ACP_PERM_CARD_HEIGHT: f32 = 98.0;
pub const ACP_AUTH_CARD_LOGIN_HEIGHT: f32 = 114.0;
pub const ACP_AUTH_CARD_SIMPLE_HEIGHT: f32 = 90.0;
pub const ACP_FOOTER_BAR_HEIGHT: f32 = 26.0;
pub const ACP_DOCK_ITEM_GAP: f32 = 6.0;
pub const ACP_PLAN_BOTTOM_GAP: f32 = 8.0;

/// Inputs for solving vertical placement of pinned ACP chat chrome inside `[body_top, body_bottom]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcpChatChromeInput {
    /// Top Y coordinate of the chat body (below the 48px header).
    pub body_top: f32,
    /// Bottom Y coordinate of the chat body (above the bottom composer strip).
    pub body_bottom: f32,
    /// Number of entries in `active_plan` (0 when no plan is active).
    pub plan_entry_count: usize,
    /// Whether an active blocking permission card (`Allow` / `Deny`) is pending.
    pub has_permission: bool,
    /// `Some(has_login_cmd)` when an auth/quota remediation banner is active.
    pub auth_banner_has_login: Option<bool>,
    /// Whether the footer bar is currently showing `Confirm revert / Cancel`.
    pub has_confirm_revert: bool,
}

/// Solved vertical `(y, height)` slots for pinned ACP chat chrome plus remaining
/// scrollable message feed region `[feed_top, feed_bottom]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcpChatChromeLayout {
    pub plan_slot: Option<(f32, f32)>,
    pub perm_slot: Option<(f32, f32)>,
    pub auth_slot: Option<(f32, f32)>,
    pub footer_slot: Option<(f32, f32)>,
    pub feed_top: f32,
    pub feed_bottom: f32,
}

/// Solve non-overlapping vertical layout for pinned ACP chat chrome in strict priority order:
///
/// 1. Blocking permission card (`chat.perm.card`) — ALWAYS reserved first so `Allow` / `Deny`
///    never silently vanish on compact chat heights (`960×680`, `1024×680`, `1280×720`, `1320×790`).
/// 2. Auth / quota remediation banner (`chat.auth.card`) — ALWAYS prioritized over footer/plan.
/// 3. Footer action bar (`Undo AI` / `Confirm revert` + `Switch harness`).
/// 4. Pinned `Plan` checklist strip (`chat.plan`) — automatically collapses when vertical budget
///    is tight so blocking cards and readable message feed retain precedence.
pub fn compute_acp_chat_chrome_layout(input: AcpChatChromeInput) -> AcpChatChromeLayout {
    let body_top = input.body_top;
    let body_bottom = input.body_bottom.max(body_top);
    let avail = (body_bottom - body_top).max(0.0);

    let mut used = 0.0_f32;
    let mut dock_count = 0usize;

    // Priority 1: Blocking interactive permission request card (`Allow` / `Deny`).
    let perm_h = if input.has_permission && avail >= 24.0 {
        let h = ACP_PERM_CARD_HEIGHT.min(avail);
        used += h;
        dock_count += 1;
        Some(h)
    } else {
        None
    };

    // Priority 2: Auth / Quota remediation banner.
    let auth_h = if let Some(has_login) = input.auth_banner_has_login {
        let pref_h = if has_login {
            ACP_AUTH_CARD_LOGIN_HEIGHT
        } else {
            ACP_AUTH_CARD_SIMPLE_HEIGHT
        };
        let gap = if dock_count > 0 {
            ACP_DOCK_ITEM_GAP
        } else {
            0.0
        };
        let rem = (avail - used - gap).max(0.0);
        if rem >= pref_h {
            used += gap + pref_h;
            dock_count += 1;
            Some(pref_h)
        } else if dock_count == 0 && rem >= 58.0 {
            used += rem;
            dock_count += 1;
            Some(rem)
        } else {
            None
        }
    } else {
        None
    };

    // Priority 3: Pinned footer action bar (`Undo AI` / `Confirm revert` + `Switch harness`).
    let footer_h = {
        let gap = if dock_count > 0 {
            ACP_DOCK_ITEM_GAP
        } else {
            0.0
        };
        let min_feed = if input.has_confirm_revert {
            0.0
        } else if dock_count > 0 {
            38.0
        } else {
            36.0
        };
        if used + gap + ACP_FOOTER_BAR_HEIGHT + min_feed <= avail {
            used += gap + ACP_FOOTER_BAR_HEIGHT;
            dock_count += 1;
            Some(ACP_FOOTER_BAR_HEIGHT)
        } else {
            None
        }
    };

    // Priority 4: Informational pinned `Plan` checklist strip at top of chat body.
    let plan_h = if input.plan_entry_count > 0 {
        let shown = input.plan_entry_count.min(4);
        let h = 24.0 + (shown as f32) * 16.0;
        let feed_gap = if dock_count > 0 {
            ACP_DOCK_ITEM_GAP
        } else {
            0.0
        };
        let min_feed = 32.0;
        if used + feed_gap + h + ACP_PLAN_BOTTOM_GAP + min_feed <= avail {
            Some(h)
        } else {
            None
        }
    } else {
        None
    };

    // Place selected items cleanly inside `[body_top, body_bottom]` with zero overlap.
    let mut cursor_top = body_top;
    let plan_slot = plan_h.map(|h| {
        let y = cursor_top;
        cursor_top = y + h + ACP_PLAN_BOTTOM_GAP;
        (y, h)
    });

    let mut cursor_bottom = body_bottom;
    let mut placed_dock = false;
    let mut place_bottom = |h_opt: Option<f32>| -> Option<(f32, f32)> {
        let h = h_opt?;
        if placed_dock {
            cursor_bottom -= ACP_DOCK_ITEM_GAP;
        }
        cursor_bottom -= h;
        placed_dock = true;
        Some((cursor_bottom, h))
    };

    let footer_slot = place_bottom(footer_h);
    let perm_slot = place_bottom(perm_h);
    let auth_slot = place_bottom(auth_h);

    let feed_bottom = if placed_dock {
        (cursor_bottom - ACP_DOCK_ITEM_GAP).max(cursor_top)
    } else {
        cursor_bottom.max(cursor_top)
    };

    AcpChatChromeLayout {
        plan_slot,
        perm_slot,
        auth_slot,
        footer_slot,
        feed_top: cursor_top,
        feed_bottom,
    }
}

/// SSOT per-item vertical layout metrics shared by `ui_model.rs` (scroll + controls)
/// and `win_gpu.rs` (Direct2D rendering) for the active ACP Chat feed.
#[derive(Debug, Clone)]
pub struct AcpTurnItemMetrics {
    pub item_idx: usize,
    pub y: f32,
    pub height: f32,
    pub is_user: bool,
    pub thought_header_offset: Option<f32>,
    pub thought_body_offset: Option<(f32, f32)>,
    pub tool_offsets: Vec<(f32, f32)>,
    pub text_offset: f32,
    pub text_height: f32,
    pub has_copy: bool,
    pub has_revert: bool,
}

fn wrapped_line_count(text: &str, chars_per_line: usize, max_lines: usize) -> usize {
    if text.trim().is_empty() {
        return 0;
    }
    text.split('\n')
        .map(|ln| ln.chars().count().max(1).div_ceil(chars_per_line.max(12)))
        .sum::<usize>()
        .clamp(1, max_lines)
}

/// Compute exact vertical coordinates & sub-section offsets for every item in `items`.
pub fn compute_acp_chat_item_metrics(
    items: &[AcpChatItem],
    checkpoints: &[(usize, AxcutDocument)],
    msg_w: f32,
) -> (Vec<AcpTurnItemMetrics>, f32) {
    let chars_per_line = ((msg_w - 28.0) / 6.7).floor().max(18.0) as usize;
    let thought_cpl = ((msg_w - 36.0) / 6.1).floor().max(18.0) as usize;
    let mut rows = Vec::with_capacity(items.len());
    let mut cy = 4.0_f32;

    for (idx, item) in items.iter().enumerate() {
        match item {
            AcpChatItem::UserMessage { text, .. } => {
                let lines = wrapped_line_count(text, chars_per_line, 16).max(1);
                let has_revert = checkpoints.iter().any(|(ci, _)| *ci == idx);
                let footer_h = if has_revert { 22.0 } else { 0.0 };
                let text_h = (lines as f32) * 16.5;
                let bh = 16.0 + text_h + footer_h;
                rows.push(AcpTurnItemMetrics {
                    item_idx: idx,
                    y: cy,
                    height: bh,
                    is_user: true,
                    thought_header_offset: None,
                    thought_body_offset: None,
                    tool_offsets: Vec::new(),
                    text_offset: 8.0,
                    text_height: text_h,
                    has_copy: false,
                    has_revert,
                });
                cy += bh + 8.0;
            }
            AcpChatItem::AssistantTurn {
                text,
                thought,
                thought_expanded,
                tool_calls,
                streaming,
            } => {
                let mut inner_y = 8.0_f32;
                let mut thought_header_offset = None;
                let mut thought_body_offset = None;
                if !thought.trim().is_empty() {
                    thought_header_offset = Some(inner_y);
                    inner_y += 24.0;
                    if *thought_expanded {
                        let t_lines = wrapped_line_count(thought, thought_cpl, 12).max(1);
                        let tb_h = 10.0 + (t_lines as f32) * 14.5;
                        thought_body_offset = Some((inner_y, tb_h));
                        inner_y += tb_h + 6.0;
                    }
                }
                let mut tool_offsets = Vec::with_capacity(tool_calls.len());
                for tc in tool_calls {
                    let has_summary = tc
                        .result_summary
                        .as_deref()
                        .or(tc.args_summary.as_deref())
                        .is_some_and(|s| !s.trim().is_empty());
                    let tc_h = if has_summary { 42.0 } else { 26.0 };
                    tool_offsets.push((inner_y, tc_h));
                    inner_y += tc_h + 4.0;
                }
                let text_offset = inner_y;
                let show_placeholder = *streaming
                    && text.trim().is_empty()
                    && thought.trim().is_empty()
                    && tool_calls.is_empty();
                let text_height = if !text.trim().is_empty() {
                    (wrapped_line_count(text, chars_per_line, 24) as f32) * 16.5
                } else if show_placeholder {
                    16.5
                } else {
                    0.0
                };
                if text_height > 0.0 {
                    inner_y += text_height + 4.0;
                }
                let has_copy = !*streaming && !text.trim().is_empty();
                let footer_h = if has_copy { 22.0 } else { 4.0 };
                let bh = (inner_y + footer_h).max(34.0);
                rows.push(AcpTurnItemMetrics {
                    item_idx: idx,
                    y: cy,
                    height: bh,
                    is_user: false,
                    thought_header_offset,
                    thought_body_offset,
                    tool_offsets,
                    text_offset,
                    text_height,
                    has_copy,
                    has_revert: false,
                });
                cy += bh + 8.0;
            }
            AcpChatItem::SystemNotice { text, .. } => {
                let lines = wrapped_line_count(text, chars_per_line, 8).max(1);
                let text_h = (lines as f32) * 15.5;
                let bh = 14.0 + text_h;
                rows.push(AcpTurnItemMetrics {
                    item_idx: idx,
                    y: cy,
                    height: bh,
                    is_user: false,
                    thought_header_offset: None,
                    thought_body_offset: None,
                    tool_offsets: Vec::new(),
                    text_offset: 7.0,
                    text_height: text_h,
                    has_copy: false,
                    has_revert: false,
                });
                cy += bh + 8.0;
            }
        }
    }

    (rows, cy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_acp::{AuthMethodInfo, PermissionOptionKind};
    use openscreen_app::chat_store::ChatSessionStore;
    use openscreen_core::document::create_empty_document;
    use std::path::PathBuf;

    #[test]
    fn badge_classification_covers_all_four_detection_states() {
        let ready = HarnessDetectionStatus::Ready {
            command: PathBuf::from(r"C:\tools\opencode.exe"),
            args: vec!["acp".into()],
            resolved_path: PathBuf::from(r"C:\tools\opencode.exe"),
            adapter_path: None,
            source: DetectionSource::ManagedInstall,
        };
        let b_ready = classify_harness_badge(&ready, false);
        assert_eq!(b_ready.kind, AcpBadgeKind::Ready);
        assert!(b_ready.label.contains("Ready"));

        let missing = HarnessDetectionStatus::MissingAdapter {
            agent_binary_path: PathBuf::from(r"C:\Users\me\claude.exe"),
            missing_detail: "Found `claude`, but neither `claude-agent-acp` nor Node.js (`node` + `npx`) is available in PATH.".into(),
            install_hint: "Install Node.js 20+ or `npm install -g @agentclientprotocol/claude-agent-acp`.".into(),
        };
        let b_missing = classify_harness_badge(&missing, false);
        assert_eq!(b_missing.kind, AcpBadgeKind::MissingAdapter);
        assert_eq!(b_missing.label, "Missing adapter");
        assert!(b_missing.detail.contains("claude-agent-acp"));
        assert_eq!(b_missing.install_steps.len(), 1);

        let not_inst = HarnessDetectionStatus::NotInstalled {
            install_steps_for_os: vec!["winget install SST.opencode".into()],
            supports_managed_download: true,
        };
        let b_not = classify_harness_badge(&not_inst, false);
        assert_eq!(b_not.kind, AcpBadgeKind::NotInstalled);
        assert_eq!(b_not.label, "Not installed");
        assert!(b_not.supports_managed_install);

        let blocked = HarnessDetectionStatus::SandboxBlocked {
            reason: "Blocked inside sandbox".into(),
            suggest_external_mcp_http: true,
        };
        let b_blocked = classify_harness_badge(&blocked, false);
        assert_eq!(b_blocked.kind, AcpBadgeKind::SandboxBlocked);
        assert_eq!(b_blocked.label, "Sandbox blocked");
        assert!(b_blocked.suggest_external_mcp_http);
    }

    #[test]
    fn wizard_state_transitions_and_config_persistence_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "os_win_acp_wiz_{}",
            openscreen_core::store::next_unique_id("w")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut ui = AcpUiState::default();
        ui.hydrate(&dir, true);
        // Fresh install defaults `allow_openscreen_edits` to true and shows Wizard.
        assert!(ui.config.allow_openscreen_edits);
        assert!(ui.config.harness_id.is_none());
        assert!(ui.should_show_wizard());
        assert!(ui.detection.has_fal_key);
        assert_eq!(ui.detection.harnesses.len(), 6);

        // Select OpenCode + use_fal_with_opencode, persist, and reload.
        ui.select_harness("opencode");
        ui.config.use_fal_with_opencode = true;
        ui.config.harness_id = Some("opencode".into());
        ui.persist_config(&dir).unwrap();

        let mut reloaded = AcpUiState::default();
        reloaded.hydrate(&dir, true);
        assert_eq!(reloaded.config.harness_id.as_deref(), Some("opencode"));
        assert!(reloaded.config.use_fal_with_opencode);
        assert!(reloaded.config.allow_openscreen_edits);
        assert!(reloaded.should_show_wizard(), "disconnected harness stays in wizard until connected");

        // Connecting transitions out of Wizard into active Chat.
        reloaded.apply_connect_outcome(
            "opencode".into(),
            AcpConnectOutcome {
                session_id: "sess_win_1".into(),
                resumed: false,
                agent_name: "OpenCode".into(),
                agent_version: Some("1.2.3".into()),
                supports_system_prompt: true,
                models: vec![ModelOption {
                    id: "google/gemini-4-hydrogen".into(),
                    name: "Gemini 4 Hydrogen".into(),
                    description: None,
                }],
                modes: vec![ModeOption {
                    id: "edit".into(),
                    name: "Edit".into(),
                    description: None,
                }],
                auth_methods: Vec::new(),
                mcp_url: "http://127.0.0.1:51234/mcp".into(),
            },
        );
        assert!(!reloaded.should_show_wizard());
        assert_eq!(reloaded.phase, AcpConnectionPhase::Connected);
        assert_eq!(reloaded.active_model_label().as_deref(), Some("Gemini 4 Hydrogen"));
        assert_eq!(reloaded.active_mode_label().as_deref(), Some("Edit"));

        // Disconnecting returns to Wizard cleanly.
        reloaded.mark_disconnected(true);
        assert!(reloaded.should_show_wizard());
        assert_eq!(reloaded.phase, AcpConnectionPhase::Disconnected);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn event_reducer_handles_streaming_thoughts_tools_permissions_plan_auth_and_persistence() {
        let dir = std::env::temp_dir().join(format!(
            "os_win_acp_ev_{}",
            openscreen_core::store::next_unique_id("e")
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut ui = AcpUiState::default();
        ui.apply_connect_outcome(
            "claude-code".into(),
            AcpConnectOutcome {
                session_id: "sess_cc_99".into(),
                resumed: false,
                agent_name: "Claude Code".into(),
                agent_version: None,
                supports_system_prompt: false,
                models: Vec::new(),
                modes: Vec::new(),
                auth_methods: Vec::new(),
                mcp_url: "http://127.0.0.1:49999/mcp".into(),
            },
        );

        // User sends a prompt
        let u_idx = ui.begin_user_turn("Add a zoom at 2s".into(), Some(0));
        assert_eq!(u_idx, 0);
        assert!(ui.streaming);

        // ThoughtDelta + toggle expand/collapse
        ui.apply_event(AcpEvent::ThoughtDelta {
            text: "Inspecting project timeline...".into(),
        });
        assert!(matches!(
            &ui.items[1],
            AcpChatItem::AssistantTurn { thought, thought_expanded: false, .. }
            if thought == "Inspecting project timeline..."
        ));
        assert!(ui.toggle_thought(1));
        assert!(matches!(
            &ui.items[1],
            AcpChatItem::AssistantTurn { thought_expanded: true, .. }
        ));
        assert!(ui.toggle_thought(1));
        assert!(matches!(
            &ui.items[1],
            AcpChatItem::AssistantTurn { thought_expanded: false, .. }
        ));

        // PlanUpdate
        ui.apply_event(AcpEvent::PlanUpdate {
            entries: vec![
                PlanEntry {
                    content: "Inspect clips".into(),
                    priority: Some("high".into()),
                    status: "completed".into(),
                },
                PlanEntry {
                    content: "Add zoom region".into(),
                    priority: None,
                    status: "in_progress".into(),
                },
            ],
        });
        assert_eq!(ui.active_plan.len(), 2);

        // ToolCallStart & ToolCallUpdate
        ui.apply_event(AcpEvent::ToolCallStart {
            id: "tc_1".into(),
            name: "mcp__openscreen__addZoom".into(),
            title: "Add zoom".into(),
            scope: PermissionScope::OpenScreenMcpMutation,
            args_summary: Some("{\"startMs\":2000}".into()),
        });
        ui.apply_event(AcpEvent::ToolCallUpdate {
            id: "tc_1".into(),
            status: "completed".into(),
            result_summary: Some("Zoom zoom_1 added".into()),
            is_error: false,
        });

        // PermissionRequest: OpenScreen Paid Media vs External Local Action
        ui.apply_event(AcpEvent::PermissionRequest {
            request_id: "perm_paid".into(),
            tool_name: "mcp__openscreen__generateNarration".into(),
            title: "Generate paid voiceover".into(),
            description: Some("Estimated cost via fal.ai".into()),
            scope: PermissionScope::OpenScreenPaidMedia,
            options: vec![
                PermissionOption {
                    option_id: "allow_once".into(),
                    name: "Allow once".into(),
                    kind: PermissionOptionKind::AllowOnce,
                },
                PermissionOption {
                    option_id: "reject_once".into(),
                    name: "Deny".into(),
                    kind: PermissionOptionKind::RejectOnce,
                },
            ],
        });
        ui.apply_event(AcpEvent::PermissionRequest {
            request_id: "perm_ext".into(),
            tool_name: "bash".into(),
            title: "Run shell command".into(),
            description: Some("rm -rf /tmp/foo".into()),
            scope: PermissionScope::ExternalLocalAction,
            options: vec![PermissionOption {
                option_id: "reject_once".into(),
                name: "Deny".into(),
                kind: PermissionOptionKind::RejectOnce,
            }],
        });
        assert_eq!(ui.pending_permissions.len(), 2);
        assert!(ui.pending_permissions[0].scope.is_paid());
        assert!(ui.pending_permissions[1].scope.is_external());
        assert_eq!(
            choose_permission_option_id(&ui.pending_permissions[0].options, true).as_deref(),
            Some("allow_once")
        );
        assert_eq!(
            choose_permission_option_id(&ui.pending_permissions[0].options, false).as_deref(),
            Some("reject_once")
        );
        assert!(ui.take_pending_permission("perm_paid").is_some());
        assert!(ui.take_pending_permission("perm_ext").is_some());

        // TextDelta & TurnComplete -> persist to ChatSessionStore
        ui.apply_event(AcpEvent::TextDelta {
            text: "Done! ".into(),
        });
        ui.apply_event(AcpEvent::TextDelta {
            text: "Added a 2x zoom at 2s.".into(),
        });
        let eff = ui.apply_event(AcpEvent::TurnComplete {
            stop_reason: "end_turn".into(),
        });
        assert_eq!(eff, AcpReduceEffect::TurnFinalized { error: None });
        assert!(!ui.streaming);

        let mut store = ChatSessionStore::load(&dir, "proj_acp_test");
        ui.sync_to_session_record(store.active_session_mut(), "2026-12-26T12:00:00Z");
        store.save(&dir).unwrap();

        let reloaded_store = ChatSessionStore::load(&dir, "proj_acp_test");
        let rec = reloaded_store.active_session();
        assert_eq!(rec.harness_id.as_deref(), Some("claude-code"));
        assert_eq!(rec.acp_session_id.as_deref(), Some("sess_cc_99"));
        assert_eq!(rec.ui_entries.len(), 4); // User text + Thinking + ToolCall + Assistant text

        let mut ui2 = AcpUiState::default();
        ui2.hydrate_from_session_record(rec);
        assert_eq!(ui2.items.len(), 2);
        match &ui2.items[1] {
            AcpChatItem::AssistantTurn {
                text,
                thought,
                tool_calls,
                ..
            } => {
                assert_eq!(text, "Done! Added a 2x zoom at 2s.");
                assert_eq!(thought, "Inspecting project timeline...");
                assert_eq!(tool_calls.len(), 1);
                assert_eq!(tool_calls[0].status, AcpToolCallStatus::Done);
            }
            other => panic!("unexpected hydrated turn: {other:?}"),
        }

        // AuthRequired surfaces official login command + fal.ai shortcut
        let eff_auth = ui.apply_event(AcpEvent::AuthRequired {
            harness_id: Some("claude-code".into()),
            message: "HTTP 401 unauthorized".into(),
            login_command: None,
            auth_methods: vec![AuthMethodInfo {
                id: "oauth".into(),
                name: "OAuth".into(),
                description: None,
            }],
            suggest_fal_fallback: true,
        });
        assert!(matches!(eff_auth, AcpReduceEffect::TurnFinalized { error: Some(_) }));
        let banner = ui.auth_banner.as_ref().expect("auth banner");
        assert_eq!(banner.login_command.as_deref(), Some("claude login"));
        assert!(banner.suggest_fal_fallback);
        assert!(!banner.is_quota);

        // Quota/429 error also surfaces remediation + OpenCode+fal shortcut
        ui.auth_banner = None;
        let eff_quota = ui.apply_event(AcpEvent::Error {
            code: AcpErrorKind::QuotaExceeded,
            message: "HTTP 429 Extra Usage quota exceeded".into(),
            remediation: Some("Upgrade plan or use fal.ai".into()),
            suggest_fal_fallback: true,
        });
        assert!(matches!(eff_quota, AcpReduceEffect::TurnFinalized { error: Some(_) }));
        let q_banner = ui.auth_banner.as_ref().expect("quota banner");
        assert!(q_banner.is_quota);
        assert!(q_banner.suggest_fal_fallback);
        assert_eq!(q_banner.login_command.as_deref(), Some("claude login"));

        // Project context summary reflects live document & allow_openscreen_edits
        let doc = create_empty_document("p1", "Demo Launch", "2026-12-26T00:00:00Z");
        let pctx = ui.build_project_context(&doc);
        assert_eq!(pctx.project_title, "Demo Launch");
        assert!(pctx.allow_edits);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn rects_overlap(a: crate::ui_model::RectF, b: crate::ui_model::RectF) -> bool {
        const EPS: f32 = 0.01;
        a.width > 0.0
            && a.height > 0.0
            && b.width > 0.0
            && b.height > 0.0
            && a.x + a.width > b.x + EPS
            && b.x + b.width > a.x + EPS
            && a.y + a.height > b.y + EPS
            && b.y + b.height > a.y + EPS
    }

    fn rect_inside(inner: crate::ui_model::RectF, outer: crate::ui_model::RectF) -> bool {
        const EPS: f32 = 0.01;
        inner.width > 0.0
            && inner.height > 0.0
            && inner.x >= outer.x - EPS
            && inner.y >= outer.y - EPS
            && inner.x + inner.width <= outer.x + outer.width + EPS
            && inner.y + inner.height <= outer.y + outer.height + EPS
    }

    fn find_uia_node<'a>(
        node: &'a crate::ui_model::UiAutomationNode,
        automation_id: &str,
    ) -> Option<&'a crate::ui_model::UiAutomationNode> {
        if node.automation_id == automation_id {
            return Some(node);
        }
        for child in &node.children {
            if let Some(found) = find_uia_node(child, automation_id) {
                return Some(found);
            }
        }
        None
    }

    fn make_connected_chat_state_with_plan() -> crate::ui_model::EditorPilotState {
        use crate::ui_model::{create_demo_project_document, EditorPilotState};
        use openscreen_app::theme::ThemeMode;

        let mut state =
            EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "en-US");
        state.chat_open = true;
        state.acp.apply_connect_outcome(
            "claude-code".into(),
            AcpConnectOutcome {
                session_id: "sess_perm_layout".into(),
                resumed: false,
                agent_name: "Claude Code".into(),
                agent_version: Some("1.0.0".into()),
                supports_system_prompt: true,
                models: vec![ModelOption {
                    id: "claude-sonnet".into(),
                    name: "Claude Sonnet".into(),
                    description: None,
                }],
                modes: vec![ModeOption {
                    id: "edit".into(),
                    name: "Edit".into(),
                    description: None,
                }],
                auth_methods: Vec::new(),
                mcp_url: "http://127.0.0.1:47291/mcp".into(),
            },
        );
        state.acp.begin_user_turn("Add zoom and narration".into(), Some(0));
        state.apply_acp_event(AcpEvent::PlanUpdate {
            entries: vec![
                PlanEntry {
                    content: "Inspect timeline clips".into(),
                    priority: Some("high".into()),
                    status: "completed".into(),
                },
                PlanEntry {
                    content: "Generate voiceover track".into(),
                    priority: Some("high".into()),
                    status: "in_progress".into(),
                },
            ],
        });
        state.apply_acp_event(AcpEvent::TextDelta {
            text: "Ready to execute the next step.".into(),
        });
        state
    }

    #[test]
    fn chat_chrome_layout_prioritizes_permission_card_across_compact_panel_rects() {
        // Test exact failing chat panel heights:
        // - 392x341 (default 1320x790 window)
        // - 340x280 (compact 960x680 / tight timeline height)
        // - 392x375 (reported compact repro height)
        // - 340x260 (ultra-compact height)
        // - 392x411 (1440x860 window where Plan + Permission both fit)
        for &(panel_w, panel_h, expect_plan_with_perm) in &[
            (392.0_f32, 341.0_f32, false),
            (340.0_f32, 280.0_f32, false),
            (392.0_f32, 375.0_f32, false),
            (340.0_f32, 260.0_f32, false),
            (392.0_f32, 411.0_f32, true),
        ] {
            let panel_y = 57.0_f32;
            let compact = panel_h < 380.0;
            let composer_h = if compact { 80.0 } else { 98.0 };
            let composer_pad = if compact { 10.0 } else { 16.0 };
            let composer_gap = if compact { 8.0 } else { 12.0 };
            let composer_y = panel_y + (panel_h - composer_h - composer_pad).max(0.0);
            let body_top = panel_y + 52.0;
            let body_bottom = (composer_y - composer_gap).max(body_top);

            let lay = compute_acp_chat_chrome_layout(AcpChatChromeInput {
                body_top,
                body_bottom,
                plan_entry_count: 2,
                has_permission: true,
                auth_banner_has_login: None,
                has_confirm_revert: false,
            });
            let (py, ph) = lay
                .perm_slot
                .unwrap_or_else(|| panic!("perm_slot missing at {panel_w}x{panel_h}"));
            assert_eq!(
                ph, ACP_PERM_CARD_HEIGHT,
                "full permission card height expected at {panel_w}x{panel_h}"
            );
            assert!(
                py >= body_top && py + ph <= body_bottom,
                "perm_slot ({py}..{}) must stay inside body ({body_top}..{body_bottom}) at {panel_w}x{panel_h}",
                py + ph
            );
            assert_eq!(
                lay.plan_slot.is_some(),
                expect_plan_with_perm,
                "plan_slot presence mismatch at {panel_w}x{panel_h}"
            );
            assert!(
                lay.feed_top <= lay.feed_bottom,
                "feed bounds inverted at {panel_w}x{panel_h}"
            );
            if let Some((pl_y, pl_h)) = lay.plan_slot {
                assert!(
                    pl_y + pl_h + ACP_PLAN_BOTTOM_GAP <= py,
                    "plan overlaps perm at {panel_w}x{panel_h}"
                );
            }
            if let Some((fy, fh)) = lay.footer_slot {
                assert!(
                    py + ph + ACP_DOCK_ITEM_GAP <= fy && fy + fh <= body_bottom,
                    "perm overlaps footer at {panel_w}x{panel_h}"
                );
            }

            // When no permission is pending, the 2-item Plan renders cleanly even at 392x341 & 340x280.
            if panel_h >= 280.0 {
                let idle = compute_acp_chat_chrome_layout(AcpChatChromeInput {
                    body_top,
                    body_bottom,
                    plan_entry_count: 2,
                    has_permission: false,
                    auth_banner_has_login: None,
                    has_confirm_revert: false,
                });
                assert!(
                    idle.plan_slot.is_some(),
                    "2-item Plan must reappear when no permission is pending at {panel_w}x{panel_h}"
                );
            }

            // Auth remediation banner with login command never vanishes either.
            let auth_lay = compute_acp_chat_chrome_layout(AcpChatChromeInput {
                body_top,
                body_bottom,
                plan_entry_count: 2,
                has_permission: false,
                auth_banner_has_login: Some(true),
                has_confirm_revert: false,
            });
            let (ay, ah) = auth_lay
                .auth_slot
                .unwrap_or_else(|| panic!("auth_slot missing at {panel_w}x{panel_h}"));
            assert!(
                ah >= 90.0 && ay >= body_top && ay + ah <= body_bottom,
                "auth_slot ({ay}..{}) must fit inside body ({body_top}..{body_bottom}) at {panel_w}x{panel_h}",
                ay + ah
            );
        }
    }

    #[test]
    fn permission_card_always_rendered_and_clickable_across_all_window_sizes_and_tiers() {
        use crate::ui_model::{
            build_uia_tree, compute_editor_layout, hit_test_editor_ui, ControlVisual,
            InspectorControlAction, RectF, UiControlHit,
        };

        let tiers = [
            (
                "perm_mcp",
                "mcp__openscreen__addZoom",
                "Add 2x zoom region",
                "Timeline mutation at 2.0s",
                PermissionScope::OpenScreenMcpMutation,
            ),
            (
                "perm_paid",
                "mcp__openscreen__generateNarration",
                "Generate paid voiceover",
                "Estimated cost via fal.ai",
                PermissionScope::OpenScreenPaidMedia,
            ),
            (
                "perm_ext",
                "bash",
                "Run shell command",
                "ffmpeg -version",
                PermissionScope::ExternalLocalAction,
            ),
        ];

        struct ViewportCase {
            win_w: f32,
            win_h: f32,
            inspector_open: bool,
            forced_chat_w: Option<f32>,
            expected_chat_dim: Option<(f32, f32)>,
        }

        // Cover every supported desktop window size (including exact 392x341 at 1320x790,
        // 392x411 at 1440x860, compact 960x680 with and without inspector, 1024x680, 1280x720,
        // and the minimum 760x540 floor):
        let viewports = [
            ViewportCase {
                win_w: 1320.0,
                win_h: 790.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: Some((392.0, 341.0)),
            },
            ViewportCase {
                win_w: 960.0,
                win_h: 680.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: None,
            },
            ViewportCase {
                win_w: 960.0,
                win_h: 680.0,
                inspector_open: false,
                forced_chat_w: Some(340.0),
                expected_chat_dim: Some((340.0, 300.0)),
            },
            ViewportCase {
                win_w: 1024.0,
                win_h: 680.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: None,
            },
            ViewportCase {
                win_w: 1280.0,
                win_h: 720.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: None,
            },
            ViewportCase {
                win_w: 1440.0,
                win_h: 860.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: Some((392.0, 411.0)),
            },
            ViewportCase {
                win_w: 760.0,
                win_h: 540.0,
                inspector_open: true,
                forced_chat_w: None,
                expected_chat_dim: None,
            },
        ];

        for vp in &viewports {
            let ViewportCase {
                win_w,
                win_h,
                inspector_open,
                forced_chat_w,
                expected_chat_dim,
            } = *vp;
            for &(req_id, tool_name, title, desc, scope) in &tiers {
                let mut state = make_connected_chat_state_with_plan();
                state.inspector_open = inspector_open;
                state.panel_sizes.chat_width = forced_chat_w;
                state.chat_scroll_y = 240.0;
                state.apply_acp_event(AcpEvent::PermissionRequest {
                    request_id: req_id.into(),
                    tool_name: tool_name.into(),
                    title: title.into(),
                    description: Some(desc.into()),
                    scope,
                    options: vec![
                        PermissionOption {
                            option_id: "allow_once".into(),
                            name: "Allow once".into(),
                            kind: PermissionOptionKind::AllowOnce,
                        },
                        PermissionOption {
                            option_id: "reject_once".into(),
                            name: "Deny".into(),
                            kind: PermissionOptionKind::RejectOnce,
                        },
                    ],
                });

                let lay = compute_editor_layout(&state, win_w, win_h);
                let chat_rect = lay.chat_panel.expect("chat panel visible");
                if let Some((exp_w, exp_h)) = expected_chat_dim {
                    assert!(
                        (chat_rect.width - exp_w).abs() <= 1.0
                            && (chat_rect.height - exp_h).abs() <= 1.0,
                        "expected chat panel ~{exp_w}x{exp_h} at {win_w}x{win_h}, got {}x{}",
                        chat_rect.width,
                        chat_rect.height
                    );
                }

                let header_rect = RectF {
                    x: chat_rect.x,
                    y: chat_rect.y,
                    width: chat_rect.width,
                    height: 48.0,
                };

                let perm_card = lay
                    .chat_controls
                    .iter()
                    .find(|c| c.id == "chat.perm.card")
                    .unwrap_or_else(|| {
                        panic!("chat.perm.card missing at {win_w}x{win_h} for {req_id}")
                    });
                assert!(matches!(
                    perm_card.visual,
                    ControlVisual::AcpPermissionCard { scope: s, .. } if s == scope
                ));
                let allow_btn = lay
                    .chat_controls
                    .iter()
                    .find(|c| c.id == "chat.perm.allow")
                    .unwrap_or_else(|| {
                        panic!("chat.perm.allow missing at {win_w}x{win_h} for {req_id}")
                    });
                let deny_btn = lay
                    .chat_controls
                    .iter()
                    .find(|c| c.id == "chat.perm.deny")
                    .unwrap_or_else(|| {
                        panic!("chat.perm.deny missing at {win_w}x{win_h} for {req_id}")
                    });

                // All three controls must have non-zero size, stay inside chat panel, and never
                // overlap the header or bottom composer.
                for (name, r) in [
                    ("card", perm_card.rect),
                    ("allow", allow_btn.rect),
                    ("deny", deny_btn.rect),
                ] {
                    assert!(
                        r.width > 0.0 && r.height > 0.0,
                        "{name} has zero size at {win_w}x{win_h}: {r:?}"
                    );
                    assert!(
                        rect_inside(r, chat_rect),
                        "{name} {r:?} outside chat_rect {chat_rect:?} at {win_w}x{win_h}"
                    );
                    assert!(
                        !rects_overlap(r, header_rect),
                        "{name} {r:?} overlaps header {header_rect:?} at {win_w}x{win_h}"
                    );
                    assert!(
                        !rects_overlap(r, lay.chat_input_rect),
                        "{name} {r:?} overlaps composer {:?} at {win_w}x{win_h}",
                        lay.chat_input_rect
                    );
                }
                assert!(
                    rect_inside(allow_btn.rect, perm_card.rect)
                        && rect_inside(deny_btn.rect, perm_card.rect),
                    "Allow/Deny buttons must sit inside perm_card at {win_w}x{win_h}"
                );
                assert!(
                    !rects_overlap(allow_btn.rect, deny_btn.rect),
                    "Allow and Deny buttons must not overlap at {win_w}x{win_h}"
                );
                if let Some(plan) = lay.chat_controls.iter().find(|c| c.id == "chat.plan") {
                    assert!(
                        !rects_overlap(plan.rect, perm_card.rect),
                        "Plan must not overlap perm_card at {win_w}x{win_h}"
                    );
                }
                if let Some(sw) = lay.chat_controls.iter().find(|c| c.id == "chat.switchHarness") {
                    assert!(
                        !rects_overlap(sw.rect, perm_card.rect),
                        "Footer bar must not overlap perm_card at {win_w}x{win_h}"
                    );
                }
                if lay.chat_messages_rect.height > 0.0 {
                    assert!(
                        !rects_overlap(lay.chat_messages_rect, perm_card.rect),
                        "Message feed must not overlap perm_card at {win_w}x{win_h}"
                    );
                }

                // UIA tree exposes ctrl.chat.perm.card, ctrl.chat.perm.allow, and ctrl.chat.perm.deny
                let uia = build_uia_tree(&state, &lay);
                for aid in [
                    "ctrl.chat.perm.card",
                    "ctrl.chat.perm.allow",
                    "ctrl.chat.perm.deny",
                ] {
                    let node = find_uia_node(&uia, aid).unwrap_or_else(|| {
                        panic!("UIA node {aid} missing at {win_w}x{win_h} for {req_id}")
                    });
                    assert!(
                        node.bounds.width > 0.0 && node.bounds.height > 0.0,
                        "UIA node {aid} has zero bounds at {win_w}x{win_h}"
                    );
                }

                // Hit-testing centers of Allow & Deny dispatches exact AcpRespondPermission actions
                assert_eq!(
                    hit_test_editor_ui(
                        &state,
                        &lay,
                        allow_btn.rect.x + allow_btn.rect.width * 0.5,
                        allow_btn.rect.y + allow_btn.rect.height * 0.5,
                    ),
                    Some(UiControlHit::PanelControl(
                        InspectorControlAction::AcpRespondPermission {
                            request_id: req_id.into(),
                            allow: true,
                        }
                    )),
                    "Allow button not clickable at {win_w}x{win_h} for {req_id}"
                );
                assert_eq!(
                    hit_test_editor_ui(
                        &state,
                        &lay,
                        deny_btn.rect.x + deny_btn.rect.width * 0.5,
                        deny_btn.rect.y + deny_btn.rect.height * 0.5,
                    ),
                    Some(UiControlHit::PanelControl(
                        InspectorControlAction::AcpRespondPermission {
                            request_id: req_id.into(),
                            allow: false,
                        }
                    )),
                    "Deny button not clickable at {win_w}x{win_h} for {req_id}"
                );
            }
        }

        // Verify that resolving the permission at 1320x790 (392x341) restores the pinned Plan strip
        let mut state = make_connected_chat_state_with_plan();
        let idle_lay = compute_editor_layout(&state, 1320.0, 790.0);
        let idle_uia = build_uia_tree(&state, &idle_lay);
        assert!(
            find_uia_node(&idle_uia, "ctrl.chat.plan").is_some(),
            "ctrl.chat.plan must render at 1320x790 once no permission is pending"
        );
        state.acp.pending_permissions.clear();
    }

    #[test]
    fn auth_remediation_card_never_vanishes_on_compact_heights() {
        use crate::ui_model::{
            build_uia_tree, compute_editor_layout, hit_test_editor_ui, InspectorControlAction,
            RectF, UiControlHit,
        };

        for &(win_w, win_h, inspector_open, forced_chat_w) in &[
            (1320.0_f32, 790.0_f32, true, None),
            (960.0_f32, 680.0_f32, true, None),
            (960.0_f32, 680.0_f32, false, Some(340.0_f32)),
            (1024.0_f32, 680.0_f32, true, None),
            (1280.0_f32, 720.0_f32, true, None),
            (1440.0_f32, 860.0_f32, true, None),
            (760.0_f32, 540.0_f32, true, None),
        ] {
            let mut state = make_connected_chat_state_with_plan();
            state.inspector_open = inspector_open;
            state.panel_sizes.chat_width = forced_chat_w;
            state.apply_acp_event(AcpEvent::AuthRequired {
                harness_id: Some("claude-code".into()),
                message: "HTTP 401 unauthorized".into(),
                login_command: Some("claude login".into()),
                auth_methods: Vec::new(),
                suggest_fal_fallback: true,
            });

            let lay = compute_editor_layout(&state, win_w, win_h);
            let chat_rect = lay.chat_panel.expect("chat panel visible");
            let header_rect = RectF {
                x: chat_rect.x,
                y: chat_rect.y,
                width: chat_rect.width,
                height: 48.0,
            };

            let card = lay
                .chat_controls
                .iter()
                .find(|c| c.id == "chat.auth.card")
                .unwrap_or_else(|| panic!("chat.auth.card missing at {win_w}x{win_h}"));
            let copy_btn = lay
                .chat_controls
                .iter()
                .find(|c| c.id == "chat.auth.copyLogin")
                .unwrap_or_else(|| panic!("chat.auth.copyLogin missing at {win_w}x{win_h}"));
            let sw_btn = lay
                .chat_controls
                .iter()
                .find(|c| c.id == "chat.auth.switchOpenCodeFal")
                .unwrap_or_else(|| {
                    panic!("chat.auth.switchOpenCodeFal missing at {win_w}x{win_h}")
                });
            let wiz_btn = lay
                .chat_controls
                .iter()
                .find(|c| c.id == "chat.auth.openWizard")
                .unwrap_or_else(|| panic!("chat.auth.openWizard missing at {win_w}x{win_h}"));
            let dismiss_btn = lay
                .chat_controls
                .iter()
                .find(|c| c.id == "chat.auth.dismiss")
                .unwrap_or_else(|| panic!("chat.auth.dismiss missing at {win_w}x{win_h}"));

            for (name, r) in [
                ("auth.card", card.rect),
                ("auth.copyLogin", copy_btn.rect),
                ("auth.switchOpenCodeFal", sw_btn.rect),
                ("auth.openWizard", wiz_btn.rect),
                ("auth.dismiss", dismiss_btn.rect),
            ] {
                assert!(
                    rect_inside(r, chat_rect),
                    "{name} {r:?} outside chat_rect {chat_rect:?} at {win_w}x{win_h}"
                );
                assert!(
                    !rects_overlap(r, header_rect),
                    "{name} overlaps header at {win_w}x{win_h}"
                );
                assert!(
                    !rects_overlap(r, lay.chat_input_rect),
                    "{name} overlaps composer at {win_w}x{win_h}"
                );
            }
            assert!(!rects_overlap(copy_btn.rect, sw_btn.rect));
            assert!(!rects_overlap(copy_btn.rect, dismiss_btn.rect));
            assert!(!rects_overlap(sw_btn.rect, wiz_btn.rect));

            let uia = build_uia_tree(&state, &lay);
            for aid in [
                "ctrl.chat.auth.card",
                "ctrl.chat.auth.copyLogin",
                "ctrl.chat.auth.switchOpenCodeFal",
                "ctrl.chat.auth.openWizard",
                "ctrl.chat.auth.dismiss",
            ] {
                assert!(
                    find_uia_node(&uia, aid).is_some(),
                    "UIA node {aid} missing at {win_w}x{win_h}"
                );
            }

            assert_eq!(
                hit_test_editor_ui(
                    &state,
                    &lay,
                    sw_btn.rect.x + sw_btn.rect.width * 0.5,
                    sw_btn.rect.y + sw_btn.rect.height * 0.5,
                ),
                Some(UiControlHit::PanelControl(
                    InspectorControlAction::AcpSwitchToOpenCodeFal
                ))
            );
            assert_eq!(
                hit_test_editor_ui(
                    &state,
                    &lay,
                    copy_btn.rect.x + copy_btn.rect.width * 0.5,
                    copy_btn.rect.y + copy_btn.rect.height * 0.5,
                ),
                Some(UiControlHit::PanelControl(
                    InspectorControlAction::AcpCopyAuthLoginCommand
                ))
            );
        }
    }
}
