//! Native Libadwaita Dialogs matching v2.5.0 parity:
//! - Single-page scrollable **AI Settings** dialog (`21_dialog_ai_settings.png`):
//!   8 LLM provider cards (2-column grid), inline API key / model / base URL config,
//!   Transcription (auto-transcribe + Whisper runtime probe), Live `McpRuntimeController`
//!   (toggle server, allow edits, bearer token, Claude Code / Codex commands),
//!   **T-002** Audio AI / TTS / HeyGen settings, and Electron `safeStorage` migration.
//! - **Keyboard Shortcuts** dialog (`22_dialog_shortcuts.png`) backed by `ShortcutMap` (`Ctrl` keycaps).
//! - **Recordings Manager & Diagnostics ZIP** dialog backed by `openscreen_app::recordings_store`.
//! - **Export Dialog** (`20_dialog_export.png`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::chat_store::curated_models_for_provider;
use openscreen_app::mcp_runtime::{
    claude_code_command, codex_command, load_or_create_mcp_token, mask_token, regenerate_mcp_token,
    McpRuntimeController,
};
use openscreen_app::recordings_store::{
    build_diagnostics_zip_from_snapshot, default_recordings_dir, format_bytes_human,
    move_to_trash, scan_recordings_dir, DiagnosticsSnapshot,
};
use openscreen_app::settings_store::{
    default_electron_user_data_dir, probe_local_tts_runtime, probe_stt_runtime,
    save_persisted_settings, tts_secret_account, PersistedNativeSettings, LLM_PROVIDER_SPECS,
    STT_LANGUAGE_CODES, TTS_PROVIDER_SPECS,
};
use openscreen_app::shortcuts_store::{KeyCode, ShortcutActionId, ShortcutBinding, ShortcutMap};
use openscreen_core::document::AxcutDocument;
use openscreen_core::secrets::{
    detect_legacy_electron_files, llm_secret_account, SafeStorageHandoffPayload, SecretStore,
    SecretString,
};

use crate::exporter::{execute_core_export, ExportFormat};
use crate::i18n::LocaleCatalog;
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::ui_state::{ExportDialogState, UiExportQuality};

