//! `ChatStripPanel`: Markdown-rendered conversation feed (via Pango markup),
//! context token budget bar, manual compaction, and live `openscreen_core::ai_http::HttpsSseTransport`
//! + `run_agent_loop` backed by `LinuxSecretServiceStore`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk4::prelude::*;
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, AgentRunResult, ChatMessage,
    ChatRole, DEFAULT_BUDGET_TOKENS, PROVIDER_DEFINITIONS,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::{next_unique_id, now_iso8601};

use crate::ai_client::{resolve_provider_auth, run_live_https_agent_turn};
use crate::i18n::{configure_widget_pango_locale, LocaleCatalog};
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::ui_state::markdown_to_pango_markup;

enum ChatWorkerEvent {
    Done(anyhow::Result<AgentRunResult>),
}

pub struct ChatStripPanelWidget {
    pub root: gtk4::Box,
    pub messages_box: gtk4::Box,
    pub budget_bar: gtk4::ProgressBar,
    pub budget_label: gtk4::Label,
    pub status_label: gtk4::Label,
    pub provider_dropdown: gtk4::DropDown,
    pub composer: gtk4::Entry,
    pub send_btn: gtk4::Button,
    pub compact_btn: gtk4::Button,
    pub messages: Rc<RefCell<Vec<ChatMessage>>>,
}

impl ChatStripPanelWidget {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        catalog: Rc<RefCell<LocaleCatalog>>,
        vault: Rc<LinuxSecretServiceStore>,
        prefs: Rc<RefCell<LinuxPreferencesBundle>>,
        on_push_undo: Rc<dyn Fn()>,
        on_doc_mutated: Rc<dyn Fn()>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.add_css_class("openscreen-panel");
        root.set_width_request(320);
        root.set_margin_start(8);
        root.set_margin_top(8);
        root.set_margin_bottom(8);
        root.set_margin_end(4);

        // Top controls: provider + compact button
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        header.set_margin_top(10);
        header.set_margin_start(10);
        header.set_margin_end(10);

        let provider_labels: Vec<&str> = PROVIDER_DEFINITIONS.iter().map(|p| p.label).collect();
        let provider_dropdown = gtk4::DropDown::from_strings(&provider_labels);
        provider_dropdown.set_hexpand(true);

        let compact_btn = gtk4::Button::with_label(&catalog.borrow().t("editor.chat.compactContext"));
        header.append(&provider_dropdown);
        header.append(&compact_btn);
        root.append(&header);

        // Context budget bar
        let budget_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        budget_box.set_margin_start(10);
        budget_box.set_margin_end(10);
        let budget_bar = gtk4::ProgressBar::new();
        let budget_label = gtk4::Label::new(Some("0% context"));
        budget_label.add_css_class("caption");
        budget_label.add_css_class("openscreen-muted");
        budget_label.set_xalign(0.0);
        let status_label = gtk4::Label::new(None);
        status_label.add_css_class("caption");
        status_label.add_css_class("openscreen-muted");
        status_label.set_xalign(0.0);
        status_label.set_wrap(true);
        budget_box.append(&budget_bar);
        budget_box.append(&budget_label);
        budget_box.append(&status_label);
        root.append(&budget_box);

        // Scrollable message list
        let scroller = gtk4::ScrolledWindow::new();
        scroller.set_vexpand(true);
        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        messages_box.set_margin_start(10);
        messages_box.set_margin_end(10);
        scroller.set_child(Some(&messages_box));
        root.append(&scroller);

        // Composer
        let composer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        composer_row.set_margin_start(10);
        composer_row.set_margin_end(10);
        composer_row.set_margin_bottom(10);
        let composer = gtk4::Entry::new();
        composer.set_hexpand(true);
        composer.set_placeholder_text(Some(&catalog.borrow().t("editor.chat.composerPlaceholder")));
        let send_btn = gtk4::Button::with_label(&catalog.borrow().t("editor.chat.send"));
        send_btn.add_css_class("suggested-action");
        composer_row.append(&composer);
        composer_row.append(&send_btn);
        root.append(&composer_row);

