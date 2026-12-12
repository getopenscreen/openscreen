//! Native Libadwaita `ExportDialog` and `PreferencesDialog` (Secret Service / `libsecret`,
//! `safeStorage` migration assistant, Audio/STT, TTS, and HeyGen providers).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use adw::prelude::*;
use libadwaita as adw;
use openscreen_core::ai::PROVIDER_DEFINITIONS;
use openscreen_core::document::AxcutDocument;
use openscreen_core::secrets::{
    detect_legacy_electron_files, llm_secret_account, SafeStorageHandoffPayload, SecretStore,
    SecretString, MCP_TOKEN_ACCOUNT,
};

use crate::exporter::{execute_core_export, ExportFormat};
use crate::i18n::LocaleCatalog;
use crate::secrets_linux::{
    LinuxPreferencesBundle, LinuxSecretServiceStore, TtsProviderKind, HEYGEN_SECRET_ACCOUNT,
};
use crate::ui_state::{ExportDialogState, UiExportQuality};

pub fn build_export_dialog(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t("editor.topbar.export"));
    dialog.set_content_width(440);
    dialog.set_content_height(360);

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
    start_btn.add_css_class("suggested-action");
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

pub fn build_preferences_dialog(
    vault: Rc<LinuxSecretServiceStore>,
    bundle: Rc<RefCell<LinuxPreferencesBundle>>,
    config_dir: PathBuf,
    catalog: &LocaleCatalog,
) -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&catalog.t("editor.providerSettings.title"));

    // Page 1: AI Providers (backed by Secret Service / libsecret)
    let ai_page = adw::PreferencesPage::new();
    ai_page.set_title("AI Providers");
    ai_page.set_icon_name(Some("system-run-symbolic"));

    let vault_group = adw::PreferencesGroup::new();
    vault_group.set_title("Keyring Backend");
    vault_group.set_description(Some("Credentials stored via Freedesktop Secret Service (libsecret compatible)."));

    let backend_row = adw::ActionRow::new();
    backend_row.set_title("Active Vault");
    backend_row.set_subtitle(&format!("{:?}", vault.vault_mode()));
    vault_group.add(&backend_row);
    ai_page.add(&vault_group);

    let llm_group = adw::PreferencesGroup::new();
    llm_group.set_title("LLM API Keys");
    for def in PROVIDER_DEFINITIONS {
        let row = adw::PasswordEntryRow::new();
        row.set_title(def.label);
        if let Ok(Some(existing)) = vault.get_secret(&llm_secret_account(def.id)) {
            if !existing.is_empty() {
                row.set_text(existing.expose());
            }
        }
        let vault_ref = Rc::clone(&vault);
        let pid = def.id;
        row.connect_apply(move |entry| {
            let text = entry.text().to_string();
            let _ = vault_ref.set_secret(&llm_secret_account(pid), &SecretString::new(text));
        });
        row.set_show_apply_button(true);
        llm_group.add(&row);
    }
    ai_page.add(&llm_group);
    dialog.add(&ai_page);

    // Page 2: Audio, TTS & HeyGen Avatar Providers
    let media_page = adw::PreferencesPage::new();
    media_page.set_title("Audio, TTS & HeyGen");
    media_page.set_icon_name(Some("audio-speakers-symbolic"));

    let audio_group = adw::PreferencesGroup::new();
    audio_group.set_title("PipeWire Audio & Whisper STT");

    let sys_audio_row = adw::SwitchRow::new();
    sys_audio_row.set_title("Capture System Audio");
    sys_audio_row.set_active(bundle.borrow().audio_config.capture_system_audio);
    {
        let b_ref = Rc::clone(&bundle);
        let dir_ref = config_dir.clone();
        sys_audio_row.connect_active_notify(move |r| {
            b_ref.borrow_mut().audio_config.capture_system_audio = r.is_active();
            let _ = b_ref.borrow().save_to_dir(&dir_ref);
        });
    }
    audio_group.add(&sys_audio_row);
    media_page.add(&audio_group);

    let tts_group = adw::PreferencesGroup::new();
    tts_group.set_title("Text-to-Speech (TTS) & HeyGen");
    let tts_row = adw::ComboRow::new();
    tts_row.set_title("TTS Provider");
    tts_row.set_model(Some(&gtk4::StringList::new(&[
        TtsProviderKind::None.label(),
        TtsProviderKind::Gemini.label(),
        TtsProviderKind::ElevenLabs.label(),
        TtsProviderKind::OpenAiTts.label(),
        TtsProviderKind::LocalKokoro.label(),
        TtsProviderKind::LocalPiper.label(),
    ])));
    tts_row.set_selected(match bundle.borrow().media_providers.tts_provider {
        TtsProviderKind::None => 0,
        TtsProviderKind::Gemini => 1,
        TtsProviderKind::ElevenLabs => 2,
        TtsProviderKind::OpenAiTts => 3,
        TtsProviderKind::LocalKokoro => 4,
        TtsProviderKind::LocalPiper => 5,
    });
    {
        let b_ref = Rc::clone(&bundle);
        let dir_ref = config_dir.clone();
        tts_row.connect_selected_notify(move |r| {
            let kind = match r.selected() {
                1 => TtsProviderKind::Gemini,
                2 => TtsProviderKind::ElevenLabs,
                3 => TtsProviderKind::OpenAiTts,
                4 => TtsProviderKind::LocalKokoro,
                5 => TtsProviderKind::LocalPiper,
                _ => TtsProviderKind::None,
            };
            b_ref.borrow_mut().media_providers.tts_provider = kind;
            let _ = b_ref.borrow().save_to_dir(&dir_ref);
        });
    }

    let eleven_row = adw::PasswordEntryRow::new();
    eleven_row.set_title("ElevenLabs API Key");
    eleven_row.set_show_apply_button(true);
    if let Some(acc) = TtsProviderKind::ElevenLabs.secret_account() {
        let vault_ref = Rc::clone(&vault);
        eleven_row.connect_apply(move |entry| {
            let _ = vault_ref.set_secret(&acc, &SecretString::new(entry.text().to_string()));
        });
    }

    let heygen_enable_row = adw::SwitchRow::new();
    heygen_enable_row.set_title("Enable HeyGen Avatar Synthesis");
    heygen_enable_row.set_active(bundle.borrow().media_providers.heygen_enabled);
    {
        let b_ref = Rc::clone(&bundle);
        let dir_ref = config_dir.clone();
        heygen_enable_row.connect_active_notify(move |r| {
            b_ref.borrow_mut().media_providers.heygen_enabled = r.is_active();
            let _ = b_ref.borrow().save_to_dir(&dir_ref);
        });
    }

    let heygen_key_row = adw::PasswordEntryRow::new();
    heygen_key_row.set_title("HeyGen API Key");
    heygen_key_row.set_show_apply_button(true);
    {
        let vault_ref = Rc::clone(&vault);
        heygen_key_row.connect_apply(move |entry| {
            let _ = vault_ref.set_secret(
                HEYGEN_SECRET_ACCOUNT,
                &SecretString::new(entry.text().to_string()),
            );
        });
    }

    let heygen_avatar_row = adw::EntryRow::new();
    heygen_avatar_row.set_title("HeyGen Avatar ID");
    heygen_avatar_row.set_show_apply_button(true);
    if let Some(id) = &bundle.borrow().media_providers.heygen_avatar_id {
        heygen_avatar_row.set_text(id);
    }
    {
        let b_ref = Rc::clone(&bundle);
        let dir_ref = config_dir.clone();
        heygen_avatar_row.connect_apply(move |entry| {
            let t = entry.text().to_string();
            b_ref.borrow_mut().media_providers.heygen_avatar_id =
                (!t.trim().is_empty()).then_some(t);
            let _ = b_ref.borrow().save_to_dir(&dir_ref);
        });
    }

    tts_group.add(&tts_row);
    tts_group.add(&eleven_row);
    tts_group.add(&heygen_enable_row);
    tts_group.add(&heygen_key_row);
    tts_group.add(&heygen_avatar_row);
    media_page.add(&tts_group);
    dialog.add(&media_page);

    // Page 3: Electron `safeStorage` Migration Assistant & MCP Server
    let mig_page = adw::PreferencesPage::new();
    mig_page.set_title("Migration & MCP");
    mig_page.set_icon_name(Some("emblem-synchronizing-symbolic"));

    let mig_group = adw::PreferencesGroup::new();
    mig_group.set_title("Electron safeStorage Migration Assistant");
    mig_group.set_description(Some(
        "Import credentials and settings from legacy Electron userData or a handoff JSON payload.",
    ));

    let user_data_row = adw::EntryRow::new();
    user_data_row.set_title("Electron userData directory");
    let default_ud = default_electron_userdata_dir();
    user_data_row.set_text(&default_ud.display().to_string());

    let handoff_row = adw::EntryRow::new();
    handoff_row.set_title("Optional Handoff JSON Path");

    let status_row = adw::ActionRow::new();
    status_row.set_title("Migration Status");
    let detected = detect_legacy_electron_files(&default_ud);
    status_row.set_subtitle(if detected.any_present() {
        "Legacy Electron files detected"
    } else {
        "No legacy Electron files found at default path"
    });

    let migrate_btn = gtk4::Button::with_label("Run Migration");
    migrate_btn.add_css_class("suggested-action");
    status_row.add_suffix(&migrate_btn);
    {
        let b_ref = Rc::clone(&bundle);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let ud_ref = user_data_row.clone();
        let ho_ref = handoff_row.clone();
        let st_ref = status_row.clone();
        migrate_btn.connect_clicked(move |_| {
            let ud_path = PathBuf::from(ud_ref.text().as_str());
            let ho_text = ho_ref.text().to_string();
            let handoff = if !ho_text.trim().is_empty() {
                std::fs::read_to_string(ho_text.trim())
                    .ok()
                    .and_then(|s| serde_json::from_str::<SafeStorageHandoffPayload>(&s).ok())
            } else {
                None
            };
            match b_ref.borrow_mut().run_safestorage_migration(
                &ud_path,
                handoff.as_ref(),
                v_ref.as_ref(),
                false,
            ) {
                Ok(report) => {
                    let _ = b_ref.borrow().save_to_dir(&dir_ref);
                    st_ref.set_subtitle(&format!(
                        "{:?}: {} provider(s) migrated",
                        report.status,
                        report.migrated_providers.len()
                    ));
                }
                Err(err) => {
                    st_ref.set_subtitle(&format!("Migration error: {err}"));
                }
            }
        });
    }

    let mcp_group = adw::PreferencesGroup::new();
    mcp_group.set_title("MCP Server");
    let mcp_enable = adw::SwitchRow::new();
    mcp_enable.set_title("Enable Local MCP Server");
    mcp_enable.set_active(bundle.borrow().mcp_settings.enabled);
    {
        let b_ref = Rc::clone(&bundle);
        let dir_ref = config_dir;
        mcp_enable.connect_active_notify(move |r| {
            b_ref.borrow_mut().mcp_settings.enabled = r.is_active();
            let _ = b_ref.borrow().save_to_dir(&dir_ref);
        });
    }
    let mcp_token_row = adw::PasswordEntryRow::new();
    mcp_token_row.set_title("MCP Bearer Token");
    mcp_token_row.set_show_apply_button(true);
    {
        let vault_ref = Rc::clone(&vault);
        mcp_token_row.connect_apply(move |entry| {
            let _ = vault_ref.set_secret(
                MCP_TOKEN_ACCOUNT,
                &SecretString::new(entry.text().to_string()),
            );
        });
    }

    mig_group.add(&user_data_row);
    mig_group.add(&handoff_row);
    mig_group.add(&status_row);
    mcp_group.add(&mcp_enable);
    mcp_group.add(&mcp_token_row);
    mig_page.add(&mig_group);
    mig_page.add(&mcp_group);
    dialog.add(&mig_page);

    dialog
}

fn default_electron_userdata_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir)
        .join("OpenScreen")
}