/// Build the Export dialog (`20_dialog_export.png`).
pub fn build_export_dialog(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t("editor.topbar.export"));
    dialog.set_content_width(460);
    dialog.set_content_height(380);

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar_view.add_top_bar(&header);

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);

    let group = adw::PreferencesGroup::new();
    group.set_title("Export Settings");

    let format_row = adw::ComboRow::new();
    format_row.set_title("Format");
    format_row.set_model(Some(&gtk4::StringList::new(&[
        "MP4 Video",
        "GIF Animation",
        "MOV Video",
    ])));
    format_row.set_selected(match export_state.borrow().format {
        ExportFormat::Mp4 => 0,
        ExportFormat::Gif => 1,
        ExportFormat::Mov => 2,
    });

    let quality_row = adw::ComboRow::new();
    quality_row.set_title("Resolution");
    quality_row.set_model(Some(&gtk4::StringList::new(&["720p", "1080p", "Source"])));
    quality_row.set_selected(match export_state.borrow().quality {
        UiExportQuality::P720 => 0,
        UiExportQuality::P1080 => 1,
        UiExportQuality::Source => 2,
    });

    let path_row = adw::EntryRow::new();
    path_row.set_title("Destination");
    path_row.set_text(&export_state.borrow().output_path);

    let summary_label = gtk4::Label::new(None);
    summary_label.add_css_class("caption");
    summary_label.add_css_class("openscreen-muted");
    summary_label.set_xalign(0.0);

    let progress = gtk4::ProgressBar::new();
    progress.set_fraction(0.0);

    let actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let start_btn = gtk4::Button::with_label(&catalog.t("editor.exportDialog.exportMp4"));
    start_btn.add_css_class("openscreen-export-btn");
    start_btn.set_hexpand(true);
    let cancel_btn = gtk4::Button::with_label("Cancel");
    cancel_btn.set_sensitive(false);
    actions_row.append(&start_btn);
    actions_row.append(&cancel_btn);

    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let c_flag = Arc::clone(&cancel_flag);
        cancel_btn.connect_clicked(move |_| {
            c_flag.store(true, Ordering::Relaxed);
        });
    }

    {
        let st_ref = Rc::clone(&export_state);
        let doc_ref = Rc::clone(&doc);
        let fmt_ref = format_row.clone();
        let qual_ref = quality_row.clone();
        let path_ref = path_row.clone();
        let sum_ref = summary_label.clone();
        let prog_ref = progress.clone();
        let start_ref = start_btn.clone();
        let cancel_ref = cancel_btn.clone();
        let c_flag = Arc::clone(&cancel_flag);

        start_btn.connect_clicked(move |_| {
            let plan = {
                let mut st = st_ref.borrow_mut();
                st.format = match fmt_ref.selected() {
                    1 => ExportFormat::Gif,
                    2 => ExportFormat::Mov,
                    _ => ExportFormat::Mp4,
                };
                st.quality = match qual_ref.selected() {
                    0 => UiExportQuality::P720,
                    2 => UiExportQuality::Source,
                    _ => UiExportQuality::P1080,
                };
                st.output_path = path_ref.text().to_string();
                st.exporting = true;
                st.progress_pct = 0;
                st.build_core_export_plan(&doc_ref.borrow())
            };
            let plan = match plan {
                Ok(p) => p,
                Err(err) => {
                    sum_ref.set_text(&format!("Export blocked: {err}"));
                    st_ref.borrow_mut().exporting = false;
                    return;
                }
            };

            c_flag.store(false, Ordering::Relaxed);
            start_ref.set_sensitive(false);
            cancel_ref.set_sensitive(true);
            prog_ref.set_fraction(0.05);
            sum_ref.set_text(&format!(
                "Exporting {}x{} @ {}fps ({} clips) -> {}",
                plan.scene.output.width,
                plan.scene.output.height,
                plan.scene.output.fps.unwrap_or(60.0),
                plan.scene.clips.len(),
                st_ref.borrow().output_path
            ));

            enum ExportMsg {
                Progress(u8),
                Finished(anyhow::Result<bool>),
            }

            let (tx, rx) = mpsc::channel::<ExportMsg>();
            let worker_cancel = Arc::clone(&c_flag);
            std::thread::spawn(move || {
                let tx_prog = tx.clone();
                let res = execute_core_export(&plan, &worker_cancel, move |progress| {
                    let pct = progress.percent.clamp(0.0, 100.0).round() as u8;
                    let _ = tx_prog.send(ExportMsg::Progress(pct));
                });
                let _ = tx.send(ExportMsg::Finished(res.map(|p| p.cancelled)));
            });

            let st_poll = Rc::clone(&st_ref);
            let sum_poll = sum_ref.clone();
            let prog_poll = prog_ref.clone();
            let start_poll = start_ref.clone();
            let cancel_poll = cancel_ref.clone();

            gtk4::glib::timeout_add_local(Duration::from_millis(60), move || {
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        ExportMsg::Progress(pct) => {
                            st_poll.borrow_mut().progress_pct = pct;
                            prog_poll.set_fraction(pct as f64 / 100.0);
                        }
                        ExportMsg::Finished(Ok(cancelled)) => {
                            st_poll.borrow_mut().exporting = false;
                            if cancelled {
                                sum_poll.set_text("Export cancelled.");
                            } else {
                                st_poll.borrow_mut().progress_pct = 100;
                                prog_poll.set_fraction(1.0);
                                sum_poll.set_text(&format!(
                                    "Export complete: {}",
                                    st_poll.borrow().output_path
                                ));
                            }
                            start_poll.set_sensitive(true);
                            cancel_poll.set_sensitive(false);
                            return gtk4::glib::ControlFlow::Break;
                        }
                        ExportMsg::Finished(Err(err)) => {
                            st_poll.borrow_mut().exporting = false;
                            sum_poll.set_text(&format!("Export stopped: {err}"));
                            start_poll.set_sensitive(true);
                            cancel_poll.set_sensitive(false);
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        });
    }

    group.add(&format_row);
    group.add(&quality_row);
    group.add(&path_row);
    content.append(&group);
    content.append(&progress);
    content.append(&summary_label);
    content.append(&actions_row);

    toolbar_view.set_content(Some(&content));
    dialog.set_child(Some(&toolbar_view));
    dialog
}

/// Single-page scrollable AI Settings Dialog matching `21_dialog_ai_settings.png`:
/// - 8 LLM providers in a 2-column card grid (with Connected / API key status pill + inline editor)
/// - Transcription section (auto-transcribe, Whisper model, language, runtime probe)
/// - Live MCP Server section backed by `openscreen_app::mcp_runtime::McpRuntimeController`
/// - T-002 Audio AI / TTS / HeyGen configuration
/// - Electron `safeStorage` migration assistant.
pub fn build_ai_settings_dialog(
    vault: Rc<LinuxSecretServiceStore>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    legacy_bundle: Rc<RefCell<LinuxPreferencesBundle>>,
    mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    config_dir: PathBuf,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t("editor.providerSettings.title"));
    dialog.set_content_width(680);
    dialog.set_content_height(660);

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar_view.add_top_bar(&header);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_hscrollbar_policy(gtk4::PolicyType::Never);

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    root.set_margin_top(18);
    root.set_margin_bottom(24);
    root.set_margin_start(22);
    root.set_margin_end(22);

    // Header title + subtitle
    let title_lbl = gtk4::Label::new(Some("AI settings"));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(
        "Choose a provider. Your keys are stored securely on this computer.",
    ));
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_xalign(0.0);
    root.append(&title_lbl);
    root.append(&sub_lbl);

    // 2-column grid of all 8 LLM Providers (in exact v2.5.0 display order)
    let display_order = [
        "anthropic",
        "openai",
        "google",
        "mistral",
        "openrouter",
        "minimax",
        "minimax-token-plan",
        "openai-compatible",
    ];
    let grid = gtk4::Grid::new();
    grid.set_column_spacing(10);
    grid.set_row_spacing(10);
    grid.set_column_homogeneous(true);

    let selected_pid = Rc::new(RefCell::new(settings.borrow().llm_config.provider.clone()));

    // Inline credential editor below grid
    let editor_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    editor_card.add_css_class("openscreen-card");
    let ed_title = gtk4::Label::new(Some("Selected Provider Credentials"));
    ed_title.add_css_class("heading");
    ed_title.set_xalign(0.0);
    let key_entry = gtk4::PasswordEntry::new();
    key_entry.set_show_peek_icon(true);
    key_entry.set_placeholder_text(Some("Paste API key…"));
    let model_entry = gtk4::Entry::new();
    model_entry.set_placeholder_text(Some("Model ID"));
    let base_url_entry = gtk4::Entry::new();
    base_url_entry.set_placeholder_text(Some("Optional custom base URL"));
    let save_key_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let save_key_btn = gtk4::Button::with_label("Save provider & API key");
    save_key_btn.add_css_class("openscreen-export-btn");
    let key_status = gtk4::Label::new(None);
    key_status.add_css_class("caption");
    key_status.add_css_class("openscreen-muted");
    save_key_row.append(&save_key_btn);
    save_key_row.append(&key_status);

    editor_card.append(&ed_title);
    editor_card.append(&key_entry);
    editor_card.append(&model_entry);
    editor_card.append(&base_url_entry);
    editor_card.append(&save_key_row);

    let load_provider_editor = {
        let vault_ref = Rc::clone(&vault);
        let settings_ref = Rc::clone(&settings);
        let title_ref = ed_title.clone();
        let k_ref = key_entry.clone();
        let m_ref = model_entry.clone();
        let u_ref = base_url_entry.clone();
        Rc::new(move |pid: &str| {
            let label = LLM_PROVIDER_SPECS
                .iter()
                .find(|&&(id, _)| id == pid)
                .map(|&(_, l)| l)
                .unwrap_or(pid);
            title_ref.set_text(&format!("{label} · Configuration"));
            let existing = vault_ref
                .get_secret(&llm_secret_account(pid))
                .ok()
                .flatten()
                .map(|s| s.expose().to_string())
                .unwrap_or_default();
            k_ref.set_text(&existing);
            let s = settings_ref.borrow();
            if s.llm_config.provider == pid {
                m_ref.set_text(&s.llm_config.model);
                u_ref.set_text(s.llm_config.base_url.as_deref().unwrap_or(""));
            } else {
                let def_model = curated_models_for_provider(pid)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                m_ref.set_text(&def_model);
                u_ref.set_text("");
            }
        })
    };

    for (idx, &pid) in display_order.iter().enumerate() {
        let label = LLM_PROVIDER_SPECS
            .iter()
            .find(|&&(id, _)| id == pid)
            .map(|&(_, l)| l)
            .unwrap_or(pid);
        let has_key = vault
            .get_secret(&llm_secret_account(pid))
            .ok()
            .flatten()
            .is_some_and(|s| !s.is_empty());
        let def_model = curated_models_for_provider(pid)
            .into_iter()
            .next()
            .unwrap_or_else(|| "—".to_string());

        let card_btn = gtk4::Button::new();
        card_btn.add_css_class(if settings.borrow().llm_config.provider == pid {
            "openscreen-card-active"
        } else {
            "openscreen-card"
        });
        let box_v = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let top_r = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let name_l = gtk4::Label::new(Some(label));
        name_l.add_css_class("heading");
        name_l.set_xalign(0.0);
        name_l.set_hexpand(true);
        let badge = gtk4::Label::new(Some(if has_key { "✓ Connected" } else { "··· API key" }));
        badge.add_css_class(if has_key {
            "openscreen-badge-accent"
        } else {
            "openscreen-badge-muted"
        });
        top_r.append(&name_l);
        top_r.append(&badge);

        let mod_l = gtk4::Label::new(Some(&def_model));
        mod_l.add_css_class("caption");
        mod_l.add_css_class("openscreen-muted");
        mod_l.set_xalign(0.0);
        box_v.append(&top_r);
        box_v.append(&mod_l);
        card_btn.set_child(Some(&box_v));

        {
            let sel_ref = Rc::clone(&selected_pid);
            let load_fn = Rc::clone(&load_provider_editor);
            card_btn.connect_clicked(move |_| {
                *sel_ref.borrow_mut() = pid.to_string();
                load_fn(pid);
            });
        }
        grid.attach(&card_btn, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }

    load_provider_editor(&selected_pid.borrow());
    {
        let sel_ref = Rc::clone(&selected_pid);
        let vault_ref = Rc::clone(&vault);
        let settings_ref = Rc::clone(&settings);
        let k_ref = key_entry.clone();
        let m_ref = model_entry.clone();
        let u_ref = base_url_entry.clone();
        let st_ref = key_status.clone();
        let dir_ref = config_dir.clone();
        save_key_btn.connect_clicked(move |_| {
            let pid = sel_ref.borrow().clone();
            let key_val = k_ref.text().to_string();
            let _ = vault_ref.set_secret(&llm_secret_account(&pid), &SecretString::new(key_val));
            {
                let mut s = settings_ref.borrow_mut();
                s.llm_config.provider = pid.clone();
                let m = m_ref.text().to_string();
                if !m.trim().is_empty() {
                    s.llm_config.model = m.trim().to_string();
                }
                let u = u_ref.text().to_string();
                s.llm_config.base_url = (!u.trim().is_empty()).then(|| u.trim().to_string());
                let _ = save_persisted_settings(&dir_ref, &s);
            }
            st_ref.set_text(&format!("Saved {pid} to Secret Service & settings."));
        });
    }

    root.append(&grid);
    root.append(&editor_card);

    // Section 2: Transcription
    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let tr_hdr = gtk4::Label::new(Some("Transcription"));
    tr_hdr.add_css_class("title-4");
    tr_hdr.set_xalign(0.0);
    root.append(&tr_hdr);

    let auto_tr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let auto_tr_lbl = gtk4::Label::new(Some("Transcribe new media automatically"));
    auto_tr_lbl.set_hexpand(true);
    auto_tr_lbl.set_xalign(0.0);
    let auto_tr_sw = gtk4::Switch::new();
    auto_tr_sw.set_active(settings.borrow().tts_audio_config.auto_transcribe_import);
    {
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        auto_tr_sw.connect_active_notify(move |sw| {
            let mut s = s_ref.borrow_mut();
            s.tts_audio_config.auto_transcribe_import = sw.is_active();
            let _ = save_persisted_settings(&dir_ref, &s);
        });
    }
    auto_tr_row.append(&auto_tr_lbl);
    auto_tr_row.append(&auto_tr_sw);
    root.append(&auto_tr_row);

    let stt_lang_dd = gtk4::DropDown::from_strings(STT_LANGUAGE_CODES);
    let cur_lang = settings.borrow().tts_audio_config.stt_language.clone();
    if let Some(pos) = STT_LANGUAGE_CODES.iter().position(|&c| c == cur_lang) {
        stt_lang_dd.set_selected(pos as u32);
    }
    {
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        stt_lang_dd.connect_selected_notify(move |dd| {
            if let Some(&code) = STT_LANGUAGE_CODES.get(dd.selected() as usize) {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.stt_language = code.to_string();
                let _ = save_persisted_settings(&dir_ref, &s);
            }
        });
    }
    let stt_probe = probe_stt_runtime(&config_dir.join("models"));
    let stt_probe_lbl = gtk4::Label::new(Some(&format!("Whisper runtime: {}", stt_probe.summary)));
    stt_probe_lbl.add_css_class("caption");
    stt_probe_lbl.add_css_class("openscreen-muted");
    stt_probe_lbl.set_xalign(0.0);
    stt_probe_lbl.set_wrap(true);
    root.append(&stt_lang_dd);
    root.append(&stt_probe_lbl);

    // Section 3: Live MCP Server (`McpRuntimeController`)
    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let mcp_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_hdr = gtk4::Label::new(Some("MCP server"));
    mcp_hdr.add_css_class("title-4");
    mcp_hdr.set_xalign(0.0);
    mcp_hdr.set_hexpand(true);
    let cur_mcp = mcp_runtime.borrow().status().clone();
    let mcp_badge = gtk4::Label::new(Some(if cur_mcp.running { "Running" } else { "Off" }));
    mcp_badge.add_css_class(if cur_mcp.running {
        "openscreen-badge-accent"
    } else {
        "openscreen-badge-muted"
    });
    mcp_hdr_row.append(&mcp_hdr);
    mcp_hdr_row.append(&mcp_badge);
    root.append(&mcp_hdr_row);

    let mcp_desc = gtk4::Label::new(Some(
        "Let MCP clients you run yourself, such as Claude Code or Codex, use the AI editing tools on any of your projects.",
    ));
    mcp_desc.add_css_class("caption");
    mcp_desc.add_css_class("openscreen-muted");
    mcp_desc.set_wrap(true);
    mcp_desc.set_xalign(0.0);
    root.append(&mcp_desc);

    let mcp_en_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_en_lbl = gtk4::Label::new(Some("Enable MCP server"));
    mcp_en_lbl.set_hexpand(true);
    mcp_en_lbl.set_xalign(0.0);
    let mcp_en_sw = gtk4::Switch::new();
    mcp_en_sw.set_active(settings.borrow().mcp_settings.enabled);
    mcp_en_row.append(&mcp_en_lbl);
    mcp_en_row.append(&mcp_en_sw);

    let mcp_edits_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_edits_lbl = gtk4::Label::new(Some(
        "Allow MCP clients to edit your projects, record and export",
    ));
    mcp_edits_lbl.set_hexpand(true);
    mcp_edits_lbl.set_xalign(0.0);
    let mcp_edits_sw = gtk4::Switch::new();
    mcp_edits_sw.set_active(settings.borrow().mcp_settings.allow_edits);
    mcp_edits_row.append(&mcp_edits_lbl);
    mcp_edits_row.append(&mcp_edits_sw);

    let mcp_info_lbl = gtk4::Label::new(Some(&format!(
        "Endpoint: {} · Token: {}",
        cur_mcp.url,
        mask_token(&cur_mcp.token)
    )));
    mcp_info_lbl.add_css_class("caption");
    mcp_info_lbl.add_css_class("monospace");
    mcp_info_lbl.set_xalign(0.0);
    mcp_info_lbl.set_selectable(true);

    let mcp_cmds_lbl = gtk4::Label::new(Some(&format!(
        "{}\n{}",
        claude_code_command(&cur_mcp.url, &cur_mcp.token),
        codex_command(&cur_mcp.url)
    )));
    mcp_cmds_lbl.add_css_class("caption");
    mcp_cmds_lbl.add_css_class("monospace");
    mcp_cmds_lbl.add_css_class("openscreen-muted");
    mcp_cmds_lbl.set_wrap(true);
    mcp_cmds_lbl.set_selectable(true);
    mcp_cmds_lbl.set_xalign(0.0);

    let regen_tok_btn = gtk4::Button::with_label("Regenerate MCP Bearer Token");
    let apply_mcp = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let s_ref = Rc::clone(&settings);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let badge_ref = mcp_badge.clone();
        let info_ref = mcp_info_lbl.clone();
        let cmds_ref = mcp_cmds_lbl.clone();
        Rc::new(move || {
            let mcp_cfg = s_ref.borrow().mcp_settings.clone();
            let _ = save_persisted_settings(&dir_ref, &s_ref.borrow());
            let token = load_or_create_mcp_token(v_ref.as_ref(), &dir_ref);
            let st = rt_ref.borrow_mut().apply_settings(&mcp_cfg, &token);
            badge_ref.set_text(if st.running { "Running" } else { "Off" });
            badge_ref.remove_css_class("openscreen-badge-accent");
            badge_ref.remove_css_class("openscreen-badge-muted");
            badge_ref.add_css_class(if st.running {
                "openscreen-badge-accent"
            } else {
                "openscreen-badge-muted"
            });
            let err_suffix = st
                .error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default();
            info_ref.set_text(&format!(
                "Endpoint: {} · Token: {}{}",
                st.url,
                mask_token(&st.token),
                err_suffix
            ));
            cmds_ref.set_text(&format!(
                "{}\n{}",
                claude_code_command(&st.url, &st.token),
                codex_command(&st.url)
            ));
        })
    };
    {
        let s_ref = Rc::clone(&settings);
        let ap = Rc::clone(&apply_mcp);
        mcp_en_sw.connect_active_notify(move |sw| {
            s_ref.borrow_mut().mcp_settings.enabled = sw.is_active();
            ap();
        });
    }
    {
        let s_ref = Rc::clone(&settings);
        let ap = Rc::clone(&apply_mcp);
        mcp_edits_sw.connect_active_notify(move |sw| {
            s_ref.borrow_mut().mcp_settings.allow_edits = sw.is_active();
            ap();
        });
    }
    {
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let ap = Rc::clone(&apply_mcp);
        regen_tok_btn.connect_clicked(move |_| {
            let _ = regenerate_mcp_token(v_ref.as_ref(), &dir_ref);
            ap();
        });
    }

    root.append(&mcp_en_row);
    root.append(&mcp_edits_row);
    root.append(&mcp_info_lbl);
    root.append(&mcp_cmds_lbl);
    root.append(&regen_tok_btn);

    // Section 4: T-002 Audio AI / TTS & HeyGen
    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let tts_hdr = gtk4::Label::new(Some("Audio AI · Text-to-Speech & HeyGen"));
    tts_hdr.add_css_class("title-4");
    tts_hdr.set_xalign(0.0);
    root.append(&tts_hdr);

    for &(tid, tlabel, _def_voice, is_local) in TTS_PROVIDER_SPECS {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let lbl = gtk4::Label::new(Some(tlabel));
        lbl.set_width_request(150);
        lbl.set_xalign(0.0);
        row.append(&lbl);
        if is_local {
            let (_ok, msg) = probe_local_tts_runtime(tid);
            let st_l = gtk4::Label::new(Some(&msg));
            st_l.add_css_class("caption");
            st_l.add_css_class("openscreen-muted");
            st_l.set_hexpand(true);
            st_l.set_xalign(0.0);
            row.append(&st_l);
        } else {
            let entry = gtk4::PasswordEntry::new();
            entry.set_show_peek_icon(true);
            entry.set_hexpand(true);
            entry.set_placeholder_text(Some("API key…"));
            if let Ok(Some(sec)) = vault.get_secret(&tts_secret_account(tid)) {
                entry.set_text(sec.expose());
            }
            let save_b = gtk4::Button::with_label("Save");
            let v_ref = Rc::clone(&vault);
            let e_ref = entry.clone();
            save_b.connect_clicked(move |_| {
                let _ = v_ref.set_secret(
                    &tts_secret_account(tid),
                    &SecretString::new(e_ref.text().to_string()),
                );
            });
            row.append(&entry);
            row.append(&save_b);
        }
        root.append(&row);
    }

    // Section 5: Electron safeStorage Migration
    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let mig_hdr = gtk4::Label::new(Some("Electron safeStorage Migration"));
    mig_hdr.add_css_class("title-4");
    mig_hdr.set_xalign(0.0);
    root.append(&mig_hdr);

    let default_ud = default_electron_user_data_dir();
    let ud_entry = gtk4::Entry::new();
    ud_entry.set_text(&default_ud.display().to_string());
    let mig_status = gtk4::Label::new(Some(if detect_legacy_electron_files(&default_ud).any_present() {
        "Legacy Electron files detected"
    } else {
        "No legacy Electron files found at default path"
    }));
    mig_status.add_css_class("caption");
    mig_status.add_css_class("openscreen-muted");
    mig_status.set_xalign(0.0);

    let mig_btn = gtk4::Button::with_label("Run Migration");
    {
        let b_ref = Rc::clone(&legacy_bundle);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir;
        let ud_ref = ud_entry.clone();
        let st_ref = mig_status.clone();
        mig_btn.connect_clicked(move |_| {
            let ud_path = PathBuf::from(ud_ref.text().as_str());
            let handoff: Option<SafeStorageHandoffPayload> = None;
            match b_ref.borrow_mut().run_safestorage_migration(
                &ud_path,
                handoff.as_ref(),
                v_ref.as_ref(),
                false,
            ) {
                Ok(report) => {
                    let _ = b_ref.borrow().save_to_dir(&dir_ref);
                    st_ref.set_text(&format!(
                        "{:?}: {} provider(s) migrated",
                        report.status,
                        report.migrated_providers.len()
                    ));
                }
                Err(err) => st_ref.set_text(&format!("Migration error: {err}")),
            }
        });
    }
    let mig_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ud_entry.set_hexpand(true);
    mig_row.append(&ud_entry);
    mig_row.append(&mig_btn);
    root.append(&mig_row);
    root.append(&mig_status);

    scroll.set_child(Some(&root));
    toolbar_view.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar_view));
    dialog
}

