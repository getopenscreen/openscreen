//! Unified GTK4 ACP Chat Panel & OpenDesign-style ACP Harness Setup Wizard.
//!
//! Backed directly by:
//! - `openscreen_app::acp_runtime::{AcpChatController, AcpHarnessConfig, detect_harnesses_for_app, install_managed_opencode, fetch_registry_catalog}`
//! - `openscreen_app::mcp_runtime::{AcpLiveMcpHandle, McpRuntimeController}` (already wired to `LinuxLiveEditorHost` + `CommandHistory` `Ctrl+Z`)
//! - `openscreen_app::chat_store::{ChatSessionStore, PersistedChatEntry, build_resume_history_summary}`
//! - `crate::acp_ui` (pure view-model mappers & `AcpChatReducer`)
//!
//! Zero legacy custom LLM agent loops or SSE chat loops remain here.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use gtk4::gdk;
use gtk4::prelude::*;
use openscreen_acp::{ModeOption, ModelOption, PermissionScope, RegistryAgentSpec};
use openscreen_app::acp_runtime::{
    detect_harnesses_for_app, fetch_registry_catalog, install_managed_opencode, load_acp_config,
    save_acp_config, AcpChatController, AcpConnectOutcome, AcpConnectRequest,
    AcpDetectionSnapshot, AcpHarnessConfig,
};
use openscreen_app::chat_store::{
    build_resume_history_summary, ChatSessionStore, PersistedChatEntry,
};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::mcp_runtime::{
    load_or_create_mcp_token, AcpLiveMcpHandle, McpRuntimeController,
};
use openscreen_core::ai::ChatRole;
use openscreen_core::document::AxcutDocument;

use crate::acp_ui::{
    build_live_mcp_http_snippet, build_project_context_summary, build_sandbox_warning_text,
    classify_permission_presentation, format_custom_args, harness_display_label,
    map_harness_entry_to_view_model, parse_custom_args, AcpChatReducer, HarnessBadgeKind,
};
use crate::ai_client::has_fal_api_key;
use crate::i18n::{configure_widget_pango_locale, LocaleCatalog, LocaleRegistry};
use crate::icons::lucide_image;
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::theme::apply_interactive_cursors;
use crate::ui_state::markdown_to_pango_markup;

fn copy_text(text: &str) -> bool {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
        true
    } else {
        false
    }
}

/// Dependencies required to construct [`ChatStripPanelWidget`].
pub struct ChatPanelDeps {
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub catalog: Rc<RefCell<LocaleCatalog>>,
    pub vault: Rc<LinuxSecretServiceStore>,
    pub mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    pub live_mcp: AcpLiveMcpHandle,
    pub config_dir: PathBuf,
    pub on_doc_mutated: Rc<dyn Fn()>,
    pub on_open_preferences: Rc<dyn Fn()>,
    pub on_open_voice_settings: Rc<dyn Fn()>,
}

#[derive(Clone)]
struct LiveWidgets {
    assistant_label: gtk4::Label,
    thought_expander: gtk4::Expander,
    thought_label: gtk4::Label,
}

type VoidCallbackSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
type ConnectHarnessSlot = Rc<RefCell<Option<Rc<dyn Fn(String, bool)>>>>;

#[derive(Clone)]
struct AcpPanelCtx {
    stack: gtk4::Stack,
    harness_pill_label: gtk4::Label,
    undo_ai_btn: gtk4::Button,
    model_mode_row: gtk4::Box,
    model_dropdown: gtk4::DropDown,
    mode_dropdown: gtk4::DropDown,
    dropdown_syncing: Rc<Cell<bool>>,
    banner_box: gtk4::Box,
    permission_box: gtk4::Box,
    messages_box: gtk4::Box,
    live_widgets: Rc<RefCell<Option<LiveWidgets>>>,
    status_label: gtk4::Label,
    composer: gtk4::TextView,
    send_btn: gtk4::Button,
    stop_btn: gtk4::Button,
    // Wizard widgets
    wizard_sandbox_box: gtk4::Box,
    wizard_cards_box: gtk4::Box,
    wizard_registry_box: gtk4::Box,
    wizard_status_label: gtk4::Label,
    allow_edits_switch: gtk4::Switch,
    check_again_btn: gtk4::Button,
    browse_registry_btn: gtk4::Button,
    // Shared state
    doc: Rc<RefCell<AxcutDocument>>,
    catalog: Rc<RefCell<LocaleCatalog>>,
    vault: Rc<LinuxSecretServiceStore>,
    mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    live_mcp: AcpLiveMcpHandle,
    config_dir: PathBuf,
    on_doc_mutated: Rc<dyn Fn()>,
    on_open_voice_settings: Rc<dyn Fn()>,
    session_store: Rc<RefCell<ChatSessionStore>>,
    reducer: Rc<RefCell<AcpChatReducer>>,
    acp_config: Rc<RefCell<AcpHarnessConfig>>,
    detection: Rc<RefCell<Option<AcpDetectionSnapshot>>>,
    registry_specs: Rc<RefCell<Vec<RegistryAgentSpec>>>,
    pending_resume_summary: Rc<RefCell<Option<String>>>,
    connecting: Rc<Cell<bool>>,
    installing_opencode: Rc<Cell<bool>>,
    fetching_registry: Rc<Cell<bool>>,
    controller: Arc<Mutex<Option<AcpChatController>>>,
    connect_gen: Arc<AtomicU64>,
    shutting_down: Arc<AtomicBool>,
    // Re-entrant rebuild callbacks
    rebuild_wizard_slot: VoidCallbackSlot,
    connect_harness_slot: ConnectHarnessSlot,
}

struct UiSyncGuard {
    flag: Rc<Cell<bool>>,
    prev: bool,
}

impl Drop for UiSyncGuard {
    fn drop(&mut self) {
        self.flag.set(self.prev);
    }
}

impl AcpPanelCtx {
    fn is_fr(&self) -> bool {
        self.catalog.borrow().locale.starts_with("fr")
    }

    fn configured_harness_id(&self) -> Option<String> {
        self.acp_config.borrow().harness_id.clone()
    }

    fn with_ui_sync<R>(&self, f: impl FnOnce() -> R) -> R {
        let prev = self.dropdown_syncing.replace(true);
        let _guard = UiSyncGuard {
            flag: Rc::clone(&self.dropdown_syncing),
            prev,
        };
        f()
    }

    fn trigger_connect_harness(&self, harness_id: String, force_use_fal: bool) {
        let cb = self.connect_harness_slot.borrow().clone();
        if let Some(cb) = cb {
            cb(harness_id, force_use_fal);
        }
    }

    fn trigger_rebuild_wizard(&self) {
        let f = self.rebuild_wizard_slot.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    fn is_connected(&self) -> bool {
        self.controller
            .try_lock()
            .ok()
            .and_then(|g| g.as_ref().map(AcpChatController::is_connected))
            .unwrap_or(false)
    }

    fn persist_active_session(&self) {
        let hid = self
            .acp_config
            .borrow()
            .harness_id
            .clone()
            .or_else(|| self.reducer.borrow().active_harness_id.clone());
        let mut st = self.session_store.borrow_mut();
        self.reducer
            .borrow()
            .sync_to_session(st.active_session_mut(), hid.as_deref());
        let _ = st.save(&self.config_dir);
    }

    fn live_mcp_snippet(&self) -> String {
        let rt_status = self.mcp_runtime.borrow().status().clone();
        let url = self
            .live_mcp
            .active_url()
            .unwrap_or_else(|| rt_status.url.clone());
        let tok = if rt_status.token.is_empty() {
            load_or_create_mcp_token(self.vault.as_ref(), &self.config_dir)
        } else {
            rt_status.token
        };
        build_live_mcp_http_snippet(&url, &tok)
    }

    fn disconnect_controller(&self, synchronous: bool) {
        self.connect_gen.fetch_add(1, Ordering::SeqCst);
        self.connecting.set(false);
        let old = self.controller.lock().ok().and_then(|mut g| g.take());
        if let Some(mut ctrl) = old {
            if synchronous {
                ctrl.disconnect();
            } else {
                std::thread::spawn(move || {
                    ctrl.disconnect();
                });
            }
        }
        let mut red = self.reducer.borrow_mut();
        red.streaming = false;
        red.live_turn = None;
        red.pending_permissions.clear();
        red.connected_session_id = None;
        drop(red);
        self.stop_btn.set_visible(false);
        self.send_btn.set_visible(true);
        self.send_btn.set_sensitive(true);
    }
}

pub struct ChatStripPanelWidget {
    pub root: gtk4::Box,
    pub stack: gtk4::Stack,
    pub acp_wizard_root: gtk4::ScrolledWindow,
    pub acp_model_mode_row: gtk4::Box,
    pub acp_auth_banner_box: gtk4::Box,
    pub acp_permission_box: gtk4::Box,
    pub harness_pill_label: gtk4::Label,
    pub switch_harness_btn: gtk4::Button,
    pub model_dropdown: gtk4::DropDown,
    pub mode_dropdown: gtk4::DropDown,
    pub session_dropdown: gtk4::DropDown,
    pub new_session_btn: gtk4::Button,
    pub history_btn: gtk4::MenuButton,
    pub ai_settings_btn: gtk4::Button,
    pub undo_ai_btn: gtk4::Button,
    pub check_again_btn: gtk4::Button,
    pub allow_edits_switch: gtk4::Switch,
    pub browse_registry_btn: gtk4::Button,
    pub messages_box: gtk4::Box,
    pub status_label: gtk4::Label,
    pub composer_scroll: gtk4::ScrolledWindow,
    pub composer: gtk4::TextView,
    pub send_btn: gtk4::Button,
    pub stop_btn: gtk4::Button,
    pub session_store: Rc<RefCell<ChatSessionStore>>,
    placeholder_label: gtk4::Label,
    ctx: AcpPanelCtx,
    locale_reg: LocaleRegistry,
    applied_width: Cell<i32>,
}

impl ChatStripPanelWidget {
    pub fn new(deps: ChatPanelDeps) -> Self {
        let locale_reg = LocaleRegistry::new();
        let cat_init = deps.catalog.borrow().clone();
        let fr_init = cat_init.locale.starts_with("fr");

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("openscreen-timeline");
        root.set_size_request(248, -1);
        root.set_hexpand(false);
        root.set_vexpand(true);
        root.set_visible(false);

        let initial_acp_cfg = load_acp_config(&deps.config_dir);
        let session_store = Rc::new(RefCell::new(ChatSessionStore::load(
            &deps.config_dir,
            &deps.doc.borrow().project.id,
        )));

        let mut initial_reducer = AcpChatReducer::new();
        initial_reducer.active_harness_id = initial_acp_cfg.harness_id.clone();
        initial_reducer.selected_model_id = initial_acp_cfg.model_id.clone();
        initial_reducer.selected_mode_id = initial_acp_cfg.mode_id.clone();
        initial_reducer.load_from_session(session_store.borrow().active_session());
        let reducer = Rc::new(RefCell::new(initial_reducer));

        let acp_config = Rc::new(RefCell::new(initial_acp_cfg.clone()));
        let detection = Rc::new(RefCell::new(None));
        let registry_specs = Rc::new(RefCell::new(Vec::new()));
        let pending_resume_summary = Rc::new(RefCell::new(None));
        let connecting = Rc::new(Cell::new(false));
        let installing_opencode = Rc::new(Cell::new(false));
        let fetching_registry = Rc::new(Cell::new(false));
        let controller: Arc<Mutex<Option<AcpChatController>>> = Arc::new(Mutex::new(None));
        let connect_gen = Arc::new(AtomicU64::new(0));
        let shutting_down = Arc::new(AtomicBool::new(false));

        // ---------------------------------------------------------------------
        // Top Header Bar: [Harness Pill] [Switch] [Undo AI] ... [Settings] [History] [+ New]
        // ---------------------------------------------------------------------
        let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        top_row.set_margin_top(8);
        top_row.set_margin_bottom(6);
        top_row.set_margin_start(10);
        top_row.set_margin_end(10);

        let initial_titles: Vec<String> = session_store
            .borrow()
            .sessions
            .iter()
            .map(|s| s.title.clone())
            .collect();
        let initial_refs: Vec<&str> = initial_titles.iter().map(String::as_str).collect();
        let session_dropdown = gtk4::DropDown::from_strings(&initial_refs);
        session_dropdown.set_visible(false);

        let harness_pill_label = gtk4::Label::new(Some(&match initial_acp_cfg.harness_id.as_deref() {
            Some(id) => format!("● {}", harness_display_label(id)),
            None => if fr_init { "ACP · Config" } else { "ACP · Setup" }.to_string(),
        }));
        harness_pill_label.add_css_class(if initial_acp_cfg.harness_id.is_some() {
            "openscreen-badge-accent"
        } else {
            "openscreen-badge-muted"
        });
        harness_pill_label.set_halign(gtk4::Align::Start);
        harness_pill_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let switch_harness_btn = gtk4::Button::new();
        switch_harness_btn.add_css_class("flat");
        switch_harness_btn.set_child(Some(&lucide_image(
            VectorIcon::SlidersHorizontal,
            14,
            "#8b95a3",
            "view-list-symbolic",
        )));
        switch_harness_btn.set_tooltip_text(Some(if fr_init {
            "Changer d'agent ACP"
        } else {
            "Switch ACP harness"
        }));
        {
            let sw = switch_harness_btn.downgrade();
            locale_reg.bind_custom(move |c| {
                if let Some(b) = sw.upgrade() {
                    let fr = c.locale.starts_with("fr");
                    b.set_tooltip_text(Some(if fr {
                        "Changer d'agent ACP"
                    } else {
                        "Switch ACP harness"
                    }));
                }
            });
        }

        let undo_ai_btn = gtk4::Button::new();
        undo_ai_btn.add_css_class("openscreen-seg-btn");
        let undo_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        undo_row.append(&lucide_image(
            VectorIcon::Undo2,
            13,
            "#8b95a3",
            "edit-undo-symbolic",
        ));
        let undo_lbl = gtk4::Label::new(Some(if fr_init { "Annuler IA" } else { "Undo AI" }));
        undo_lbl.add_css_class("caption");
        undo_row.append(&undo_lbl);
        undo_ai_btn.set_child(Some(&undo_row));
        undo_ai_btn.set_tooltip_text(Some(if fr_init {
            "Annuler le dernier tour IA (instantané avant tour)"
        } else {
            "Revert the last AI turn (pre-turn document snapshot)"
        }));
        undo_ai_btn.set_visible(false);
        {
            let uw = undo_lbl.downgrade();
            let bw = undo_ai_btn.downgrade();
            locale_reg.bind_custom(move |c| {
                let fr = c.locale.starts_with("fr");
                if let Some(l) = uw.upgrade() {
                    l.set_text(if fr { "Annuler IA" } else { "Undo AI" });
                }
                if let Some(b) = bw.upgrade() {
                    b.set_tooltip_text(Some(if fr {
                        "Annuler le dernier tour IA (instantané avant tour)"
                    } else {
                        "Revert the last AI turn (pre-turn document snapshot)"
                    }));
                }
            });
        }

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
            let open_prefs = Rc::clone(&deps.on_open_preferences);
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

        top_row.append(&harness_pill_label);
        top_row.append(&switch_harness_btn);
        top_row.append(&undo_ai_btn);
        top_row.append(&top_spacer);
        top_row.append(&ai_settings_btn);
        top_row.append(&history_btn);
        top_row.append(&new_session_btn);
        root.append(&top_row);
        root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // ---------------------------------------------------------------------
        // Main Stack: "wizard" (ACP Setup Wizard) | "chat" (Active ACP Chat)
        // ---------------------------------------------------------------------
        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.set_hexpand(true);
        stack.set_vhomogeneous(false);
        stack.set_hhomogeneous(false);
        root.append(&stack);

        // =====================================================================
        // PAGE 1: OpenDesign-style ACP Harness Setup Wizard ("wizard")
        // =====================================================================
        let wizard_scroll = gtk4::ScrolledWindow::new();
        wizard_scroll.set_widget_name("chat-acp-wizard");
        wizard_scroll.set_vexpand(true);
        wizard_scroll.set_hexpand(true);
        wizard_scroll.set_min_content_width(248);
        wizard_scroll.set_min_content_height(0);
        wizard_scroll.set_propagate_natural_width(false);
        wizard_scroll.set_propagate_natural_height(false);
        wizard_scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);
        wizard_scroll.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        wizard_scroll.set_overlay_scrolling(false);

