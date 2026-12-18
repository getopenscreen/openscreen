//! `ChatStripPanel` backed directly by `openscreen_app::chat_store::ChatSessionStore`:
//! - Top-right v2.5.0 chrome: AI Settings, Conversation History popover, New conversation, Compact
//! - Persistent multi-session chat switcher (+ New session, switch session)
//! - All LLM providers (`LLM_PROVIDER_SPECS`) + curated model selector (`curated_models_for_provider`)
//! - Context token budget bar & manual compaction
//! - Markdown-rendered Pango feed & live `HttpsSseTransport` agent execution.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk4::prelude::*;
use openscreen_app::chat_store::{curated_models_for_provider, ChatSessionStore};
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::settings_store::{PersistedNativeSettings, LLM_PROVIDER_SPECS};
use openscreen_core::ai::{
    apply_compaction, budget_snapshot, compaction_split_index, AgentRunResult, ChatMessage,
    ChatRole, DEFAULT_BUDGET_TOKENS,
};
use openscreen_core::document::AxcutDocument;
use openscreen_core::store::{next_unique_id, now_iso8601};

use crate::ai_client::{resolve_provider_auth, run_live_https_agent_turn};
use crate::i18n::{configure_widget_pango_locale, LocaleCatalog, LocaleRegistry};
use crate::icons::lucide_image;
use crate::secrets_linux::LinuxSecretServiceStore;
use crate::ui_state::markdown_to_pango_markup;

enum ChatWorkerEvent {
    Done(anyhow::Result<AgentRunResult>),
}

pub struct ChatStripPanelWidget {
    pub root: gtk4::Box,
    pub session_dropdown: gtk4::DropDown,
    pub new_session_btn: gtk4::Button,
    pub messages_box: gtk4::Box,
    pub budget_bar: gtk4::ProgressBar,
    pub budget_label: gtk4::Label,
    pub status_label: gtk4::Label,
    pub provider_dropdown: gtk4::DropDown,
    pub model_dropdown: gtk4::DropDown,
    pub composer: gtk4::Entry,
    pub send_btn: gtk4::Button,
    pub compact_btn: gtk4::Button,
    pub session_store: Rc<RefCell<ChatSessionStore>>,
    pub messages: Rc<RefCell<Vec<ChatMessage>>>,
    onboard_box: gtk4::Box,
    locale_reg: LocaleRegistry,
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
        root.set_size_request(392, -1);
        root.set_hexpand(false);
        root.set_visible(false); // Hidden by default matching v2.5.0 02_editor_dark.png

        let inner_scroll = gtk4::ScrolledWindow::new();
        inner_scroll.set_vexpand(true);
        inner_scroll.set_hexpand(false);
        inner_scroll.set_min_content_width(392);
        inner_scroll.set_max_content_width(392);
        inner_scroll.set_propagate_natural_width(false);
        inner_scroll.set_hscrollbar_policy(gtk4::PolicyType::External);
        let inner_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        inner_vbox.set_size_request(390, -1);
        inner_scroll.set_child(Some(&inner_vbox));
        root.append(&inner_scroll);

        let session_store = Rc::new(RefCell::new(ChatSessionStore::load(&config_dir)));
        let initial_msgs = session_store.borrow().active_session().messages.clone();
        let messages = Rc::new(RefCell::new(initial_msgs));

        // Top bar matching v2.5.0: [● 0% context] ... [Settings] [History] [Compact] [+ New]
        let sess_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        sess_row.set_margin_top(10);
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
        history_list.set_width_request(240);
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
        sess_row.append(&top_spacer);
        sess_row.append(&ai_settings_btn);
        sess_row.append(&history_btn);
        sess_row.append(&compact_btn);
        sess_row.append(&new_session_btn);
        inner_vbox.append(&sess_row);
        inner_vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        // Provider + Model row (kept wired for live AI chat)
        let prov_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        prov_row.set_visible(false);
        let provider_labels: Vec<&str> = LLM_PROVIDER_SPECS.iter().map(|&(_, lbl)| lbl).collect();
        let provider_dropdown = gtk4::DropDown::from_strings(&provider_labels);
        let active_pid = settings.borrow().llm_config.provider.clone();
        if let Some(pos) = LLM_PROVIDER_SPECS.iter().position(|&(id, _)| id == active_pid) {
            provider_dropdown.set_selected(pos as u32);
        }

