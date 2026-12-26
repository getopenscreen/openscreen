//! `ChatStripPanel` backed directly by `openscreen_app::chat_store::ChatSessionStore`:
//! - Top-right v2.5.0 chrome: AI Settings, Conversation History popover (switch + delete),
//!   Compact, New conversation, and contextual Undo AI edit rollback
//! - Persistent multi-session chat switcher (+ New session, switch session, delete session)
//! - All LLM providers (`LLM_PROVIDER_SPECS`), curated models, and Reasoning effort selector
//! - Multiline `TextView` composer (Enter sends / Shift+Enter newline) + live Stop Streaming
//!   (`AtomicBool` cancellation) + live SSE streaming deltas
//! - Per-message Copy to clipboard, Rewind-to-message (restoring prompt + pre-turn document
//!   snapshot), and collapsible Steps disclosure (`gtk4::Expander`) for tool executions.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::{bail, Result};
use gtk4::prelude::*;
use openscreen_app::agent_host::{run_mcp_chat_turn_with_vault, DEFAULT_CHAT_MAX_TURNS};
use openscreen_app::chat_store::ChatSessionStore;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{
    provider_supports_reasoning, save_persisted_settings, PersistedNativeSettings,
    LLM_PROVIDER_SPECS,
};
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, AgentLoopConfig,
    AgentRunResult, AgentTransport, ChatMessage, ChatRole, ModelTurnOutput, ReasoningEffort,
    DEFAULT_BUDGET_TOKENS,
};
use openscreen_core::ai_http::{HttpsSseTransport, HttpsTransportConfig};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::{next_unique_id, now_iso8601};
use serde_json::Value;

use crate::ai_client::{resolve_provider_auth, ResolvedProviderAuth};
use crate::i18n::{configure_widget_pango_locale, LocaleCatalog, LocaleRegistry};
use crate::icons::lucide_image;
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::theme::apply_interactive_cursors;
use crate::ui_state::markdown_to_pango_markup;
use crate::widgets::dialogs::{
    activate_fal_for_chat, has_saved_fal_key_for_chat_cta, is_active_chat_provider_configured,
};

const REASONING_CHOICES: &[(&str, &str, Option<ReasoningEffort>)] = &[
    ("none", "Reasoning: Off", None),
    ("minimal", "Reasoning: Minimal", Some(ReasoningEffort::Minimal)),
    ("low", "Reasoning: Low", Some(ReasoningEffort::Low)),
    ("medium", "Reasoning: Medium", Some(ReasoningEffort::Medium)),
    ("high", "Reasoning: High", Some(ReasoningEffort::High)),
    ("xhigh", "Reasoning: Extra high", Some(ReasoningEffort::Xhigh)),
];

fn reasoning_index_from_str(raw: Option<&str>) -> u32 {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    REASONING_CHOICES
        .iter()
        .position(|(wire, _, _)| wire.eq_ignore_ascii_case(s))
        .unwrap_or(0) as u32
}

fn reasoning_effort_for_index(idx: u32) -> (Option<&'static str>, Option<ReasoningEffort>) {
    let &(wire, _, effort) = REASONING_CHOICES
        .get(idx as usize)
        .unwrap_or(&REASONING_CHOICES[0]);
    if effort.is_some() {
        (Some(wire), effort)
    } else {
        (None, None)
    }
}

enum ChatWorkerEvent {
    TextDelta(String),
    Step(String),
    Done(Box<Result<AgentRunResult>>),
}

struct CancellableSseTransport {
    inner: HttpsSseTransport,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<ChatWorkerEvent>,
    turn_counter: usize,
}

impl AgentTransport for CancellableSseTransport {
    fn complete_turn(&mut self, wire_request_body: &Value) -> Result<ModelTurnOutput> {
        if self.cancel.load(Ordering::SeqCst) {
            bail!("Cancelled by user");
        }
        self.turn_counter += 1;
        let _ = self
            .tx
            .send(ChatWorkerEvent::Step(format!("Turn {}…", self.turn_counter)));
        let out = self.inner.complete_turn(wire_request_body)?;
        if self.cancel.load(Ordering::SeqCst) {
            bail!("Cancelled by user");
        }
        for tc in &out.tool_calls {
            let _ = self
                .tx
                .send(ChatWorkerEvent::Step(format!("Running `{}`…", tc.name)));
        }
        Ok(out)
    }
}

struct AgentTurnRequest {
    config_dir: PathBuf,
    doc: AxcutDocument,
    history: Vec<ChatMessage>,
    user_prompt: String,
    auth: ResolvedProviderAuth,
    allow_agent_edits: bool,
    reasoning_effort: Option<ReasoningEffort>,
}

fn run_cancellable_agent_turn(
    req: AgentTurnRequest,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<ChatWorkerEvent>,
) -> Result<AgentRunResult> {
    if cancel.load(Ordering::SeqCst) {
        bail!("Cancelled by user");
    }
    let key = req.auth.api_key.clone().unwrap_or_default();
    if key.is_empty() && req.auth.base_url.is_none() {
        bail!(
            "No API key configured for `{}`. Open AI Preferences to save a key in Secret Service.",
            req.auth.provider_id
        );
    }
    let cfg = HttpsTransportConfig::for_provider(
        &req.auth.provider_id,
        key,
        req.auth.base_url.as_deref(),
    )?;
    let tx_delta = tx.clone();
    let cancel_delta = Arc::clone(&cancel);
    let inner = HttpsSseTransport::new(cfg).with_delta_callback(move |delta| {
        if !cancel_delta.load(Ordering::SeqCst) {
            let _ = tx_delta.send(ChatWorkerEvent::TextDelta(delta.to_string()));
        }
    });
    let mut transport = CancellableSseTransport {
        inner,
        cancel,
        tx,
        turn_counter: 0,
    };
    let loop_cfg = AgentLoopConfig {
        provider_id: req.auth.provider_id,
        model: req.auth.model,
        allow_agent_edits: req.allow_agent_edits,
        reasoning_effort: req.reasoning_effort,
        max_turns: DEFAULT_CHAT_MAX_TURNS,
    };
    let vault: Arc<dyn openscreen_core::secrets::SecretStore + Send + Sync> =
        Arc::new(LinuxSecretServiceStore::open_default());
    run_mcp_chat_turn_with_vault(
        &req.config_dir,
        &req.doc,
        &req.history,
        &req.user_prompt,
        &loop_cfg,
        &mut transport,
        Some(vault),
    )
}