        let wizard_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        wizard_vbox.set_margin_top(10);
        wizard_vbox.set_margin_bottom(14);
        wizard_vbox.set_margin_start(12);
        wizard_vbox.set_margin_end(12);
        wizard_scroll.set_child(Some(&wizard_vbox));

        let wiz_title = gtk4::Label::new(Some(if fr_init {
            "Connecter un agent IA (ACP)"
        } else {
            "Connect an AI Agent (ACP)"
        }));
        wiz_title.add_css_class("heading");
        wiz_title.set_xalign(0.0);
        wiz_title.set_wrap(true);

        let wiz_sub = gtk4::Label::new(Some(if fr_init {
            "OpenScreen attache automatiquement ses outils Live MCP à l'agent ACP choisi."
        } else {
            "OpenScreen attaches its Live MCP tools directly to your chosen ACP harness."
        }));
        wiz_sub.add_css_class("caption");
        wiz_sub.add_css_class("openscreen-muted");
        wiz_sub.set_xalign(0.0);
        wiz_sub.set_wrap(true);
        wiz_sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);

        let wiz_ctrl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let allow_edits_lbl = gtk4::Label::new(Some(if fr_init {
            "Autoriser les éditions OpenScreen"
        } else {
            "Allow OpenScreen edits"
        }));
        allow_edits_lbl.add_css_class("caption");
        allow_edits_lbl.set_hexpand(true);
        allow_edits_lbl.set_xalign(0.0);
        allow_edits_lbl.set_wrap(true);
        let allow_edits_switch = gtk4::Switch::new();
        allow_edits_switch.set_valign(gtk4::Align::Center);
        allow_edits_switch.set_active(initial_acp_cfg.allow_openscreen_edits);
        wiz_ctrl_row.append(&allow_edits_lbl);
        wiz_ctrl_row.append(&allow_edits_switch);

        let wiz_actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let check_again_btn = gtk4::Button::new();
        check_again_btn.add_css_class("openscreen-seg-btn");
        check_again_btn.set_hexpand(true);
        let ca_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        ca_box.set_halign(gtk4::Align::Center);
        ca_box.append(&lucide_image(
            VectorIcon::RefreshCw,
            13,
            crate::theme::BRAND_HEX,
            "view-refresh-symbolic",
        ));
        let ca_lbl = gtk4::Label::new(Some(if fr_init {
            "Vérifier à nouveau"
        } else {
            "Check again"
        }));
        ca_box.append(&ca_lbl);
        check_again_btn.set_child(Some(&ca_box));
        check_again_btn.set_tooltip_text(Some(if fr_init {
            "Re-détecter les agents ACP installés"
        } else {
            "Re-detect installed ACP harnesses"
        }));

        let browse_registry_btn = gtk4::Button::new();
        browse_registry_btn.add_css_class("openscreen-seg-btn");
        browse_registry_btn.set_hexpand(true);
        let br_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        br_box.set_halign(gtk4::Align::Center);
        br_box.append(&lucide_image(
            VectorIcon::Globe,
            13,
            "#8b95a3",
            "network-server-symbolic",
        ));
        let br_lbl = gtk4::Label::new(Some(if fr_init {
            "Registre ACP"
        } else {
            "Browse ACP Registry"
        }));
        br_box.append(&br_lbl);
        browse_registry_btn.set_child(Some(&br_box));
        browse_registry_btn.set_tooltip_text(Some(if fr_init {
            "Charger le catalogue public ACP Registry (sur demande)"
        } else {
            "Fetch public ACP Registry catalog on demand"
        }));

        wiz_actions_row.append(&check_again_btn);
        wiz_actions_row.append(&browse_registry_btn);

        {
            let wt = wiz_title.downgrade();
            let ws = wiz_sub.downgrade();
            let ae = allow_edits_lbl.downgrade();
            let ca = ca_lbl.downgrade();
            let br = br_lbl.downgrade();
            locale_reg.bind_custom(move |c| {
                let fr = c.locale.starts_with("fr");
                if let Some(l) = wt.upgrade() {
                    l.set_text(if fr {
                        "Connecter un agent IA (ACP)"
                    } else {
                        "Connect an AI Agent (ACP)"
                    });
                }
                if let Some(l) = ws.upgrade() {
                    l.set_text(if fr {
                        "OpenScreen attache automatiquement ses outils Live MCP à l'agent ACP choisi."
                    } else {
                        "OpenScreen attaches its Live MCP tools directly to your chosen ACP harness."
                    });
                }
                if let Some(l) = ae.upgrade() {
                    l.set_text(if fr {
                        "Autoriser les éditions OpenScreen"
                    } else {
                        "Allow OpenScreen edits"
                    });
                }
                if let Some(l) = ca.upgrade() {
                    l.set_text(if fr {
                        "Vérifier à nouveau"
                    } else {
                        "Check again"
                    });
                }
                if let Some(l) = br.upgrade() {
                    l.set_text(if fr {
                        "Registre ACP"
                    } else {
                        "Browse ACP Registry"
                    });
                }
            });
        }

        let wizard_sandbox_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        wizard_sandbox_box.set_visible(false);

        let wizard_cards_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let wizard_registry_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        wizard_registry_box.set_visible(false);

        let wizard_status_label = gtk4::Label::new(None);
        wizard_status_label.add_css_class("caption");
        wizard_status_label.add_css_class("openscreen-muted");
        wizard_status_label.set_xalign(0.0);
        wizard_status_label.set_wrap(true);
        wizard_status_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        wizard_status_label.set_visible(false);

        wizard_vbox.append(&wiz_title);
        wizard_vbox.append(&wiz_sub);
        wizard_vbox.append(&wiz_ctrl_row);
        wizard_vbox.append(&wiz_actions_row);
        wizard_vbox.append(&wizard_status_label);
        wizard_vbox.append(&wizard_sandbox_box);
        wizard_vbox.append(&wizard_cards_box);
        wizard_vbox.append(&wizard_registry_box);
        stack.add_named(&wizard_scroll, Some("wizard"));

        // =====================================================================
        // PAGE 2: Active ACP Chat View ("chat")
        // =====================================================================
        let chat_page = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        chat_page.set_vexpand(true);
        chat_page.set_hexpand(true);

        // Agent-advertised Model & Mode selector row (hidden until agent advertises options)
        let model_mode_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        model_mode_row.set_widget_name("chat-acp-model-mode");
        model_mode_row.set_margin_start(10);
        model_mode_row.set_margin_end(10);
        model_mode_row.set_margin_top(6);
        model_mode_row.set_margin_bottom(4);
        model_mode_row.set_visible(false);

        let model_dropdown = gtk4::DropDown::from_strings(&[]);
        model_dropdown.set_hexpand(true);
        model_dropdown.set_tooltip_text(Some(if fr_init {
            "Modèle ACP"
        } else {
            "ACP Model"
        }));
        model_dropdown.set_visible(false);

        let mode_dropdown = gtk4::DropDown::from_strings(&[]);
        mode_dropdown.set_tooltip_text(Some(if fr_init {
            "Mode ACP"
        } else {
            "ACP Mode"
        }));
        mode_dropdown.set_visible(false);

        model_mode_row.append(&model_dropdown);
        model_mode_row.append(&mode_dropdown);
        chat_page.append(&model_mode_row);

        // Auth / Quota banner slot
        let banner_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        banner_box.set_widget_name("chat-acp-auth-banner");
        banner_box.set_margin_start(10);
        banner_box.set_margin_end(10);
        banner_box.set_margin_top(6);
        banner_box.set_visible(false);
        chat_page.append(&banner_box);

        // Scrollable conversation body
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

        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        messages_box.set_margin_top(8);
        messages_box.set_margin_bottom(8);
        messages_box.set_margin_start(10);
        messages_box.set_margin_end(10);
        messages_box.set_vexpand(true);
        body_scroll.set_child(Some(&messages_box));
        chat_page.append(&body_scroll);

        // Dedicated interactive Permission Request card slot pinned right above Composer
        let permission_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        permission_box.set_widget_name("chat-acp-permission-box");
        permission_box.set_margin_start(10);
        permission_box.set_margin_end(10);
        permission_box.set_margin_top(4);
        permission_box.set_margin_bottom(4);
        permission_box.set_visible(false);
        chat_page.append(&permission_box);

        // Status + pinned Composer Footer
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

        chat_page.append(&status_label);
        chat_page.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let composer_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        composer_wrap.set_vexpand(false);
        composer_wrap.set_margin_start(10);
        composer_wrap.set_margin_end(10);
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

        let comp_foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let composer_hint = gtk4::Label::new(Some(if fr_init {
            "Entrée envoyer · Maj+Entrée ligne"
        } else {
            "Enter send · Shift+Enter newline"
        }));
        composer_hint.add_css_class("caption");
        composer_hint.add_css_class("openscreen-muted");
        composer_hint.set_hexpand(true);
        composer_hint.set_xalign(0.0);
        {
            let hw = composer_hint.downgrade();
            locale_reg.bind_custom(move |c| {
                if let Some(l) = hw.upgrade() {
                    l.set_text(if c.locale.starts_with("fr") {
                        "Entrée envoyer · Maj+Entrée ligne"
                    } else {
                        "Enter send · Shift+Enter newline"
                    });
                }
            });
        }

        let stop_btn = gtk4::Button::new();
        stop_btn.add_css_class("openscreen-danger-btn");
        let stop_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        stop_inner.append(&lucide_image(
            VectorIcon::Square,
            12,
            "#ef4444",
            "media-playback-stop-symbolic",
        ));
        let stop_lbl = gtk4::Label::new(Some(&cat_init.t_or("editor.chat.stop", "Stop")));
        stop_inner.append(&stop_lbl);
        stop_btn.set_child(Some(&stop_inner));
        stop_btn.set_tooltip_text(Some(if fr_init {
            "Arrêter le tour ACP en cours"
        } else {
            "Cancel the active ACP turn"
        }));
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
        composer_wrap.append(&comp_foot);
        chat_page.append(&composer_wrap);

