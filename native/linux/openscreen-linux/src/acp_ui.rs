//! Pure-Rust ACP Harness Wizard view-model mappers, sandbox helpers, permission scope
//! presentation, and unified ACP Chat event reducer shared by `chat_panel.rs` and `dialogs.rs`.
//!
//! Kept strictly independent of GTK4 widgets so every status badge, sandbox banner,
//! permission classification, streaming turn accumulation, auth/quota fallback, and
//! Undo AI / Rewind snapshot invariant is exhaustively unit-testable headless.

use openscreen_acp::{
    AcpErrorKind, AcpEvent, DetectionSource, HarnessDetectionStatus, HarnessId, ModeOption,
    ModelOption, PermissionOption, PermissionScope, PlanEntry, ProjectContextSummary, SandboxKind,
};
use openscreen_app::acp_runtime::{parse_harness_id, HarnessCatalogEntry};
use openscreen_app::chat_store::{ChatSessionRecord, PersistedChatEntry};
use openscreen_app::mcp_runtime::claude_code_command;
use openscreen_core::ai::{ChatMessage, ChatRole};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::{next_unique_id, now_iso8601};

// =============================================================================
// 1. Harness Setup Wizard View-Models & Status Badge Mapping
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessBadgeKind {
    Ready,
    MissingAdapter,
    NotInstalled,
    SandboxBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessCardViewModel {
    pub id: String,
    pub label: String,
    pub tagline: String,
    pub featured: bool,
    pub zero_node_badge: bool,
    pub badge_kind: HarnessBadgeKind,
    pub badge_label: String,
    pub badge_css_class: &'static str,
    pub detail_text: Option<String>,
    pub install_hint: Option<String>,
    pub install_commands: Vec<String>,
    pub copyable_command: Option<String>,
    pub can_connect: bool,
    pub supports_fal_option: bool,
    pub supports_managed_install: bool,
    pub suggest_external_mcp_http: bool,
    pub login_command: Option<String>,
}

/// Extract a copyable shell command from human-readable install text
/// (e.g. `"Or install manually: curl -fsSL https://opencode.ai/install | bash"` ->
/// `"curl -fsSL https://opencode.ai/install | bash"`).
pub fn extract_copyable_command(steps: &[String], hint: Option<&str>) -> Option<String> {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(h) = hint {
        // Look for backtick-wrapped shell commands in install hints first.
        let mut rest = h;
        while let Some(start) = rest.find('`') {
            let after = &rest[start + 1..];
            if let Some(end) = after.find('`') {
                let inner = after[..end].trim();
                if inner.contains(' ')
                    && (inner.starts_with("npm ")
                        || inner.starts_with("curl ")
                        || inner.starts_with("claude ")
                        || inner.starts_with("codex ")
                        || inner.starts_with("opencode ")
                        || inner.starts_with("agy ")
                        || inner.starts_with("dsh "))
                {
                    return Some(inner.to_string());
                }
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
        candidates.push(h);
    }
    for s in steps {
        candidates.push(s.as_str());
    }

    for line in candidates {
        let trimmed = line.trim();
        if let Some((_, rhs)) = trimmed.split_once(": ") {
            let cmd = rhs.trim();
            if cmd.starts_with("curl ")
                || cmd.starts_with("npm ")
                || cmd.starts_with("winget ")
                || cmd.starts_with("brew ")
                || cmd.starts_with("irm ")
                || cmd.starts_with("claude ")
                || cmd.starts_with("codex ")
                || cmd.starts_with("opencode ")
                || cmd.starts_with("agy ")
                || cmd.starts_with("dsh ")
            {
                return Some(cmd.to_string());
            }
        }
        if trimmed.starts_with("curl ") || trimmed.starts_with("npm ") {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Map a [`HarnessCatalogEntry`] returned by `detect_harnesses_for_app` into its
/// localized Linux GTK4 Wizard card presentation.
pub fn map_harness_entry_to_view_model(
    entry: &HarnessCatalogEntry,
    sandbox: SandboxKind,
    fr: bool,
) -> HarnessCardViewModel {
    let featured = entry.id == "opencode";
    let zero_node_badge = entry.id == "opencode";

    let (
        badge_kind,
        badge_label,
        badge_css_class,
        detail_text,
        install_hint,
        install_commands,
        can_connect,
        supports_managed_install,
        suggest_external_mcp_http,
    ) = match &entry.status {
        HarnessDetectionStatus::Ready {
            resolved_path,
            source,
            ..
        } => {
            let source_lbl = match (source, fr) {
                (DetectionSource::ManagedInstall, true) => "OpenCode géré par OpenScreen",
                (DetectionSource::ManagedInstall, false) => "Managed OpenCode binary",
                (DetectionSource::NativeBinary, true) => "Binaire natif détecté",
                (DetectionSource::NativeBinary, false) => "Native binary detected",
                (DetectionSource::NpxAdapter, true) => "Adaptateur ACP via npx",
                (DetectionSource::NpxAdapter, false) => "ACP adapter via npx",
                (DetectionSource::CustomPath, true) => "Exécutable personnalisé",
                (DetectionSource::CustomPath, false) => "Custom executable",
            };
            let detail = format!("{source_lbl} · {}", resolved_path.display());
            (
                HarnessBadgeKind::Ready,
                if fr { "Prêt" } else { "Ready" }.to_string(),
                "openscreen-badge-accent",
                Some(detail),
                None,
                Vec::new(),
                true,
                false,
                false,
            )
        }
        HarnessDetectionStatus::MissingAdapter {
            missing_detail,
            install_hint,
            ..
        } => (
            HarnessBadgeKind::MissingAdapter,
            if fr {
                "Adaptateur manquant"
            } else {
                "Missing adapter"
            }
            .to_string(),
            "openscreen-badge-warn",
            Some(missing_detail.clone()),
            Some(install_hint.clone()),
            entry.install_commands.clone(),
            false,
            false,
            false,
        ),
        HarnessDetectionStatus::NotInstalled {
            install_steps_for_os,
            supports_managed_download,
        } => {
            let cmds = if install_steps_for_os.is_empty() {
                entry.install_commands.clone()
            } else {
                install_steps_for_os.clone()
            };
            let detail = if featured && sandbox.blocks_host_harnesses() {
                Some(if fr {
                    format!(
                        "Compatible {} : OpenCode s'installe dans le dossier de données d'OpenScreen et fonctionne avec votre clé fal.ai.",
                        sandbox.label()
                    )
                } else {
                    format!(
                        "{}-friendly: managed OpenCode installs inside OpenScreen's app data directory and works directly with your fal.ai key.",
                        sandbox.label()
                    )
                })
            } else {
                None
            };
            (
                HarnessBadgeKind::NotInstalled,
                if fr { "Non installé" } else { "Not installed" }.to_string(),
                "openscreen-badge-muted",
                detail,
                None,
                cmds,
                false,
                *supports_managed_download || entry.supports_managed_install,
                false,
            )
        }
        HarnessDetectionStatus::SandboxBlocked {
            reason,
            suggest_external_mcp_http,
        } => (
            HarnessBadgeKind::SandboxBlocked,
            if fr {
                "Bloqué par le bac à sable"
            } else {
                "Sandbox blocked"
            }
            .to_string(),
            "openscreen-badge-warn",
            Some(reason.clone()),
            None,
            Vec::new(),
            false,
            false,
            *suggest_external_mcp_http,
        ),
    };

    let copyable_command = extract_copyable_command(&install_commands, install_hint.as_deref());

    HarnessCardViewModel {
        id: entry.id.clone(),
        label: entry.label.clone(),
        tagline: entry.tagline.clone(),
        featured,
        zero_node_badge,
        badge_kind,
        badge_label,
        badge_css_class,
        detail_text,
        install_hint,
        install_commands,
        copyable_command,
        can_connect,
        supports_fal_option: entry.supports_fal_option,
        supports_managed_install,
        suggest_external_mcp_http,
        login_command: entry.login_command.clone(),
    }
}

/// Return a localized Flatpak / Snap confinement warning banner explaining host CLI
/// restrictions, highlighting managed OpenCode + `fal.ai`, and recommending Live MCP HTTP.
pub fn build_sandbox_warning_text(sandbox: SandboxKind, fr: bool) -> Option<String> {
    if !sandbox.blocks_host_harnesses() {
        return None;
    }
    let label = sandbox.label();
    Some(if fr {
        format!(
            "Confinement {label} détecté : OpenScreen ne peut pas lancer les CLI installés sur l'hôte (Claude Code, Codex, etc.). Utilisez OpenCode géré + fal.ai dans le dossier d'application, ou copiez la configuration Live MCP HTTP pour connecter un agent externe."
        )
    } else {
        format!(
            "{label} sandbox detected: host CLI tools (Claude Code, Codex, etc.) cannot be spawned from inside confinement. Managed OpenCode + fal.ai works inside OpenScreen's app data directory, or copy the Live MCP HTTP snippet below to connect an external host agent."
        )
    })
}

/// Build a 1-click Live MCP HTTP configuration snippet (JSON + Claude CLI command)
/// for users running inside Flatpak / Snap confinement. Never log this snippet.
pub fn build_live_mcp_http_snippet(url: &str, token: &str) -> String {
    let claude_cmd = claude_code_command(url, token);
    let json_cfg = serde_json::json!({
        "mcpServers": {
            "openscreen": {
                "type": "http",
                "url": url,
                "headers": {
                    "Authorization": format!("Bearer {token}")
                }
            }
        }
    });
    let pretty = serde_json::to_string_pretty(&json_cfg).unwrap_or_default();
    format!("# Claude Code CLI:\n{claude_cmd}\n\n# Generic MCP HTTP JSON:\n{pretty}")
}

/// Parse a user-entered Custom ACP argument string into individual arguments,
/// supporting simple single- and double-quoted tokens.
pub fn parse_custom_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

/// Format Custom ACP arguments back into an editable entry string.
pub fn format_custom_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.chars().any(char::is_whitespace) {
                format!("\"{arg}\"")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Friendly localized display label for a persisted harness id.
pub fn harness_display_label(harness_id: &str) -> String {
    parse_harness_id(harness_id)
        .map(|id| id.display_name().to_string())
        .unwrap_or_else(|| harness_id.to_string())
}

// =============================================================================
// 2. Permission Request Presentation (OpenScreen MCP vs Paid fal.ai vs External)
// =============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPresentation {
    pub scope: PermissionScope,
    pub badge_text: String,
    pub badge_css_class: &'static str,
    pub card_css_class: &'static str,
    pub warning_text: Option<String>,
    pub is_external_local: bool,
    pub is_paid_fal: bool,
}

/// Visually distinguish OpenScreen MCP reads/edits, Paid `fal.ai` media generation,
/// and External local shell/filesystem actions outside OpenScreen.
pub fn classify_permission_presentation(scope: PermissionScope, fr: bool) -> PermissionPresentation {
    match scope {
        PermissionScope::OpenScreenMcpRead => PermissionPresentation {
            scope,
            badge_text: if fr {
                "OpenScreen MCP · Lecture"
            } else {
                "OpenScreen MCP · Read"
            }
            .to_string(),
            badge_css_class: "openscreen-badge-accent",
            card_css_class: "openscreen-card",
            warning_text: None,
            is_external_local: false,
            is_paid_fal: false,
        },
        PermissionScope::OpenScreenMcpMutation => PermissionPresentation {
            scope,
            badge_text: if fr {
                "OpenScreen MCP · Édition"
            } else {
                "OpenScreen MCP · Edit"
            }
            .to_string(),
            badge_css_class: "openscreen-badge-accent",
            card_css_class: "openscreen-card-active",
            warning_text: Some(if fr {
                "Modifie le projet OpenScreen ouvert (annulable avec Ctrl+Z / Annuler IA)."
            } else {
                "Edits the active OpenScreen project (undoable via Ctrl+Z / Undo AI)."
            }
            .to_string()),
            is_external_local: false,
            is_paid_fal: false,
        },
        PermissionScope::OpenScreenPaidMedia => PermissionPresentation {
            scope,
            badge_text: if fr {
                "OpenScreen · Médias payants fal.ai"
            } else {
                "OpenScreen · Paid fal.ai"
            }
            .to_string(),
            badge_css_class: "openscreen-badge-paid",
            card_css_class: "openscreen-card-warn",
            warning_text: Some(if fr {
                "Action payante : utilise vos crédits fal.ai pour générer voix ou lip-sync."
            } else {
                "Paid cloud action: uses your fal.ai credits for voice or lip-sync generation."
            }
            .to_string()),
            is_external_local: false,
            is_paid_fal: true,
        },
        PermissionScope::ExternalLocalAction => PermissionPresentation {
            scope,
            badge_text: if fr {
                "⚠ Action locale externe"
            } else {
                "⚠ External local action"
            }
            .to_string(),
            badge_css_class: "openscreen-badge-danger",
            card_css_class: "openscreen-card-danger",
            warning_text: Some(if fr {
                "Hors d'OpenScreen : accès shell, fichiers système ou serveur MCP tiers. Refusez sauf si vous faites confiance à cette action."
            } else {
                "Outside OpenScreen: shell command, local filesystem, or third-party tool. Deny unless you explicitly want this action."
            }
            .to_string()),
            is_external_local: true,
            is_paid_fal: false,
        },
    }
}

/// Build an accurate [`ProjectContextSummary`] for the currently open Linux project.
pub fn build_project_context_summary(
    doc: &AxcutDocument,
    allow_edits: bool,
) -> ProjectContextSummary {
    let duration_sec = doc
        .timeline
        .clips
        .iter()
        .map(|c| c.timeline_end_sec)
        .fold(0.0_f64, f64::max);
    let has_transcript = doc.transcripts.iter().any(|t| !t.words.is_empty())
        || doc.transcript.as_ref().is_some_and(|t| !t.words.is_empty());
    let mut ctx = ProjectContextSummary::new(
        if doc.project.title.trim().is_empty() {
            "Untitled Project"
        } else {
            doc.project.title.as_str()
        },
        duration_sec,
        doc.timeline.clips.len(),
        doc.audio_tracks.len() + 1,
        allow_edits,
    );
    ctx.has_transcript = has_transcript;
    ctx
}

// =============================================================================
// 3. Unified ACP Chat Event Reducer & Turn State Machine
// =============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveToolCall {
    pub id: String,
    pub name: String,
    pub title: String,
    pub scope: PermissionScope,
    pub args_summary: Option<String>,
    pub status: String,
    pub result_summary: Option<String>,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPermissionCard {
    pub request_id: String,
    pub tool_name: String,
    pub title: String,
    pub description: Option<String>,
    pub scope: PermissionScope,
    pub options: Vec<PermissionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthErrorBanner {
    pub title: String,
    pub message: String,
    pub login_command: Option<String>,
    pub remediation: Option<String>,
    pub suggest_fal_fallback: bool,
    pub is_auth_or_quota: bool,
}

#[derive(Debug, Clone)]
pub struct AcpTurnUndoSnapshot {
    pub entry_index: usize,
    pub doc_before: AxcutDocument,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcpLiveTurn {
    pub user_prompt: String,
    pub assistant_text: String,
    pub thought_text: String,
    pub tool_calls: Vec<LiveToolCall>,
    pub plan: Vec<PlanEntry>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AcpReducerEffects {
    pub turn_finished: bool,
    pub persist_needed: bool,
    pub needs_full_rebuild: bool,
    pub live_text_changed: bool,
    pub live_thought_changed: bool,
    pub metadata_changed: bool,
}

#[derive(Debug, Default)]
pub struct AcpChatReducer {
    pub entries: Vec<PersistedChatEntry>,
    pub live_turn: Option<AcpLiveTurn>,
    pub pending_permissions: Vec<PendingPermissionCard>,
    pub active_banner: Option<AuthErrorBanner>,
    pub streaming: bool,
    pub active_harness_id: Option<String>,
    pub connected_agent_name: Option<String>,
    pub connected_session_id: Option<String>,
    pub models: Vec<ModelOption>,
    pub modes: Vec<ModeOption>,
    pub selected_model_id: Option<String>,
    pub selected_mode_id: Option<String>,
    pub undo_stack: Vec<AcpTurnUndoSnapshot>,
    pub last_status: String,
}

impl AcpChatReducer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load display entries & ACP metadata from a persisted [`ChatSessionRecord`].
    /// Gracefully upgrades legacy `messages`-only sessions when `ui_entries` is empty.
    pub fn load_from_session(&mut self, session: &ChatSessionRecord) {
        self.live_turn = None;
        self.pending_permissions.clear();
        self.active_banner = None;
        self.streaming = false;
        self.undo_stack.clear();

        if !session.ui_entries.is_empty() {
            self.entries = session.ui_entries.clone();
        } else {
            self.entries = session
                .messages
                .iter()
                .filter(|m| !matches!(m.role, ChatRole::Tool))
                .filter(|m| !m.content.trim().is_empty())
                .map(|m| {
                    PersistedChatEntry::text(m.role, &m.content, Some(m.created_at.clone()))
                })
                .collect();
        }
        if self.selected_model_id.is_none() {
            self.selected_model_id = session.model_id.clone();
        }
    }

    /// Record a new user prompt turn and save a pre-turn document snapshot for Undo AI / Rewind.
    pub fn begin_user_turn(&mut self, prompt: &str, doc_before: AxcutDocument) {
        let entry_index = self.entries.len();
        self.undo_stack.push(AcpTurnUndoSnapshot {
            entry_index,
            doc_before,
        });
        self.entries.push(PersistedChatEntry::text(
            ChatRole::User,
            prompt,
            Some(now_iso8601()),
        ));
        self.live_turn = Some(AcpLiveTurn {
            user_prompt: prompt.to_string(),
            ..Default::default()
        });
        self.pending_permissions.clear();
        self.active_banner = None;
        self.streaming = true;
    }

    /// Flush the currently streaming [`AcpLiveTurn`] into persisted `entries`.
    pub fn flush_live_turn(&mut self) -> bool {
        let Some(turn) = self.live_turn.take() else {
            return false;
        };
        let mut pushed_any = false;
        if !turn.thought_text.trim().is_empty() {
            self.entries
                .push(PersistedChatEntry::thinking(&turn.thought_text, true));
            pushed_any = true;
        }
        for tc in turn.tool_calls {
            self.entries.push(PersistedChatEntry::tool_call(
                tc.id,
                tc.name,
                tc.title,
                tc.scope,
                tc.status,
                tc.args_summary.as_deref(),
                tc.result_summary.as_deref(),
                tc.is_error,
            ));
            pushed_any = true;
        }
        if !turn.assistant_text.trim().is_empty() {
            self.entries.push(PersistedChatEntry::text(
                ChatRole::Assistant,
                &turn.assistant_text,
                Some(now_iso8601()),
            ));
            pushed_any = true;
        }
        pushed_any
    }

    /// Apply one normalized [`AcpEvent`] from `AcpChatController::poll_events()`.
    pub fn apply_event(&mut self, event: AcpEvent, fr: bool) -> AcpReducerEffects {
        let mut fx = AcpReducerEffects::default();
        match event {
            AcpEvent::Initialized {
                agent_name,
                models,
                modes,
                ..
            } => {
                self.connected_agent_name = Some(agent_name);
                if !models.is_empty() {
                    self.models = models;
                }
                if !modes.is_empty() {
                    self.modes = modes;
                }
                fx.metadata_changed = true;
            }
            AcpEvent::SessionReady {
                session_id,
                resumed,
            } => {
                self.connected_session_id = Some(session_id);
                self.last_status = match (resumed, fr) {
                    (true, true) => "Session ACP reprise.".to_string(),
                    (true, false) => "Resumed ACP session.".to_string(),
                    (false, true) => "Session ACP connectée (Live MCP actif).".to_string(),
                    (false, false) => "ACP session connected (Live MCP active).".to_string(),
                };
                fx.metadata_changed = true;
                fx.persist_needed = true;
            }
            AcpEvent::TextDelta { text } => {
                let turn = self.live_turn.get_or_insert_with(AcpLiveTurn::default);
                turn.assistant_text.push_str(&text);
                self.streaming = true;
                fx.live_text_changed = true;
            }
            AcpEvent::ThoughtDelta { text } => {
                let turn = self.live_turn.get_or_insert_with(AcpLiveTurn::default);
                turn.thought_text.push_str(&text);
                self.streaming = true;
                fx.live_thought_changed = true;
            }
            AcpEvent::ToolCallStart {
                id,
                name,
                title,
                scope,
                args_summary,
            } => {
                let turn = self.live_turn.get_or_insert_with(AcpLiveTurn::default);
                if let Some(existing) = turn.tool_calls.iter_mut().find(|t| t.id == id) {
                    existing.name = name;
                    existing.title = title.clone();
                    existing.scope = scope;
                    if args_summary.is_some() {
                        existing.args_summary = args_summary;
                    }
                    existing.status = "running".to_string();
                } else {
                    turn.tool_calls.push(LiveToolCall {
                        id,
                        name: name.clone(),
                        title: title.clone(),
                        scope,
                        args_summary,
                        status: "running".to_string(),
                        result_summary: None,
                        is_error: false,
                    });
                }
                self.last_status = if fr {
                    format!("Exécution : {title}…")
                } else {
                    format!("Running: {title}…")
                };
                self.streaming = true;
                fx.needs_full_rebuild = true;
            }
            AcpEvent::ToolCallUpdate {
                id,
                status,
                result_summary,
                is_error,
            } => {
                let turn = self.live_turn.get_or_insert_with(AcpLiveTurn::default);
                if let Some(existing) = turn.tool_calls.iter_mut().find(|t| t.id == id) {
                    existing.status = status;
                    if result_summary.is_some() {
                        existing.result_summary = result_summary;
                    }
                    existing.is_error = is_error;
                } else {
                    turn.tool_calls.push(LiveToolCall {
                        id: id.clone(),
                        name: id.clone(),
                        title: id,
                        scope: PermissionScope::OpenScreenMcpRead,
                        args_summary: None,
                        status,
                        result_summary,
                        is_error,
                    });
                }
                fx.needs_full_rebuild = true;
            }
            AcpEvent::PlanUpdate { entries } => {
                let turn = self.live_turn.get_or_insert_with(AcpLiveTurn::default);
                turn.plan = entries;
                fx.needs_full_rebuild = true;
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
                    self.pending_permissions.push(PendingPermissionCard {
                        request_id,
                        tool_name,
                        title: title.clone(),
                        description,
                        scope,
                        options,
                    });
                }
                self.last_status = if fr {
                    format!("Autorisation requise : {title}")
                } else {
                    format!("Permission required: {title}")
                };
                fx.needs_full_rebuild = true;
            }
            AcpEvent::TurnComplete { stop_reason } => {
                self.flush_live_turn();
                self.pending_permissions.clear();
                self.streaming = false;
                self.last_status = if stop_reason.eq_ignore_ascii_case("cancelled")
                    || stop_reason.eq_ignore_ascii_case("canceled")
                {
                    if fr {
                        "Arrêté. Les modifications déjà appliquées sont conservées."
                    } else {
                        "Stopped. Edits already applied have been kept."
                    }
                    .to_string()
                } else if fr {
                    "Réponse terminée.".to_string()
                } else {
                    "Turn completed.".to_string()
                };
                fx.turn_finished = true;
                fx.persist_needed = true;
                fx.needs_full_rebuild = true;
            }
            AcpEvent::AuthRequired {
                harness_id,
                message,
                login_command,
                suggest_fal_fallback,
                ..
            } => {
                self.flush_live_turn();
                self.pending_permissions.clear();
                self.streaming = false;
                let fallback_login = login_command.or_else(|| {
                    harness_id
                        .as_deref()
                        .or(self.active_harness_id.as_deref())
                        .and_then(parse_harness_id)
                        .and_then(HarnessId::official_login_command)
                        .map(str::to_string)
                });
                self.active_banner = Some(AuthErrorBanner {
                    title: if fr {
                        "Authentification requise"
                    } else {
                        "Authentication required"
                    }
                    .to_string(),
                    message: message.clone(),
                    login_command: fallback_login,
                    remediation: Some(if fr {
                        "Connectez-vous dans votre terminal avec la commande officielle ci-dessous, ou basculez sur OpenCode + fal.ai."
                    } else {
                        "Sign in via your terminal using the official command below, or switch to OpenCode + fal.ai."
                    }
                    .to_string()),
                    suggest_fal_fallback,
                    is_auth_or_quota: true,
                });
                self.last_status = message;
                fx.turn_finished = true;
                fx.persist_needed = true;
                fx.needs_full_rebuild = true;
            }
            AcpEvent::Error {
                code,
                message,
                remediation,
                suggest_fal_fallback,
            } => {
                self.flush_live_turn();
                self.pending_permissions.clear();
                self.streaming = false;
                if code == AcpErrorKind::Cancelled {
                    self.last_status = if fr {
                        "Arrêté par l'utilisateur."
                    } else {
                        "Stopped by user."
                    }
                    .to_string();
                } else {
                    let is_auth_or_quota = matches!(
                        code,
                        AcpErrorKind::AuthRequired
                            | AcpErrorKind::QuotaExceeded
                            | AcpErrorKind::RateLimited
                    ) || suggest_fal_fallback;
                    let title = match (code, fr) {
                        (AcpErrorKind::QuotaExceeded, true) => "Quota atteint",
                        (AcpErrorKind::QuotaExceeded, false) => "Quota limit reached",
                        (AcpErrorKind::RateLimited, true) => "Limite de requêtes atteinte",
                        (AcpErrorKind::RateLimited, false) => "Rate limit reached",
                        (AcpErrorKind::AuthRequired, true) => "Authentification requise",
                        (AcpErrorKind::AuthRequired, false) => "Authentication required",
                        (AcpErrorKind::ProcessExited, true) => "L'agent ACP s'est arrêté",
                        (AcpErrorKind::ProcessExited, false) => "ACP agent exited",
                        (_, true) => "Erreur ACP",
                        (_, false) => "ACP error",
                    }
                    .to_string();
                    let login_command = if is_auth_or_quota {
                        self.active_harness_id
                            .as_deref()
                            .and_then(parse_harness_id)
                            .and_then(HarnessId::official_login_command)
                            .map(str::to_string)
                    } else {
                        None
                    };
                    self.active_banner = Some(AuthErrorBanner {
                        title,
                        message: message.clone(),
                        login_command,
                        remediation,
                        suggest_fal_fallback,
                        is_auth_or_quota,
                    });
                    self.last_status = message;
                }
                fx.turn_finished = true;
                fx.persist_needed = true;
                fx.needs_full_rebuild = true;
            }
        }
        fx
    }

    /// Remove a pending permission request card once the user clicks Allow or Deny.
    pub fn resolve_permission(&mut self, request_id: &str) -> Option<PendingPermissionCard> {
        let pos = self
            .pending_permissions
            .iter()
            .position(|p| p.request_id == request_id)?;
        Some(self.pending_permissions.remove(pos))
    }

    /// Pop the most recent pre-turn document snapshot for 1-click **Undo AI**.
    pub fn pop_undo_ai(&mut self) -> Option<AcpTurnUndoSnapshot> {
        self.undo_stack.pop()
    }

    /// Rewind the conversation to before the User entry at `entry_idx`, returning
    /// `(restored_prompt, rollback_document)` if any pre-turn snapshot was captured at or after `entry_idx`.
    pub fn rewind_to_user_entry(
        &mut self,
        entry_idx: usize,
    ) -> Option<(String, Option<AxcutDocument>)> {
        let restored_prompt = match self.entries.get(entry_idx)? {
            PersistedChatEntry::Text {
                role: ChatRole::User,
                text,
                ..
            } => text.clone(),
            _ => return None,
        };
        self.live_turn = None;
        self.pending_permissions.clear();
        self.active_banner = None;
        self.streaming = false;
        self.entries.truncate(entry_idx);

        let rollback_doc = self
            .undo_stack
            .iter()
            .position(|snap| snap.entry_index >= entry_idx)
            .and_then(|pos| self.undo_stack.drain(pos..).next().map(|s| s.doc_before));

        Some((restored_prompt, rollback_doc))
    }

    /// Synchronize current ACP session metadata and bounded display entries into a
    /// [`ChatSessionRecord`] ready to persist via `ChatSessionStore::save`.
    pub fn sync_to_session(&self, session: &mut ChatSessionRecord, harness_id: Option<&str>) {
        if let Some(hid) = harness_id.or(self.active_harness_id.as_deref()) {
            session.harness_id = Some(hid.to_string());
        }
        if let Some(sid) = &self.connected_session_id {
            session.acp_session_id = Some(sid.clone());
        }
        if let Some(mid) = &self.selected_model_id {
            session.model_id = Some(mid.clone());
        }
        session.ui_entries = self.entries.clone();
        // Keep `messages` mirrored for `build_resume_history_summary` and session titles.
        let mut text_msgs = Vec::new();
        for entry in &self.entries {
            if let PersistedChatEntry::Text {
                role,
                text,
                created_at,
            } = entry
            {
                if session.messages.is_empty() && *role == ChatRole::User {
                    let preview: String = text.trim().chars().take(28).collect();
                    if !preview.is_empty() {
                        session.title = preview;
                    }
                }
                text_msgs.push(ChatMessage {
                    id: next_unique_id("msg"),
                    role: *role,
                    content: text.clone(),
                    created_at: created_at.clone().unwrap_or_else(now_iso8601),
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                });
            }
        }
        if !text_msgs.is_empty() {
            if let Some(first_user) = text_msgs.iter().find(|m| m.role == ChatRole::User) {
                let preview: String = first_user.content.trim().chars().take(28).collect();
                if !preview.is_empty() && session.title.starts_with("Session ") {
                    session.title = preview;
                }
            }
        }
        session.messages = text_msgs;
        session.updated_at = now_iso8601();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use openscreen_acp::{AuthMethodInfo, PermissionOptionKind};
    use openscreen_core::document::create_empty_document;

    fn sample_entry(id: &str, label: &str, status: HarnessDetectionStatus) -> HarnessCatalogEntry {
        HarnessCatalogEntry {
            id: id.to_string(),
            label: label.to_string(),
            tagline: "Test tagline".to_string(),
            status,
            supports_fal_option: id == "opencode",
            supports_managed_install: id == "opencode",
            login_command: Some(format!("{id} login")),
            install_commands: vec![
                "Or install manually: curl -fsSL https://opencode.ai/install | bash".to_string(),
            ],
        }
    }

    #[test]
    fn wizard_status_mapping_covers_ready_missing_adapter_not_installed_and_sandbox_blocked() {
        // 1. Ready (Managed OpenCode)
        let oc_ready = sample_entry(
            "opencode",
            "OpenCode",
            HarnessDetectionStatus::Ready {
                command: PathBuf::from("/home/u/.config/Openscreen/tools/opencode/opencode"),
                args: vec!["acp".into()],
                resolved_path: PathBuf::from("/home/u/.config/Openscreen/tools/opencode/opencode"),
                adapter_path: None,
                source: DetectionSource::ManagedInstall,
            },
        );
        let vm_ready = map_harness_entry_to_view_model(&oc_ready, SandboxKind::Flatpak, false);
        assert!(vm_ready.featured);
        assert!(vm_ready.zero_node_badge);
        assert_eq!(vm_ready.badge_kind, HarnessBadgeKind::Ready);
        assert_eq!(vm_ready.badge_css_class, "openscreen-badge-accent");
        assert!(vm_ready.can_connect);
        assert!(vm_ready.detail_text.as_deref().unwrap().contains("Managed OpenCode"));

        // 2. MissingAdapter (Claude CLI found, adapter / npx missing)
        let claude_missing = sample_entry(
            "claude-code",
            "Claude Code",
            HarnessDetectionStatus::MissingAdapter {
                agent_binary_path: PathBuf::from("/usr/local/bin/claude"),
                missing_detail: "Found `claude`, but neither `claude-agent-acp` nor Node.js (`node` + `npx`) is available in PATH.".into(),
                install_hint: "Install Node.js 20+ or run `npm install -g @agentclientprotocol/claude-agent-acp`.".into(),
            },
        );
        let vm_missing = map_harness_entry_to_view_model(&claude_missing, SandboxKind::None, false);
        assert_eq!(vm_missing.badge_kind, HarnessBadgeKind::MissingAdapter);
        assert_eq!(vm_missing.badge_css_class, "openscreen-badge-warn");
        assert!(!vm_missing.can_connect);
        assert!(vm_missing
            .detail_text
            .as_deref()
            .unwrap()
            .contains("claude-agent-acp"));
        assert_eq!(
            vm_missing.copyable_command.as_deref(),
            Some("npm install -g @agentclientprotocol/claude-agent-acp")
        );

        // 3. NotInstalled (OpenCode in Snap still supports managed download!)
        let oc_not_installed = sample_entry(
            "opencode",
            "OpenCode",
            HarnessDetectionStatus::NotInstalled {
                install_steps_for_os: vec![
                    "Click 'Install OpenCode' in OpenScreen.".into(),
                    "Or install manually: curl -fsSL https://opencode.ai/install | bash".into(),
                ],
                supports_managed_download: true,
            },
        );
        let vm_ni = map_harness_entry_to_view_model(&oc_not_installed, SandboxKind::Snap, false);
        assert_eq!(vm_ni.badge_kind, HarnessBadgeKind::NotInstalled);
        assert_eq!(vm_ni.badge_css_class, "openscreen-badge-muted");
        assert!(vm_ni.supports_managed_install);
        assert_eq!(
            vm_ni.copyable_command.as_deref(),
            Some("curl -fsSL https://opencode.ai/install | bash")
        );
        assert!(vm_ni.detail_text.as_deref().unwrap().contains("Snap"));

        // 4. SandboxBlocked (Flatpak + Snap warning + Live MCP HTTP snippet)
        let claude_blocked = sample_entry(
            "claude-code",
            "Claude Code",
            HarnessDetectionStatus::SandboxBlocked {
                reason: "Claude Code cannot be launched directly from inside Flatpak confinement."
                    .into(),
                suggest_external_mcp_http: true,
            },
        );
        let vm_sb = map_harness_entry_to_view_model(&claude_blocked, SandboxKind::Flatpak, false);
        assert_eq!(vm_sb.badge_kind, HarnessBadgeKind::SandboxBlocked);
        assert_eq!(vm_sb.badge_css_class, "openscreen-badge-warn");
        assert!(vm_sb.suggest_external_mcp_http);
        assert!(!vm_sb.can_connect);

        let warn_en = build_sandbox_warning_text(SandboxKind::Flatpak, false).unwrap();
        assert!(warn_en.contains("Flatpak"));
        assert!(warn_en.contains("OpenCode + fal.ai"));
        let warn_fr = build_sandbox_warning_text(SandboxKind::Snap, true).unwrap();
        assert!(warn_fr.contains("Snap"));
        assert!(warn_fr.contains("OpenCode"));
        assert!(build_sandbox_warning_text(SandboxKind::None, false).is_none());

        let snippet = build_live_mcp_http_snippet("http://127.0.0.1:4321/mcp", "tok_abc");
        assert!(snippet.contains("http://127.0.0.1:4321/mcp"));
        assert!(snippet.contains("Bearer tok_abc"));
        assert!(snippet.contains("claude mcp add"));
    }

    #[test]
    fn permission_presentation_distinguishes_openscreen_mcp_paid_fal_and_external_local() {
        let os_edit = classify_permission_presentation(PermissionScope::OpenScreenMcpMutation, false);
        assert!(!os_edit.is_external_local);
        assert!(!os_edit.is_paid_fal);
        assert_eq!(os_edit.badge_css_class, "openscreen-badge-accent");

        let paid = classify_permission_presentation(PermissionScope::OpenScreenPaidMedia, false);
        assert!(paid.is_paid_fal);
        assert!(!paid.is_external_local);
        assert_eq!(paid.badge_css_class, "openscreen-badge-paid");
        assert!(paid.badge_text.contains("fal.ai"));

        let ext = classify_permission_presentation(PermissionScope::ExternalLocalAction, false);
        assert!(ext.is_external_local);
        assert!(!ext.is_paid_fal);
        assert_eq!(ext.badge_css_class, "openscreen-badge-danger");
        assert_eq!(ext.card_css_class, "openscreen-card-danger");
        assert!(ext.warning_text.unwrap().contains("Outside OpenScreen"));
    }

    #[test]
    fn reducer_handles_streaming_thought_tools_plan_permissions_auth_and_undo_rewind() {
        let mut reducer = AcpChatReducer::new();
        reducer.active_harness_id = Some("claude-code".into());

        let mut doc_v0 = create_empty_document("p1", "Demo", "2026-01-01T00:00:00Z");
        doc_v0.project.title = "Before Turn 1".into();

        // Start turn 1
        reducer.begin_user_turn("Add a zoom on the button click", doc_v0.clone());
        assert!(reducer.streaming);
        assert_eq!(reducer.entries.len(), 1);
        assert_eq!(reducer.undo_stack.len(), 1);

        // ThoughtDelta + TextDelta + PlanUpdate + ToolCallStart/Update
        let fx1 = reducer.apply_event(
            AcpEvent::ThoughtDelta {
                text: "Inspecting timeline clips first.".into(),
            },
            false,
        );
        assert!(fx1.live_thought_changed);

        let fx_plan = reducer.apply_event(
            AcpEvent::PlanUpdate {
                entries: vec![
                    PlanEntry {
                        content: "Read project summary".into(),
                        priority: Some("high".into()),
                        status: "completed".into(),
                    },
                    PlanEntry {
                        content: "Insert zoom region".into(),
                        priority: None,
                        status: "in_progress".into(),
                    },
                ],
            },
            false,
        );
        assert!(fx_plan.needs_full_rebuild);
        assert_eq!(reducer.live_turn.as_ref().unwrap().plan.len(), 2);

        reducer.apply_event(
            AcpEvent::ToolCallStart {
                id: "tc_1".into(),
                name: "mcp__openscreen__addZoom".into(),
                title: "Add zoom".into(),
                scope: PermissionScope::OpenScreenMcpMutation,
                args_summary: Some("{\"startMs\":1000}".into()),
            },
            false,
        );

        // Interactive PermissionRequests: both OpenScreen Paid Media and External Local Action
        reducer.apply_event(
            AcpEvent::PermissionRequest {
                request_id: "perm_paid".into(),
                tool_name: "mcp__openscreen__generateNarration".into(),
                title: "Generate Narration".into(),
                description: Some("Generate voiceover via fal.ai".into()),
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
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::PermissionRequest {
                request_id: "perm_ext".into(),
                tool_name: "bash".into(),
                title: "Run bash command".into(),
                description: Some("rm -rf /tmp/foo".into()),
                scope: PermissionScope::ExternalLocalAction,
                options: vec![],
            },
            false,
        );
        assert_eq!(reducer.pending_permissions.len(), 2);
        assert_eq!(
            reducer.pending_permissions[0].scope,
            PermissionScope::OpenScreenPaidMedia
        );
        assert_eq!(
            reducer.pending_permissions[1].scope,
            PermissionScope::ExternalLocalAction
        );
        assert!(reducer.resolve_permission("perm_ext").is_some());
        assert_eq!(reducer.pending_permissions.len(), 1);

        reducer.apply_event(
            AcpEvent::ToolCallUpdate {
                id: "tc_1".into(),
                status: "completed".into(),
                result_summary: Some("Zoom zoom_1 added".into()),
                is_error: false,
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::TextDelta {
                text: "Added zoom ".into(),
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::TextDelta {
                text: "at 1.0s.".into(),
            },
            false,
        );
        let fx_done = reducer.apply_event(
            AcpEvent::TurnComplete {
                stop_reason: "end_turn".into(),
            },
            false,
        );
        assert!(fx_done.turn_finished);
        assert!(fx_done.persist_needed);
        assert!(!reducer.streaming);
        assert!(reducer.live_turn.is_none());
        assert!(reducer.pending_permissions.is_empty());
        // Entries: [User, Thinking, ToolCall, Assistant]
        assert_eq!(reducer.entries.len(), 4);
        assert!(matches!(
            reducer.entries[1],
            PersistedChatEntry::Thinking { collapsed: true, .. }
        ));
        assert!(matches!(
            reducer.entries[2],
            PersistedChatEntry::ToolCall {
                scope: PermissionScope::OpenScreenMcpMutation,
                ..
            }
        ));
        assert!(matches!(
            &reducer.entries[3],
            PersistedChatEntry::Text {
                role: ChatRole::Assistant,
                text,
                ..
            } if text == "Added zoom at 1.0s."
        ));

        // AuthRequired surfaces official login command + fal.ai fallback
        let fx_auth = reducer.apply_event(
            AcpEvent::AuthRequired {
                harness_id: Some("claude-code".into()),
                message: "Not authenticated (HTTP 401)".into(),
                login_command: Some("claude login".into()),
                auth_methods: vec![AuthMethodInfo {
                    id: "cli".into(),
                    name: "CLI login".into(),
                    description: None,
                }],
                suggest_fal_fallback: true,
            },
            false,
        );
        assert!(fx_auth.turn_finished);
        let banner = reducer.active_banner.as_ref().expect("auth banner");
        assert_eq!(banner.login_command.as_deref(), Some("claude login"));
        assert!(banner.suggest_fal_fallback);
        assert!(banner.is_auth_or_quota);

        // QuotaExceeded error also surfaces fal.ai fallback
        reducer.apply_event(
            AcpEvent::Error {
                code: AcpErrorKind::QuotaExceeded,
                message: "Monthly quota exceeded".into(),
                remediation: Some("Switch to OpenCode + fal.ai".into()),
                suggest_fal_fallback: true,
            },
            false,
        );
        let q_banner = reducer.active_banner.as_ref().expect("quota banner");
        assert!(q_banner.suggest_fal_fallback);
        assert!(q_banner.is_auth_or_quota);

        // Undo AI snapshot & Rewind rollback
        let mut doc_v1 = doc_v0.clone();
        doc_v1.project.title = "After Turn 1".into();
        reducer.begin_user_turn("Second edit", doc_v1);
        assert_eq!(reducer.undo_stack.len(), 2);
        let popped = reducer.pop_undo_ai().expect("pop undo");
        assert_eq!(popped.doc_before.project.title, "After Turn 1");

        // Rewind to entry 0 restores Turn 1 prompt + pre-turn doc_v0
        let (prompt, rollback) = reducer.rewind_to_user_entry(0).expect("rewind");
        assert_eq!(prompt, "Add a zoom on the button click");
        assert_eq!(rollback.unwrap().project.title, "Before Turn 1");
        assert!(reducer.entries.is_empty());
    }

    #[test]
    fn custom_args_roundtrip_preserves_quoted_tokens() {
        let parsed = parse_custom_args("--profile acp --cwd \"/tmp/my dir\"");
        assert_eq!(parsed, vec!["--profile", "acp", "--cwd", "/tmp/my dir"]);
        assert_eq!(
            format_custom_args(&parsed),
            "--profile acp --cwd \"/tmp/my dir\""
        );
    }

    #[test]
    fn session_persistence_roundtrip_preserves_acp_metadata_and_resume_summary() {
        use openscreen_app::chat_store::{build_resume_history_summary, ChatSessionStore};

        let dir = std::env::temp_dir().join(format!("os_linux_acp_sess_{}", next_unique_id("s")));
        let mut store = ChatSessionStore::load(&dir, "proj_acp_1");
        let mut reducer = AcpChatReducer::new();
        reducer.active_harness_id = Some("opencode".into());
        reducer.connected_session_id = Some("acp_sess_99".into());
        reducer.selected_model_id = Some("google/gemini-4-hydrogen".into());

        let doc = create_empty_document("proj_acp_1", "ACP Demo", "2026-01-01T00:00:00Z");
        reducer.begin_user_turn("Tighten intro pauses", doc);
        reducer.apply_event(
            AcpEvent::ThoughtDelta {
                text: "Scanning transcript pauses.".into(),
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::ToolCallStart {
                id: "tc_trim".into(),
                name: "mcp__openscreen__addTrim".into(),
                title: "Add trim".into(),
                scope: PermissionScope::OpenScreenMcpMutation,
                args_summary: Some("{\"startSec\":0,\"endSec\":1.2}".into()),
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::ToolCallUpdate {
                id: "tc_trim".into(),
                status: "completed".into(),
                result_summary: Some("Trimmed 1.2s".into()),
                is_error: false,
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::TextDelta {
                text: "Trimmed the opening silence.".into(),
            },
            false,
        );
        reducer.apply_event(
            AcpEvent::TurnComplete {
                stop_reason: "end_turn".into(),
            },
            false,
        );
        reducer.sync_to_session(store.active_session_mut(), Some("opencode"));
        store.save(&dir).unwrap();

        let reloaded = ChatSessionStore::load(&dir, "proj_acp_1");
        let rec = reloaded.active_session();
        assert_eq!(rec.harness_id.as_deref(), Some("opencode"));
        assert_eq!(rec.acp_session_id.as_deref(), Some("acp_sess_99"));
        assert_eq!(rec.model_id.as_deref(), Some("google/gemini-4-hydrogen"));
        assert_eq!(rec.ui_entries.len(), 4);

        let resume = build_resume_history_summary(rec, 6).expect("resume summary");
        assert!(resume.contains("Tighten intro pauses"));
        assert!(resume.contains("Trimmed the opening silence."));

        let mut restored = AcpChatReducer::new();
        restored.load_from_session(rec);
        assert_eq!(restored.entries.len(), 4);
        assert_eq!(
            restored.selected_model_id.as_deref(),
            Some("google/gemini-4-hydrogen")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn openscreen_linux_sources_contain_zero_legacy_agent_loop_symbols() {
        // Hard regression guard ensuring legacy custom LLM agent loops are never reintroduced.
        let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let forbidden = [
            "run_agent_loop",
            "run_agent_loop_with_host",
            "AgentToolHost",
            "agent_host",
            "SseParser",
            "HttpsSseTransport",
        ];
        fn visit(dir: &std::path::Path, forbidden: &[&str]) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, forbidden);
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                    if path.file_name().and_then(|s| s.to_str()) == Some("acp_ui.rs") {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap();
                    for sym in forbidden {
                        assert!(
                            !text.contains(sym),
                            "Forbidden legacy agent-loop symbol `{sym}` found in {}",
                            path.display()
                        );
                    }
                }
            }
        }
        visit(&src_dir, &forbidden);
    }
}