        let messages: Rc<RefCell<Vec<ChatMessage>>> = Rc::new(RefCell::new(Vec::new()));

        let panel = Self {
            root,
            messages_box,
            budget_bar,
            budget_label,
            status_label,
            provider_dropdown,
            composer,
            send_btn,
            compact_btn,
            messages,
        };

        {
            let msgs_ref = Rc::clone(&panel.messages);
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let cat_ref = Rc::clone(&catalog);
            panel.compact_btn.connect_clicked(move |_| {
                let mut guard = msgs_ref.borrow_mut();
                if let Some(split) = compaction_split_index(&guard) {
                    *guard = apply_compaction(
                        &guard,
                        split,
                        "Compacted earlier conversation context.".into(),
                        now_iso8601(),
                    );
                    drop(guard);
                    refresh_chat_view(&mbox_ref, &bar_ref, &lbl_ref, &msgs_ref.borrow(), &cat_ref.borrow());
                }
            });
        }

        {
            let doc_ref = Rc::clone(&doc);
            let msgs_ref = Rc::clone(&panel.messages);
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let st_ref = panel.status_label.clone();
            let cat_ref = Rc::clone(&catalog);
            let comp_ref = panel.composer.clone();
            let send_ref = panel.send_btn.clone();
            let prov_ref = panel.provider_dropdown.clone();
            let vault_ref = Rc::clone(&vault);
            let prefs_ref = Rc::clone(&prefs);
            let undo_cb = Rc::clone(&on_push_undo);
            let mut_cb = Rc::clone(&on_doc_mutated);

            let submit = Rc::new(move || {
                let prompt = comp_ref.text().to_string();
                if prompt.trim().is_empty() {
                    return;
                }
                let def = PROVIDER_DEFINITIONS
                    .get(prov_ref.selected() as usize)
                    .copied()
                    .unwrap_or(PROVIDER_DEFINITIONS[0]);

                let prefs_borrow = prefs_ref.borrow();
                let llm_cfg = prefs_borrow.llm_config.as_ref();
                let model_override = llm_cfg
                    .filter(|c| c.provider == def.id)
                    .map(|c| c.model.as_str());
                let base_url_override = llm_cfg
                    .filter(|c| c.provider == def.id)
                    .and_then(|c| c.base_url.as_deref());
                let allow_edits = llm_cfg.and_then(|c| c.allow_agent_edits).unwrap_or(true);

                let auth = match resolve_provider_auth(
                    vault_ref.as_ref(),
                    def.id,
                    model_override,
                    base_url_override,
                ) {
                    Ok(a) => a,
                    Err(err) => {
                        st_ref.set_text(&format!("Provider error: {err}"));
                        return;
                    }
                };
                drop(prefs_borrow);

                comp_ref.set_text("");
                send_ref.set_sensitive(false);
                st_ref.set_text(&format!("Streaming via {} ({})…", def.label, auth.model));

                let doc_snapshot = doc_ref.borrow().clone();
                let history_snapshot = msgs_ref.borrow().clone();
                let prompt_owned = prompt.trim().to_string();
                let (tx, rx) = mpsc::channel::<ChatWorkerEvent>();

                std::thread::spawn(move || {
                    let result = run_live_https_agent_turn(
                        &doc_snapshot,
                        &history_snapshot,
                        &prompt_owned,
                        &auth,
                        allow_edits,
                        None,
                    );
                    let _ = tx.send(ChatWorkerEvent::Done(result));
                });

                let doc_poll = Rc::clone(&doc_ref);
                let msgs_poll = Rc::clone(&msgs_ref);
                let mbox_poll = mbox_ref.clone();
                let bar_poll = bar_ref.clone();
                let lbl_poll = lbl_ref.clone();
                let st_poll = st_ref.clone();
                let send_poll = send_ref.clone();
                let cat_poll = Rc::clone(&cat_ref);
                let undo_poll = Rc::clone(&undo_cb);
                let mut_poll = Rc::clone(&mut_cb);
                let prompt_err_copy = prompt.trim().to_string();

                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    match rx.try_recv() {
                        Ok(ChatWorkerEvent::Done(Ok(res))) => {
                            if res.mutated {
                                undo_poll();
                                *doc_poll.borrow_mut() = res.after;
                                mut_poll();
                            }
                            *msgs_poll.borrow_mut() = res.final_history;
                            refresh_chat_view(
                                &mbox_poll,
                                &bar_poll,
                                &lbl_poll,
                                &msgs_poll.borrow(),
                                &cat_poll.borrow(),
                            );
                            st_poll.set_text(&format!(
                                "Completed ({} turn(s), {} tool call(s))",
                                res.turns,
                                res.wire_calls.len()
                            ));
                            send_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(ChatWorkerEvent::Done(Err(err))) => {
                            let mut guard = msgs_poll.borrow_mut();
                            guard.push(ChatMessage {
                                id: next_unique_id("msg"),
                                role: ChatRole::User,
                                content: prompt_err_copy.clone(),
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
                            drop(guard);
                            refresh_chat_view(
                                &mbox_poll,
                                &bar_poll,
                                &lbl_poll,
                                &msgs_poll.borrow(),
                                &cat_poll.borrow(),
                            );
                            st_poll.set_text(&format!("AI error: {err}"));
                            send_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            send_poll.set_sensitive(true);
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            });

            let submit_click = Rc::clone(&submit);
            panel.send_btn.connect_clicked(move |_| submit_click());
            let submit_enter = Rc::clone(&submit);
            panel.composer.connect_activate(move |_| submit_enter());
        }

        panel
    }

    pub fn refresh(&self, catalog: &LocaleCatalog) {
        self.composer
            .set_placeholder_text(Some(&catalog.t("editor.chat.composerPlaceholder")));
        self.send_btn.set_label(&catalog.t("editor.chat.send"));
        self.compact_btn
            .set_label(&catalog.t("editor.chat.compactContext"));
        refresh_chat_view(
            &self.messages_box,
            &self.budget_bar,
            &self.budget_label,
            &self.messages.borrow(),
            catalog,
        );
    }
}

fn refresh_chat_view(
    messages_box: &gtk4::Box,
    budget_bar: &gtk4::ProgressBar,
    budget_label: &gtk4::Label,
    messages: &[ChatMessage],
    catalog: &LocaleCatalog,
) {
    while let Some(child) = messages_box.first_child() {
        messages_box.remove(&child);
    }

    let snap = budget_snapshot(messages, DEFAULT_BUDGET_TOKENS);
    budget_bar.set_fraction(snap.ratio.clamp(0.0, 1.0));
    budget_label.set_text(&format!(
        "{:.0}% ({}/{})",
        snap.ratio * 100.0,
        snap.used_tokens,
        snap.budget_tokens
    ));

    for msg in messages {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        card.add_css_class("openscreen-panel");
        card.set_margin_top(2);
        card.set_margin_bottom(2);

        let author = gtk4::Label::new(Some(match msg.role {
            ChatRole::User => "You",
            ChatRole::Assistant => "OpenScreen",
            ChatRole::Tool => "Tool",
            ChatRole::System => "System",
        }));
        author.add_css_class("caption-heading");
        author.set_xalign(0.0);

        let body = gtk4::Label::new(None);
        body.set_wrap(true);
        body.set_xalign(0.0);
        body.set_selectable(true);
        let markup = markdown_to_pango_markup(&msg.content);
        body.set_markup(&markup);
        configure_widget_pango_locale(&body, catalog);

        card.append(&author);
        card.append(&body);
        messages_box.append(&card);
    }
}