        stack.add_named(&chat_page, Some("chat"));
        stack.set_visible_child_name(if initial_acp_cfg.harness_id.is_some() {
            "chat"
        } else {
            "wizard"
        });

        let ctx = AcpPanelCtx {
            stack: stack.clone(),
            harness_pill_label: harness_pill_label.clone(),
            undo_ai_btn: undo_ai_btn.clone(),
            model_mode_row: model_mode_row.clone(),
            model_dropdown: model_dropdown.clone(),
            mode_dropdown: mode_dropdown.clone(),
            dropdown_syncing: Rc::new(Cell::new(false)),
            banner_box: banner_box.clone(),
            permission_box: permission_box.clone(),
            messages_box: messages_box.clone(),
            live_widgets: Rc::new(RefCell::new(None)),
            status_label: status_label.clone(),
            composer: composer.clone(),
            send_btn: send_btn.clone(),
            stop_btn: stop_btn.clone(),
            wizard_sandbox_box,
            wizard_cards_box,
            wizard_registry_box,
            wizard_status_label,
            allow_edits_switch: allow_edits_switch.clone(),
            check_again_btn: check_again_btn.clone(),
            browse_registry_btn: browse_registry_btn.clone(),
            doc: deps.doc,
            catalog: deps.catalog,
            vault: deps.vault,
            mcp_runtime: deps.mcp_runtime,
            live_mcp: deps.live_mcp,
            config_dir: deps.config_dir,
            on_doc_mutated: deps.on_doc_mutated,
            on_open_voice_settings: deps.on_open_voice_settings,
            session_store: Rc::clone(&session_store),
            reducer,
            acp_config,
            detection,
            registry_specs,
            pending_resume_summary,
            connecting,
            installing_opencode,
            fetching_registry,
            controller,
            connect_gen,
            shutting_down,
            rebuild_wizard_slot: Rc::new(RefCell::new(None)),
            connect_harness_slot: Rc::new(RefCell::new(None)),
        };