        let init_models = curated_models_for_provider(&active_pid);
        let init_model_refs: Vec<&str> = init_models.iter().map(String::as_str).collect();
        let model_dropdown = gtk4::DropDown::from_strings(&init_model_refs);
        model_dropdown.set_hexpand(true);

        {
            let m_dd = model_dropdown.clone();
            provider_dropdown.connect_selected_notify(move |dd| {
                let pid = LLM_PROVIDER_SPECS
                    .get(dd.selected() as usize)
                    .map(|&(id, _)| id)
                    .unwrap_or("google");
                let models = curated_models_for_provider(pid);
                let refs: Vec<&str> = models.iter().map(String::as_str).collect();
                m_dd.set_model(Some(&gtk4::StringList::new(&refs)));
                m_dd.set_selected(0);
            });
        }

        prov_row.append(&provider_dropdown);
        prov_row.append(&model_dropdown);
        inner_vbox.append(&prov_row);

        let budget_bar = gtk4::ProgressBar::new();
        budget_bar.set_visible(false);
        let status_label = gtk4::Label::new(None);
        status_label.add_css_class("caption");
        status_label.add_css_class("openscreen-muted");
        status_label.set_xalign(0.0);
        status_label.set_wrap(true);
        status_label.set_margin_start(14);
        status_label.set_margin_end(14);
        status_label.set_visible(false);

        // Onboarding card matching 06_chat_panel.png ("Bring your own AI")
        let onboard = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        onboard.set_margin_start(14);
        onboard.set_margin_end(14);
        onboard.set_margin_top(6);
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
        ob_sub.set_justify(gtk4::Justification::Center);
        locale_reg.bind_label(
            &ob_sub,
            "editor.chat.welcome.subtitle",
            "The chat edits your video by talking to a language model. Pick a provider you trust and connect an API key to get started.",
        );

        let ob_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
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
        setup_cta.set_height_request(36);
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
        inner_vbox.append(&onboard);

        // Scrollable message list
        let messages_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        messages_box.set_margin_start(12);
        messages_box.set_margin_end(12);
        messages_box.set_vexpand(true);
        inner_vbox.append(&messages_box);
        inner_vbox.append(&status_label);

        // Composer matching 06_chat_panel.png
        let composer_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        composer_wrap.set_margin_start(14);
        composer_wrap.set_margin_end(14);
        composer_wrap.set_margin_bottom(12);
        let composer = gtk4::Entry::new();
        composer.set_hexpand(true);
        composer.set_height_request(54);
        composer.set_placeholder_text(Some(
            &cat_init.t_or("editor.chat.composerPlaceholder", "Describe the edit you want."),
        ));
        let comp_foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let cfg_btn = gtk4::Button::with_label(&format!(
            "≡  {}",
            cat_init.t_or("editor.chat.configureModel", "Configure AI Model")
        ));
        cfg_btn.add_css_class("openscreen-seg-btn");
        {
            let cw = cfg_btn.downgrade();
            locale_reg.bind_custom(move |c| {
                if let Some(b) = cw.upgrade() {
                    b.set_label(&format!(
                        "≡  {}",
                        c.t_or("editor.chat.configureModel", "Configure AI Model")
                    ));
                }
            });
        }
        {
            let open_prefs = Rc::clone(&on_open_preferences);
            cfg_btn.connect_clicked(move |_| open_prefs());
        }
        let foot_sp = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        foot_sp.set_hexpand(true);
        let send_btn = gtk4::Button::from_icon_name("mail-send-symbolic");
        send_btn.add_css_class("openscreen-seg-btn");
        comp_foot.append(&cfg_btn);
        comp_foot.append(&foot_sp);
        comp_foot.append(&send_btn);
        composer_wrap.append(&composer);
        composer_wrap.append(&comp_foot);
        inner_vbox.append(&composer_wrap);

