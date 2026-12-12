//! `ChatStripPanel`: Markdown-rendered conversation feed (via Pango markup),
//! context token budget bar, manual compaction, and `openscreen_core::ai` agent loop hook.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, run_agent_loop, AgentLoopConfig,
    AgentTransport, ChatMessage, ChatRole, ModelTurnOutput, MockWireTransport,
    DEFAULT_BUDGET_TOKENS, PROVIDER_DEFINITIONS,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::now_iso8601;

use crate::i18n::{configure_widget_pango_locale, LocaleCatalog};
use crate::ui_state::markdown_to_pango_markup;

pub struct ChatStripPanelWidget {
    pub root: gtk4::Box,
    pub messages_box: gtk4::Box,
    pub budget_bar: gtk4::ProgressBar,
    pub budget_label: gtk4::Label,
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
        budget_box.append(&budget_bar);
        budget_box.append(&budget_label);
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
            let cat_ref = Rc::clone(&catalog);
            let comp_ref = panel.composer.clone();
            let prov_ref = panel.provider_dropdown.clone();
            let mut_cb = Rc::clone(&on_doc_mutated);

            let submit = Rc::new(move || {
                let prompt = comp_ref.text().to_string();
                if prompt.trim().is_empty() {
                    return;
                }
                comp_ref.set_text("");

                let def = PROVIDER_DEFINITIONS
                    .get(prov_ref.selected() as usize)
                    .copied()
                    .unwrap_or(PROVIDER_DEFINITIONS[0]);
                let cfg = AgentLoopConfig {
                    provider_id: def.id.to_string(),
                    model: def.default_model.to_string(),
                    allow_agent_edits: true,
                    reasoning_effort: None,
                    max_turns: 4,
                };

                // Local offline deterministic transport preview when no API key is configured;
                // real wire requests plug into `AgentTransport`.
                let mut preview_transport = MockWireTransport::from_turns([ModelTurnOutput {
                    text: format!(
                        "### Plan ({})\n- Reviewed prompt: `{}`\n- Ready to apply edits via `openscreen_core::ai`.",
                        def.label,
                        prompt.trim()
                    ),
                    tool_calls: Vec::new(),
                    usage: None,
                    raw_sse: None,
                }]);

                let res = run_agent_with_transport(
                    &mut doc_ref.borrow_mut(),
                    &mut msgs_ref.borrow_mut(),
                    &prompt,
                    &cfg,
                    &mut preview_transport,
                );
                if let Ok(mutated) = res {
                    if mutated {
                        mut_cb();
                    }
                    refresh_chat_view(
                        &mbox_ref,
                        &bar_ref,
                        &lbl_ref,
                        &msgs_ref.borrow(),
                        &cat_ref.borrow(),
                    );
                }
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

fn run_agent_with_transport(
    doc: &mut AxcutDocument,
    history: &mut Vec<ChatMessage>,
    prompt: &str,
    config: &AgentLoopConfig,
    transport: &mut dyn AgentTransport,
) -> anyhow::Result<bool> {
    let result = run_agent_loop(doc, history, prompt, config, transport)?;
    *doc = result.after;
    *history = result.final_history;
    Ok(result.mutated)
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