fn remove_stream_card(container: &gtk4::Box, card: &gtk4::Box) {
    if card.parent().as_ref() == Some(container.upcast_ref::<gtk4::Widget>()) {
        container.remove(card);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChatStepItem {
    name: String,
    args_preview: String,
    ok: bool,
    result_preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DisplayChatEntry {
    source_index: usize,
    role: ChatRole,
    content: String,
    steps: Vec<ChatStepItem>,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let single_line = text.trim().replace('\n', " ");
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let prefix: String = single_line.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

fn collect_display_entries(messages: &[ChatMessage]) -> Vec<DisplayChatEntry> {
    let mut entries = Vec::new();
    let mut pending_steps: Vec<ChatStepItem> = Vec::new();
    let mut pending_first_idx: Option<usize> = None;
    let mut pending_text: Vec<String> = Vec::new();
    let mut consumed_tool_indices = vec![false; messages.len()];

    let flush_pending = |entries: &mut Vec<DisplayChatEntry>,
                         steps: &mut Vec<ChatStepItem>,
                         first_idx: &mut Option<usize>,
                         text_parts: &mut Vec<String>| {
        if steps.is_empty() && text_parts.is_empty() {
            *first_idx = None;
            return;
        }
        entries.push(DisplayChatEntry {
            source_index: first_idx.take().unwrap_or(0),
            role: ChatRole::Assistant,
            content: std::mem::take(text_parts).join("\n\n"),
            steps: std::mem::take(steps),
        });
    };

    for (idx, msg) in messages.iter().enumerate() {
        match msg.role {
            ChatRole::User => {
                flush_pending(
                    &mut entries,
                    &mut pending_steps,
                    &mut pending_first_idx,
                    &mut pending_text,
                );
                entries.push(DisplayChatEntry {
                    source_index: idx,
                    role: ChatRole::User,
                    content: msg.content.clone(),
                    steps: Vec::new(),
                });
            }
            ChatRole::Assistant if !msg.tool_calls.is_empty() => {
                pending_first_idx.get_or_insert(idx);
                if !msg.content.trim().is_empty() {
                    pending_text.push(msg.content.clone());
                }
                for tc in &msg.tool_calls {
                    let matched = messages
                        .iter()
                        .enumerate()
                        .skip(idx + 1)
                        .find(|(j, m)| {
                            !consumed_tool_indices[*j]
                                && m.role == ChatRole::Tool
                                && m.tool_call_id.as_deref() == Some(tc.id.as_str())
                        });
                    let result_str = if let Some((j, tool_msg)) = matched {
                        consumed_tool_indices[j] = true;
                        tool_msg.content.as_str()
                    } else {
                        "completed"
                    };
                    let ok = !result_str.contains("\"error\"");
                    pending_steps.push(ChatStepItem {
                        name: tc.name.clone(),
                        args_preview: truncate_chars(&tc.arguments_json, 88),
                        ok,
                        result_preview: truncate_chars(result_str, 110),
                    });
                }
            }
            ChatRole::Tool => {
                if !consumed_tool_indices[idx] {
                    pending_first_idx.get_or_insert(idx);
                    let ok = !msg.content.contains("\"error\"");
                    pending_steps.push(ChatStepItem {
                        name: msg
                            .tool_call_id
                            .clone()
                            .unwrap_or_else(|| "tool".to_string()),
                        args_preview: String::new(),
                        ok,
                        result_preview: truncate_chars(&msg.content, 110),
                    });
                }
            }
            ChatRole::Assistant => {
                let first = pending_first_idx.take().unwrap_or(idx);
                let mut combined = std::mem::take(&mut pending_text);
                if !msg.content.trim().is_empty() {
                    combined.push(msg.content.clone());
                }
                entries.push(DisplayChatEntry {
                    source_index: first,
                    role: ChatRole::Assistant,
                    content: combined.join("\n\n"),
                    steps: std::mem::take(&mut pending_steps),
                });
            }
            ChatRole::System => {
                flush_pending(
                    &mut entries,
                    &mut pending_steps,
                    &mut pending_first_idx,
                    &mut pending_text,
                );
                entries.push(DisplayChatEntry {
                    source_index: idx,
                    role: ChatRole::System,
                    content: msg.content.clone(),
                    steps: Vec::new(),
                });
            }
        }
    }

    flush_pending(
        &mut entries,
        &mut pending_steps,
        &mut pending_first_idx,
        &mut pending_text,
    );
    entries
}

#[derive(Clone)]
struct ChatViewCtx {
    messages_box: gtk4::Box,
    budget_bar: gtk4::ProgressBar,
    budget_label: gtk4::Label,
    onboard_box: gtk4::Box,
    fal_onboard_box: gtk4::Box,
    status_label: gtk4::Label,
    undo_ai_btn: gtk4::Button,
    cfg_btn: gtk4::Button,
    reasoning_dropdown: gtk4::DropDown,
    composer: gtk4::TextView,
    doc: Rc<RefCell<AxcutDocument>>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    session_store: Rc<RefCell<ChatSessionStore>>,
    messages: Rc<RefCell<Vec<ChatMessage>>>,
    undo_ai_stack: Rc<RefCell<Vec<(usize, AxcutDocument)>>>,
    catalog: Rc<RefCell<LocaleCatalog>>,
    config_dir: PathBuf,
    on_doc_mutated: Rc<dyn Fn()>,
    on_cancel_active: Rc<dyn Fn()>,
    /// Model the next message will use, or `None` until a provider is connected.
    active_model: Rc<dyn Fn() -> Option<String>>,
    /// True when the active Chat provider is unconfigured yet a `fal.ai` key is already saved.
    has_saved_fal_cta: Rc<dyn Fn() -> bool>,
}

pub struct ChatStripPanelWidget {
    pub root: gtk4::Box,
    pub session_dropdown: gtk4::DropDown,
    pub new_session_btn: gtk4::Button,
    pub history_btn: gtk4::MenuButton,
    pub ai_settings_btn: gtk4::Button,
    pub undo_ai_btn: gtk4::Button,
    pub messages_box: gtk4::Box,
    pub budget_bar: gtk4::ProgressBar,
    pub budget_label: gtk4::Label,
    pub status_label: gtk4::Label,
    pub reasoning_dropdown: gtk4::DropDown,
    pub composer_scroll: gtk4::ScrolledWindow,
    pub composer: gtk4::TextView,
    pub send_btn: gtk4::Button,
    pub stop_btn: gtk4::Button,
    pub compact_btn: gtk4::Button,
    pub session_store: Rc<RefCell<ChatSessionStore>>,
    pub messages: Rc<RefCell<Vec<ChatMessage>>>,
    placeholder_label: gtk4::Label,
    view_ctx: ChatViewCtx,
    locale_reg: LocaleRegistry,
    /// Last width this window size asked for, see `set_responsive_width`.
    applied_width: Cell<i32>,
}

impl ChatStripPanelWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        catalog: Rc<RefCell<LocaleCatalog>>,
        vault: Rc<LinuxSecretServiceStore>,
        settings: Rc<RefCell<PersistedNativeSettings>>,
        config_dir: PathBuf,
        on_doc_mutated: Rc<dyn Fn()>,
        on_open_preferences: Rc<dyn Fn()>,
    ) -> Self {
        let locale_reg = LocaleRegistry::new();
        let cat_init = catalog.borrow().clone();

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("openscreen-timeline");
        root.set_size_request(248, -1);
        root.set_hexpand(false);
        root.set_vexpand(true);
        root.set_visible(false); // Hidden by default matching v2.5.0 02_editor_dark.png

        let session_store = Rc::new(RefCell::new(ChatSessionStore::load(
            &config_dir,
            &doc.borrow().project.id,
        )));
        let initial_msgs = session_store.borrow().active_session().messages.clone();
        let messages = Rc::new(RefCell::new(initial_msgs));
        let undo_ai_stack: Rc<RefCell<Vec<(usize, AxcutDocument)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let active_cancel: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));
        let active_stream_card: Rc<RefCell<Option<gtk4::Box>>> = Rc::new(RefCell::new(None));

        // Pinned top bar matching v2.5.0: [● 0% context] [Undo AI] ... [Settings] [History] [Compact] [+ New]
        let sess_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        sess_row.set_margin_top(8);
        sess_row.set_margin_bottom(6);
        sess_row.set_margin_start(12);
        sess_row.set_margin_end(12);

        let initial_titles: Vec<String> = session_store
            .borrow()
            .sessions
            .iter()
            .map(|s| s.title.clone())
            .collect();
        let initial_refs: Vec<&str> = initial_titles.iter().map(String::as_str).collect();
        let session_dropdown = gtk4::DropDown::from_strings(&initial_refs);
        session_dropdown.set_visible(false);

        let budget_label = gtk4::Label::new(Some("● 0% context"));
        budget_label.add_css_class("openscreen-badge-accent");
        budget_label.set_halign(gtk4::Align::Start);

        let undo_ai_btn = gtk4::Button::new();
        undo_ai_btn.add_css_class("openscreen-seg-btn");
        let undo_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        undo_row.append(&lucide_image(
            VectorIcon::Undo2,
            13,
            "#8b95a3",
            "edit-undo-symbolic",
        ));
        let undo_lbl = gtk4::Label::new(Some("Undo AI"));
        undo_lbl.add_css_class("caption");
        undo_row.append(&undo_lbl);
        undo_ai_btn.set_child(Some(&undo_row));
        undo_ai_btn.set_tooltip_text(Some("Revert the last AI edit batch"));
        undo_ai_btn.set_visible(false);

        let top_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        top_spacer.set_hexpand(true);

        let ai_settings_btn = gtk4::Button::new();
        ai_settings_btn.add_css_class("flat");
        ai_settings_btn.set_child(Some(&lucide_image(
            VectorIcon::Settings,
            15,
            "#8b95a3",
            "preferences-system-symbolic",
        )));
        ai_settings_btn
            .set_tooltip_text(Some(&cat_init.t_or("editor.chat.aiSettings", "AI settings")));
        locale_reg.bind_tooltip(&ai_settings_btn, "editor.chat.aiSettings", "AI settings");
        {
            let open_prefs = Rc::clone(&on_open_preferences);
            ai_settings_btn.connect_clicked(move |_| open_prefs());
        }

        let history_btn = gtk4::MenuButton::new();
        history_btn.add_css_class("flat");
        history_btn.set_child(Some(&lucide_image(
            VectorIcon::Clock,
            15,
            "#8b95a3",
            "document-open-recent-symbolic",
        )));
        history_btn.set_tooltip_text(Some(
            &cat_init.t_or("editor.chat.history", "Conversation history"),
        ));
        locale_reg.bind_tooltip(&history_btn, "editor.chat.history", "Conversation history");
        let history_popover = gtk4::Popover::new();
        let history_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        history_list.set_margin_top(8);
        history_list.set_margin_bottom(8);
        history_list.set_margin_start(8);
        history_list.set_margin_end(8);
        history_list.set_width_request(264);
        history_popover.set_child(Some(&history_list));
        history_btn.set_popover(Some(&history_popover));

        let compact_btn = gtk4::Button::new();
        compact_btn.add_css_class("flat");
        compact_btn.set_child(Some(&lucide_image(
            VectorIcon::FoldVertical,
            15,
            "#8b95a3",
            "view-restore-symbolic",
        )));
        compact_btn.set_tooltip_text(Some(
            &cat_init.t_or("editor.chat.compactContext", "Compact context"),
        ));
        locale_reg.bind_tooltip(
            &compact_btn,
            "editor.chat.compactContext",
            "Compact context",
        );

        let new_session_btn = gtk4::Button::new();
        new_session_btn.add_css_class("flat");
        new_session_btn.set_child(Some(&lucide_image(
            VectorIcon::Plus,
            15,
            "#8b95a3",
            "list-add-symbolic",
        )));
        new_session_btn.set_tooltip_text(Some(
            &cat_init.t_or("editor.chat.newConversation", "New conversation"),
        ));
        locale_reg.bind_tooltip(
            &new_session_btn,
            "editor.chat.newConversation",
            "New conversation",
        );

        sess_row.append(&budget_label);
        sess_row.append(&undo_ai_btn);
        sess_row.append(&top_spacer);
        sess_row.append(&ai_settings_btn);
        sess_row.append(&history_btn);
        sess_row.append(&compact_btn);
        sess_row.append(&new_session_btn);
        root.append(&sess_row);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // Provider and model come from the saved settings, read again at every use.
        let active_model: Rc<dyn Fn() -> Option<String>> = {
            let (vault, settings) = (Rc::clone(&vault), Rc::clone(&settings));
            Rc::new(move || {
                let cfg = settings.borrow().llm_config.clone();
                if !is_active_chat_provider_configured(vault.as_ref(), &cfg) {
                    return None;
                }
                let auth = resolve_provider_auth(
                    vault.as_ref(),
                    &cfg.provider,
                    Some(&cfg.model),
                    cfg.base_url.as_deref(),
                )
                .ok()?;
                Some(auth.model)
            })
        };
        let has_saved_fal_cta: Rc<dyn Fn() -> bool> = {
            let (vault, settings) = (Rc::clone(&vault), Rc::clone(&settings));
            Rc::new(move || {
                let cfg = settings.borrow().llm_config.clone();
                has_saved_fal_key_for_chat_cta(vault.as_ref(), &cfg)
            })
        };

        // Reasoning effort dropdown
        let reasoning_labels: Vec<&str> = REASONING_CHOICES.iter().map(|&(_, lbl, _)| lbl).collect();
        let reasoning_dropdown = gtk4::DropDown::from_strings(&reasoning_labels);
        reasoning_dropdown.set_selected(reasoning_index_from_str(
            settings.borrow().llm_config.reasoning_effort.as_deref(),
        ));
        {
            let (dd, s_ref) = (reasoning_dropdown.clone(), Rc::clone(&settings));
            locale_reg.bind_custom(move |_| {
                let cfg = s_ref.borrow().llm_config.clone();
                dd.set_sensitive(provider_supports_reasoning(&cfg.provider));
                dd.set_selected(reasoning_index_from_str(cfg.reasoning_effort.as_deref()));
            });
        }
        reasoning_dropdown.set_tooltip_text(Some(
            &cat_init.t_or("editor.chat.reasoningEffortLabel", "Reasoning effort"),
        ));
        locale_reg.bind_tooltip(
            &reasoning_dropdown,
            "editor.chat.reasoningEffortLabel",
            "Reasoning effort",
        );

        {
            let s_ref = Rc::clone(&settings);
            let dir_ref = config_dir.clone();
            reasoning_dropdown.connect_selected_notify(move |dd| {
                let (wire, _) = reasoning_effort_for_index(dd.selected());
                let mut s = s_ref.borrow_mut();
                s.llm_config.reasoning_effort = wire.map(str::to_string);
                let _ = save_persisted_settings(&dir_ref, &s);
            });
        }

        let budget_bar = gtk4::ProgressBar::new();
        budget_bar.set_visible(false);
        let status_label = gtk4::Label::new(None);
        status_label.add_css_class("caption");
        status_label.add_css_class("openscreen-muted");
        status_label.set_xalign(0.0);
        status_label.set_wrap(true);
        status_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        status_label.set_margin_start(12);
        status_label.set_margin_end(12);
        status_label.set_margin_top(4);
        status_label.set_margin_bottom(2);
        status_label.set_visible(false);

        // Scrollable middle region holding BOTH empty-state onboarding and conversation messages.
        // `propagate_natural_height(false)` + `min_content_height(0)` guarantee the bottom
        // composer & Send/Stop footer remain 100% visible & clickable even at 1280×720.
        let body_scroll = gtk4::ScrolledWindow::new();
        body_scroll.set_vexpand(true);
        body_scroll.set_hexpand(true);
        body_scroll.set_min_content_width(248);
        body_scroll.set_min_content_height(0);
        body_scroll.set_propagate_natural_width(false);
        body_scroll.set_propagate_natural_height(false);
        body_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        body_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        body_scroll.set_overlay_scrolling(false);

        let body_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        body_vbox.set_margin_top(8);
        body_vbox.set_margin_bottom(8);
        body_scroll.set_child(Some(&body_vbox));
        root.append(&body_scroll);

        // Onboarding card matching 06_chat_panel.png ("Bring your own AI")
        let onboard = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        onboard.set_margin_start(12);
        onboard.set_margin_end(12);
        onboard.set_margin_top(2);
        let ob_title = gtk4::Label::new(Some(
            &cat_init.t_or("editor.chat.welcome.title", "Bring your own AI"),
        ));
        ob_title.add_css_class("heading");
        locale_reg.bind_label(&ob_title, "editor.chat.welcome.title", "Bring your own AI");

        let ob_sub = gtk4::Label::new(Some(&cat_init.t_or(
            "editor.chat.welcome.subtitle",
            "The chat edits your video by talking to a language model. Pick a provider you trust and connect an API key to get started.",
        )));
        ob_sub.add_css_class("caption");
        ob_sub.add_css_class("openscreen-muted");
        ob_sub.set_wrap(true);
        ob_sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        ob_sub.set_justify(gtk4::Justification::Center);
        locale_reg.bind_label(
            &ob_sub,
            "editor.chat.welcome.subtitle",
            "The chat edits your video by talking to a language model. Pick a provider you trust and connect an API key to get started.",
        );

        let ob_card = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        ob_card.add_css_class("openscreen-card");
        for (key, fb) in [
            (
                "editor.chat.welcome.feature1",
                "Cut silences, tighten pauses, drop filler words",
            ),
            (
                "editor.chat.welcome.feature2",
                "Add captions, zoom on the camera, generate a title",
            ),
            (
                "editor.chat.welcome.feature3",
                "Rewrite a section, rephrase, or rearrange clips on request",
            ),
        ] {
            let bl = gtk4::Label::new(Some(&format!("•  {}", cat_init.t_or(key, fb))));
            bl.add_css_class("caption");
            bl.set_xalign(0.0);
            bl.set_wrap(true);
            bl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            let bw = bl.downgrade();
            locale_reg.bind_custom(move |c| {
                if let Some(l) = bw.upgrade() {
                    l.set_text(&format!("•  {}", c.t_or(key, fb)));
                }
            });
            ob_card.append(&bl);
        }
        let setup_cta = gtk4::Button::with_label(&format!(
            "{}  →",
            cat_init.t_or("editor.chat.welcome.cta", "Set up a provider")
        ));
        setup_cta.add_css_class("openscreen-export-btn");
        setup_cta.set_height_request(34);
        {
            let sw = setup_cta.downgrade();
            locale_reg.bind_custom(move |c| {
                if let Some(b) = sw.upgrade() {
                    b.set_label(&format!(
                        "{}  →",
                        c.t_or("editor.chat.welcome.cta", "Set up a provider")
                    ));
                }
            });
        }
        {
            let open_prefs = Rc::clone(&on_open_preferences);
            setup_cta.connect_clicked(move |_| open_prefs());
        }
        onboard.append(&ob_title);
        onboard.append(&ob_sub);
        onboard.append(&ob_card);
        onboard.append(&setup_cta);
        body_vbox.append(&onboard);

        // Explicit fal.ai confirmation card shown when a fal.ai key is already saved for Voice & Lip-Sync
        // while the currently selected Chat LLM provider is unconfigured.
        let fal_onboard = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        fal_onboard.add_css_class("openscreen-card");
        fal_onboard.set_margin_start(12);
        fal_onboard.set_margin_end(12);
        fal_onboard.set_margin_top(6);
        fal_onboard.set_visible(false);
        let init_fr = cat_init.locale.starts_with("fr");
        let fal_ob_title = gtk4::Label::new(Some(if init_fr {
            "Utiliser votre clé fal.ai ?"
        } else {
            "Use your fal.ai key?"
        }));
        fal_ob_title.add_css_class("heading");
        let fal_ob_sub = gtk4::Label::new(Some(if init_fr {
            "Votre clé fal.ai est déjà enregistrée pour Voix & Synchro labiale. Confirmez pour l’utiliser dans le Chat IA (google/gemini-4-hydrogen), ou choisissez un autre fournisseur."
        } else {
            "Your fal.ai key is already saved for Voice & Lip-Sync. Confirm to use it for Chat AI (google/gemini-4-hydrogen), or pick another provider."
        }));
        fal_ob_sub.add_css_class("caption");
        fal_ob_sub.add_css_class("openscreen-muted");
        fal_ob_sub.set_wrap(true);
        fal_ob_sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        fal_ob_sub.set_justify(gtk4::Justification::Center);
        let fal_use_cta = gtk4::Button::with_label(if init_fr {
            "Utiliser la clé fal.ai pour le Chat IA"
        } else {
            "Use fal.ai key for Chat AI"
        });
        fal_use_cta.add_css_class("openscreen-export-btn");
        fal_use_cta.set_height_request(34);
        let fal_choose_other_cta = gtk4::Button::with_label(if init_fr {
            "Choisir un autre fournisseur"
        } else {
            "Choose another provider"
        });
        fal_choose_other_cta.add_css_class("openscreen-seg-btn");
        fal_choose_other_cta.set_height_request(32);
        {
            let tw = fal_ob_title.downgrade();
            let sw = fal_ob_sub.downgrade();
            let uw = fal_use_cta.downgrade();
            let cw = fal_choose_other_cta.downgrade();
            locale_reg.bind_custom(move |c| {
                let is_fr = c.locale.starts_with("fr");
                if let Some(l) = tw.upgrade() {
                    l.set_text(if is_fr {
                        "Utiliser votre clé fal.ai ?"
                    } else {
                        "Use your fal.ai key?"
                    });
                }
                if let Some(l) = sw.upgrade() {
                    l.set_text(if is_fr {
                        "Votre clé fal.ai est déjà enregistrée pour Voix & Synchro labiale. Confirmez pour l’utiliser dans le Chat IA (google/gemini-4-hydrogen), ou choisissez un autre fournisseur."
                    } else {
                        "Your fal.ai key is already saved for Voice & Lip-Sync. Confirm to use it for Chat AI (google/gemini-4-hydrogen), or pick another provider."
                    });
                }
                if let Some(b) = uw.upgrade() {
                    b.set_label(if is_fr {
                        "Utiliser la clé fal.ai pour le Chat IA"
                    } else {
                        "Use fal.ai key for Chat AI"
                    });
                }
                if let Some(b) = cw.upgrade() {
                    b.set_label(if is_fr {
                        "Choisir un autre fournisseur"
                    } else {
                        "Choose another provider"
                    });
                }
            });
        }
        {
            let open_prefs = Rc::clone(&on_open_preferences);
            fal_choose_other_cta.connect_clicked(move |_| open_prefs());
        }
        fal_onboard.append(&fal_ob_title);
        fal_onboard.append(&fal_ob_sub);
        fal_onboard.append(&fal_use_cta);
        fal_onboard.append(&fal_choose_other_cta);
        body_vbox.append(&fal_onboard);

        // Scrollable message list inside `body_scroll`
        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        messages_box.set_margin_start(12);
        messages_box.set_margin_end(12);
        messages_box.set_vexpand(true);
        body_vbox.append(&messages_box);

        // Pinned status + multiline TextView composer footer (always visible above timeline at 720p)
        root.append(&status_label);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let composer_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        composer_wrap.set_vexpand(false);
        composer_wrap.set_margin_start(12);
        composer_wrap.set_margin_end(12);
        composer_wrap.set_margin_top(8);
        composer_wrap.set_margin_bottom(8);

        let composer = gtk4::TextView::new();
        composer.set_wrap_mode(gtk4::WrapMode::WordChar);
        composer.set_accepts_tab(false);
        composer.set_top_margin(6);
        composer.set_bottom_margin(6);
        composer.set_left_margin(10);
        composer.set_right_margin(10);
        composer.set_hexpand(true);

        let composer_scroll = gtk4::ScrolledWindow::new();
        composer_scroll.add_css_class("openscreen-card");
        composer_scroll.set_hexpand(true);
        composer_scroll.set_min_content_height(44);
        composer_scroll.set_max_content_height(84);
        composer_scroll.set_propagate_natural_height(true);
        composer_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        composer_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        composer_scroll.set_child(Some(&composer));

        let placeholder_label = gtk4::Label::new(Some(
            &cat_init.t_or("editor.chat.composerPlaceholder", "Describe the edit you want."),
        ));
        placeholder_label.add_css_class("caption");
        placeholder_label.add_css_class("openscreen-muted");
        placeholder_label.set_halign(gtk4::Align::Start);
        placeholder_label.set_valign(gtk4::Align::Start);
        placeholder_label.set_margin_start(12);
        placeholder_label.set_margin_top(8);
        placeholder_label.set_can_target(false);
        {
            let ph_ref = placeholder_label.clone();
            composer.buffer().connect_changed(move |buf| {
                let empty = buf.text(&buf.start_iter(), &buf.end_iter(), false).is_empty();
                ph_ref.set_visible(empty);
            });
        }

        let composer_overlay = gtk4::Overlay::new();
        composer_overlay.set_child(Some(&composer_scroll));
        composer_overlay.add_overlay(&placeholder_label);

        let comp_meta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let cfg_btn = gtk4::Button::new();
        cfg_btn.add_css_class("openscreen-seg-btn");
        {
            let cw = cfg_btn.downgrade();
            let active_model = Rc::clone(&active_model);
            locale_reg.bind_custom(move |c| {
                if let Some(b) = cw.upgrade() {
                    b.set_label(&format!(
                        "≡  {}",
                        active_model().unwrap_or_else(|| c
                            .t_or("editor.chat.configureModel", "Configure AI Model"))
                    ));
                }
            });
        }
        {
            let open_prefs = Rc::clone(&on_open_preferences);
            cfg_btn.connect_clicked(move |_| open_prefs());
        }
        let meta_sp = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        meta_sp.set_hexpand(true);
        comp_meta_row.append(&cfg_btn);
        comp_meta_row.append(&meta_sp);
        comp_meta_row.append(&reasoning_dropdown);

        let comp_foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let composer_hint = gtk4::Label::new(Some("Enter send · Shift+Enter newline"));
        composer_hint.add_css_class("caption");
        composer_hint.add_css_class("openscreen-muted");
        composer_hint.set_hexpand(true);
        composer_hint.set_xalign(0.0);

        let stop_btn = gtk4::Button::new();
        stop_btn.add_css_class("openscreen-danger-btn");
        let stop_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        stop_inner.append(&lucide_image(
            VectorIcon::Square,
            12,
            "#ef4444",
            "media-playback-stop-symbolic",
        ));
        stop_inner.append(&gtk4::Label::new(Some(
            &cat_init.t_or("editor.chat.stop", "Stop"),
        )));
        stop_btn.set_child(Some(&stop_inner));
        stop_btn.set_tooltip_text(Some("Stop streaming"));
        stop_btn.set_visible(false);

        let send_btn = gtk4::Button::new();
        send_btn.add_css_class("openscreen-seg-btn");
        send_btn.set_child(Some(&lucide_image(
            VectorIcon::Send,
            14,
            "#8b95a3",
            "mail-send-symbolic",
        )));
        send_btn.set_tooltip_text(Some(&cat_init.t_or("editor.chat.send", "Send")));

        comp_foot.append(&composer_hint);
        comp_foot.append(&stop_btn);
        comp_foot.append(&send_btn);
        composer_wrap.append(&composer_overlay);
        composer_wrap.append(&comp_meta_row);
        composer_wrap.append(&comp_foot);
        root.append(&composer_wrap);

        // Shared cancellation helper for Stop button, Rewind, New Session, and History switch
        let cancel_active_turn: Rc<dyn Fn()> = {
            let cancel_slot = Rc::clone(&active_cancel);
            let card_slot = Rc::clone(&active_stream_card);
            let mbox_ref = messages_box.clone();
            let send_ref = send_btn.clone();
            let stop_ref = stop_btn.clone();
            let st_ref = status_label.clone();
            Rc::new(move || {
                if let Some(flag) = cancel_slot.borrow_mut().take() {
                    flag.store(true, Ordering::SeqCst);
                    if let Some(card) = card_slot.borrow_mut().take() {
                        remove_stream_card(&mbox_ref, &card);
                    }
                    stop_ref.set_visible(false);
                    send_ref.set_visible(true);
                    send_ref.set_sensitive(true);
                    st_ref.set_visible(true);
                    st_ref.set_text("Stopped by you. Edits already applied have been kept.");
                }
            })
        };

        {
            let cancel_cb = Rc::clone(&cancel_active_turn);
            stop_btn.connect_clicked(move |_| cancel_cb());
        }

        let view_ctx = ChatViewCtx {
            messages_box: messages_box.clone(),
            budget_bar: budget_bar.clone(),
            budget_label: budget_label.clone(),
            onboard_box: onboard,
            fal_onboard_box: fal_onboard,
            status_label: status_label.clone(),
            undo_ai_btn: undo_ai_btn.clone(),
            cfg_btn: cfg_btn.clone(),
            reasoning_dropdown: reasoning_dropdown.clone(),
            composer: composer.clone(),
            doc: Rc::clone(&doc),
            settings: Rc::clone(&settings),
            session_store: Rc::clone(&session_store),
            messages: Rc::clone(&messages),
            undo_ai_stack: Rc::clone(&undo_ai_stack),
            catalog: Rc::clone(&catalog),
            config_dir: config_dir.clone(),
            on_doc_mutated: Rc::clone(&on_doc_mutated),
            on_cancel_active: Rc::clone(&cancel_active_turn),
            active_model,
            has_saved_fal_cta,
        };

        // Wire explicit confirmation CTA: activate fal.ai + default model and enter live Chat view
        {
            let ctx = view_ctx.clone();
            fal_use_cta.connect_clicked(move |_| {
                {
                    let mut s = ctx.settings.borrow_mut();
                    let _ = activate_fal_for_chat(&mut s, &ctx.config_dir);
                }
                refresh_chat_view(&ctx, &ctx.catalog.borrow());
            });
        }

        // Undo AI button handler: pops the latest pre-turn document snapshot and restores it
        {
            let ctx = view_ctx.clone();
            undo_ai_btn.connect_clicked(move |_| {
                let prev = ctx.undo_ai_stack.borrow_mut().pop().map(|(_, d)| d);
                if let Some(prev_doc) = prev {
                    *ctx.doc.borrow_mut() = prev_doc;
                    (ctx.on_doc_mutated)();
                    ctx.undo_ai_btn
                        .set_visible(!ctx.undo_ai_stack.borrow().is_empty());
                    ctx.status_label.set_visible(true);
                    ctx.status_label.set_text("Reverted last AI edit.");
                }
            });
        }

        // Populate History popover dynamically whenever opened (with Switch + Delete session)
        {
            let ctx = view_ctx.clone();
            let list_ref = history_list.clone();
            let pop_ref = history_popover.clone();
            let dd_ref = session_dropdown.clone();
            history_popover.connect_show(move |_| {
                rebuild_history_popover(&list_ref, &pop_ref, &dd_ref, &ctx);
            });
        }

        // Switch session handler (hidden dropdown kept synced for programmatic use)
        {
            let ctx = view_ctx.clone();
            session_dropdown.connect_selected_notify(move |dd| {
                let idx = dd.selected() as usize;
                let mut st = ctx.session_store.borrow_mut();
                if let Some((sid, msgs)) = st
                    .sessions
                    .get(idx)
                    .map(|rec| (rec.id.clone(), rec.messages.clone()))
                {
                    if st.active_session_id == sid {
                        return;
                    }
                    st.active_session_id = sid;
                    drop(st);
                    (ctx.on_cancel_active)();
                    *ctx.messages.borrow_mut() = msgs;
                    ctx.undo_ai_stack.borrow_mut().clear();
                    ctx.undo_ai_btn.set_visible(false);
                    refresh_chat_view(&ctx, &ctx.catalog.borrow());
                }
            });
        }

        // New session handler
        {
            let ctx = view_ctx.clone();
            let dd_ref = session_dropdown.clone();
            new_session_btn.connect_clicked(move |_| {
                (ctx.on_cancel_active)();
                {
                    let mut st = ctx.session_store.borrow_mut();
                    st.create_session();
                    let _ = st.save(&ctx.config_dir);
                }
                show_active_session(&ctx, &dd_ref);
            });
        }

        // Compact conversation handler
        {
            let ctx = view_ctx.clone();
            compact_btn.connect_clicked(move |_| {
                let mut guard = ctx.messages.borrow_mut();
                if let Some(split) = compaction_split_index(&guard) {
                    *guard = apply_compaction(
                        &guard,
                        split,
                        "Compacted earlier conversation context.".into(),
                        now_iso8601(),
                    );
                    let updated = guard.clone();
                    drop(guard);
                    {
                        let mut st = ctx.session_store.borrow_mut();
                        st.active_session_mut().messages = updated;
                        let _ = st.save(&ctx.config_dir);
                    }
                    ctx.status_label.set_visible(true);
                    ctx.status_label.set_text("Compacted earlier context.");
                    refresh_chat_view(&ctx, &ctx.catalog.borrow());
                } else {
                    drop(guard);
                    ctx.status_label.set_visible(true);
                    ctx.status_label
                        .set_text("Not enough history to compact yet.");
                }
            });
        }

        // Send message handler (multiline TextView + Reasoning Effort + live SSE + Stop button)
        {
            let ctx = view_ctx.clone();
            let send_ref = send_btn.clone();
            let stop_ref = stop_btn.clone();
            let reason_ref = reasoning_dropdown.clone();
            let vault_ref = Rc::clone(&vault);
            let settings_ref = Rc::clone(&settings);
            let cancel_slot = Rc::clone(&active_cancel);
            let card_slot = Rc::clone(&active_stream_card);

            let submit = Rc::new(move || {
                if cancel_slot.borrow().is_some() {
                    return;
                }
                let buf = ctx.composer.buffer();
                let prompt = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                let prompt_trimmed = prompt.trim().to_string();
                if prompt_trimmed.is_empty() {
                    return;
                }

                let cfg = settings_ref.borrow().llm_config.clone();
                let pid = cfg.provider.as_str();
                let plabel = LLM_PROVIDER_SPECS
                    .iter()
                    .find(|&&(id, _)| id == pid)
                    .map_or(pid, |&(_, label)| label);

                let (_, reasoning_effort) = reasoning_effort_for_index(reason_ref.selected());
                let effective_reasoning = if provider_supports_reasoning(pid) {
                    reasoning_effort
                } else {
                    None
                };

                let allow_edits = cfg.allow_agent_edits.unwrap_or(true);

                let auth = match resolve_provider_auth(
                    vault_ref.as_ref(),
                    pid,
                    Some(&cfg.model),
                    cfg.base_url.as_deref(),
                ) {
                    Ok(a) => a,
                    Err(err) => {
                        ctx.status_label.set_visible(true);
                        ctx.status_label.set_text(&format!("Provider error: {err}"));
                        return;
                    }
                };

                buf.set_text("");
                send_ref.set_sensitive(false);
                send_ref.set_visible(false);
                stop_ref.set_visible(true);
                stop_ref.set_sensitive(true);
                ctx.onboard_box.set_visible(false);
                ctx.fal_onboard_box.set_visible(false);
                ctx.messages_box.set_visible(true);
                ctx.status_label.set_visible(true);
                ctx.status_label
                    .set_text(&format!("Streaming via {plabel} ({})…", auth.model));

                // Show live streaming preview card while worker streams deltas
                let stream_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                stream_card.add_css_class("openscreen-card");
                let stream_hdr = gtk4::Label::new(Some("OpenScreen · Streaming…"));
                stream_hdr.add_css_class("caption-heading");
                stream_hdr.set_xalign(0.0);
                let stream_body = gtk4::Label::new(Some("Thinking…"));
                stream_body.set_wrap(true);
                stream_body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                stream_body.set_xalign(0.0);
                stream_body.set_selectable(true);
                stream_card.append(&stream_hdr);
                stream_card.append(&stream_body);
                ctx.messages_box.append(&stream_card);
                *card_slot.borrow_mut() = Some(stream_card.clone());

                let cancel_flag = Arc::new(AtomicBool::new(false));
                *cancel_slot.borrow_mut() = Some(Arc::clone(&cancel_flag));

                let doc_snapshot = ctx.doc.borrow().clone();
                let history_snapshot = ctx.messages.borrow().clone();
                let turn_start_idx = history_snapshot.len();
                let prompt_owned = prompt_trimmed.clone();
                let (tx, rx) = mpsc::channel::<ChatWorkerEvent>();
                let worker_cancel = Arc::clone(&cancel_flag);
                let worker_tx = tx.clone();

                let turn_req = AgentTurnRequest {
                    config_dir: ctx.config_dir.clone(),
                    doc: doc_snapshot,
                    history: history_snapshot,
                    user_prompt: prompt_owned,
                    auth,
                    allow_agent_edits: allow_edits,
                    reasoning_effort: effective_reasoning,
                };
                std::thread::spawn(move || {
                    let result = run_cancellable_agent_turn(turn_req, worker_cancel, worker_tx);
                    let _ = tx.send(ChatWorkerEvent::Done(Box::new(result)));
                });

                let ctx_poll = ctx.clone();
                let send_poll = send_ref.clone();
                let stop_poll = stop_ref.clone();
                let cancel_poll_slot = Rc::clone(&cancel_slot);
                let card_poll_slot = Rc::clone(&card_slot);
                let cancel_poll = Arc::clone(&cancel_flag);
                let stream_body_poll = stream_body;
                let stream_accum = Rc::new(RefCell::new(String::new()));

                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    if cancel_poll.load(Ordering::SeqCst) {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    loop {
                        match rx.try_recv() {
                            Ok(ChatWorkerEvent::TextDelta(delta)) => {
                                let mut acc = stream_accum.borrow_mut();
                                acc.push_str(&delta);
                                let markup = markdown_to_pango_markup(&acc);
                                stream_body_poll.set_markup(&markup);
                            }
                            Ok(ChatWorkerEvent::Step(step_msg)) => {
                                ctx_poll.status_label.set_visible(true);
                                ctx_poll.status_label.set_text(&step_msg);
                            }
                            Ok(ChatWorkerEvent::Done(boxed)) => match *boxed {
                                Ok(res) => {
                                    *cancel_poll_slot.borrow_mut() = None;
                                    if let Some(card) = card_poll_slot.borrow_mut().take() {
                                        remove_stream_card(&ctx_poll.messages_box, &card);
                                    }
                                    if res.mutated {
                                        ctx_poll
                                            .undo_ai_stack
                                            .borrow_mut()
                                            .push((turn_start_idx, res.before));
                                        *ctx_poll.doc.borrow_mut() = res.after;
                                        (ctx_poll.on_doc_mutated)();
                                        ctx_poll.undo_ai_btn.set_visible(true);
                                    }
                                    *ctx_poll.messages.borrow_mut() = res.final_history.clone();
                                    {
                                        let mut s = ctx_poll.session_store.borrow_mut();
                                        let sess = s.active_session_mut();
                                        if sess.messages.is_empty() {
                                            let preview = truncate_chars(&prompt_trimmed, 26);
                                            if !preview.is_empty() {
                                                sess.title = preview;
                                            }
                                        }
                                        sess.messages = res.final_history;
                                        sess.updated_at = now_iso8601();
                                        let _ = s.save(&ctx_poll.config_dir);
                                    }
                                    refresh_chat_view(&ctx_poll, &ctx_poll.catalog.borrow());
                                    ctx_poll.status_label.set_visible(true);
                                    ctx_poll.status_label.set_text(&format!(
                                        "Completed ({} turn(s), {} tool call(s))",
                                        res.turns,
                                        res.wire_calls.len()
                                    ));
                                    stop_poll.set_visible(false);
                                    send_poll.set_visible(true);
                                    send_poll.set_sensitive(true);
                                    return gtk4::glib::ControlFlow::Break;
                                }
                                Err(err) => {
                                    *cancel_poll_slot.borrow_mut() = None;
                                    if let Some(card) = card_poll_slot.borrow_mut().take() {
                                        remove_stream_card(&ctx_poll.messages_box, &card);
                                    }
                                    if !cancel_poll.load(Ordering::SeqCst) {
                                        let mut guard = ctx_poll.messages.borrow_mut();
                                        guard.push(ChatMessage {
                                            id: next_unique_id("msg"),
                                            role: ChatRole::User,
                                            content: prompt_trimmed.clone(),
                                            created_at: now_iso8601(),
                                            tool_calls: Vec::new(),
                                            tool_call_id: None,
                                        });
                                        guard.push(ChatMessage {
                                            id: next_unique_id("msg"),
                                            role: ChatRole::Assistant,
                                            content: format!("**AI connection note**: `{err}`"),
                                            created_at: now_iso8601(),
                                            tool_calls: Vec::new(),
                                            tool_call_id: None,
                                        });
                                        let snapshot = guard.clone();
                                        drop(guard);
                                        {
                                            let mut s = ctx_poll.session_store.borrow_mut();
                                            s.active_session_mut().messages = snapshot;
                                            let _ = s.save(&ctx_poll.config_dir);
                                        }
                                        refresh_chat_view(&ctx_poll, &ctx_poll.catalog.borrow());
                                        ctx_poll.status_label.set_visible(true);
                                        ctx_poll.status_label.set_text(&format!("AI error: {err}"));
                                    }
                                    stop_poll.set_visible(false);
                                    send_poll.set_visible(true);
                                    send_poll.set_sensitive(true);
                                    return gtk4::glib::ControlFlow::Break;
                                }
                            },
                            Err(mpsc::TryRecvError::Empty) => {
                                return gtk4::glib::ControlFlow::Continue;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => {
                                *cancel_poll_slot.borrow_mut() = None;
                                if let Some(card) = card_poll_slot.borrow_mut().take() {
                                    remove_stream_card(&ctx_poll.messages_box, &card);
                                }
                                stop_poll.set_visible(false);
                                send_poll.set_visible(true);
                                send_poll.set_sensitive(true);
                                return gtk4::glib::ControlFlow::Break;
                            }
                        }
                    }
                });
            });

            let submit_click = Rc::clone(&submit);
            send_btn.connect_clicked(move |_| submit_click());

            // Enter sends; Shift+Enter inserts a newline in the multiline TextView
            let key_ctrl = gtk4::EventControllerKey::new();
            key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let submit_enter = Rc::clone(&submit);
            key_ctrl.connect_key_pressed(move |_, keyval, _, mods| {
                if matches!(keyval, gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter)
                    && !mods.contains(gtk4::gdk::ModifierType::SHIFT_MASK)
                {
                    submit_enter();
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
            composer.add_controller(key_ctrl);
        }

        apply_interactive_cursors(&root);
        let panel = Self {
            root,
            session_dropdown,
            new_session_btn,
            history_btn,
            ai_settings_btn,
            undo_ai_btn,
            messages_box,
            budget_bar,
            budget_label,
            status_label,
            reasoning_dropdown,
            composer_scroll,
            composer,
            send_btn,
            stop_btn,
            compact_btn,
            session_store,
            messages,
            placeholder_label,
            view_ctx,
            locale_reg,
            applied_width: Cell::new(0),
        };

        panel.refresh(&catalog.borrow());
        panel
    }

    /// Applies the default width for this window, unless the user dragged the edge.
    /// Returns how much wider than that default the chat is.
    pub fn set_responsive_width(&self, width: i32) -> i32 {
        let Some(split) = self.root.parent().and_downcast::<gtk4::Paned>() else {
            return 0;
        };
        let (now, applied) = (split.position(), self.applied_width.get());
        if self.root.get_visible() && applied > 0 && now != applied {
            return now - width;
        }
        self.applied_width.set(width);
        split.set_position(width);
        0
    }

    /// Conversations belong to a project: follow the one that is open.
    pub fn sync_project(&self) {
        let project_id = self.view_ctx.doc.borrow().project.id.clone();
        if self.session_store.borrow().project_id() == project_id {
            return;
        }
        (self.view_ctx.on_cancel_active)();
        self.status_label.set_visible(false);
        let store = ChatSessionStore::load(&self.view_ctx.config_dir, &project_id);
        *self.session_store.borrow_mut() = store;
        show_active_session(&self.view_ctx, &self.session_dropdown);
    }

    pub fn refresh(&self, catalog: &LocaleCatalog) {
        self.locale_reg.apply(catalog);
        super::timeline::sync_locale_from_catalog(catalog);
        self.placeholder_label.set_text(
            &catalog.t_or("editor.chat.composerPlaceholder", "Describe the edit you want."),
        );
        self.send_btn
            .set_tooltip_text(Some(&catalog.t_or("editor.chat.send", "Send")));
        refresh_chat_view(&self.view_ctx, catalog);
    }
}

fn show_active_session(ctx: &ChatViewCtx, dropdown: &gtk4::DropDown) {
    let (titles, active_idx, messages) = {
        let st = ctx.session_store.borrow();
        let titles: Vec<String> = st.sessions.iter().map(|s| s.title.clone()).collect();
        let active = st.sessions.iter().position(|s| s.id == st.active_session_id);
        (titles, active.unwrap_or(0), st.active_session().messages.clone())
    };
    let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
    dropdown.set_model(Some(&gtk4::StringList::new(&refs)));
    dropdown.set_selected(active_idx as u32);
    *ctx.messages.borrow_mut() = messages;
    ctx.undo_ai_stack.borrow_mut().clear();
    ctx.undo_ai_btn.set_visible(false);
    refresh_chat_view(ctx, &ctx.catalog.borrow());
}

fn rebuild_history_popover(
    list_ref: &gtk4::Box,
    pop_ref: &gtk4::Popover,
    dd_ref: &gtk4::DropDown,
    ctx: &ChatViewCtx,
) {
    while let Some(ch) = list_ref.first_child() {
        list_ref.remove(&ch);
    }
    let cat = ctx.catalog.borrow().clone();
    let hdr = gtk4::Label::new(Some(
        &cat.t_or("editor.chat.historyDialog.title", "Conversation history"),
    ));
    hdr.add_css_class("heading");
    hdr.set_xalign(0.0);
    list_ref.append(&hdr);

    let st = ctx.session_store.borrow();
    let active_id = st.active_session_id.clone();
    let items: Vec<(String, String, usize)> = st
        .sessions
        .iter()
        .map(|s| (s.id.clone(), s.title.clone(), s.messages.len()))
        .collect();
    drop(st);

    if items.is_empty() {
        let emp = gtk4::Label::new(Some(
            &cat.t_or("editor.chat.historyDialog.empty", "No conversations yet."),
        ));
        emp.add_css_class("caption");
        emp.add_css_class("openscreen-muted");
        list_ref.append(&emp);
        return;
    }

    for (sid, title, count) in items {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let select_btn = gtk4::Button::with_label(&format!(
            "{}{} ({})",
            if sid == active_id { "● " } else { "" },
            title,
            count
        ));
        select_btn.add_css_class("flat");
        select_btn.set_hexpand(true);
        {
            let ctx_c = ctx.clone();
            let pop_c = pop_ref.clone();
            let sid_c = sid.clone();
            select_btn.connect_clicked(move |_| {
                (ctx_c.on_cancel_active)();
                let msgs_next = {
                    let mut s = ctx_c.session_store.borrow_mut();
                    s.active_session_id = sid_c.clone();
                    s.active_session().messages.clone()
                };
                *ctx_c.messages.borrow_mut() = msgs_next;
                ctx_c.undo_ai_stack.borrow_mut().clear();
                ctx_c.undo_ai_btn.set_visible(false);
                refresh_chat_view(&ctx_c, &ctx_c.catalog.borrow());
                pop_c.popdown();
            });
        }

        let del_btn = gtk4::Button::new();
        del_btn.add_css_class("flat");
        del_btn.set_child(Some(&lucide_image(
            VectorIcon::Trash2,
            13,
            "#8b95a3",
            "user-trash-symbolic",
        )));
        del_btn.set_tooltip_text(Some(
            &cat.t_or("editor.chat.deleteConversation", "Delete conversation"),
        ));
        {
            let ctx_d = ctx.clone();
            let list_d = list_ref.clone();
            let pop_d = pop_ref.clone();
            let dd_d = dd_ref.clone();
            let sid_d = sid;
            let cat = cat.clone();
            let title = title.clone();
            del_btn.connect_clicked(move |_| {
                let confirm = gtk4::AlertDialog::builder()
                    .message(cat.t_with("editor.chat.confirmDeleteConversation", &[("title", &title)]))
                    .buttons([
                        cat.t_or("common.actions.cancel", "Cancel"),
                        cat.t_or("editor.chat.deleteConversation", "Delete conversation"),
                    ])
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                let owner = ctx_d.messages_box.root().and_downcast::<gtk4::Window>();
                pop_d.popdown();
                let (ctx, list, pop) = (ctx_d.clone(), list_d.clone(), pop_d.clone());
                let (dropdown, id) = (dd_d.clone(), sid_d.clone());
                confirm.choose(owner.as_ref(), gtk4::gio::Cancellable::NONE, move |choice| {
                    if choice != Ok(1) {
                        return;
                    }
                    (ctx.on_cancel_active)();
                    {
                        let mut st = ctx.session_store.borrow_mut();
                        st.delete_session(&id);
                        let _ = st.save(&ctx.config_dir);
                    }
                    show_active_session(&ctx, &dropdown);
                    rebuild_history_popover(&list, &pop, &dropdown, &ctx);
                });
            });
        }

        row.append(&select_btn);
        row.append(&del_btn);
        list_ref.append(&row);
    }
    apply_interactive_cursors(list_ref);
}

fn refresh_chat_view(ctx: &ChatViewCtx, catalog: &LocaleCatalog) {
    while let Some(child) = ctx.messages_box.first_child() {
        ctx.messages_box.remove(&child);
    }
    let msgs_snapshot = ctx.messages.borrow().clone();
    let current_model = (ctx.active_model)();
    let onboarding = msgs_snapshot.is_empty() && current_model.is_none();
    let show_fal_cta = onboarding && (ctx.has_saved_fal_cta)();
    ctx.fal_onboard_box.set_visible(show_fal_cta);
    ctx.onboard_box.set_visible(onboarding && !show_fal_cta);
    ctx.messages_box.set_visible(!onboarding);
    ctx.cfg_btn.set_label(&format!(
        "≡  {}",
        current_model.unwrap_or_else(|| catalog
            .t_or("editor.chat.configureModel", "Configure AI Model"))
    ));
    {
        let cfg = ctx.settings.borrow().llm_config.clone();
        ctx.reasoning_dropdown
            .set_sensitive(provider_supports_reasoning(&cfg.provider));
        ctx.reasoning_dropdown
            .set_selected(reasoning_index_from_str(cfg.reasoning_effort.as_deref()));
    }
    if msgs_snapshot.is_empty() && !onboarding {
        let empty = gtk4::Label::new(Some(&catalog.t_or(
            "editor.chat.emptyState",
            "No messages yet. Ask the agent to cut silences, tighten pauses, or add captions.",
        )));
        empty.add_css_class("openscreen-muted");
        empty.set_wrap(true);
        empty.set_justify(gtk4::Justification::Center);
        ctx.messages_box.append(&empty);
    }

    let snap = budget_snapshot(&msgs_snapshot, DEFAULT_BUDGET_TOKENS);
    ctx.budget_bar.set_fraction(snap.ratio.clamp(0.0, 1.0));
    ctx.budget_label
        .set_text(&format!("● {:.0}% context", snap.ratio * 100.0));
    ctx.undo_ai_btn
        .set_visible(!ctx.undo_ai_stack.borrow().is_empty());

    let user_lbl = catalog.t_or("editor.chat.authorUser", "You");
    let copy_tip = catalog.t_or("editor.chat.copyMessage", "Copy message");
    let copied_msg = catalog.t_or("editor.chat.copiedToClipboard", "Copied to clipboard");
    let rewind_tip = catalog.t_or("editor.chat.rewindToMessage", "Rewind to this message");
    let steps_title = catalog.t_or("editor.chat.executionSteps", "Execution steps");

    for entry in collect_display_entries(&msgs_snapshot) {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        card.add_css_class("openscreen-card");
        card.set_margin_top(2);
        card.set_margin_bottom(2);

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let author = gtk4::Label::new(Some(match entry.role {
            ChatRole::User => user_lbl.as_str(),
            ChatRole::Assistant => "OpenScreen",
            ChatRole::Tool => "Tool",
            ChatRole::System => "System",
        }));
        author.add_css_class("caption-heading");
        author.set_xalign(0.0);
        author.set_hexpand(true);
        header.append(&author);

        // Copy message to clipboard button
        if !entry.content.is_empty() {
            let copy_btn = gtk4::Button::new();
            copy_btn.add_css_class("flat");
            copy_btn.set_child(Some(&lucide_image(
                VectorIcon::FileText,
                13,
                "#8b95a3",
                "edit-copy-symbolic",
            )));
            copy_btn.set_tooltip_text(Some(&copy_tip));
            let text_to_copy = entry.content.clone();
            let st_ref = ctx.status_label.clone();
            let copied_text = copied_msg.clone();
            copy_btn.connect_clicked(move |btn| {
                btn.clipboard().set_text(&text_to_copy);
                st_ref.set_visible(true);
                st_ref.set_text(&copied_text);
            });
            header.append(&copy_btn);
        }

        // Rewind-to-message button on User turns (rolls back conversation + any subsequent AI edits)
        if entry.role == ChatRole::User {
            let rewind_btn = gtk4::Button::new();
            rewind_btn.add_css_class("flat");
            rewind_btn.set_child(Some(&lucide_image(
                VectorIcon::RotateCcw,
                13,
                "#8b95a3",
                "edit-undo-symbolic",
            )));
            rewind_btn.set_tooltip_text(Some(&rewind_tip));
            let ctx_rw = ctx.clone();
            let target_idx = entry.source_index;
            let prompt_restore = entry.content.clone();
            let rewind: Rc<dyn Fn()> = Rc::new(move || {
                (ctx_rw.on_cancel_active)();
                {
                    let mut guard = ctx_rw.messages.borrow_mut();
                    let keep = target_idx.min(guard.len());
                    guard.truncate(keep);
                    let updated = guard.clone();
                    drop(guard);
                    let mut st = ctx_rw.session_store.borrow_mut();
                    st.active_session_mut().messages = updated;
                    let _ = st.save(&ctx_rw.config_dir);
                }
                // Roll back document to the earliest saved snapshot at or after `target_idx`.
                let rollback_doc = {
                    let mut stack = ctx_rw.undo_ai_stack.borrow_mut();
                    stack
                        .iter()
                        .position(|(msg_i, _)| *msg_i >= target_idx)
                        .and_then(|pos| stack.drain(pos..).next().map(|(_, d)| d))
                };
                if let Some(prev_doc) = rollback_doc {
                    *ctx_rw.doc.borrow_mut() = prev_doc;
                    (ctx_rw.on_doc_mutated)();
                }
                ctx_rw.composer.buffer().set_text(&prompt_restore);
                ctx_rw.status_label.set_visible(true);
                ctx_rw
                    .status_label
                    .set_text("Rewound to before this message.");
                refresh_chat_view(&ctx_rw, &ctx_rw.catalog.borrow());
            });
            let confirm = gtk4::AlertDialog::builder()
                .message(catalog.t_or("editor.chat.rewindConfirmTitle", "Rewind here?"))
                .detail(catalog.t("editor.chat.rewindConfirmBody"))
                .buttons([
                    catalog.t_or("common.actions.cancel", "Cancel"),
                    catalog.t_or("editor.chat.rewindConfirm", "Rewind"),
                ])
                .cancel_button(0)
                .default_button(0)
                .build();
            rewind_btn.connect_clicked(move |btn| {
                let owner = btn.root().and_downcast::<gtk4::Window>();
                let rewind = Rc::clone(&rewind);
                confirm.choose(owner.as_ref(), gtk4::gio::Cancellable::NONE, move |choice| {
                    if choice == Ok(1) {
                        rewind();
                    }
                });
            });
            header.append(&rewind_btn);
        }

        card.append(&header);

        // Collapsible Steps disclosure (`gtk4::Expander`) for AI tool calls
        if !entry.steps.is_empty() {
            let exp_label = format!("{steps_title} ({})", entry.steps.len());
            let expander = gtk4::Expander::new(Some(&exp_label));
            expander.set_expanded(false);
            let steps_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            steps_box.set_margin_top(4);
            steps_box.set_margin_start(6);
            for step in &entry.steps {
                let icon = if step.ok { "✓" } else { "✗" };
                let line = if step.args_preview.is_empty() {
                    format!("{icon} {} — {}", step.name, step.result_preview)
                } else {
                    format!("{icon} {}({})", step.name, step.args_preview)
                };
                let step_lbl = gtk4::Label::new(Some(&line));
                step_lbl.add_css_class("caption");
                step_lbl.add_css_class("monospace");
                step_lbl.add_css_class("openscreen-muted");
                step_lbl.set_wrap(true);
                step_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                step_lbl.set_xalign(0.0);
                steps_box.append(&step_lbl);
            }
            expander.set_child(Some(&steps_box));
            card.append(&expander);
        }

        if !entry.content.is_empty() {
            let body = gtk4::Label::new(None);
            body.set_wrap(true);
            body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body.set_xalign(0.0);
            body.set_selectable(true);
            let markup = markdown_to_pango_markup(&entry.content);
            body.set_markup(&markup);
            configure_widget_pango_locale(&body, catalog);
            card.append(&body);
        }

        ctx.messages_box.append(&card);
    }
    apply_interactive_cursors(&ctx.messages_box);
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::ai::ModelToolCall;

    #[test]
    fn reasoning_effort_roundtrips_indices_and_options() {
        assert_eq!(reasoning_index_from_str(None), 0);
        assert_eq!(reasoning_index_from_str(Some("medium")), 3);
        assert_eq!(reasoning_index_from_str(Some("HIGH")), 4);
        assert_eq!(reasoning_effort_for_index(0), (None, None));
        assert_eq!(
            reasoning_effort_for_index(3),
            (Some("medium"), Some(ReasoningEffort::Medium))
        );
        assert_eq!(
            reasoning_effort_for_index(5),
            (Some("xhigh"), Some(ReasoningEffort::Xhigh))
        );
    }

    #[test]
    fn collect_display_entries_groups_tool_steps_into_assistant_disclosure() {
        let msgs = vec![
            ChatMessage {
                id: "m1".into(),
                role: ChatRole::User,
                content: "Zoom in on 2s-5s".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
            },
            ChatMessage {
                id: "m2".into(),
                role: ChatRole::Assistant,
                content: String::new(),
                created_at: "2026-01-01T00:00:01Z".into(),
                tool_calls: vec![ModelToolCall {
                    id: "call_1".into(),
                    name: "addZoom".into(),
                    arguments_json: r#"{"startSec":2,"endSec":5}"#.into(),
                }],
                tool_call_id: None,
            },
            ChatMessage {
                id: "m3".into(),
                role: ChatRole::Tool,
                content: r#"{"ok":true,"id":"zoom_1"}"#.into(),
                created_at: "2026-01-01T00:00:02Z".into(),
                tool_calls: Vec::new(),
                tool_call_id: Some("call_1".into()),
            },
            ChatMessage {
                id: "m4".into(),
                role: ChatRole::Assistant,
                content: "Added a 2x zoom from 2s to 5s.".into(),
                created_at: "2026-01-01T00:00:03Z".into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
            },
        ];

        let entries = collect_display_entries(&msgs);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].role, ChatRole::User);
        assert_eq!(entries[0].source_index, 0);
        assert_eq!(entries[1].role, ChatRole::Assistant);
        assert_eq!(entries[1].content, "Added a 2x zoom from 2s to 5s.");
        assert_eq!(entries[1].steps.len(), 1);
        assert_eq!(entries[1].steps[0].name, "addZoom");
        assert!(entries[1].steps[0].ok);
    }
}