/// Keyboard Shortcuts Dialog (`22_dialog_shortcuts.png`) backed directly by
/// `openscreen_app::shortcuts_store::ShortcutMap` with Linux `Ctrl` keycaps & live rebinding.
pub fn build_shortcuts_dialog(
    shortcuts: Rc<RefCell<ShortcutMap>>,
    config_dir: PathBuf,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title("Keyboard Shortcuts");
    dialog.set_content_width(480);
    dialog.set_content_height(600);

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar_view.add_top_bar(&header);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    outer.set_margin_top(14);
    outer.set_margin_bottom(14);
    outer.set_margin_start(18);
    outer.set_margin_end(18);

    let hint = gtk4::Label::new(Some("Click any shortcut keycap and press a new key combination."));
    hint.add_css_class("caption");
    hint.add_css_class("openscreen-muted");
    hint.set_xalign(0.0);
    outer.append(&hint);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    let rows_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    scroll.set_child(Some(&rows_box));
    outer.append(&scroll);

    let capturing: Rc<RefCell<Option<(ShortcutActionId, gtk4::Button)>>> =
        Rc::new(RefCell::new(None));
    let draft = Rc::new(RefCell::new(shortcuts.borrow().clone()));
    let buttons_list: Rc<RefCell<Vec<(ShortcutActionId, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for &action in ShortcutActionId::all() {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let lbl = gtk4::Label::new(Some(action.label()));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);

        let key_str = draft.borrow().binding_for(action).format_keycap();
        let cap_btn = gtk4::Button::with_label(&key_str);
        cap_btn.add_css_class("openscreen-keycap");
        {
            let cap_ref = Rc::clone(&capturing);
            let b_ref = cap_btn.clone();
            cap_btn.connect_clicked(move |_| {
                b_ref.set_label("Press keys…");
                *cap_ref.borrow_mut() = Some((action, b_ref.clone()));
            });
        }
        buttons_list.borrow_mut().push((action, cap_btn.clone()));
        row.append(&lbl);
        row.append(&cap_btn);
        rows_box.append(&row);
    }

    // Fixed shortcuts section
    let fixed_hdr = gtk4::Label::new(Some("Fixed"));
    fixed_hdr.add_css_class("heading");
    fixed_hdr.set_xalign(0.0);
    fixed_hdr.set_margin_top(10);
    rows_box.append(&fixed_hdr);
    for (name, cap) in [("Undo", "Ctrl + Z"), ("Redo", "Ctrl + Shift + Z"), ("Save", "Ctrl + S")] {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let l = gtk4::Label::new(Some(name));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        let k = gtk4::Label::new(Some(cap));
        k.add_css_class("openscreen-keycap");
        row.append(&l);
        row.append(&k);
        rows_box.append(&row);
    }

    // Key capture controller on outer container
    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let cap_ref = Rc::clone(&capturing);
        let draft_ref = Rc::clone(&draft);
        key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
            let active = cap_ref.borrow_mut().take();
            if let Some((action, btn)) = active {
                if let Some(kc) = gdk_key_to_keycode(keyval) {
                    let binding = ShortcutBinding::from_key_code(
                        kc,
                        state.contains(gdk::ModifierType::CONTROL_MASK),
                        state.contains(gdk::ModifierType::SHIFT_MASK),
                        state.contains(gdk::ModifierType::ALT_MASK),
                    );
                    let lbl = binding.format_keycap();
                    draft_ref.borrow_mut().rebind(action, binding);
                    btn.set_label(&lbl);
                } else {
                    btn.set_label(&draft_ref.borrow().binding_for(action).format_keycap());
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    outer.add_controller(key_ctrl);

    // Footer: Reset to defaults | Cancel | Save
    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reset_btn = gtk4::Button::with_label("Reset to defaults");
    reset_btn.add_css_class("flat");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let cancel_btn = gtk4::Button::with_label("Cancel");
    let save_btn = gtk4::Button::with_label("Save");
    save_btn.add_css_class("openscreen-export-btn");

    {
        let draft_ref = Rc::clone(&draft);
        let btns = Rc::clone(&buttons_list);
        reset_btn.connect_clicked(move |_| {
            let fresh = ShortcutMap::default();
            for (act, btn) in btns.borrow().iter() {
                btn.set_label(&fresh.binding_for(*act).format_keycap());
            }
            *draft_ref.borrow_mut() = fresh;
        });
    }
    {
        let dlg = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            dlg.close();
        });
    }
    {
        let sc_ref = Rc::clone(&shortcuts);
        let draft_ref = Rc::clone(&draft);
        let dir_ref = config_dir;
        let dlg = dialog.clone();
        save_btn.connect_clicked(move |_| {
            let updated = draft_ref.borrow().clone();
            let _ = updated.save(&dir_ref);
            *sc_ref.borrow_mut() = updated;
            dlg.close();
        });
    }

    footer.append(&reset_btn);
    footer.append(&spacer);
    footer.append(&cancel_btn);
    footer.append(&save_btn);
    outer.append(&footer);

    toolbar_view.set_content(Some(&outer));
    dialog.set_child(Some(&toolbar_view));
    dialog
}