        // ---------------------------------------------------------------------
        // Core Connect / Detection / Rebuild Closures
        // ---------------------------------------------------------------------
        let connect_harness: Rc<dyn Fn(String, bool)> = {
            let c = ctx.clone();
            Rc::new(move |harness_id: String, force_use_fal: bool| {
                if c.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                let fr = c.is_fr();
                let mut cfg = load_acp_config(&c.config_dir);
                cfg.harness_id = Some(harness_id.clone());
                if harness_id == "opencode" && force_use_fal {
                    cfg.use_fal_with_opencode = true;
                }
                cfg.allow_openscreen_edits = c.allow_edits_switch.is_active();
                let _ = save_acp_config(&c.config_dir, &cfg);
                *c.acp_config.borrow_mut() = cfg.clone();

                // Update header & switch to Chat view while connecting asynchronously.
                c.stack.set_visible_child_name("chat");
                c.connecting.set(true);
                c.harness_pill_label.set_text(&if fr {
                    format!("● Connexion {}…", harness_display_label(&harness_id))
                } else {
                    format!("● Connecting {}…", harness_display_label(&harness_id))
                });
                c.harness_pill_label.remove_css_class("openscreen-badge-accent");
                c.harness_pill_label.remove_css_class("openscreen-badge-muted");
                c.harness_pill_label.add_css_class("openscreen-badge-warn");
                c.status_label.set_visible(true);
                c.status_label.set_text(&if fr {
                    format!("Démarrage de {} + serveur Live MCP…", harness_display_label(&harness_id))
                } else {
                    format!("Starting {} + Live MCP server…", harness_display_label(&harness_id))
                });

                let gen = c.connect_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let old_ctrl = c.controller.lock().ok().and_then(|mut g| g.take());

                let active_sess = c.session_store.borrow().active_session().clone();
                let same_harness = active_sess.harness_id.as_deref() == Some(harness_id.as_str());
                let resume_session_id = if same_harness {
                    active_sess.acp_session_id.clone()
                } else {
                    None
                };
                let fallback_resume_summary = build_resume_history_summary(&active_sess, 8);
                let project_ctx =
                    build_project_context_summary(&c.doc.borrow(), cfg.allow_openscreen_edits);

                let req = AcpConnectRequest {
                    harness_id: Some(harness_id.clone()),
                    use_fal_with_opencode: cfg.use_fal_with_opencode,
                    fal_api_key: None,
                    model_id: cfg.model_id.clone(),
                    mode_id: cfg.mode_id.clone(),
                    custom_command: cfg.custom_command.clone(),
                    custom_args: cfg.custom_args.clone(),
                    extra_env: Default::default(),
                    cwd: Some(c.config_dir.clone()),
                    resume_session_id,
                    project_context: Some(project_ctx),
                    allow_openscreen_edits: cfg.allow_openscreen_edits,
                };

                let (tx, rx) = mpsc::channel::<Result<AcpConnectOutcome, String>>();
                let cfg_dir_w = c.config_dir.clone();
                let live_mcp_w = c.live_mcp.clone();
                let ctrl_slot_w = Arc::clone(&c.controller);
                let gen_w = Arc::clone(&c.connect_gen);
                let shut_w = Arc::clone(&c.shutting_down);

                std::thread::spawn(move || {
                    if let Some(mut old) = old_ctrl {
                        old.disconnect();
                    }
                    if shut_w.load(Ordering::SeqCst) || gen_w.load(Ordering::SeqCst) != gen {
                        return;
                    }
                    let mut fresh = AcpChatController::new(cfg_dir_w, live_mcp_w);
                    let res = fresh.connect(req);
                    if shut_w.load(Ordering::SeqCst) || gen_w.load(Ordering::SeqCst) != gen {
                        fresh.disconnect();
                        return;
                    }
                    match res {
                        Ok(outcome) => {
                            if let Ok(mut guard) = ctrl_slot_w.lock() {
                                *guard = Some(fresh);
                            } else {
                                fresh.disconnect();
                            }
                            let _ = tx.send(Ok(outcome));
                        }
                        Err(err) => {
                            fresh.disconnect();
                            let _ = tx.send(Err(format!("{err:#}")));
                        }
                    }
                });

                let c_poll = c.clone();
                let hid_poll = harness_id;
                let resume_fallback_poll = fallback_resume_summary;
                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    if c_poll.shutting_down.load(Ordering::SeqCst)
                        || c_poll.connect_gen.load(Ordering::SeqCst) != gen
                    {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    match rx.try_recv() {
                        Ok(Ok(outcome)) => {
                            c_poll.connecting.set(false);
                            {
                                let mut red = c_poll.reducer.borrow_mut();
                                red.active_harness_id = Some(hid_poll.clone());
                                red.connected_agent_name = Some(outcome.agent_name.clone());
                                red.connected_session_id = Some(outcome.session_id.clone());
                                red.models = outcome.models.clone();
                                red.modes = outcome.modes.clone();
                                red.active_banner = None;
                            }
                            *c_poll.pending_resume_summary.borrow_mut() = if outcome.resumed {
                                None
                            } else {
                                resume_fallback_poll.clone()
                            };
                            c_poll.persist_active_session();
                            refresh_header_and_dropdowns(&c_poll);
                            refresh_chat_messages(&c_poll);
                            c_poll.status_label.set_visible(true);
                            c_poll.status_label.set_text(&if c_poll.is_fr() {
                                format!(
                                    "Connecté à {} · Live MCP prêt.",
                                    outcome.agent_name
                                )
                            } else {
                                format!(
                                    "Connected to {} · Live MCP ready.",
                                    outcome.agent_name
                                )
                            });
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(err_msg)) => {
                            c_poll.connecting.set(false);
                            {
                                let mut red = c_poll.reducer.borrow_mut();
                                red.active_harness_id = Some(hid_poll.clone());
                                red.apply_event(
                                    openscreen_acp::AcpEvent::Error {
                                        code: openscreen_acp::AcpErrorKind::ProcessSpawnFailed,
                                        message: err_msg.clone(),
                                        remediation: None,
                                        suggest_fal_fallback: true,
                                    },
                                    c_poll.is_fr(),
                                );
                            }
                            refresh_header_and_dropdowns(&c_poll);
                            refresh_chat_messages(&c_poll);
                            c_poll.status_label.set_visible(true);
                            c_poll.status_label.set_text(&err_msg);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            c_poll.connecting.set(false);
                            refresh_header_and_dropdowns(&c_poll);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            })
        };
        *ctx.connect_harness_slot.borrow_mut() = Some(Rc::clone(&connect_harness));

        let rebuild_wizard: Rc<dyn Fn()> = {
            let c = ctx.clone();
            Rc::new(move || rebuild_wizard_cards(&c))
        };
        *ctx.rebuild_wizard_slot.borrow_mut() = Some(Rc::clone(&rebuild_wizard));

        // Async detection helper
        let trigger_detect: Rc<dyn Fn()> = {
            let c = ctx.clone();
            Rc::new(move || {
                let dir = c.config_dir.clone();
                let fal_ok = has_fal_api_key(c.vault.as_ref());
                c.check_again_btn.set_sensitive(false);
                let (tx, rx) = mpsc::channel::<AcpDetectionSnapshot>();
                std::thread::spawn(move || {
                    let snap = detect_harnesses_for_app(&dir, fal_ok);
                    let _ = tx.send(snap);
                });
                let c_poll = c.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    if c_poll.shutting_down.load(Ordering::SeqCst) {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    match rx.try_recv() {
                        Ok(snap) => {
                            *c_poll.detection.borrow_mut() = Some(snap);
                            c_poll.check_again_btn.set_sensitive(true);
                            rebuild_wizard_cards(&c_poll);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            c_poll.check_again_btn.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            })
        };

        // ---------------------------------------------------------------------
        // Wire Top Bar & Wizard Controls
        // ---------------------------------------------------------------------
        {
            let c = ctx.clone();
            let det = Rc::clone(&trigger_detect);
            switch_harness_btn.connect_clicked(move |_| {
                if c.stack.visible_child_name().as_deref() == Some("wizard") {
                    if c.configured_harness_id().is_some() {
                        c.stack.set_visible_child_name("chat");
                        refresh_header_and_dropdowns(&c);
                        refresh_chat_messages(&c);
                    }
                } else {
                    c.stack.set_visible_child_name("wizard");
                    det();
                }
            });
        }

        {
            let c = ctx.clone();
            allow_edits_switch.connect_active_notify(move |sw| {
                if c.dropdown_syncing.get() {
                    return;
                }
                let mut cfg = load_acp_config(&c.config_dir);
                cfg.allow_openscreen_edits = sw.is_active();
                let _ = save_acp_config(&c.config_dir, &cfg);
                *c.acp_config.borrow_mut() = cfg;
            });
        }

        {
            let det = Rc::clone(&trigger_detect);
            check_again_btn.connect_clicked(move |_| det());
        }

        // Opt-in ACP Registry browser (ONLY fetched on explicit click!)
        {
            let c = ctx.clone();
            browse_registry_btn.connect_clicked(move |_| {
                if c.fetching_registry.get() {
                    return;
                }
                c.fetching_registry.set(true);
                c.browse_registry_btn.set_sensitive(false);
                c.wizard_status_label.set_visible(true);
                c.wizard_status_label.set_text(if c.is_fr() {
                    "Chargement du registre ACP…"
                } else {
                    "Fetching ACP Registry catalog…"
                });

                let (tx, rx) = mpsc::channel::<Result<Vec<RegistryAgentSpec>, String>>();
                std::thread::spawn(move || {
                    let res = fetch_registry_catalog().map_err(|e| format!("{e:#}"));
                    let _ = tx.send(res);
                });

                let c_poll = c.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(60), move || {
                    if c_poll.shutting_down.load(Ordering::SeqCst) {
                        return gtk4::glib::ControlFlow::Break;
                    }
                    match rx.try_recv() {
                        Ok(Ok(specs)) => {
                            c_poll.fetching_registry.set(false);
                            c_poll.browse_registry_btn.set_sensitive(true);
                            let count = specs.len();
                            *c_poll.registry_specs.borrow_mut() = specs;
                            c_poll.wizard_status_label.set_text(&if c_poll.is_fr() {
                                format!("{count} agents trouvés dans le registre ACP.")
                            } else {
                                format!("Loaded {count} agents from ACP Registry.")
                            });
                            rebuild_registry_list(&c_poll);
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(err)) => {
                            c_poll.fetching_registry.set(false);
                            c_poll.browse_registry_btn.set_sensitive(true);
                            c_poll.wizard_status_label.set_text(&err);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            c_poll.fetching_registry.set(false);
                            c_poll.browse_registry_btn.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            });
        }

        // Model DropDown change -> `controller.set_model` on worker thread
        {
            let c = ctx.clone();
            model_dropdown.connect_selected_notify(move |dd| {
                if c.dropdown_syncing.get() {
                    return;
                }
                let idx = dd.selected() as usize;
                let chosen = c
                    .reducer
                    .borrow()
                    .models
                    .get(idx)
                    .map(|m| m.id.clone());
                let Some(model_id) = chosen else {
                    return;
                };
                c.reducer.borrow_mut().selected_model_id = Some(model_id.clone());
                {
                    let mut cfg = load_acp_config(&c.config_dir);
                    cfg.model_id = Some(model_id.clone());
                    let _ = save_acp_config(&c.config_dir, &cfg);
                    *c.acp_config.borrow_mut() = cfg;
                }
                c.persist_active_session();
                let ctrl_arc = Arc::clone(&c.controller);
                let (tx, rx) = mpsc::channel::<Result<(), String>>();
                std::thread::spawn(move || {
                    let res = if let Ok(g) = ctrl_arc.lock() {
                        if let Some(ctrl) = g.as_ref() {
                            ctrl.set_model(&model_id).map_err(|e| format!("{e:#}"))
                        } else {
                            Ok(())
                        }
                    } else {
                        Ok(())
                    };
                    let _ = tx.send(res);
                });
                let c_p = c.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(60), move || match rx.try_recv() {
                    Ok(Ok(())) => gtk4::glib::ControlFlow::Break,
                    Ok(Err(e)) => {
                        c_p.status_label.set_visible(true);
                        c_p.status_label.set_text(&e);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                });
            });
        }

        // Mode DropDown change -> `controller.set_mode` on worker thread
        {
            let c = ctx.clone();
            mode_dropdown.connect_selected_notify(move |dd| {
                if c.dropdown_syncing.get() {
                    return;
                }
                let idx = dd.selected() as usize;
                let chosen = c
                    .reducer
                    .borrow()
                    .modes
                    .get(idx)
                    .map(|m| m.id.clone());
                let Some(mode_id) = chosen else {
                    return;
                };
                c.reducer.borrow_mut().selected_mode_id = Some(mode_id.clone());
                {
                    let mut cfg = load_acp_config(&c.config_dir);
                    cfg.mode_id = Some(mode_id.clone());
                    let _ = save_acp_config(&c.config_dir, &cfg);
                    *c.acp_config.borrow_mut() = cfg;
                }
                let ctrl_arc = Arc::clone(&c.controller);
                let (tx, rx) = mpsc::channel::<Result<(), String>>();
                std::thread::spawn(move || {
                    let res = if let Ok(g) = ctrl_arc.lock() {
                        if let Some(ctrl) = g.as_ref() {
                            ctrl.set_mode(&mode_id).map_err(|e| format!("{e:#}"))
                        } else {
                            Ok(())
                        }
                    } else {
                        Ok(())
                    };
                    let _ = tx.send(res);
                });
                let c_p = c.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(60), move || match rx.try_recv() {
                    Ok(Ok(())) => gtk4::glib::ControlFlow::Break,
                    Ok(Err(e)) => {
                        c_p.status_label.set_visible(true);
                        c_p.status_label.set_text(&e);
                        gtk4::glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                });
            });
        }

        // Undo AI button (pre-turn document snapshot in addition to per-tool Ctrl+Z!)
        {
            let c = ctx.clone();
            undo_ai_btn.connect_clicked(move |_| {
                let snap = c.reducer.borrow_mut().pop_undo_ai();
                if let Some(snap) = snap {
                    *c.doc.borrow_mut() = snap.doc_before;
                    (c.on_doc_mutated)();
                    let has_undo = !c.reducer.borrow().undo_stack.is_empty();
                    c.undo_ai_btn.set_visible(has_undo);
                    c.status_label.set_visible(true);
                    c.status_label.set_text(if c.is_fr() {
                        "Dernier tour IA annulé."
                    } else {
                        "Reverted last AI turn."
                    });
                }
            });
        }

        // Stop button -> `controller.cancel()`
        {
            let c = ctx.clone();
            stop_btn.connect_clicked(move |_| {
                if let Ok(guard) = c.controller.try_lock() {
                    if let Some(ctrl) = guard.as_ref() {
                        let _ = ctrl.cancel();
                    }
                }
                c.status_label.set_visible(true);
                c.status_label.set_text(if c.is_fr() {
                    "Annulation du tour en cours…"
                } else {
                    "Cancelling active turn…"
                });
            });
        }

        // History popover
        {
            let c = ctx.clone();
            let list_ref = history_list.clone();
            let pop_ref = history_popover.clone();
            let dd_ref = session_dropdown.clone();
            history_popover.connect_show(move |_| {
                rebuild_history_popover(&list_ref, &pop_ref, &dd_ref, &c);
            });
        }

        // New conversation button
        {
            let c = ctx.clone();
            let dd_ref = session_dropdown.clone();
            new_session_btn.connect_clicked(move |_| {
                c.disconnect_controller(false);
                {
                    let mut st = c.session_store.borrow_mut();
                    st.create_session();
                    let _ = st.save(&c.config_dir);
                }
                load_active_session_into_view(&c, &dd_ref);
                if let Some(hid) = c.configured_harness_id() {
                    if !cfg!(test) {
                        c.trigger_connect_harness(hid, false);
                    }
                }
            });
        }

        // Send message handler (Enter sends / Shift+Enter inserts newline)
        {
            let c = ctx.clone();
            let submit = Rc::new(move || {
                if c.reducer.borrow().streaming || c.connecting.get() {
                    return;
                }
                let buf = c.composer.buffer();
                let raw = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                let prompt = raw.trim().to_string();
                if prompt.is_empty() {
                    return;
                }

                // If disconnected, prompt the user to connect (or reconnect saved harness).
                if !c.is_connected() {
                    if let Some(hid) = c.configured_harness_id() {
                        c.trigger_connect_harness(hid, false);
                        c.status_label.set_visible(true);
                        c.status_label.set_text(if c.is_fr() {
                            "Connexion à l'agent ACP… renvoyez votre message une fois connecté."
                        } else {
                            "Connecting ACP harness… press Enter again once connected."
                        });
                    } else {
                        c.stack.set_visible_child_name("wizard");
                    }
                    return;
                }

                let doc_before = c.doc.borrow().clone();
                let allow_edits = c.acp_config.borrow().allow_openscreen_edits;
                let proj_ctx = build_project_context_summary(&doc_before, allow_edits);
                let resume_summary = c.pending_resume_summary.borrow_mut().take();

                let send_res = if let Ok(mut guard) = c.controller.try_lock() {
                    if let Some(ctrl) = guard.as_mut() {
                        ctrl.send_prompt(&prompt, Some(&proj_ctx), resume_summary.as_deref())
                    } else {
                        Err(anyhow::anyhow!("ACP session is not connected"))
                    }
                } else {
                    Err(anyhow::anyhow!("ACP controller busy; retry in a moment"))
                };

                match send_res {
                    Ok(()) => {
                        buf.set_text("");
                        c.reducer.borrow_mut().begin_user_turn(&prompt, doc_before);
                        c.persist_active_session();
                        c.undo_ai_btn.set_visible(true);
                        c.send_btn.set_visible(false);
                        c.stop_btn.set_visible(true);
                        c.status_label.set_visible(true);
                        c.status_label.set_text(if c.is_fr() {
                            "L'agent réfléchit…"
                        } else {
                            "Agent thinking…"
                        });
                        refresh_chat_messages(&c);
                    }
                    Err(err) => {
                        c.status_label.set_visible(true);
                        c.status_label.set_text(&format!("{err:#}"));
                    }
                }
            });

            let submit_click = Rc::clone(&submit);
            send_btn.connect_clicked(move |_| submit_click());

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

        // ---------------------------------------------------------------------
        // 50ms GTK Main-Loop Event Poller (`controller.poll_events()`)
        // ---------------------------------------------------------------------
        {
            let c_poll = ctx.clone();
            let root_weak = root.downgrade();
            gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                if c_poll.shutting_down.load(Ordering::SeqCst) || root_weak.upgrade().is_none() {
                    return gtk4::glib::ControlFlow::Break;
                }
                let events = match c_poll.controller.try_lock() {
                    Ok(guard) => match guard.as_ref() {
                        Some(ctrl) => ctrl.poll_events(),
                        None => Vec::new(),
                    },
                    Err(_) => Vec::new(),
                };
                if events.is_empty() {
                    return gtk4::glib::ControlFlow::Continue;
                }

                let fr = c_poll.is_fr();
                let mut any_rebuild = false;
                let mut any_text = false;
                let mut any_thought = false;
                let mut any_persist = false;
                let mut any_meta = false;
                let mut any_finished = false;
                {
                    let mut red = c_poll.reducer.borrow_mut();
                    for ev in events {
                        let fx = red.apply_event(ev, fr);
                        any_rebuild |= fx.needs_full_rebuild;
                        any_text |= fx.live_text_changed;
                        any_thought |= fx.live_thought_changed;
                        any_persist |= fx.persist_needed;
                        any_meta |= fx.metadata_changed;
                        any_finished |= fx.turn_finished;
                    }
                }

                if any_persist {
                    c_poll.persist_active_session();
                }
                if any_meta {
                    refresh_header_and_dropdowns(&c_poll);
                }
                if any_finished {
                    c_poll.stop_btn.set_visible(false);
                    c_poll.send_btn.set_visible(true);
                    c_poll.send_btn.set_sensitive(true);
                }

                let status_txt = c_poll.reducer.borrow().last_status.clone();
                if !status_txt.is_empty() {
                    c_poll.status_label.set_visible(true);
                    c_poll.status_label.set_text(&status_txt);
                }

                if any_rebuild || c_poll.live_widgets.borrow().is_none() {
                    refresh_chat_messages(&c_poll);
                } else if any_text || any_thought {
                    let lw = c_poll.live_widgets.borrow().clone();
                    let live_snap = c_poll.reducer.borrow().live_turn.as_ref().map(|turn| {
                        (
                            any_text.then(|| turn.assistant_text.clone()),
                            any_thought.then(|| turn.thought_text.clone()),
                        )
                    });
                    if let (Some(lw), Some((text_opt, thought_opt))) = (lw, live_snap) {
                        if let Some(assistant_text) = text_opt {
                            let markup = markdown_to_pango_markup(&assistant_text);
                            lw.assistant_label.set_markup(&markup);
                            lw.assistant_label.set_visible(!assistant_text.is_empty());
                        }
                        if let Some(thought_text) = thought_opt {
                            lw.thought_label.set_text(&thought_text);
                            lw.thought_expander
                                .set_visible(!thought_text.trim().is_empty());
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        // Auto-detect on first show & auto-connect configured harness when user opens Chat panel
        // (skipped in `cfg!(test)` so headless Xvfb unit tests never spawn external binaries).
        {
            let c_vis = ctx.clone();
            let det = Rc::clone(&trigger_detect);
            root.connect_visible_notify(move |w| {
                if !w.get_visible() || cfg!(test) {
                    return;
                }
                let needs_detect = c_vis.detection.borrow().is_none();
                if needs_detect {
                    det();
                }
                if c_vis.stack.visible_child_name().as_deref() == Some("chat")
                    && !c_vis.is_connected()
                    && !c_vis.connecting.get()
                {
                    if let Some(hid) = c_vis.configured_harness_id() {
                        c_vis.trigger_connect_harness(hid, false);
                    }
                }
            });
        }

        // Guarantee deterministic teardown when widget is destroyed.
        {
            let c_dest = ctx.clone();
            root.connect_destroy(move |_| {
                c_dest.shutting_down.store(true, Ordering::SeqCst);
                c_dest.disconnect_controller(true);
            });
        }

        // Run a fast synchronous local detection snapshot for initial Wizard population when needed.
        if initial_acp_cfg.harness_id.is_none() {
            let snap = detect_harnesses_for_app(&ctx.config_dir, has_fal_api_key(ctx.vault.as_ref()));
            *ctx.detection.borrow_mut() = Some(snap);
            rebuild_wizard_cards(&ctx);
        }

        refresh_header_and_dropdowns(&ctx);
        refresh_chat_messages(&ctx);
        apply_interactive_cursors(&root);

        let panel = Self {
            root,
            stack,
            acp_wizard_root: wizard_scroll,
            acp_model_mode_row: model_mode_row,
            acp_auth_banner_box: banner_box,
            acp_permission_box: permission_box,
            harness_pill_label,
            switch_harness_btn,
            model_dropdown,
            mode_dropdown,
            session_dropdown,
            new_session_btn,
            history_btn,
            ai_settings_btn,
            undo_ai_btn,
            check_again_btn,
            allow_edits_switch,
            browse_registry_btn,
            messages_box,
            status_label,
            composer_scroll,
            composer,
            send_btn,
            stop_btn,
            session_store,
            placeholder_label,
            ctx,
            locale_reg,
            applied_width: Cell::new(0),
        };
        let init_catalog = panel.ctx.catalog.borrow().clone();
        panel.refresh(&init_catalog);
        panel
    }

    /// Populate agent-advertised model & mode dropdown options and refresh the header controls.
    pub fn set_advertised_options(&self, models: Vec<ModelOption>, modes: Vec<ModeOption>) {
        {
            let mut red = self.ctx.reducer.borrow_mut();
            red.models = models;
            red.modes = modes;
        }
        refresh_header_and_dropdowns(&self.ctx);
    }

    /// Cleanly disconnect the active ACP child process and its ephemeral Live MCP server.
    pub fn disconnect(&self) {
        self.ctx.disconnect_controller(true);
    }

    /// Permanent teardown invoked on window destroy / app shutdown so zero orphan ACP processes remain.
    pub fn shutdown(&self) {
        self.ctx.shutting_down.store(true, Ordering::SeqCst);
        self.ctx.disconnect_controller(true);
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

    /// Conversations belong to a project: disconnect the prior project's ACP session and load the new one.
    pub fn sync_project(&self) {
        let project_id = self.ctx.doc.borrow().project.id.clone();
        if self.session_store.borrow().project_id() == project_id {
            return;
        }
        self.ctx.disconnect_controller(true);
        self.status_label.set_visible(false);
        let store = ChatSessionStore::load(&self.ctx.config_dir, &project_id);
        *self.session_store.borrow_mut() = store;
        load_active_session_into_view(&self.ctx, &self.session_dropdown);
    }

    /// Reload persisted ACP config, re-apply translations, and refresh Wizard + Chat views.
    pub fn refresh(&self, catalog: &LocaleCatalog) {
        self.locale_reg.apply(catalog);
        super::timeline::sync_locale_from_catalog(catalog);
        self.placeholder_label.set_text(
            &catalog.t_or("editor.chat.composerPlaceholder", "Describe the edit you want."),
        );
        self.send_btn
            .set_tooltip_text(Some(&catalog.t_or("editor.chat.send", "Send")));

        let latest_cfg = load_acp_config(&self.ctx.config_dir);
        let (prev_harness, prev_fal) = {
            let cur = self.ctx.acp_config.borrow();
            (cur.harness_id.clone(), cur.use_fal_with_opencode)
        };
        *self.ctx.acp_config.borrow_mut() = latest_cfg.clone();
        self.ctx.with_ui_sync(|| {
            self.allow_edits_switch
                .set_active(latest_cfg.allow_openscreen_edits);
        });

        // Refresh detection snapshot with latest `fal.ai` key state so Wizard stays in sync.
        let snap = detect_harnesses_for_app(
            &self.ctx.config_dir,
            has_fal_api_key(self.ctx.vault.as_ref()),
        );
        *self.ctx.detection.borrow_mut() = Some(snap);
        rebuild_wizard_cards(&self.ctx);
        rebuild_registry_list(&self.ctx);

        if latest_cfg.harness_id.is_none() {
            self.stack.set_visible_child_name("wizard");
        } else if prev_harness != latest_cfg.harness_id
            || (latest_cfg.harness_id.as_deref() == Some("opencode")
                && prev_fal != latest_cfg.use_fal_with_opencode)
        {
            // User changed harness/fal setting in AI Settings dialog -> reconnect cleanly when visible.
            self.ctx.disconnect_controller(false);
            self.stack.set_visible_child_name("chat");
            if self.root.get_visible() && !cfg!(test) {
                if let Some(hid) = latest_cfg.harness_id.clone() {
                    self.ctx.trigger_connect_harness(hid, false);
                }
            }
        }

        refresh_header_and_dropdowns(&self.ctx);
        refresh_chat_messages(&self.ctx);
    }
}

// =============================================================================
// Wizard Rendering Helpers
// =============================================================================

fn rebuild_wizard_cards(ctx: &AcpPanelCtx) {
    while let Some(ch) = ctx.wizard_sandbox_box.first_child() {
        ctx.wizard_sandbox_box.remove(&ch);
    }
    while let Some(ch) = ctx.wizard_cards_box.first_child() {
        ctx.wizard_cards_box.remove(&ch);
    }

    let fr = ctx.is_fr();
    let cfg = ctx.acp_config.borrow().clone();
    let snap = ctx.detection.borrow().clone();
    let Some(snap) = snap else {
        let loading = gtk4::Label::new(Some(if fr {
            "Détection des agents ACP…"
        } else {
            "Detecting ACP harnesses…"
        }));
        loading.add_css_class("caption");
        loading.add_css_class("openscreen-muted");
        ctx.wizard_cards_box.append(&loading);
        return;
    };

    // Sandbox warning banner (Flatpak / Snap)
    if let Some(warn_text) = build_sandbox_warning_text(snap.sandbox_kind, fr) {
        let sb_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        sb_card.add_css_class("openscreen-card-warn");

        let sb_hdr = gtk4::Label::new(Some(&if fr {
            format!("⚠ Confinement {}", snap.sandbox_kind.label())
        } else {
            format!("⚠ {} Sandbox Confinement", snap.sandbox_kind.label())
        }));
        sb_hdr.add_css_class("heading");
        sb_hdr.set_xalign(0.0);
        sb_hdr.set_wrap(true);

        let sb_body = gtk4::Label::new(Some(&warn_text));
        sb_body.add_css_class("caption");
        sb_body.set_xalign(0.0);
        sb_body.set_wrap(true);
        sb_body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);

        let copy_mcp_btn = gtk4::Button::with_label(if fr {
            "Copier la config Live MCP HTTP"
        } else {
            "Copy Live MCP HTTP config"
        });
        copy_mcp_btn.add_css_class("openscreen-seg-btn");
        {
            let c = ctx.clone();
            copy_mcp_btn.connect_clicked(move |_| {
                let snippet = c.live_mcp_snippet();
                if copy_text(&snippet) {
                    c.wizard_status_label.set_visible(true);
                    c.wizard_status_label.set_text(if c.is_fr() {
                        "Configuration Live MCP HTTP copiée dans le presse-papiers."
                    } else {
                        "Copied Live MCP HTTP configuration snippet to clipboard."
                    });
                }
            });
        }

        sb_card.append(&sb_hdr);
        sb_card.append(&sb_body);
        sb_card.append(&copy_mcp_btn);
        ctx.wizard_sandbox_box.append(&sb_card);
        ctx.wizard_sandbox_box.set_visible(true);
    } else {
        ctx.wizard_sandbox_box.set_visible(false);
    }

    let has_fal = snap.has_fal_key;

    for entry in &snap.harnesses {
        let vm = map_harness_entry_to_view_model(entry, snap.sandbox_kind, fr);
        let is_selected = cfg.harness_id.as_deref() == Some(vm.id.as_str());

        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        if vm.featured {
            card.add_css_class("openscreen-card-featured");
        } else if is_selected {
            card.add_css_class("openscreen-card-active");
        } else {
            card.add_css_class("openscreen-card");
        }

        // Card header: Title + (Zero Node.js) + Status badge
        let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let title_l = gtk4::Label::new(Some(&vm.label));
        title_l.add_css_class("heading");
        title_l.set_xalign(0.0);
        title_l.set_hexpand(true);
        title_l.set_wrap(true);
        hdr.append(&title_l);

        let status_badge = gtk4::Label::new(Some(&vm.badge_label));
        status_badge.add_css_class(vm.badge_css_class);
        status_badge.set_valign(gtk4::Align::Center);
        hdr.append(&status_badge);
        card.append(&hdr);

        if vm.zero_node_badge {
            let feat_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let zn_badge = gtk4::Label::new(Some(if fr {
                "Recommandé · Sans Node.js"
            } else {
                "Featured · Zero Node.js"
            }));
            zn_badge.add_css_class("openscreen-badge-ai");
            feat_row.append(&zn_badge);
            card.append(&feat_row);
        }

        let tagline_l = gtk4::Label::new(Some(&vm.tagline));
        tagline_l.add_css_class("caption");
        tagline_l.add_css_class("openscreen-muted");
        tagline_l.set_xalign(0.0);
        tagline_l.set_wrap(true);
        tagline_l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        card.append(&tagline_l);

        // Detail text (exact missing_detail, sandbox reason, or resolved binary path)
        if let Some(detail) = &vm.detail_text {
            let d_lbl = gtk4::Label::new(Some(detail));
            d_lbl.add_css_class("caption");
            d_lbl.add_css_class("openscreen-muted");
            d_lbl.set_xalign(0.0);
            d_lbl.set_wrap(true);
            d_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            d_lbl.set_selectable(true);
            card.append(&d_lbl);
        }

        if let Some(hint) = &vm.install_hint {
            let h_lbl = gtk4::Label::new(Some(hint));
            h_lbl.add_css_class("caption");
            h_lbl.add_css_class("monospace");
            h_lbl.set_xalign(0.0);
            h_lbl.set_wrap(true);
            h_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            h_lbl.set_selectable(true);
            card.append(&h_lbl);
        }

        // OpenCode 1st-class `Use my fal.ai key` switch + status indicator
        if vm.supports_fal_option {
            let fal_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let fal_lbl = gtk4::Label::new(Some(if fr {
                "Utiliser ma clé fal.ai"
            } else {
                "Use my fal.ai key"
            }));
            fal_lbl.add_css_class("caption");
            fal_lbl.set_hexpand(true);
            fal_lbl.set_xalign(0.0);

            let fal_state_badge = gtk4::Label::new(Some(match (has_fal, fr) {
                (true, true) => "Clé prête",
                (true, false) => "Key ready",
                (false, true) => "Non configurée",
                (false, false) => "Not set",
            }));
            fal_state_badge.add_css_class(if has_fal {
                "openscreen-badge-accent"
            } else {
                "openscreen-badge-muted"
            });

            let fal_sw = gtk4::Switch::new();
            fal_sw.set_valign(gtk4::Align::Center);
            fal_sw.set_active(cfg.use_fal_with_opencode);
            {
                let c = ctx.clone();
                fal_sw.connect_active_notify(move |sw| {
                    let mut next = load_acp_config(&c.config_dir);
                    next.use_fal_with_opencode = sw.is_active();
                    let _ = save_acp_config(&c.config_dir, &next);
                    *c.acp_config.borrow_mut() = next;
                });
            }

            fal_row.append(&fal_lbl);
            fal_row.append(&fal_state_badge);
            fal_row.append(&fal_sw);
            card.append(&fal_row);

            if !has_fal {
                let set_fal_btn = gtk4::Button::with_label(if fr {
                    "Configurer la clé fal.ai…"
                } else {
                    "Configure fal.ai key…"
                });
                set_fal_btn.add_css_class("flat");
                set_fal_btn.set_halign(gtk4::Align::Start);
                {
                    let open_v = Rc::clone(&ctx.on_open_voice_settings);
                    set_fal_btn.connect_clicked(move |_| open_v());
                }
                card.append(&set_fal_btn);
            }
        }

        // Custom ACP command & args inputs
        if vm.id == "custom" {
            let cmd_entry = gtk4::Entry::new();
            cmd_entry.set_placeholder_text(Some(if fr {
                "Exécutable ACP (ex. /usr/local/bin/mon-agent)"
            } else {
                "ACP executable path or command"
            }));
            if let Some(cmd) = &cfg.custom_command {
                cmd_entry.set_text(cmd);
            }

            let args_entry = gtk4::Entry::new();
            args_entry.set_placeholder_text(Some(if fr {
                "Arguments (ex. acp --stdio)"
            } else {
                "Arguments (e.g. acp --stdio)"
            }));
            if !cfg.custom_args.is_empty() {
                args_entry.set_text(&format_custom_args(&cfg.custom_args));
            }

            let save_custom_btn = gtk4::Button::with_label(if fr {
                "Enregistrer & vérifier"
            } else {
                "Save & check"
            });
            save_custom_btn.add_css_class("openscreen-seg-btn");
            {
                let c = ctx.clone();
                let ce = cmd_entry.clone();
                let ae = args_entry.clone();
                save_custom_btn.connect_clicked(move |_| {
                    let mut next = load_acp_config(&c.config_dir);
                    let cmd_txt = ce.text().trim().to_string();
                    next.custom_command = (!cmd_txt.is_empty()).then_some(cmd_txt);
                    next.custom_args = parse_custom_args(&ae.text());
                    let _ = save_acp_config(&c.config_dir, &next);
                    *c.acp_config.borrow_mut() = next;
                    let snap = detect_harnesses_for_app(
                        &c.config_dir,
                        has_fal_api_key(c.vault.as_ref()),
                    );
                    *c.detection.borrow_mut() = Some(snap);
                    c.trigger_rebuild_wizard();
                });
            }

            card.append(&cmd_entry);
            card.append(&args_entry);
            card.append(&save_custom_btn);
        }

        // Install steps (for NotInstalled)
        if vm.badge_kind == HarnessBadgeKind::NotInstalled && !vm.install_commands.is_empty() && vm.id != "custom" {
            let steps_txt = vm.install_commands.join("\n");
            let steps_lbl = gtk4::Label::new(Some(&steps_txt));
            steps_lbl.add_css_class("caption");
            steps_lbl.add_css_class("monospace");
            steps_lbl.add_css_class("openscreen-muted");
            steps_lbl.set_xalign(0.0);
            steps_lbl.set_wrap(true);
            steps_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            steps_lbl.set_selectable(true);
            card.append(&steps_lbl);
        }

        // Action row: [Connect] / [Install OpenCode] / [Copy install cmd] / [Copy MCP snippet]
        let act_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);

        if vm.can_connect {
            let connect_btn = gtk4::Button::with_label(if fr { "Connecter" } else { "Connect" });
            connect_btn.add_css_class("openscreen-export-btn");
            connect_btn.set_hexpand(true);
            {
                let c = ctx.clone();
                let hid = vm.id.clone();
                connect_btn.connect_clicked(move |_| {
                    let cfg_now = c.acp_config.borrow().clone();
                    if hid == "opencode"
                        && cfg_now.use_fal_with_opencode
                        && !has_fal_api_key(c.vault.as_ref())
                    {
                        c.wizard_status_label.set_visible(true);
                        c.wizard_status_label.set_text(if c.is_fr() {
                            "Ajoutez d'abord votre clé fal.ai (Voix & Lip-Sync), ou désactivez 'Utiliser ma clé fal.ai'."
                        } else {
                            "Save your fal.ai key in Voice & Lip-Sync first, or turn off 'Use my fal.ai key'."
                        });
                        return;
                    }
                    c.trigger_connect_harness(hid.clone(), false);
                });
            }
            act_row.append(&connect_btn);
        }

        if vm.supports_managed_install && vm.badge_kind == HarnessBadgeKind::NotInstalled {
            let install_btn = gtk4::Button::with_label(if ctx.installing_opencode.get() {
                if fr { "Installation…" } else { "Installing…" }
            } else if fr {
                "Installer OpenCode"
            } else {
                "Install OpenCode"
            });
            install_btn.add_css_class("openscreen-export-btn");
            install_btn.set_hexpand(true);
            install_btn.set_sensitive(!ctx.installing_opencode.get());
            {
                let c = ctx.clone();
                install_btn.connect_clicked(move |_| {
                    if c.installing_opencode.get() {
                        return;
                    }
                    c.installing_opencode.set(true);
                    c.wizard_status_label.set_visible(true);
                    c.wizard_status_label.set_text(if c.is_fr() {
                        "Téléchargement et vérification SHA-256 d'OpenCode…"
                    } else {
                        "Downloading and verifying OpenCode (SHA-256)…"
                    });
                    c.trigger_rebuild_wizard();

                    let dir_w = c.config_dir.clone();
                    let (tx, rx) = mpsc::channel::<Result<PathBuf, String>>();
                    std::thread::spawn(move || {
                        let res = install_managed_opencode(&dir_w).map_err(|e| format!("{e:#}"));
                        let _ = tx.send(res);
                    });

                    let c_poll = c.clone();
                    gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                        if c_poll.shutting_down.load(Ordering::SeqCst) {
                            return gtk4::glib::ControlFlow::Break;
                        }
                        match rx.try_recv() {
                            Ok(Ok(path)) => {
                                c_poll.installing_opencode.set(false);
                                {
                                    let mut next = load_acp_config(&c_poll.config_dir);
                                    next.managed_opencode_path =
                                        Some(path.to_string_lossy().into_owned());
                                    let _ = save_acp_config(&c_poll.config_dir, &next);
                                    *c_poll.acp_config.borrow_mut() = next;
                                }
                                let snap = detect_harnesses_for_app(
                                    &c_poll.config_dir,
                                    has_fal_api_key(c_poll.vault.as_ref()),
                                );
                                *c_poll.detection.borrow_mut() = Some(snap);
                                c_poll.wizard_status_label.set_visible(true);
                                c_poll.wizard_status_label.set_text(if c_poll.is_fr() {
                                    "✓ OpenCode installé et vérifié (SHA-256). Cliquez sur Connecter."
                                } else {
                                    "✓ Installed & SHA-256 verified OpenCode. Click Connect."
                                });
                                c_poll.trigger_rebuild_wizard();
                                gtk4::glib::ControlFlow::Break
                            }
                            Ok(Err(err)) => {
                                c_poll.installing_opencode.set(false);
                                c_poll.wizard_status_label.set_visible(true);
                                c_poll.wizard_status_label.set_text(&err);
                                c_poll.trigger_rebuild_wizard();
                                gtk4::glib::ControlFlow::Break
                            }
                            Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                c_poll.installing_opencode.set(false);
                                gtk4::glib::ControlFlow::Break
                            }
                        }
                    });
                });
            }
            act_row.append(&install_btn);
        }

        if let Some(cmd_copy) = vm.copyable_command.clone() {
            let copy_btn = gtk4::Button::with_label(if fr {
                "Copier la commande"
            } else {
                "Copy command"
            });
            copy_btn.add_css_class("openscreen-seg-btn");
            {
                let c = ctx.clone();
                copy_btn.connect_clicked(move |_| {
                    if copy_text(&cmd_copy) {
                        c.wizard_status_label.set_visible(true);
                        c.wizard_status_label.set_text(if c.is_fr() {
                            "Commande copiée dans le presse-papiers."
                        } else {
                            "Install command copied to clipboard."
                        });
                    }
                });
            }
            act_row.append(&copy_btn);
        }

        if vm.suggest_external_mcp_http {
            let mcp_copy_btn = gtk4::Button::with_label(if fr {
                "Copier Live MCP HTTP"
            } else {
                "Copy Live MCP HTTP"
            });
            mcp_copy_btn.add_css_class("openscreen-seg-btn");
            {
                let c = ctx.clone();
                mcp_copy_btn.connect_clicked(move |_| {
                    let snippet = c.live_mcp_snippet();
                    if copy_text(&snippet) {
                        c.wizard_status_label.set_visible(true);
                        c.wizard_status_label.set_text(if c.is_fr() {
                            "Configuration Live MCP HTTP copiée."
                        } else {
                            "Copied Live MCP HTTP snippet."
                        });
                    }
                });
            }
            act_row.append(&mcp_copy_btn);
        }

        if act_row.first_child().is_some() {
            card.append(&act_row);
        }
        ctx.wizard_cards_box.append(&card);
    }

    apply_interactive_cursors(&ctx.wizard_sandbox_box);
    apply_interactive_cursors(&ctx.wizard_cards_box);
}

fn rebuild_registry_list(ctx: &AcpPanelCtx) {
    while let Some(ch) = ctx.wizard_registry_box.first_child() {
        ctx.wizard_registry_box.remove(&ch);
    }
    let specs = ctx.registry_specs.borrow().clone();
    if specs.is_empty() {
        ctx.wizard_registry_box.set_visible(false);
        return;
    }
    let fr = ctx.is_fr();
    let hdr = gtk4::Label::new(Some(if fr {
        "Catalogue ACP Registry"
    } else {
        "ACP Registry Agents"
    }));
    hdr.add_css_class("heading");
    hdr.set_xalign(0.0);
    ctx.wizard_registry_box.append(&hdr);

    for spec in specs.iter().take(24) {
        let row_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        row_card.add_css_class("openscreen-card");

        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let name_lbl = gtk4::Label::new(Some(&match &spec.version {
            Some(v) => format!("{} ({v})", spec.name),
            None => spec.name.clone(),
        }));
        name_lbl.add_css_class("heading");
        name_lbl.set_hexpand(true);
        name_lbl.set_xalign(0.0);
        name_lbl.set_wrap(true);
        let dist_badge = gtk4::Label::new(Some(&spec.distribution_kind));
        dist_badge.add_css_class("openscreen-badge-muted");
        top.append(&name_lbl);
        top.append(&dist_badge);
        row_card.append(&top);

        if let Some(desc) = &spec.description {
            let d = gtk4::Label::new(Some(desc));
            d.add_css_class("caption");
            d.add_css_class("openscreen-muted");
            d.set_xalign(0.0);
            d.set_wrap(true);
            d.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            row_card.append(&d);
        }

        let cmd_preview = format!("{} {}", spec.command, format_custom_args(&spec.args));
        let cmd_lbl = gtk4::Label::new(Some(cmd_preview.trim()));
        cmd_lbl.add_css_class("caption");
        cmd_lbl.add_css_class("monospace");
        cmd_lbl.add_css_class("openscreen-muted");
        cmd_lbl.set_xalign(0.0);
        cmd_lbl.set_wrap(true);
        row_card.append(&cmd_lbl);

        let use_btn = gtk4::Button::with_label(if fr {
            "Utiliser comme agent personnalisé"
        } else {
            "Use as Custom ACP"
        });
        use_btn.add_css_class("openscreen-seg-btn");
        {
            let c = ctx.clone();
            let cmd_c = spec.command.clone();
            let args_c = spec.args.clone();
            let spec_name = spec.name.clone();
            use_btn.connect_clicked(move |_| {
                let mut next = load_acp_config(&c.config_dir);
                next.custom_command = Some(cmd_c.clone());
                next.custom_args = args_c.clone();
                let _ = save_acp_config(&c.config_dir, &next);
                *c.acp_config.borrow_mut() = next;
                let snap =
                    detect_harnesses_for_app(&c.config_dir, has_fal_api_key(c.vault.as_ref()));
                *c.detection.borrow_mut() = Some(snap);
                c.wizard_status_label.set_visible(true);
                c.wizard_status_label.set_text(&if c.is_fr() {
                    format!("{spec_name} configuré dans Custom ACP.")
                } else {
                    format!("Configured {spec_name} in Custom ACP.")
                });
                c.trigger_rebuild_wizard();
            });
        }
        row_card.append(&use_btn);
        ctx.wizard_registry_box.append(&row_card);
    }

    ctx.wizard_registry_box.set_visible(true);
    apply_interactive_cursors(&ctx.wizard_registry_box);
}

// =============================================================================
// Active Chat View Rendering Helpers
// =============================================================================

fn refresh_header_and_dropdowns(ctx: &AcpPanelCtx) {
    let fr = ctx.is_fr();
    let cfg = ctx.acp_config.borrow().clone();
    let (
        connected_agent_name,
        has_undo,
        model_labels,
        selected_model_idx,
        mode_labels,
        selected_mode_idx,
    ) = {
        let red = ctx.reducer.borrow();
        let model_labels: Vec<String> = red.models.iter().map(|m| m.name.clone()).collect();
        let selected_model_idx = red
            .selected_model_id
            .as_deref()
            .and_then(|id| red.models.iter().position(|m| m.id == id))
            .unwrap_or(0) as u32;
        let mode_labels: Vec<String> = red.modes.iter().map(|m| m.name.clone()).collect();
        let selected_mode_idx = red
            .selected_mode_id
            .as_deref()
            .and_then(|id| red.modes.iter().position(|m| m.id == id))
            .unwrap_or(0) as u32;
        (
            red.connected_agent_name.clone(),
            !red.undo_stack.is_empty(),
            model_labels,
            selected_model_idx,
            mode_labels,
            selected_mode_idx,
        )
    };
    let connected = ctx.is_connected();

    let pill_text = if ctx.connecting.get() {
        let name = cfg
            .harness_id
            .as_deref()
            .map(harness_display_label)
            .unwrap_or_else(|| "ACP".to_string());
        if fr {
            format!("● Connexion {name}…")
        } else {
            format!("● Connecting {name}…")
        }
    } else if connected {
        let name = connected_agent_name
            .or_else(|| cfg.harness_id.as_deref().map(harness_display_label))
            .unwrap_or_else(|| "ACP".to_string());
        format!("● {name}")
    } else if let Some(hid) = cfg.harness_id.as_deref() {
        format!("○ {}", harness_display_label(hid))
    } else if fr {
        "ACP · Config".to_string()
    } else {
        "ACP · Setup".to_string()
    };

    ctx.harness_pill_label.set_text(&pill_text);
    ctx.harness_pill_label
        .remove_css_class("openscreen-badge-accent");
    ctx.harness_pill_label
        .remove_css_class("openscreen-badge-warn");
    ctx.harness_pill_label
        .remove_css_class("openscreen-badge-muted");
    ctx.harness_pill_label.add_css_class(if connected {
        "openscreen-badge-accent"
    } else if ctx.connecting.get() {
        "openscreen-badge-warn"
    } else {
        "openscreen-badge-muted"
    });

    ctx.undo_ai_btn.set_visible(has_undo);

    // Populate Model & Mode dropdowns only when advertised by the ACP agent.
    ctx.with_ui_sync(|| {
        let has_models = !model_labels.is_empty();
        if has_models {
            let labels: Vec<&str> = model_labels.iter().map(String::as_str).collect();
            ctx.model_dropdown
                .set_model(Some(&gtk4::StringList::new(&labels)));
            ctx.model_dropdown.set_selected(selected_model_idx);
        }
        ctx.model_dropdown.set_visible(has_models);

        let has_modes = !mode_labels.is_empty();
        if has_modes {
            let labels: Vec<&str> = mode_labels.iter().map(String::as_str).collect();
            ctx.mode_dropdown
                .set_model(Some(&gtk4::StringList::new(&labels)));
            ctx.mode_dropdown.set_selected(selected_mode_idx);
        }
        ctx.mode_dropdown.set_visible(has_modes);
        ctx.model_mode_row.set_visible(has_models || has_modes);
    });
}

fn refresh_auth_banner(ctx: &AcpPanelCtx) {
    while let Some(ch) = ctx.banner_box.first_child() {
        ctx.banner_box.remove(&ch);
    }
    let banner = ctx.reducer.borrow().active_banner.clone();
    let Some(banner) = banner else {
        ctx.banner_box.set_visible(false);
        return;
    };
    let fr = ctx.is_fr();

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    card.add_css_class("openscreen-card-warn");

    let title_l = gtk4::Label::new(Some(&banner.title));
    title_l.add_css_class("heading");
    title_l.set_xalign(0.0);
    title_l.set_wrap(true);
    card.append(&title_l);

    let msg_l = gtk4::Label::new(Some(&banner.message));
    msg_l.add_css_class("caption");
    msg_l.set_xalign(0.0);
    msg_l.set_wrap(true);
    msg_l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    msg_l.set_selectable(true);
    card.append(&msg_l);

    if let Some(rem) = &banner.remediation {
        let rem_l = gtk4::Label::new(Some(rem));
        rem_l.add_css_class("caption");
        rem_l.add_css_class("openscreen-muted");
        rem_l.set_xalign(0.0);
        rem_l.set_wrap(true);
        rem_l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        card.append(&rem_l);
    }

    if let Some(login_cmd) = banner.login_command.clone() {
        let cmd_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let cmd_l = gtk4::Label::new(Some(&login_cmd));
        cmd_l.add_css_class("caption");
        cmd_l.add_css_class("monospace");
        cmd_l.set_hexpand(true);
        cmd_l.set_xalign(0.0);
        cmd_l.set_selectable(true);

        let copy_cmd_btn = gtk4::Button::with_label(if fr { "Copier" } else { "Copy" });
        copy_cmd_btn.add_css_class("openscreen-seg-btn");
        {
            let c = ctx.clone();
            copy_cmd_btn.connect_clicked(move |_| {
                if copy_text(&login_cmd) {
                    c.status_label.set_visible(true);
                    c.status_label.set_text(if c.is_fr() {
                        "Commande de connexion copiée."
                    } else {
                        "Login command copied to clipboard."
                    });
                }
            });
        }
        cmd_row.append(&cmd_l);
        cmd_row.append(&copy_cmd_btn);
        card.append(&cmd_row);
    }

    let btns_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    if banner.suggest_fal_fallback {
        let fal_btn = gtk4::Button::with_label(if fr {
            "Basculer sur OpenCode + fal.ai"
        } else {
            "Switch to OpenCode + fal.ai"
        });
        fal_btn.add_css_class("openscreen-export-btn");
        fal_btn.set_hexpand(true);
        {
            let c = ctx.clone();
            fal_btn.connect_clicked(move |_| {
                let mut cfg = load_acp_config(&c.config_dir);
                cfg.harness_id = Some("opencode".to_string());
                cfg.use_fal_with_opencode = true;
                let _ = save_acp_config(&c.config_dir, &cfg);
                *c.acp_config.borrow_mut() = cfg;

                let has_fal = has_fal_api_key(c.vault.as_ref());
                let snap = detect_harnesses_for_app(&c.config_dir, has_fal);
                let oc_ready = snap
                    .harnesses
                    .iter()
                    .find(|h| h.id == "opencode")
                    .is_some_and(|h| {
                        matches!(
                            h.status,
                            openscreen_acp::HarnessDetectionStatus::Ready { .. }
                        )
                    });
                *c.detection.borrow_mut() = Some(snap);

                if oc_ready && has_fal {
                    c.trigger_connect_harness("opencode".to_string(), true);
                } else {
                    c.stack.set_visible_child_name("wizard");
                    c.wizard_status_label.set_visible(true);
                    c.wizard_status_label.set_text(if !oc_ready {
                        if c.is_fr() {
                            "Cliquez sur 'Installer OpenCode' puis Connecter."
                        } else {
                            "Click 'Install OpenCode' below, then Connect."
                        }
                    } else if c.is_fr() {
                        "Ajoutez votre clé fal.ai (Voix & Lip-Sync) pour utiliser OpenCode + fal.ai."
                    } else {
                        "Add your fal.ai key in Voice & Lip-Sync to connect OpenCode + fal.ai."
                    });
                    rebuild_wizard_cards(&c);
                }
            });
        }
        btns_row.append(&fal_btn);
    }

    let wizard_btn = gtk4::Button::with_label(if fr { "Assistant" } else { "Wizard" });
    wizard_btn.add_css_class("openscreen-seg-btn");
    {
        let c = ctx.clone();
        wizard_btn.connect_clicked(move |_| {
            let snap = detect_harnesses_for_app(&c.config_dir, has_fal_api_key(c.vault.as_ref()));
            *c.detection.borrow_mut() = Some(snap);
            rebuild_wizard_cards(&c);
            c.stack.set_visible_child_name("wizard");
        });
    }
    btns_row.append(&wizard_btn);
    card.append(&btns_row);

    ctx.banner_box.append(&card);
    ctx.banner_box.set_visible(true);
    apply_interactive_cursors(&ctx.banner_box);
}

#[allow(clippy::too_many_arguments)]
fn render_tool_status_row(
    title: &str,
    name: &str,
    scope: PermissionScope,
    status: &str,
    args_summary: Option<&str>,
    result_summary: Option<&str>,
    is_error: bool,
    fr: bool,
) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    row.add_css_class(if is_error {
        "openscreen-card-danger"
    } else if matches!(scope, PermissionScope::OpenScreenPaidMedia) {
        "openscreen-card-warn"
    } else {
        "openscreen-card-ai"
    });

    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let glyph = if is_error {
        "✗"
    } else if status.eq_ignore_ascii_case("running") || status.eq_ignore_ascii_case("in_progress") {
        "◐"
    } else {
        "✓"
    };
    let ttl = gtk4::Label::new(Some(&format!("{glyph} {title}")));
    ttl.add_css_class("caption-heading");
    ttl.set_xalign(0.0);
    ttl.set_hexpand(true);
    ttl.set_wrap(true);

    let pres = classify_permission_presentation(scope, fr);
    let scope_badge = gtk4::Label::new(Some(&pres.badge_text));
    scope_badge.add_css_class(pres.badge_css_class);
    scope_badge.set_valign(gtk4::Align::Center);

    top.append(&ttl);
    top.append(&scope_badge);
    row.append(&top);

    let sub_text = if let Some(res) = result_summary.filter(|s| !s.trim().is_empty()) {
        format!("{name} · {status} — {res}")
    } else if let Some(args) = args_summary.filter(|s| !s.trim().is_empty()) {
        format!("{name}({args}) · {status}")
    } else {
        format!("{name} · {status}")
    };
    let sub = gtk4::Label::new(Some(&sub_text));
    sub.add_css_class("caption");
    sub.add_css_class("monospace");
    sub.add_css_class("openscreen-muted");
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    row.append(&sub);

    row
}

fn refresh_chat_messages(ctx: &AcpPanelCtx) {
    refresh_auth_banner(ctx);
    while let Some(child) = ctx.messages_box.first_child() {
        ctx.messages_box.remove(&child);
    }
    while let Some(child) = ctx.permission_box.first_child() {
        ctx.permission_box.remove(&child);
    }
    *ctx.live_widgets.borrow_mut() = None;

    let catalog = ctx.catalog.borrow().clone();
    let fr = catalog.locale.starts_with("fr");
    let user_lbl = catalog.t_or("editor.chat.authorUser", "You");
    let copy_tip = catalog.t_or("editor.chat.copyMessage", "Copy message");
    let copied_msg = catalog.t_or("editor.chat.copiedToClipboard", "Copied to clipboard");
    let rewind_tip = catalog.t_or("editor.chat.rewindToMessage", "Rewind to this message");
    let thinking_lbl = if fr { "Réflexion…" } else { "Thinking…" };

    let (entries, live_turn, pending_perms, agent_name) = {
        let red = ctx.reducer.borrow();
        (
            red.entries.clone(),
            red.live_turn.clone(),
            red.pending_permissions.clone(),
            red.connected_agent_name
                .clone()
                .or_else(|| {
                    ctx.acp_config
                        .borrow()
                        .harness_id
                        .as_deref()
                        .map(harness_display_label)
                })
                .unwrap_or_else(|| "ACP Agent".to_string()),
        )
    };

    // Show quick Reconnect bar if configured harness is currently disconnected.
    if !ctx.is_connected() && !ctx.connecting.get() {
        if let Some(hid) = ctx.configured_harness_id() {
            let reconn_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            reconn_card.add_css_class("openscreen-card");
            let info = gtk4::Label::new(Some(&if fr {
                format!("{} prêt à se connecter", harness_display_label(&hid))
            } else {
                format!("{} ready to connect", harness_display_label(&hid))
            }));
            info.add_css_class("caption");
            info.set_hexpand(true);
            info.set_xalign(0.0);
            info.set_wrap(true);
            let btn = gtk4::Button::with_label(if fr { "Connecter" } else { "Connect" });
            btn.add_css_class("openscreen-export-btn");
            {
                let c = ctx.clone();
                btn.connect_clicked(move |_| {
                    c.trigger_connect_harness(hid.clone(), false);
                });
            }
            reconn_card.append(&info);
            reconn_card.append(&btn);
            ctx.messages_box.append(&reconn_card);
        }
    }

    if entries.is_empty() && live_turn.is_none() && pending_perms.is_empty() {
        let empty = gtk4::Label::new(Some(&catalog.t_or(
            "editor.chat.emptyState",
            if fr {
                "Aucun message. Demandez à l'agent ACP de couper les silences, ajouter des zooms ou éditer votre vidéo."
            } else {
                "No messages yet. Ask your ACP agent to cut silences, add zooms, or edit this project via Live MCP."
            },
        )));
        empty.add_css_class("openscreen-muted");
        empty.set_wrap(true);
        empty.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        empty.set_justify(gtk4::Justification::Center);
        empty.set_margin_top(16);
        ctx.messages_box.append(&empty);
    }

    // 1. Render persisted conversation entries
    for (idx, entry) in entries.iter().enumerate() {
        match entry {
            PersistedChatEntry::Text { role, text, .. } => {
                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                card.add_css_class("openscreen-card");

                let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
                let author = gtk4::Label::new(Some(match role {
                    ChatRole::User => user_lbl.as_str(),
                    ChatRole::Assistant => agent_name.as_str(),
                    ChatRole::Tool => "Tool",
                    ChatRole::System => "System",
                }));
                author.add_css_class("caption-heading");
                author.set_xalign(0.0);
                author.set_hexpand(true);
                hdr.append(&author);

                if !text.is_empty() {
                    let copy_btn = gtk4::Button::new();
                    copy_btn.add_css_class("flat");
                    copy_btn.set_child(Some(&lucide_image(
                        VectorIcon::FileText,
                        13,
                        "#8b95a3",
                        "edit-copy-symbolic",
                    )));
                    copy_btn.set_tooltip_text(Some(&copy_tip));
                    let copy_t = text.clone();
                    let st_ref = ctx.status_label.clone();
                    let copied_s = copied_msg.clone();
                    copy_btn.connect_clicked(move |b| {
                        b.clipboard().set_text(&copy_t);
                        st_ref.set_visible(true);
                        st_ref.set_text(&copied_s);
                    });
                    hdr.append(&copy_btn);
                }

                if *role == ChatRole::User {
                    let rewind_btn = gtk4::Button::new();
                    rewind_btn.add_css_class("flat");
                    rewind_btn.set_child(Some(&lucide_image(
                        VectorIcon::RotateCcw,
                        13,
                        "#8b95a3",
                        "edit-undo-symbolic",
                    )));
                    rewind_btn.set_tooltip_text(Some(&rewind_tip));
                    let c_rw = ctx.clone();
                    let target_idx = idx;
                    let confirm = gtk4::AlertDialog::builder()
                        .message(catalog.t_or("editor.chat.rewindConfirmTitle", "Rewind here?"))
                        .detail(catalog.t_or(
                            "editor.chat.rewindConfirmBody",
                            "This restores the conversation and project snapshot from before this message.",
                        ))
                        .buttons([
                            catalog.t_or("common.actions.cancel", "Cancel"),
                            catalog.t_or("editor.chat.rewindConfirm", "Rewind"),
                        ])
                        .cancel_button(0)
                        .default_button(0)
                        .build();
                    rewind_btn.connect_clicked(move |btn| {
                        let owner = btn.root().and_downcast::<gtk4::Window>();
                        let c_inner = c_rw.clone();
                        confirm.choose(
                            owner.as_ref(),
                            gtk4::gio::Cancellable::NONE,
                            move |choice| {
                                if choice != Ok(1) {
                                    return;
                                }
                                if let Ok(g) = c_inner.controller.try_lock() {
                                    if let Some(ctrl) = g.as_ref() {
                                        let _ = ctrl.cancel();
                                    }
                                }
                                let outcome =
                                    c_inner.reducer.borrow_mut().rewind_to_user_entry(target_idx);
                                if let Some((prompt_restore, rollback_doc)) = outcome {
                                    if let Some(prev_doc) = rollback_doc {
                                        *c_inner.doc.borrow_mut() = prev_doc;
                                        (c_inner.on_doc_mutated)();
                                    }
                                    c_inner.composer.buffer().set_text(&prompt_restore);
                                    c_inner.persist_active_session();
                                    c_inner.status_label.set_visible(true);
                                    c_inner.status_label.set_text(if c_inner.is_fr() {
                                        "Revenu avant ce message."
                                    } else {
                                        "Rewound to before this message."
                                    });
                                    refresh_header_and_dropdowns(&c_inner);
                                    refresh_chat_messages(&c_inner);
                                }
                            },
                        );
                    });
                    hdr.append(&rewind_btn);
                }

                card.append(&hdr);

                if !text.is_empty() {
                    let body = gtk4::Label::new(None);
                    body.set_wrap(true);
                    body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                    body.set_xalign(0.0);
                    body.set_selectable(true);
                    let markup = markdown_to_pango_markup(text);
                    body.set_markup(&markup);
                    configure_widget_pango_locale(&body, &catalog);
                    card.append(&body);
                }

                ctx.messages_box.append(&card);
            }
            PersistedChatEntry::Thinking { summary, collapsed } => {
                let think_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                think_card.add_css_class("openscreen-card-ai");
                let exp = gtk4::Expander::new(Some(thinking_lbl));
                exp.set_expanded(!*collapsed);
                let l = gtk4::Label::new(Some(summary));
                l.add_css_class("caption");
                l.add_css_class("openscreen-muted");
                l.set_xalign(0.0);
                l.set_wrap(true);
                l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                l.set_margin_top(4);
                l.set_margin_start(6);
                exp.set_child(Some(&l));
                think_card.append(&exp);
                ctx.messages_box.append(&think_card);
            }
            PersistedChatEntry::ToolCall {
                name,
                title,
                scope,
                status,
                args_summary,
                result_summary,
                is_error,
                ..
            } => {
                let row = render_tool_status_row(
                    title,
                    name,
                    *scope,
                    status,
                    args_summary.as_deref(),
                    result_summary.as_deref(),
                    *is_error,
                    fr,
                );
                ctx.messages_box.append(&row);
            }
        }
    }

    // 2. Render live streaming turn (Thinking expander + Plan checklist + Tool rows + Streamed Text)
    if let Some(turn) = live_turn {
        let live_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        live_card.add_css_class("openscreen-card");

        let live_hdr = gtk4::Label::new(Some(&if fr {
            format!("{agent_name} · En cours…")
        } else {
            format!("{agent_name} · Streaming…")
        }));
        live_hdr.add_css_class("caption-heading");
        live_hdr.set_xalign(0.0);
        live_card.append(&live_hdr);

        // Collapsible ThoughtDelta expander
        let thought_expander = gtk4::Expander::new(Some(thinking_lbl));
        thought_expander.set_expanded(false);
        thought_expander.set_visible(!turn.thought_text.trim().is_empty());
        let thought_label = gtk4::Label::new(Some(&turn.thought_text));
        thought_label.add_css_class("caption");
        thought_label.add_css_class("openscreen-muted");
        thought_label.set_xalign(0.0);
        thought_label.set_wrap(true);
        thought_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        thought_label.set_margin_top(4);
        thought_label.set_margin_start(6);
        thought_expander.set_child(Some(&thought_label));
        live_card.append(&thought_expander);

        // Compact Plan checklist when emitted by agent
        if !turn.plan.is_empty() {
            let plan_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
            plan_box.add_css_class("openscreen-plan-box");
            let plan_hdr = gtk4::Label::new(Some("Plan"));
            plan_hdr.add_css_class("caption-heading");
            plan_hdr.set_xalign(0.0);
            plan_box.append(&plan_hdr);
            for item in &turn.plan {
                let mark = match item.status.to_ascii_lowercase().as_str() {
                    "completed" | "done" => "✓",
                    "in_progress" | "running" => "◐",
                    "failed" | "cancelled" => "✗",
                    _ => "○",
                };
                let pl = gtk4::Label::new(Some(&format!("{mark} {}", item.content)));
                pl.add_css_class("caption");
                pl.set_xalign(0.0);
                pl.set_wrap(true);
                pl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                plan_box.append(&pl);
            }
            live_card.append(&plan_box);
        }

        // Live ToolCallStart / ToolCallUpdate rows
        for tc in &turn.tool_calls {
            let row = render_tool_status_row(
                &tc.title,
                &tc.name,
                tc.scope,
                &tc.status,
                tc.args_summary.as_deref(),
                tc.result_summary.as_deref(),
                tc.is_error,
                fr,
            );
            live_card.append(&row);
        }

        // Streamed TextDelta assistant output
        let assistant_label = gtk4::Label::new(None);
        assistant_label.set_wrap(true);
        assistant_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        assistant_label.set_xalign(0.0);
        assistant_label.set_selectable(true);
        if !turn.assistant_text.is_empty() {
            let markup = markdown_to_pango_markup(&turn.assistant_text);
            assistant_label.set_markup(&markup);
        } else {
            assistant_label.set_text(thinking_lbl);
        }
        configure_widget_pango_locale(&assistant_label, &catalog);
        live_card.append(&assistant_label);

        *ctx.live_widgets.borrow_mut() = Some(LiveWidgets {
            assistant_label,
            thought_expander,
            thought_label,
        });
        ctx.messages_box.append(&live_card);
    }

    // 3. Render interactive Permission Request cards (OpenScreen MCP vs Paid fal.ai vs External Local)
    for perm in pending_perms {
        let pres = classify_permission_presentation(perm.scope, fr);
        let p_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        p_card.add_css_class(pres.card_css_class);

        let p_top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let p_title = gtk4::Label::new(Some(&perm.title));
        p_title.add_css_class("heading");
        p_title.set_xalign(0.0);
        p_title.set_hexpand(true);
        p_title.set_wrap(true);
        let p_badge = gtk4::Label::new(Some(&pres.badge_text));
        p_badge.add_css_class(pres.badge_css_class);
        p_badge.set_valign(gtk4::Align::Center);
        p_top.append(&p_title);
        p_top.append(&p_badge);
        p_card.append(&p_top);

        let tool_lbl = gtk4::Label::new(Some(&perm.tool_name));
        tool_lbl.add_css_class("caption");
        tool_lbl.add_css_class("monospace");
        tool_lbl.add_css_class("openscreen-muted");
        tool_lbl.set_xalign(0.0);
        tool_lbl.set_wrap(true);
        p_card.append(&tool_lbl);

        if let Some(warn) = &pres.warning_text {
            let w_lbl = gtk4::Label::new(Some(warn));
            w_lbl.add_css_class("caption");
            w_lbl.set_xalign(0.0);
            w_lbl.set_wrap(true);
            w_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            p_card.append(&w_lbl);
        }

        if let Some(desc) = &perm.description {
            let d_lbl = gtk4::Label::new(Some(desc));
            d_lbl.add_css_class("caption");
            d_lbl.add_css_class("monospace");
            d_lbl.add_css_class("openscreen-muted");
            d_lbl.set_xalign(0.0);
            d_lbl.set_wrap(true);
            d_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            p_card.append(&d_lbl);
        }

        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let allow_opt = perm
            .options
            .iter()
            .find(|o| o.kind.is_allow())
            .map(|o| (o.option_id.clone(), o.name.clone()));
        let deny_opt = perm
            .options
            .iter()
            .find(|o| o.kind.is_reject())
            .map(|o| (o.option_id.clone(), o.name.clone()));

        let allow_btn = gtk4::Button::with_label(
            allow_opt
                .as_ref()
                .map(|(_, n)| n.as_str())
                .unwrap_or(if fr { "Autoriser" } else { "Allow" }),
        );
        allow_btn.add_css_class(if pres.is_external_local {
            "openscreen-seg-btn"
        } else {
            "openscreen-export-btn"
        });
        allow_btn.set_hexpand(true);
        {
            let c = ctx.clone();
            let req_id = perm.request_id.clone();
            let opt_id = allow_opt.map(|(id, _)| id);
            allow_btn.connect_clicked(move |_| {
                let res = if let Ok(g) = c.controller.try_lock() {
                    if let Some(ctrl) = g.as_ref() {
                        ctrl.respond_permission(&req_id, opt_id.as_deref(), true)
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                };
                if let Err(err) = res {
                    c.status_label.set_visible(true);
                    c.status_label.set_text(&format!("{err:#}"));
                }
                c.reducer.borrow_mut().resolve_permission(&req_id);
                refresh_chat_messages(&c);
            });
        }

        let deny_btn = gtk4::Button::with_label(
            deny_opt
                .as_ref()
                .map(|(_, n)| n.as_str())
                .unwrap_or(if fr { "Refuser" } else { "Deny" }),
        );
        deny_btn.add_css_class("openscreen-danger-btn");
        deny_btn.set_hexpand(true);
        {
            let c = ctx.clone();
            let req_id = perm.request_id.clone();
            let opt_id = deny_opt.map(|(id, _)| id);
            deny_btn.connect_clicked(move |_| {
                let res = if let Ok(g) = c.controller.try_lock() {
                    if let Some(ctrl) = g.as_ref() {
                        ctrl.respond_permission(&req_id, opt_id.as_deref(), false)
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                };
                if let Err(err) = res {
                    c.status_label.set_visible(true);
                    c.status_label.set_text(&format!("{err:#}"));
                }
                c.reducer.borrow_mut().resolve_permission(&req_id);
                refresh_chat_messages(&c);
            });
        }

        btn_row.append(&allow_btn);
        btn_row.append(&deny_btn);
        p_card.append(&btn_row);
        ctx.permission_box.append(&p_card);
    }

    ctx.permission_box
        .set_visible(ctx.permission_box.first_child().is_some());
    apply_interactive_cursors(&ctx.permission_box);
    apply_interactive_cursors(&ctx.messages_box);
}

fn load_active_session_into_view(ctx: &AcpPanelCtx, dropdown: &gtk4::DropDown) {
    let (titles, active_idx, active_rec) = {
        let st = ctx.session_store.borrow();
        let titles: Vec<String> = st.sessions.iter().map(|s| s.title.clone()).collect();
        let active = st.sessions.iter().position(|s| s.id == st.active_session_id);
        (titles, active.unwrap_or(0), st.active_session().clone())
    };
    let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
    dropdown.set_model(Some(&gtk4::StringList::new(&refs)));
    dropdown.set_selected(active_idx as u32);
    ctx.reducer.borrow_mut().load_from_session(&active_rec);
    refresh_header_and_dropdowns(ctx);
    refresh_chat_messages(ctx);
}

fn rebuild_history_popover(
    list_ref: &gtk4::Box,
    pop_ref: &gtk4::Popover,
    dd_ref: &gtk4::DropDown,
    ctx: &AcpPanelCtx,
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
        .map(|s| {
            let cnt = if !s.ui_entries.is_empty() {
                s.ui_entries.len()
            } else {
                s.messages.len()
            };
            (s.id.clone(), s.title.clone(), cnt)
        })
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
            let dd_c = dd_ref.clone();
            let sid_c = sid.clone();
            select_btn.connect_clicked(move |_| {
                ctx_c.disconnect_controller(false);
                {
                    let mut s = ctx_c.session_store.borrow_mut();
                    s.select_session(&sid_c);
                }
                load_active_session_into_view(&ctx_c, &dd_c);
                pop_c.popdown();
                if let Some(hid) = ctx_c.configured_harness_id() {
                    if !cfg!(test) {
                        ctx_c.trigger_connect_harness(hid, false);
                    }
                }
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
            let cat_d = cat.clone();
            let title_d = title.clone();
            del_btn.connect_clicked(move |_| {
                let confirm = gtk4::AlertDialog::builder()
                    .message(cat_d.t_with("editor.chat.confirmDeleteConversation", &[("title", &title_d)]))
                    .buttons([
                        cat_d.t_or("common.actions.cancel", "Cancel"),
                        cat_d.t_or("editor.chat.deleteConversation", "Delete conversation"),
                    ])
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                let owner = ctx_d.messages_box.root().and_downcast::<gtk4::Window>();
                pop_d.popdown();
                let (c, list, pop, dropdown, id) = (
                    ctx_d.clone(),
                    list_d.clone(),
                    pop_d.clone(),
                    dd_d.clone(),
                    sid_d.clone(),
                );
                confirm.choose(owner.as_ref(), gtk4::gio::Cancellable::NONE, move |choice| {
                    if choice != Ok(1) {
                        return;
                    }
                    c.disconnect_controller(false);
                    {
                        let mut st = c.session_store.borrow_mut();
                        st.delete_session(&id);
                        let _ = st.save(&c.config_dir);
                    }
                    load_active_session_into_view(&c, &dropdown);
                    rebuild_history_popover(&list, &pop, &dropdown, &c);
                });
            });
        }

        row.append(&select_btn);
        row.append(&del_btn);
        list_ref.append(&row);
    }
    apply_interactive_cursors(list_ref);
}