        // Populate History popover dynamically whenever opened
        {
            let store_ref = Rc::clone(&session_store);
            let msgs_ref = Rc::clone(&messages);
            let mbox_ref = messages_box.clone();
            let bar_ref = budget_bar.clone();
            let lbl_ref = budget_label.clone();
            let ob_ref = onboard.clone();
            let cat_ref = Rc::clone(&catalog);
            let list_ref = history_list.clone();
            let pop_ref = history_popover.clone();
            history_popover.connect_show(move |_| {
                while let Some(ch) = list_ref.first_child() {
                    list_ref.remove(&ch);
                }
                let cat = cat_ref.borrow().clone();
                let hdr = gtk4::Label::new(Some(
                    &cat.t_or("editor.chat.historyDialog.title", "Conversation history"),
                ));
                hdr.add_css_class("heading");
                hdr.set_xalign(0.0);
                list_ref.append(&hdr);

                let st = store_ref.borrow();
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
                } else {
                    for (sid, title, count) in items {
                        let b = gtk4::Button::with_label(&format!(
                            "{}{} ({})",
                            if sid == active_id { "● " } else { "" },
                            title,
                            count
                        ));
                        b.add_css_class("flat");
                        let st_c = Rc::clone(&store_ref);
                        let m_c = Rc::clone(&msgs_ref);
                        let mb_c = mbox_ref.clone();
                        let br_c = bar_ref.clone();
                        let lb_c = lbl_ref.clone();
                        let ob_c = ob_ref.clone();
                        let ct_c = Rc::clone(&cat_ref);
                        let pop_c = pop_ref.clone();
                        b.connect_clicked(move |_| {
                            let msgs_next = {
                                let mut s = st_c.borrow_mut();
                                s.active_session_id = sid.clone();
                                s.active_session().messages.clone()
                            };
                            *m_c.borrow_mut() = msgs_next;
                            refresh_chat_view(
                                &mb_c,
                                &br_c,
                                &lb_c,
                                &ob_c,
                                &m_c.borrow(),
                                &ct_c.borrow(),
                            );
                            pop_c.popdown();
                        });
                        list_ref.append(&b);
                    }
                }
            });
        }

        let panel = Self {
            root,
            session_dropdown,
            new_session_btn,
            messages_box,
            budget_bar,
            budget_label,
            status_label,
            provider_dropdown,
            model_dropdown,
            composer,
            send_btn,
            compact_btn,
            session_store,
            messages,
            onboard_box: onboard,
            locale_reg,
        };

        // Switch session handler
        {
            let store_ref = Rc::clone(&panel.session_store);
            let msgs_ref = Rc::clone(&panel.messages);
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let ob_ref = panel.onboard_box.clone();
            let cat_ref = Rc::clone(&catalog);
            panel.session_dropdown.connect_selected_notify(move |dd| {
                let idx = dd.selected() as usize;
                let mut st = store_ref.borrow_mut();
                if let Some((sid, msgs)) = st
                    .sessions
                    .get(idx)
                    .map(|rec| (rec.id.clone(), rec.messages.clone()))
                {
                    st.active_session_id = sid;
                    *msgs_ref.borrow_mut() = msgs;
                }
                drop(st);
                refresh_chat_view(
                    &mbox_ref,
                    &bar_ref,
                    &lbl_ref,
                    &ob_ref,
                    &msgs_ref.borrow(),
                    &cat_ref.borrow(),
                );
            });
        }

        // New session handler
        {
            let store_ref = Rc::clone(&panel.session_store);
            let msgs_ref = Rc::clone(&panel.messages);
            let dd_ref = panel.session_dropdown.clone();
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let ob_ref = panel.onboard_box.clone();
            let cat_ref = Rc::clone(&catalog);
            let dir_ref = config_dir.clone();
            panel.new_session_btn.connect_clicked(move |_| {
                let (titles, new_idx) = {
                    let mut st = store_ref.borrow_mut();
                    st.create_session();
                    let _ = st.save(&dir_ref);
                    let titles: Vec<String> = st.sessions.iter().map(|s| s.title.clone()).collect();
                    let idx = st.sessions.len().saturating_sub(1);
                    (titles, idx)
                };
                *msgs_ref.borrow_mut() = Vec::new();
                let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
                dd_ref.set_model(Some(&gtk4::StringList::new(&refs)));
                dd_ref.set_selected(new_idx as u32);
                refresh_chat_view(
                    &mbox_ref,
                    &bar_ref,
                    &lbl_ref,
                    &ob_ref,
                    &msgs_ref.borrow(),
                    &cat_ref.borrow(),
                );
            });
        }

        // Compact conversation handler
        {
            let store_ref = Rc::clone(&panel.session_store);
            let msgs_ref = Rc::clone(&panel.messages);
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let ob_ref = panel.onboard_box.clone();
            let cat_ref = Rc::clone(&catalog);
            let dir_ref = config_dir.clone();
            panel.compact_btn.connect_clicked(move |_| {
                let mut guard = msgs_ref.borrow_mut();
                if let Some(split) = compaction_split_index(&guard) {
                    *guard = apply_compaction(
                        &guard,
                        split,
                        "Compacted earlier conversation context.".into(),
                        now_iso8601(),
                    );
                    let updated = guard.clone();
                    drop(guard);
                    let mut st = store_ref.borrow_mut();
                    st.active_session_mut().messages = updated;
                    let _ = st.save(&dir_ref);
                    refresh_chat_view(
                        &mbox_ref,
                        &bar_ref,
                        &lbl_ref,
                        &ob_ref,
                        &msgs_ref.borrow(),
                        &cat_ref.borrow(),
                    );
                }
            });
        }

        // Send message handler
        {
            let doc_ref = Rc::clone(&doc);
            let store_ref = Rc::clone(&panel.session_store);
            let msgs_ref = Rc::clone(&panel.messages);
            let mbox_ref = panel.messages_box.clone();
            let bar_ref = panel.budget_bar.clone();
            let lbl_ref = panel.budget_label.clone();
            let ob_ref = panel.onboard_box.clone();
            let st_ref = panel.status_label.clone();
            let cat_ref = Rc::clone(&catalog);
            let comp_ref = panel.composer.clone();
            let send_ref = panel.send_btn.clone();
            let prov_ref = panel.provider_dropdown.clone();
            let model_ref = panel.model_dropdown.clone();
            let vault_ref = Rc::clone(&vault);
            let settings_ref = Rc::clone(&settings);
            let dir_ref = config_dir;
            let mut_cb = Rc::clone(&on_doc_mutated);

            let submit = Rc::new(move || {
                let prompt = comp_ref.text().to_string();
                if prompt.trim().is_empty() {
                    return;
                }
                let (pid, plabel) = LLM_PROVIDER_SPECS
                    .get(prov_ref.selected() as usize)
                    .copied()
                    .unwrap_or(LLM_PROVIDER_SPECS[0]);

                let selected_model = model_ref
                    .selected_item()
                    .and_then(|o| o.downcast::<gtk4::StringObject>().ok())
                    .map(|s| s.string().to_string());

                let s_borrow = settings_ref.borrow();
                let base_url_override = (s_borrow.llm_config.provider == pid)
                    .then(|| s_borrow.llm_config.base_url.clone())
                    .flatten();
                let allow_edits = s_borrow.llm_config.allow_agent_edits.unwrap_or(true);
                drop(s_borrow);

                let auth = match resolve_provider_auth(
                    vault_ref.as_ref(),
                    pid,
                    selected_model.as_deref(),
                    base_url_override.as_deref(),
                ) {
                    Ok(a) => a,
                    Err(err) => {
                        st_ref.set_visible(true);
                        st_ref.set_text(&format!("Provider error: {err}"));
                        return;
                    }
                };

                comp_ref.set_text("");
                send_ref.set_sensitive(false);
                st_ref.set_visible(true);
                st_ref.set_text(&format!("Streaming via {plabel} ({})…", auth.model));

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
                let store_poll = Rc::clone(&store_ref);
                let msgs_poll = Rc::clone(&msgs_ref);
                let mbox_poll = mbox_ref.clone();
                let bar_poll = bar_ref.clone();
                let lbl_poll = lbl_ref.clone();
                let ob_poll = ob_ref.clone();
                let st_poll = st_ref.clone();
                let send_poll = send_ref.clone();
                let cat_poll = Rc::clone(&cat_ref);
                let dir_poll = dir_ref.clone();
                let mut_poll = Rc::clone(&mut_cb);
                let prompt_err_copy = prompt.trim().to_string();

                gtk4::glib::timeout_add_local(Duration::from_millis(50), move || {
                    match rx.try_recv() {
                        Ok(ChatWorkerEvent::Done(Ok(res))) => {
                            if res.mutated {
                                *doc_poll.borrow_mut() = res.after;
                                mut_poll();
                            }
                            *msgs_poll.borrow_mut() = res.final_history.clone();
                            {
                                let mut s = store_poll.borrow_mut();
                                s.active_session_mut().messages = res.final_history;
                                s.active_session_mut().updated_at = now_iso8601();
                                let _ = s.save(&dir_poll);
                            }
                            refresh_chat_view(
                                &mbox_poll,
                                &bar_poll,
                                &lbl_poll,
                                &ob_poll,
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
                            let snapshot = guard.clone();
                            drop(guard);
                            {
                                let mut s = store_poll.borrow_mut();
                                s.active_session_mut().messages = snapshot;
                                let _ = s.save(&dir_poll);
                            }
                            refresh_chat_view(
                                &mbox_poll,
                                &bar_poll,
                                &lbl_poll,
                                &ob_poll,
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

        panel.refresh(&catalog.borrow());
        panel
    }

    pub fn refresh(&self, catalog: &LocaleCatalog) {
        self.locale_reg.apply(catalog);
        self.composer
            .set_placeholder_text(Some(&catalog.t("editor.chat.composerPlaceholder")));
        self.send_btn
            .set_tooltip_text(Some(&catalog.t_or("editor.chat.send", "Send")));
        refresh_chat_view(
            &self.messages_box,
            &self.budget_bar,
            &self.budget_label,
            &self.onboard_box,
            &self.messages.borrow(),
            catalog,
        );
    }
}

fn refresh_chat_view(
    messages_box: &gtk4::Box,
    budget_bar: &gtk4::ProgressBar,
    budget_label: &gtk4::Label,
    onboard_box: &gtk4::Box,
    messages: &[ChatMessage],
    catalog: &LocaleCatalog,
) {
    while let Some(child) = messages_box.first_child() {
        messages_box.remove(&child);
    }
    onboard_box.set_visible(messages.is_empty());

    let snap = budget_snapshot(messages, DEFAULT_BUDGET_TOKENS);
    budget_bar.set_fraction(snap.ratio.clamp(0.0, 1.0));
    budget_label.set_text(&format!("● {:.0}% context", snap.ratio * 100.0));

    let user_lbl = catalog.t_or("editor.chat.authorUser", "You");
    for msg in messages {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        card.add_css_class("openscreen-card");
        card.set_margin_top(2);
        card.set_margin_bottom(2);

        let author = gtk4::Label::new(Some(match msg.role {
            ChatRole::User => user_lbl.as_str(),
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