/// Recordings Manager & Diagnostics ZIP Dialog backed by `openscreen_app::recordings_store`.
pub fn build_recordings_manager_dialog(
    config_dir: PathBuf,
    on_open_recording: Rc<dyn Fn(PathBuf)>,
    diag_snapshot: DiagnosticsSnapshot,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title("Recordings Manager");
    dialog.set_content_width(560);
    dialog.set_content_height(460);

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar_view.add_top_bar(&header);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    outer.set_margin_top(14);
    outer.set_margin_bottom(14);
    outer.set_margin_start(16);
    outer.set_margin_end(16);

    let rec_dir = default_recordings_dir(&config_dir);
    let dir_lbl = gtk4::Label::new(Some(&format!("Folder: {}", rec_dir.display())));
    dir_lbl.add_css_class("caption");
    dir_lbl.add_css_class("openscreen-muted");
    dir_lbl.set_xalign(0.0);
    outer.append(&dir_lbl);

    let status_lbl = gtk4::Label::new(None);
    status_lbl.add_css_class("caption");
    status_lbl.set_xalign(0.0);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let entries = scan_recordings_dir(&rec_dir);
    if entries.is_empty() {
        let empty = gtk4::Label::new(Some("No recordings found yet."));
        empty.add_css_class("openscreen-muted");
        list_box.append(&empty);
    } else {
        for entry in entries {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.add_css_class("openscreen-card");
            let info = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            info.set_hexpand(true);
            let name_l = gtk4::Label::new(Some(&entry.name));
            name_l.add_css_class("heading");
            name_l.set_xalign(0.0);
            let meta_l = gtk4::Label::new(Some(&format_bytes_human(entry.size_bytes)));
            meta_l.add_css_class("caption");
            meta_l.add_css_class("openscreen-muted");
            meta_l.set_xalign(0.0);
            info.append(&name_l);
            info.append(&meta_l);

            let open_b = gtk4::Button::with_label("Open");
            {
                let p = entry.path.clone();
                let cb = Rc::clone(&on_open_recording);
                let dlg = dialog.clone();
                open_b.connect_clicked(move |_| {
                    cb(p.clone());
                    dlg.close();
                });
            }
            let trash_b = gtk4::Button::from_icon_name("user-trash-symbolic");
            trash_b.add_css_class("flat");
            {
                let p = entry.path.clone();
                let row_ref = row.clone();
                let st_ref = status_lbl.clone();
                trash_b.connect_clicked(move |_| match move_to_trash(&p) {
                    Ok(()) => {
                        row_ref.set_visible(false);
                        st_ref.set_text(&format!("Moved {} to trash.", p.display()));
                    }
                    Err(e) => st_ref.set_text(&format!("Delete failed: {e}")),
                });
            }
            row.append(&info);
            row.append(&open_b);
            row.append(&trash_b);
            list_box.append(&row);
        }
    }
    scroll.set_child(Some(&list_box));
    outer.append(&scroll);

    let diag_btn = gtk4::Button::with_label("Save Diagnostics ZIP");
    {
        let cfg_dir = config_dir;
        let st_ref = status_lbl.clone();
        diag_btn.connect_clicked(move |_| {
            let bytes = build_diagnostics_zip_from_snapshot(&diag_snapshot);
            let out_path = cfg_dir.join("openscreen-linux-diagnostics.zip");
            let _ = std::fs::create_dir_all(&cfg_dir);
            match std::fs::write(&out_path, &bytes) {
                Ok(()) => st_ref.set_text(&format!(
                    "Saved diagnostics ZIP ({} bytes) -> {}",
                    bytes.len(),
                    out_path.display()
                )),
                Err(e) => st_ref.set_text(&format!("Diagnostics save error: {e}")),
            }
        });
    }
    outer.append(&diag_btn);
    outer.append(&status_lbl);

    toolbar_view.set_content(Some(&outer));
    dialog.set_child(Some(&toolbar_view));
    dialog
}

/// Convert a GDK keyval into `openscreen_app::shortcuts_store::KeyCode`.
pub fn gdk_key_to_keycode(keyval: gdk::Key) -> Option<KeyCode> {
    if keyval == gdk::Key::space {
        return Some(KeyCode::Space);
    }
    if keyval == gdk::Key::Left {
        return Some(KeyCode::Left);
    }
    if keyval == gdk::Key::Right {
        return Some(KeyCode::Right);
    }
    if keyval == gdk::Key::Up {
        return Some(KeyCode::Up);
    }
    if keyval == gdk::Key::Down {
        return Some(KeyCode::Down);
    }
    if keyval == gdk::Key::BackSpace {
        return Some(KeyCode::Backspace);
    }
    if keyval == gdk::Key::Delete {
        return Some(KeyCode::Delete);
    }
    if keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter {
        return Some(KeyCode::Enter);
    }
    if keyval == gdk::Key::Escape {
        return Some(KeyCode::Escape);
    }
    if let Some(ch) = keyval.to_unicode() {
        if ch.is_ascii_alphanumeric() {
            return Some(KeyCode::Char(ch.to_ascii_uppercase()));
        }
    }
    None
}
