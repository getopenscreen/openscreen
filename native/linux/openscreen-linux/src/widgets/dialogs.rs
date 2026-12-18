//! Native Libadwaita Dialogs matching v2.5.0 / V3 parity:
//! - V3 4-Tab **AI Settings** dialog (`MCP` | `Chat AI` | `Transcription` | `Voice & Lip-Sync`)
//!   with fixed header, Escape-to-close, `fal.ai` Voice & Lip-Sync controls, and legacy removed
//!   providers (`Gemini TTS`, `ElevenLabs`, `Kokoro`, `Piper`, `HeyGen`, `Electron safeStorage
//!   Migration`) completely removed from the UI.
//! - **Export Dialog** with separate MP4 & GIF option views, native Save file picker, and Escape close.
//! - **Edit Clip Dialog** with multi-clip switcher, interactive crop frame drag, aspect ratio
//!   presets, instant `0°`/`180°` preview flip, live trim range controls, and Undo history.
//! - **Keyboard Shortcuts** dialog backed by `ShortcutMap` (`Ctrl` keycaps).
//! - **Recordings Manager & Diagnostics ZIP** dialog backed by `openscreen_app::recordings_store`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use adw::prelude::*;
use gtk4::gdk;
use libadwaita as adw;
use openscreen_app::avatar_store;
use openscreen_app::chat_store::curated_models_for_provider;
use openscreen_app::lucide_data::VectorIcon;
use openscreen_app::mcp_runtime::{
    claude_code_command, codex_command, load_or_create_mcp_token, mask_token, regenerate_mcp_token,
    McpRuntimeController,
};
use openscreen_app::recordings_store::{
    build_diagnostics_zip_from_snapshot, default_recordings_dir, format_bytes_human,
    move_to_trash, scan_recordings_dir, DiagnosticsSnapshot,
};
use openscreen_app::settings_store::{
    self, probe_stt_runtime, save_persisted_settings, tts_secret_account, PersistedNativeSettings,
    FAL_LIPSYNC_MODES, FAL_VIDEO_MODELS, FAL_VIDEO_RESOLUTIONS, FAL_VOICE_MODELS,
    LLM_PROVIDER_SPECS, STT_LANGUAGE_CODES,
};
use openscreen_app::shortcuts_store::{KeyCode, ShortcutActionId, ShortcutBinding, ShortcutMap};
use openscreen_core::commands::CommandHistory;
use openscreen_core::document::{AxcutClipCropRegion, AxcutDocument};
use openscreen_core::secrets::{llm_secret_account, SecretStore, SecretString};

use crate::exporter::{dimensions_for, execute_native_export, gif_dimensions_for, ExportFormat};
use crate::gpu_surface::paint_clip_frame;
use crate::i18n::LocaleCatalog;
use crate::icons::lucide_image;
use crate::secrets_linux::{LinuxPreferencesBundle, LinuxSecretServiceStore};
use crate::ui_state::{
    apply_clip_edit_with_history, display_crop, ExportDialogState, UiExportQuality, UiGifSize,
    FULL_FRAME,
};
use crate::video_player::DecodedFrame;

/// Keep out-of-order frame callbacks from moving the bar backwards.
/// Only the worker's successful completion can report 100%.
fn render_progress_pct(previous: u8, frames: u64, total: u64) -> u8 {
    let calculated = frames.saturating_mul(100) / total.max(1);
    previous.max(calculated.min(99) as u8)
}

fn attach_escape_to_close(widget: &impl IsA<gtk4::Widget>, dialog: &adw::Dialog) {
    let key_ctrl = gtk4::EventControllerKey::new();
    let d_weak = dialog.downgrade();
    key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
        if keyval == gdk::Key::Escape {
            if let Some(d) = d_weak.upgrade() {
                d.close();
            }
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    widget.add_controller(key_ctrl);
}

/// Build the Export dialog (`MP4` & `GIF` tabs with distinct format-specific controls).
pub fn build_export_dialog(
    doc: Rc<RefCell<AxcutDocument>>,
    export_state: Rc<RefCell<ExportDialogState>>,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t_or("editor.exportDialog.title", "Export"));
    dialog.set_content_width(720);
    dialog.set_content_height(460);

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    content.add_css_class("openscreen-modal-card");
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    content.set_margin_start(22);
    content.set_margin_end(22);

    // Header row: Export + subtitle + close X
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let hdr_text = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    hdr_text.set_hexpand(true);
    let title_lbl = gtk4::Label::new(Some(&catalog.t_or("editor.exportDialog.title", "Export")));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.exportDialog.subtitle",
        "Render your timeline to a file",
    )));
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_xalign(0.0);
    hdr_text.append(&title_lbl);
    hdr_text.append(&sub_lbl);
    let close_btn = gtk4::Button::new();
    close_btn.add_css_class("flat");
    close_btn.set_valign(gtk4::Align::Start);
    close_btn.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_btn.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr_row.append(&hdr_text);
    hdr_row.append(&close_btn);
    content.append(&hdr_row);

    // Format row: [MP4 | GIF] with high-contrast icons visible on both Dark & Light themes
    let fmt_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let mp4_btn = gtk4::ToggleButton::new();
    mp4_btn.add_css_class("openscreen-seg-btn");
    mp4_btn.set_hexpand(true);
    mp4_btn.set_height_request(44);
    let mp4_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    mp4_box.set_halign(gtk4::Align::Center);
    mp4_box.append(&lucide_image(
        VectorIcon::Film,
        16,
        "#10b981",
        "video-x-generic-symbolic",
    ));
    mp4_box.append(&gtk4::Label::new(Some(
        &catalog.t_or("settings.exportFormat.mp4", "MP4"),
    )));
    mp4_btn.set_child(Some(&mp4_box));

    let gif_btn = gtk4::ToggleButton::new();
    gif_btn.add_css_class("openscreen-seg-btn");
    gif_btn.set_hexpand(true);
    gif_btn.set_height_request(44);
    gif_btn.set_group(Some(&mp4_btn));
    let gif_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    gif_box.set_halign(gtk4::Align::Center);
    gif_box.append(&lucide_image(
        VectorIcon::Image,
        16,
        "#10b981",
        "image-x-generic-symbolic",
    ));
    gif_box.append(&gtk4::Label::new(Some(
        &catalog.t_or("settings.exportFormat.gif", "GIF"),
    )));
    gif_btn.set_child(Some(&gif_box));
    if export_state.borrow().format == ExportFormat::Gif {
        gif_btn.set_active(true);
    } else {
        mp4_btn.set_active(true);
    }
    fmt_row.append(&mp4_btn);
    fmt_row.append(&gif_btn);
    content.append(&fmt_row);

    // Format-specific controls stack ("mp4" vs "gif")
    let options_stack = gtk4::Stack::new();
    options_stack.set_vhomogeneous(false);

    let make_option_card = |title: &str, dim: &str| {
        let b = gtk4::ToggleButton::new();
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(54);
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        vb.set_halign(gtk4::Align::Center);
        vb.set_valign(gtk4::Align::Center);
        let t = gtk4::Label::new(Some(title));
        t.add_css_class("heading");
        let d = gtk4::Label::new(Some(dim));
        d.add_css_class("caption");
        d.add_css_class("openscreen-muted");
        vb.append(&t);
        vb.append(&d);
        b.set_child(Some(&vb));
        b
    };

    // --- MP4 Options Page ---
    let mp4_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let qual_lbl = gtk4::Label::new(Some(&catalog.t_or("editor.exportDialog.quality", "Quality")));
    qual_lbl.add_css_class("heading");
    qual_lbl.set_xalign(0.0);
    mp4_page.append(&qual_lbl);

    let qual_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let mp4_dims = |quality| {
        let (w, h) = dimensions_for(&doc.borrow(), quality);
        format!("{w} × {h}")
    };
    let q720 = make_option_card(
        &catalog.t_or("settings.exportQuality.low", "720p"),
        &mp4_dims(UiExportQuality::P720),
    );
    let q1080 = make_option_card(
        &catalog.t_or("settings.exportQuality.medium", "1080p"),
        &mp4_dims(UiExportQuality::P1080),
    );
    let qsrc = make_option_card(
        &catalog.t_or("settings.exportQuality.high", "Source"),
        &mp4_dims(UiExportQuality::Source),
    );
    q1080.set_group(Some(&q720));
    qsrc.set_group(Some(&q720));
    match export_state.borrow().quality {
        UiExportQuality::P720 => q720.set_active(true),
        UiExportQuality::Source => qsrc.set_active(true),
        UiExportQuality::P1080 => q1080.set_active(true),
    }
    qual_row.append(&q720);
    qual_row.append(&q1080);
    qual_row.append(&qsrc);
    mp4_page.append(&qual_row);

    let fps_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.exportDialog.frameRate", "Frame rate"),
    ));
    fps_lbl.add_css_class("heading");
    fps_lbl.set_xalign(0.0);
    mp4_page.append(&fps_lbl);

    let fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let f24 = gtk4::ToggleButton::with_label("24");
    let f30 = gtk4::ToggleButton::with_label("30");
    let f60 = gtk4::ToggleButton::with_label("60");
    for b in [&f24, &f30, &f60] {
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(36);
    }
    f30.set_group(Some(&f24));
    f60.set_group(Some(&f24));
    match export_state.borrow().fps {
        24 => f24.set_active(true),
        30 => f30.set_active(true),
        _ => f60.set_active(true),
    }
    fps_row.append(&f24);
    fps_row.append(&f30);
    fps_row.append(&f60);
    mp4_page.append(&fps_row);
    options_stack.add_named(&mp4_page, Some("mp4"));

    // --- GIF Options Page (`Frame rate`: 15/20/25/30, `Size`: Small/Medium/Large/Original, `Loop GIF`) ---
    let gif_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    let gif_fps_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "settings.gifSettings.frameRate",
        "GIF frame rate",
    )));
    gif_fps_lbl.add_css_class("heading");
    gif_fps_lbl.set_xalign(0.0);
    gif_page.append(&gif_fps_lbl);

    let gif_fps_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let gf15 = gtk4::ToggleButton::with_label("15");
    let gf20 = gtk4::ToggleButton::with_label("20");
    let gf25 = gtk4::ToggleButton::with_label("25");
    let gf30 = gtk4::ToggleButton::with_label("30");
    for b in [&gf15, &gf20, &gf25, &gf30] {
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        b.set_height_request(36);
    }
    gf20.set_group(Some(&gf15));
    gf25.set_group(Some(&gf15));
    gf30.set_group(Some(&gf15));
    match export_state.borrow().gif_fps {
        15 => gf15.set_active(true),
        25 => gf25.set_active(true),
        30 => gf30.set_active(true),
        _ => gf20.set_active(true),
    }
    gif_fps_row.append(&gf15);
    gif_fps_row.append(&gf20);
    gif_fps_row.append(&gf25);
    gif_fps_row.append(&gf30);
    gif_page.append(&gif_fps_row);

    let gif_size_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "settings.gifSettings.size",
        "GIF size",
    )));
    gif_size_lbl.add_css_class("heading");
    gif_size_lbl.set_xalign(0.0);
    gif_page.append(&gif_size_lbl);

    let gif_dims = |sz| {
        let (w, h) = gif_dimensions_for(&doc.borrow(), sz);
        format!("{w} × {h}")
    };
    let gif_size_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let gs_small = make_option_card(if fr { "Petit" } else { "Small" }, &gif_dims(UiGifSize::Small));
    let gs_med = make_option_card(if fr { "Moyen" } else { "Medium" }, &gif_dims(UiGifSize::Medium));
    let gs_large = make_option_card(if fr { "Grand" } else { "Large" }, &gif_dims(UiGifSize::Large));
    let gs_orig = make_option_card(
        &catalog.t_or("settings.effects.formatOriginal", "Original"),
        &gif_dims(UiGifSize::Original),
    );
    gs_med.set_group(Some(&gs_small));
    gs_large.set_group(Some(&gs_small));
    gs_orig.set_group(Some(&gs_small));
    match export_state.borrow().gif_size {
        UiGifSize::Small => gs_small.set_active(true),
        UiGifSize::Medium => gs_med.set_active(true),
        UiGifSize::Large => gs_large.set_active(true),
        UiGifSize::Original => gs_orig.set_active(true),
    }
    gif_size_row.append(&gs_small);
    gif_size_row.append(&gs_med);
    gif_size_row.append(&gs_large);
    gif_size_row.append(&gs_orig);
    gif_page.append(&gif_size_row);

    let loop_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let loop_lbl = gtk4::Label::new(Some(&catalog.t_or("editor.exportDialog.loopGif", "Loop GIF")));
    loop_lbl.add_css_class("heading");
    loop_lbl.set_hexpand(true);
    loop_lbl.set_xalign(0.0);
    let gif_loop_sw = gtk4::Switch::new();
    gif_loop_sw.set_active(export_state.borrow().gif_loop);
    loop_row.append(&loop_lbl);
    loop_row.append(&gif_loop_sw);
    gif_page.append(&loop_row);
    options_stack.add_named(&gif_page, Some("gif"));

    options_stack.set_visible_child_name(if gif_btn.is_active() { "gif" } else { "mp4" });
    content.append(&options_stack);

    // Output path + Browse button
    let dest_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let destination = gtk4::Entry::new();
    destination.set_hexpand(true);
    destination.set_placeholder_text(Some(if fr {
        "Fichier de sortie"
    } else {
        "Output file"
    }));
    let movies = default_recordings_dir(&std::env::temp_dir());
    let filename = openscreen_core::store::next_unique_id("export");
    let extension = if gif_btn.is_active() { "gif" } else { "mp4" };
    destination.set_text(
        &movies
            .join(filename)
            .with_extension(extension)
            .to_string_lossy(),
    );
    let browse_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.openProjectDialog.browseFiles",
        "Browse…",
    ));
    browse_btn.add_css_class("openscreen-seg-btn");
    {
        let dest_ref = destination.clone();
        let gif_ref = gif_btn.clone();
        let save_title_mp4 = catalog.t_or("dialogs.fileDialogs.saveVideo", "Save Exported Video");
        let save_title_gif = catalog.t_or("dialogs.fileDialogs.saveGif", "Save Exported GIF");
        browse_btn.connect_clicked(move |btn| {
            let is_gif = gif_ref.is_active();
            let current_path = PathBuf::from(dest_ref.text().as_str());
            let initial_name = current_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| if is_gif { "export.gif".into() } else { "export.mp4".into() });
            let filter = gtk4::FileFilter::new();
            if is_gif {
                filter.set_name(Some("GIF"));
                filter.add_pattern("*.gif");
            } else {
                filter.set_name(Some("MP4"));
                filter.add_pattern("*.mp4");
            }
            let saver = gtk4::FileDialog::builder()
                .title(if is_gif { &save_title_gif } else { &save_title_mp4 })
                .initial_name(&initial_name)
                .default_filter(&filter)
                .build();
            let parent = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let dr = dest_ref.clone();
            saver.save(parent.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(p) = file.path() {
                        let ext = if is_gif { "gif" } else { "mp4" };
                        let final_p = if p.extension().is_none() {
                            p.with_extension(ext)
                        } else {
                            p
                        };
                        dr.set_text(&final_p.to_string_lossy());
                    }
                }
            });
        });
    }
    dest_row.append(&destination);
    dest_row.append(&browse_btn);
    content.append(&dest_row);

    let summary_label = gtk4::Label::new(None);
    summary_label.set_wrap(true);
    summary_label.set_max_width_chars(80);
    summary_label.add_css_class("caption");
    summary_label.add_css_class("openscreen-muted");
    summary_label.set_xalign(0.0);
    summary_label.set_visible(false);

    let progress = gtk4::ProgressBar::new();
    progress.set_fraction(0.0);
    progress.set_visible(false);
    content.append(&progress);
    content.append(&summary_label);

    content.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    actions_row.set_halign(gtk4::Align::End);
    let cancel_btn =
        gtk4::Button::with_label(&catalog.t_or("editor.exportDialog.cancel", "Cancel"));
    cancel_btn.add_css_class("openscreen-seg-btn");
    let start_btn = gtk4::Button::new();
    start_btn.add_css_class("openscreen-export-btn");
    let exp_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    exp_box.append(&lucide_image(
        VectorIcon::Download,
        15,
        "#0a0d12",
        "document-save-symbolic",
    ));
    let mp4_cta = catalog.t_or("editor.exportDialog.exportMp4", "Export MP4");
    let gif_cta = catalog.t_or("editor.exportDialog.exportGif", "Export GIF");
    let format_label = gtk4::Label::new(Some(if gif_btn.is_active() {
        &gif_cta
    } else {
        &mp4_cta
    }));
    exp_box.append(&format_label);
    {
        let target = destination.clone();
        let stack_ref = options_stack.clone();
        let fl = format_label.clone();
        let mp4_s = mp4_cta.clone();
        let gif_s = gif_cta.clone();
        gif_btn.connect_toggled(move |b| {
            let is_gif = b.is_active();
            stack_ref.set_visible_child_name(if is_gif { "gif" } else { "mp4" });
            let ext = if is_gif { "gif" } else { "mp4" };
            target.set_text(
                &PathBuf::from(target.text().as_str())
                    .with_extension(ext)
                    .to_string_lossy(),
            );
            fl.set_text(if is_gif { &gif_s } else { &mp4_s });
        });
    }
    start_btn.set_child(Some(&exp_box));
    actions_row.append(&cancel_btn);
    actions_row.append(&start_btn);

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_on_close = cancel_flag.clone();
    dialog.connect_closed(move |_| cancel_on_close.store(true, Ordering::Relaxed));
    {
        let c_flag = Arc::clone(&cancel_flag);
        let d_ref = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            c_flag.store(true, Ordering::Relaxed);
            d_ref.close();
        });
    }

    // Escape closes Export modal cleanly
    {
        let c_flag = Arc::clone(&cancel_flag);
        let d_weak = dialog.downgrade();
        let esc = gtk4::EventControllerKey::new();
        esc.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                c_flag.store(true, Ordering::Relaxed);
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        content.add_controller(esc);
    }

    {
        let st_ref = Rc::clone(&export_state);
        let doc_ref = Rc::clone(&doc);
        let gif_ref = gif_btn.clone();
        let q720_ref = q720.clone();
        let qsrc_ref = qsrc.clone();
        let sum_ref = summary_label.clone();
        let prog_ref = progress.clone();
        let start_ref = start_btn.clone();
        let c_flag = Arc::clone(&cancel_flag);
        let cancelled_msg = catalog.t_or("editor.export.canceled", "Export cancelled.");
        let complete_prefix = catalog.t_or("dialogs.export.complete", "Export complete");
        let failed_prefix = catalog.t_or("editor.exportDialog.exportFailed", "Export failed");

        start_btn.connect_clicked(move |_| {
            let plan = {
                let mut st = st_ref.borrow_mut();
                st.format = if gif_ref.is_active() {
                    ExportFormat::Gif
                } else {
                    ExportFormat::Mp4
                };
                st.quality = if q720_ref.is_active() {
                    UiExportQuality::P720
                } else if qsrc_ref.is_active() {
                    UiExportQuality::Source
                } else {
                    UiExportQuality::P1080
                };
                st.fps = if f24.is_active() {
                    24
                } else if f30.is_active() {
                    30
                } else {
                    60
                };
                st.gif_fps = if gf15.is_active() {
                    15
                } else if gf25.is_active() {
                    25
                } else if gf30.is_active() {
                    30
                } else {
                    20
                };
                st.gif_size = if gs_small.is_active() {
                    UiGifSize::Small
                } else if gs_large.is_active() {
                    UiGifSize::Large
                } else if gs_orig.is_active() {
                    UiGifSize::Original
                } else {
                    UiGifSize::Medium
                };
                st.gif_loop = gif_loop_sw.is_active();
                let out = PathBuf::from(destination.text().trim())
                    .with_extension(if gif_ref.is_active() { "gif" } else { "mp4" });
                if out.is_file() || out.as_os_str().is_empty() {
                    sum_ref.set_visible(true);
                    sum_ref.set_text(if fr {
                        "Choisissez un chemin de sortie inutilisé pour ne pas écraser votre fichier."
                    } else {
                        "Choose an unused output path to keep your existing file."
                    });
                    return;
                }
                st.output_path = out.to_string_lossy().to_string();
                st.exporting = true;
                st.progress_pct = 0;
                st.build_core_export_plan(&doc_ref.borrow())
            };
            sum_ref.set_visible(true);
            prog_ref.set_fraction(0.0);
            prog_ref.set_visible(true);
            let plan = match plan {
                Ok(p) => p,
                Err(err) => {
                    sum_ref.set_text(&format!("{failed_prefix}: {err}"));
                    st_ref.borrow_mut().exporting = false;
                    return;
                }
            };

            c_flag.store(false, Ordering::Relaxed);
            start_ref.set_sensitive(false);
            sum_ref.set_text(&format!(
                "{}×{} @ {}fps ({} clips) → {}",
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
            let snapshot = doc_ref.borrow().clone();
            let config = st_ref.borrow().clone();
            std::thread::spawn(move || {
                let tx_prog = tx.clone();
                let mut last_sent = 0;
                let res = execute_native_export(&snapshot, &config, worker_cancel, move |frames| {
                    let pct = render_progress_pct(last_sent, frames, plan.total_frames);
                    if pct > last_sent {
                        last_sent = pct;
                        let _ = tx_prog.send(ExportMsg::Progress(pct));
                    }
                });
                let _ = tx.send(ExportMsg::Finished(res));
            });

            let st_poll = Rc::clone(&st_ref);
            let sum_poll = sum_ref.clone();
            let prog_poll = prog_ref.clone();
            let start_poll = start_ref.clone();
            let cancelled_c = cancelled_msg.clone();
            let complete_c = complete_prefix.clone();
            let failed_c = failed_prefix.clone();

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
                                sum_poll.set_text(&cancelled_c);
                            } else {
                                st_poll.borrow_mut().progress_pct = 100;
                                prog_poll.set_fraction(1.0);
                                sum_poll.set_text(&format!(
                                    "{complete_c}: {}",
                                    st_poll.borrow().output_path
                                ));
                            }
                            start_poll.set_sensitive(true);
                            return gtk4::glib::ControlFlow::Break;
                        }
                        ExportMsg::Finished(Err(err)) => {
                            st_poll.borrow_mut().exporting = false;
                            sum_poll.set_text(&format!("{failed_c}: {err}"));
                            start_poll.set_sensitive(true);
                            return gtk4::glib::ControlFlow::Break;
                        }
                    }
                }
                gtk4::glib::ControlFlow::Continue
            });
        });
    }

    content.append(&actions_row);
    dialog.set_child(Some(&content));
    dialog
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CropDragMode {
    None,
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

fn compute_ratio_crop(source_w: f64, source_h: f64, target_ratio: f64) -> AxcutClipCropRegion {
    let src_aspect = (source_w / source_h.max(1.0)).max(0.05);
    let (cw, ch) = if src_aspect > target_ratio {
        ((target_ratio / src_aspect).clamp(0.08, 1.0), 1.0)
    } else {
        (1.0, (src_aspect / target_ratio).clamp(0.08, 1.0))
    };
    AxcutClipCropRegion {
        x: (1.0 - cw) * 0.5,
        y: (1.0 - ch) * 0.5,
        width: cw,
        height: ch,
    }
}

/// Centered Edit Clip modal with multi-clip picker, live preview + draggable crop frame,
/// Ratio presets, immediate `0°`/`180°` flip, Trim in/out controls, Reset, Cancel, and Undoable Apply.
pub fn build_edit_clip_dialog(
    doc: Rc<RefCell<AxcutDocument>>,
    history: Rc<RefCell<CommandHistory>>,
    clip_id: String,
    preview_frame: Option<DecodedFrame>,
    crop_override: Option<(f64, f64, f64, f64, f64, f64)>,
    catalog: &LocaleCatalog,
    on_doc_changed: Rc<dyn Fn()>,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title_str = catalog.t_or("editor.editClipDialog.title", "Edit clip");
    dialog.set_title(&title_str);
    dialog.set_content_width(740);
    dialog.set_content_height(780);

    let read_clip_meta = |d: &AxcutDocument, cid: &str| {
        let clip = d.timeline.clips.iter().find(|c| c.id == cid);
        let asset = clip.and_then(|c| d.assets.iter().find(|a| a.id == c.asset_id));
        let dimensions = asset
            .and_then(|a| a.video.as_ref())
            .filter(|v| v.width > 0 && v.height > 0)
            .map(|v| (v.width as f64, v.height as f64))
            .unwrap_or((1920.0, 1080.0));
        let orig_dur = asset
            .and_then(|a| a.duration_sec)
            .or_else(|| clip.and_then(|c| c.source_end_sec))
            .unwrap_or(12.0)
            .max(0.2);
        let clip_start = clip.map(|c| c.source_start_sec).unwrap_or(0.0).clamp(0.0, orig_dur);
        let clip_end = clip
            .and_then(|c| c.source_end_sec)
            .unwrap_or(orig_dur)
            .clamp((clip_start + 0.1).min(orig_dur), orig_dur);
        (
            asset
                .map(|a| a.label.clone())
                .unwrap_or_else(|| "screen.mp4".to_string()),
            orig_dur,
            clip_start,
            clip_end,
            clip.map(display_crop).unwrap_or(FULL_FRAME),
            clip.is_some_and(|c| c.rotation == Some(180)),
            dimensions,
        )
    };

    let (asset_label, orig_dur, clip_start, clip_end, cur_crop, was_turned, dimensions) =
        read_clip_meta(&doc.borrow(), &clip_id);

    let active_clip_id = Rc::new(RefCell::new(clip_id.clone()));
    let dims_state = Rc::new(Cell::new(dimensions));
    let orig_dur_state = Rc::new(Cell::new(orig_dur));
    let turned = Rc::new(Cell::new(was_turned));
    let (init_cx, init_cy, init_cw, init_ch, init_ts, init_te) = crop_override.unwrap_or((
        cur_crop.x,
        cur_crop.y,
        cur_crop.width,
        cur_crop.height,
        clip_start,
        clip_end,
    ));
    let crop_state = Rc::new(Cell::new(AxcutClipCropRegion {
        x: init_cx,
        y: init_cy,
        width: init_cw,
        height: init_ch,
    }));
    let trim_state = Rc::new(Cell::new((init_ts, init_te)));
    let locked_ratio: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    let syncing = Rc::new(Cell::new(false));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.add_css_class("openscreen-modal-card");
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(22);
    root.set_margin_end(22);
    attach_escape_to_close(&root, &dialog);

    // Header
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let h_txt = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    h_txt.set_hexpand(true);
    let t_lbl = gtk4::Label::new(Some(&title_str));
    t_lbl.add_css_class("title-2");
    t_lbl.set_xalign(0.0);
    let s_lbl = gtk4::Label::new(Some(&asset_label));
    s_lbl.add_css_class("caption");
    s_lbl.add_css_class("openscreen-muted");
    s_lbl.set_xalign(0.0);
    h_txt.append(&t_lbl);
    h_txt.append(&s_lbl);
    let close_b = gtk4::Button::new();
    close_b.add_css_class("flat");
    close_b.set_valign(gtk4::Align::Start);
    close_b.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr.append(&h_txt);
    hdr.append(&close_b);
    root.append(&hdr);

    // Multi-clip picker strip (when project has multiple clips)
    let clip_list: Vec<(String, String)> = doc
        .borrow()
        .timeline
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), format!("Clip {}", i + 1)))
        .collect();
    let clip_picker_buttons: Rc<RefCell<Vec<(String, gtk4::ToggleButton)>>> =
        Rc::new(RefCell::new(Vec::new()));
    if clip_list.len() > 1 {
        let clip_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let mut first_c: Option<gtk4::ToggleButton> = None;
        for (cid, clbl) in &clip_list {
            let b = gtk4::ToggleButton::with_label(clbl);
            b.add_css_class("openscreen-seg-btn");
            if let Some(f) = &first_c {
                b.set_group(Some(f));
            } else {
                first_c = Some(b.clone());
            }
            if *cid == clip_id {
                b.set_active(true);
            }
            clip_picker_buttons.borrow_mut().push((cid.clone(), b.clone()));
            clip_row.append(&b);
        }
        root.append(&clip_row);
    }

    // Video preview canvas with white L-shaped crop handles + dim exterior mask + live drag
    let crop_canvas = gtk4::DrawingArea::new();
    crop_canvas.set_content_height(if clip_list.len() > 1 { 224 } else { 252 });
    crop_canvas.set_hexpand(true);
    let viewport_rect = move |wf: f64, hf: f64, (sw, sh): (f64, f64)| {
        let aspect = (sw / sh.max(1.0)).max(0.1);
        let (vw, vh) = if wf / hf.max(1.0) > aspect {
            (hf * aspect, hf)
        } else {
            (wf, wf / aspect)
        };
        ((wf - vw) * 0.5, (hf - vh) * 0.5, vw, vh)
    };
    {
        let frame_rc = Rc::new(preview_frame);
        let cs_ref = Rc::clone(&crop_state);
        let rotation = Rc::clone(&turned);
        let ds_ref = Rc::clone(&dims_state);
        crop_canvas.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            let (sw, sh) = ds_ref.get();
            let aspect = (sw / sh.max(1.0)).max(0.1);
            let (vx, vy, vw, vh) = viewport_rect(wf, hf, (sw, sh));

            if let Some(frame) = frame_rc.as_ref() {
                paint_clip_frame(cr, frame, (vx, vy, vw, vh), aspect, FULL_FRAME, rotation.get());
            } else {
                cr.set_source_rgb(0.08, 0.10, 0.14);
                cr.rectangle(vx, vy, vw, vh);
                let _ = cr.fill();
            }

            let AxcutClipCropRegion {
                x: cx,
                y: cy,
                width: cw,
                height: ch,
            } = cs_ref.get();
            let rx = vx + cx * vw;
            let ry = vy + cy * vh;
            let rw = cw * vw;
            let rh = ch * vh;

            // Dimmed exterior outside crop rect
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.58);
            cr.rectangle(vx, vy, vw, (ry - vy).max(0.0));
            cr.rectangle(vx, ry + rh, vw, (vy + vh - (ry + rh)).max(0.0));
            cr.rectangle(vx, ry, (rx - vx).max(0.0), rh);
            cr.rectangle(rx + rw, ry, (vx + vw - (rx + rw)).max(0.0), rh);
            let _ = cr.fill();

            // Crisp white crop border + corner/edge handles
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            cr.rectangle(rx, ry, rw, rh);
            let _ = cr.stroke();
            cr.set_line_width(3.5);
            let arm = 16.0_f64.min(rw * 0.35).min(rh * 0.35);
            for (hx, hy, dx, dy) in [
                (rx, ry, arm, arm),
                (rx + rw, ry, -arm, arm),
                (rx, ry + rh, arm, -arm),
                (rx + rw, ry + rh, -arm, -arm),
            ] {
                cr.move_to(hx, hy + dy);
                cr.line_to(hx, hy);
                cr.line_to(hx + dx, hy);
                let _ = cr.stroke();
            }
            cr.move_to(rx + rw * 0.5 - 12.0, ry);
            cr.line_to(rx + rw * 0.5 + 12.0, ry);
            cr.move_to(rx + rw * 0.5 - 12.0, ry + rh);
            cr.line_to(rx + rw * 0.5 + 12.0, ry + rh);
            cr.move_to(rx, ry + rh * 0.5 - 12.0);
            cr.line_to(rx, ry + rh * 0.5 + 12.0);
            cr.move_to(rx + rw, ry + rh * 0.5 - 12.0);
            cr.line_to(rx + rw, ry + rh * 0.5 + 12.0);
            let _ = cr.stroke();
        });
    }
    root.append(&crop_canvas);

    // Duration stats row: Original duration | Trim range | Final duration
    let fmt_t = |s: f64| {
        let mins = (s / 60.0).floor() as u64;
        let rem = (s - (mins as f64) * 60.0).max(0.0);
        format!("{mins}:{rem:04.1}")
    };
    let stats_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 28);
    let make_stat = |val: String, cap: &str| {
        let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let v = gtk4::Label::new(Some(&val));
        v.add_css_class("heading");
        v.set_xalign(0.0);
        let c = gtk4::Label::new(Some(cap));
        c.add_css_class("caption");
        c.add_css_class("openscreen-muted");
        c.set_xalign(0.0);
        vb.append(&v);
        vb.append(&c);
        (vb, v)
    };
    let (ts0, te0) = trim_state.get();
    let (orig_box, orig_val_lbl) = make_stat(
        fmt_t(orig_dur),
        &catalog.t_or("editor.editClipDialog.originalDuration", "Original duration"),
    );
    let (range_box, range_val_lbl) = make_stat(
        format!("{}–{}", fmt_t(ts0), fmt_t(te0)),
        &catalog.t_or("editor.editClipDialog.trimRange", "Trim range"),
    );
    let (final_box, final_val_lbl) = make_stat(
        fmt_t((te0 - ts0).max(0.0)),
        &catalog.t_or("editor.editClipDialog.duration", "Final duration"),
    );
    stats_row.append(&orig_box);
    stats_row.append(&range_box);
    stats_row.append(&final_box);
    root.append(&stats_row);

    // Trim range visual bar
    let trim_bar = gtk4::DrawingArea::new();
    trim_bar.set_content_height(46);
    trim_bar.set_hexpand(true);
    {
        let ts_ref = Rc::clone(&trim_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        trim_bar.set_draw_func(move |_area, cr, w, h| {
            let wf = w as f64;
            let orig = dur_ref.get().max(0.1);
            let (s, e) = ts_ref.get();
            cr.set_source_rgba(0.55, 0.60, 0.68, 0.85);
            cr.set_font_size(10.5);
            cr.move_to(0.0, 12.0);
            let _ = cr.show_text("0:00.0");
            let mins = (orig / 60.0).floor() as u64;
            let rem = orig - (mins as f64) * 60.0;
            let end_lbl = format!("{mins}:{rem:04.1}");
            cr.move_to((wf - 40.0).max(40.0), 12.0);
            let _ = cr.show_text(&end_lbl);

            let bar_y = 18.0;
            let bar_h = (h as f64 - 22.0).max(20.0);
            cr.set_source_rgb(0.14, 0.16, 0.21);
            cr.rectangle(0.0, bar_y, wf, bar_h);
            let _ = cr.fill();

            let x0 = (s / orig).clamp(0.0, 1.0) * wf;
            let x1 = (e / orig).clamp(0.0, 1.0) * wf;
            let g = gtk4::cairo::LinearGradient::new(x0, bar_y, x1, bar_y);
            g.add_color_stop_rgb(0.0, 0.28, 0.82, 0.58);
            g.add_color_stop_rgb(1.0, 0.16, 0.68, 0.48);
            let _ = cr.set_source(&g);
            cr.rectangle(x0, bar_y, (x1 - x0).max(12.0), bar_h);
            let _ = cr.fill();

            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(2.5);
            cr.move_to(x0 + 1.5, bar_y);
            cr.line_to(x0 + 1.5, bar_y + bar_h);
            cr.move_to(x1 - 1.5, bar_y);
            cr.line_to(x1 - 1.5, bar_y + bar_h);
            let _ = cr.stroke();
        });
    }
    root.append(&trim_bar);

    // Trim In / Out numeric controls
    let trim_ctrl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let start_lbl = gtk4::Label::new(Some(if fr { "Début (s)" } else { "In (s)" }));
    start_lbl.add_css_class("caption");
    let trim_start_spin = gtk4::SpinButton::with_range(0.0, (orig_dur - 0.1).max(0.0), 0.1);
    trim_start_spin.set_digits(1);
    trim_start_spin.set_value(ts0);
    let end_lbl = gtk4::Label::new(Some(if fr { "Fin (s)" } else { "Out (s)" }));
    end_lbl.add_css_class("caption");
    let trim_end_spin = gtk4::SpinButton::with_range(0.1, orig_dur.max(0.2), 0.1);
    trim_end_spin.set_digits(1);
    trim_end_spin.set_value(te0);
    trim_ctrl_row.append(&start_lbl);
    trim_ctrl_row.append(&trim_start_spin);
    trim_ctrl_row.append(&end_lbl);
    trim_ctrl_row.append(&trim_end_spin);
    root.append(&trim_ctrl_row);

    let update_trim_ui = {
        let ts_ref = Rc::clone(&trim_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        let orig_l = orig_val_lbl.clone();
        let range_l = range_val_lbl.clone();
        let final_l = final_val_lbl.clone();
        let tb_ref = trim_bar.clone();
        Rc::new(move || {
            let (s, e) = ts_ref.get();
            orig_l.set_text(&fmt_t(dur_ref.get()));
            range_l.set_text(&format!("{}–{}", fmt_t(s), fmt_t(e)));
            final_l.set_text(&fmt_t((e - s).max(0.0)));
            tb_ref.queue_draw();
        })
    };
    {
        let ts_ref = Rc::clone(&trim_state);
        let end_sp = trim_end_spin.clone();
        let sync_ref = Rc::clone(&syncing);
        let upd = Rc::clone(&update_trim_ui);
        trim_start_spin.connect_value_changed(move |sp| {
            if sync_ref.get() {
                return;
            }
            let (_, e) = ts_ref.get();
            let s = sp.value().clamp(0.0, (e - 0.1).max(0.0));
            ts_ref.set((s, e.max(s + 0.1)));
            if end_sp.value() < s + 0.1 {
                let prev = sync_ref.replace(true);
                end_sp.set_value(s + 0.1);
                sync_ref.set(prev);
            }
            upd();
        });
    }
    {
        let ts_ref = Rc::clone(&trim_state);
        let start_sp = trim_start_spin.clone();
        let dur_ref = Rc::clone(&orig_dur_state);
        let sync_ref = Rc::clone(&syncing);
        let upd = Rc::clone(&update_trim_ui);
        trim_end_spin.connect_value_changed(move |sp| {
            if sync_ref.get() {
                return;
            }
            let (s, _) = ts_ref.get();
            let e = sp.value().clamp(s + 0.1, dur_ref.get().max(0.2));
            ts_ref.set((s.min(e - 0.1).max(0.0), e));
            if start_sp.value() > e - 0.1 {
                let prev = sync_ref.replace(true);
                start_sp.set_value((e - 0.1).max(0.0));
                sync_ref.set(prev);
            }
            upd();
        });
    }

    // Ratio + Rotation row
    let rr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let r_lbl = gtk4::Label::new(Some(&catalog.t_or("settings.crop.ratio", "Ratio")));
    r_lbl.add_css_class("heading");
    rr_row.append(&r_lbl);
    let ratio_specs: &[(&str, Option<f64>)] = &[
        ("Free", None),
        ("16:9", Some(16.0 / 9.0)),
        ("9:16", Some(9.0 / 16.0)),
        ("1:1", Some(1.0)),
        ("4:3", Some(4.0 / 3.0)),
        ("3:4", Some(3.0 / 4.0)),
        ("21:9", Some(21.0 / 9.0)),
    ];
    let free_label = catalog.t_or("settings.crop.free", "Free");
    let mut ratio_buttons: Vec<(Option<f64>, gtk4::ToggleButton)> = Vec::new();
    let mut first_r: Option<gtk4::ToggleButton> = None;
    for (idx, &(lbl, ratio)) in ratio_specs.iter().enumerate() {
        let disp = if idx == 0 { free_label.as_str() } else { lbl };
        let b = gtk4::ToggleButton::with_label(disp);
        b.add_css_class("openscreen-seg-btn");
        if let Some(f) = &first_r {
            b.set_group(Some(f));
        } else {
            first_r = Some(b.clone());
        }
        if idx == 0 {
            b.set_active(true);
        }
        rr_row.append(&b);
        ratio_buttons.push((ratio, b));
    }

    let rot_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.editClipDialog.rotation", "Rotation"),
    ));
    rot_lbl.add_css_class("heading");
    rot_lbl.set_margin_start(8);
    rr_row.append(&rot_lbl);
    let rot0 = gtk4::ToggleButton::with_label("0°");
    rot0.add_css_class("openscreen-seg-btn");
    rot0.set_active(!was_turned);
    let rot180 = gtk4::ToggleButton::with_label("180°");
    rot180.add_css_class("openscreen-seg-btn");
    rot180.set_group(Some(&rot0));
    rot180.set_active(was_turned);
    rr_row.append(&rot0);
    rr_row.append(&rot180);
    root.append(&rr_row);

    // X / Y / Width / Height numeric inputs in display pixels
    let xy_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let make_num = |lbl: &str, val: i32| {
        let b = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let l = gtk4::Label::new(Some(lbl));
        l.add_css_class("caption");
        let e = gtk4::Entry::new();
        e.set_text(&val.to_string());
        e.set_width_chars(6);
        b.append(&l);
        b.append(&e);
        (b, e)
    };
    let (sw0, sh0) = dims_state.get();
    let (bx, ex) = make_num(
        &catalog.t_or("settings.crop.x", "X (px)"),
        (init_cx * sw0).round() as i32,
    );
    let (by, ey) = make_num(
        &catalog.t_or("settings.crop.y", "Y (px)"),
        (init_cy * sh0).round() as i32,
    );
    let (bw, ew) = make_num(
        &catalog.t_or("settings.crop.width", "Width (px)"),
        (init_cw * sw0).round() as i32,
    );
    let (bh, eh) = make_num(
        &catalog.t_or("settings.crop.height", "Height (px)"),
        (init_ch * sh0).round() as i32,
    );
    xy_row.append(&bx);
    xy_row.append(&by);
    xy_row.append(&bw);
    xy_row.append(&bh);
    root.append(&xy_row);

    let fields = [ex, ey, ew, eh];
    let show_crop: Rc<dyn Fn(AxcutClipCropRegion)> = {
        let state = Rc::clone(&crop_state);
        let ds_ref = Rc::clone(&dims_state);
        let sync_ref = Rc::clone(&syncing);
        let canvas = crop_canvas.clone();
        let flds = fields.clone();
        Rc::new(move |r: AxcutClipCropRegion| {
            let clamped = AxcutClipCropRegion {
                x: r.x.clamp(0.0, 0.95),
                y: r.y.clamp(0.0, 0.95),
                width: r.width.clamp(0.05, 1.0 - r.x.clamp(0.0, 0.95)),
                height: r.height.clamp(0.05, 1.0 - r.y.clamp(0.0, 0.95)),
            };
            let (sw, sh) = ds_ref.get();
            let pixels = [
                clamped.x * sw,
                clamped.y * sh,
                clamped.width * sw,
                clamped.height * sh,
            ];
            let prev = sync_ref.replace(true);
            for (field, px) in flds.iter().zip(pixels) {
                field.set_text(&format!("{px:.0}"));
            }
            sync_ref.set(prev);
            state.set(clamped);
            canvas.queue_draw();
        })
    };

    // Wire numeric entries
    for (i, entry) in fields.iter().enumerate() {
        let state = Rc::clone(&crop_state);
        let ds_ref = Rc::clone(&dims_state);
        let sync_ref = Rc::clone(&syncing);
        let canvas = crop_canvas.clone();
        entry.connect_changed(move |field| {
            if sync_ref.get() {
                return;
            }
            let Ok(px) = field.text().parse::<f64>() else {
                return;
            };
            let (sw, sh) = ds_ref.get();
            let size = if i % 2 == 0 { sw } else { sh }.max(1.0);
            let mut r = state.get();
            let value = (px / size).clamp(0.0, 1.0);
            match i {
                0 => r.x = value.min(1.0 - r.width),
                1 => r.y = value.min(1.0 - r.height),
                2 => r.width = value.clamp(0.05, 1.0 - r.x),
                _ => r.height = value.clamp(0.05, 1.0 - r.y),
            }
            state.set(r);
            canvas.queue_draw();
        });
    }

    // Wire interactive drag on crop_canvas
    {
        let drag = gtk4::GestureDrag::new();
        let drag_mode = Rc::new(Cell::new(CropDragMode::None));
        let start_crop = Rc::new(Cell::new(FULL_FRAME));
        let start_vp = Rc::new(Cell::new((0.0_f64, 0.0_f64, 1.0_f64, 1.0_f64)));

        let cs_b = Rc::clone(&crop_state);
        let ds_b = Rc::clone(&dims_state);
        let dm_b = Rc::clone(&drag_mode);
        let sc_b = Rc::clone(&start_crop);
        let vp_b = Rc::clone(&start_vp);
        let area_b = crop_canvas.clone();
        drag.connect_drag_begin(move |_, x, y| {
            let vp = viewport_rect(area_b.width() as f64, area_b.height() as f64, ds_b.get());
            vp_b.set(vp);
            let r = cs_b.get();
            sc_b.set(r);
            let rx = vp.0 + r.x * vp.2;
            let ry = vp.1 + r.y * vp.3;
            let rw = r.width * vp.2;
            let rh = r.height * vp.3;
            let tol = 18.0;
            let near_l = (x - rx).abs() <= tol;
            let near_r = (x - (rx + rw)).abs() <= tol;
            let near_t = (y - ry).abs() <= tol;
            let near_b = (y - (ry + rh)).abs() <= tol;
            let inside = x >= rx && x <= rx + rw && y >= ry && y <= ry + rh;
            let mode = match (near_l, near_r, near_t, near_b, inside) {
                (true, _, true, _, _) => CropDragMode::TopLeft,
                (_, true, true, _, _) => CropDragMode::TopRight,
                (true, _, _, true, _) => CropDragMode::BottomLeft,
                (_, true, _, true, _) => CropDragMode::BottomRight,
                (true, _, _, _, _) => CropDragMode::Left,
                (_, true, _, _, _) => CropDragMode::Right,
                (_, _, true, _, _) => CropDragMode::Top,
                (_, _, _, true, _) => CropDragMode::Bottom,
                (_, _, _, _, true) => CropDragMode::Move,
                _ => CropDragMode::None,
            };
            dm_b.set(mode);
        });

        let dm_u = Rc::clone(&drag_mode);
        let sc_u = Rc::clone(&start_crop);
        let vp_u = Rc::clone(&start_vp);
        let show_u = Rc::clone(&show_crop);
        drag.connect_drag_update(move |_, ox, oy| {
            let mode = dm_u.get();
            if mode == CropDragMode::None {
                return;
            }
            let (_, _, vw, vh) = vp_u.get();
            let dx = ox / vw.max(1.0);
            let dy = oy / vh.max(1.0);
            let s = sc_u.get();
            let mut next = s;
            let min_s = 0.08;
            match mode {
                CropDragMode::Move => {
                    next.x = (s.x + dx).clamp(0.0, 1.0 - s.width);
                    next.y = (s.y + dy).clamp(0.0, 1.0 - s.height);
                }
                CropDragMode::Left => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    next.width = s.x + s.width - nx;
                    next.x = nx;
                }
                CropDragMode::Right => {
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                }
                CropDragMode::Top => {
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.height = s.y + s.height - ny;
                    next.y = ny;
                }
                CropDragMode::Bottom => {
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::TopLeft => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.width = s.x + s.width - nx;
                    next.height = s.y + s.height - ny;
                    next.x = nx;
                    next.y = ny;
                }
                CropDragMode::TopRight => {
                    let ny = (s.y + dy).clamp(0.0, s.y + s.height - min_s);
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                    next.height = s.y + s.height - ny;
                    next.y = ny;
                }
                CropDragMode::BottomLeft => {
                    let nx = (s.x + dx).clamp(0.0, s.x + s.width - min_s);
                    next.width = s.x + s.width - nx;
                    next.x = nx;
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::BottomRight => {
                    next.width = (s.width + dx).clamp(min_s, 1.0 - s.x);
                    next.height = (s.height + dy).clamp(min_s, 1.0 - s.y);
                }
                CropDragMode::None => {}
            }
            show_u(next);
        });
        crop_canvas.add_controller(drag);
    }

    // Wire Ratio preset toggles
    for (ratio, btn) in &ratio_buttons {
        let ratio = *ratio;
        let lr = Rc::clone(&locked_ratio);
        let ds_ref = Rc::clone(&dims_state);
        let show = Rc::clone(&show_crop);
        let sync_ref = Rc::clone(&syncing);
        btn.connect_toggled(move |b| {
            if !b.is_active() || sync_ref.get() {
                return;
            }
            lr.set(ratio);
            if let Some(target) = ratio {
                let (sw, sh) = ds_ref.get();
                show(compute_ratio_crop(sw, sh, target));
            }
        });
    }

    // Wire 0° / 180° rotation toggles (immediately refreshes preview!)
    {
        let state = Rc::clone(&crop_state);
        let turned_ref = Rc::clone(&turned);
        let show = Rc::clone(&show_crop);
        let sync_ref = Rc::clone(&syncing);
        rot180.connect_toggled(move |b| {
            if sync_ref.get() {
                return;
            }
            let is_180 = b.is_active();
            if turned_ref.get() != is_180 {
                turned_ref.set(is_180);
                show(state.get().rotated(180));
            }
        });
    }

    // Wire multi-clip selector buttons
    for (cid, btn) in clip_picker_buttons.borrow().iter() {
        let cid = cid.clone();
        let doc_ref = Rc::clone(&doc);
        let acid = Rc::clone(&active_clip_id);
        let ds_ref = Rc::clone(&dims_state);
        let dur_ref = Rc::clone(&orig_dur_state);
        let ts_ref = Rc::clone(&trim_state);
        let turned_ref = Rc::clone(&turned);
        let sync_ref = Rc::clone(&syncing);
        let show = Rc::clone(&show_crop);
        let upd_trim = Rc::clone(&update_trim_ui);
        let s_lbl_ref = s_lbl.clone();
        let rot0_r = rot0.clone();
        let rot180_r = rot180.clone();
        let start_sp = trim_start_spin.clone();
        let end_sp = trim_end_spin.clone();
        btn.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            *acid.borrow_mut() = cid.clone();
            let (lbl, odur, cs, ce, crop, is_turn, dims) = read_clip_meta(&doc_ref.borrow(), &cid);
            s_lbl_ref.set_text(&lbl);
            ds_ref.set(dims);
            dur_ref.set(odur);
            ts_ref.set((cs, ce));
            turned_ref.set(is_turn);
            let prev = sync_ref.replace(true);
            rot0_r.set_active(!is_turn);
            rot180_r.set_active(is_turn);
            start_sp.set_range(0.0, (odur - 0.1).max(0.0));
            end_sp.set_range(0.1, odur.max(0.2));
            start_sp.set_value(cs);
            end_sp.set_value(ce);
            sync_ref.set(prev);
            show(crop);
            upd_trim();
        });
    }

    // Footer: [Reset] ... [Cancel] [Apply]
    let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reset_b = gtk4::Button::with_label(&catalog.t_or("editor.editClipDialog.reset", "Reset"));
    reset_b.add_css_class("openscreen-seg-btn");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let cancel_b = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    cancel_b.add_css_class("openscreen-seg-btn");
    let apply_b = gtk4::Button::with_label(&catalog.t_or("editor.editClipDialog.apply", "Apply"));
    apply_b.add_css_class("openscreen-export-btn");

    {
        let d_ref = dialog.clone();
        cancel_b.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    {
        let turned_ref = Rc::clone(&turned);
        let sync_ref = Rc::clone(&syncing);
        let dur_ref = Rc::clone(&orig_dur_state);
        let ts_ref = Rc::clone(&trim_state);
        let lr_ref = Rc::clone(&locked_ratio);
        let show = Rc::clone(&show_crop);
        let upd_trim = Rc::clone(&update_trim_ui);
        let start_sp = trim_start_spin.clone();
        let end_sp = trim_end_spin.clone();
        let first_ratio_btn = ratio_buttons.first().map(|(_, b)| b.clone());
        reset_b.connect_clicked(move |_| {
            let odur = dur_ref.get();
            turned_ref.set(false);
            lr_ref.set(None);
            ts_ref.set((0.0, odur));
            let prev = sync_ref.replace(true);
            rot0.set_active(true);
            if let Some(fb) = &first_ratio_btn {
                fb.set_active(true);
            }
            start_sp.set_value(0.0);
            end_sp.set_value(odur);
            sync_ref.set(prev);
            show(FULL_FRAME);
            upd_trim();
        });
    }
    {
        let d_ref = dialog.clone();
        let doc_ref = Rc::clone(&doc);
        let hist_ref = Rc::clone(&history);
        let acid = Rc::clone(&active_clip_id);
        let cs_ref = Rc::clone(&crop_state);
        let turned_ref = Rc::clone(&turned);
        let ts_ref = Rc::clone(&trim_state);
        apply_b.connect_clicked(move |_| {
            let cid = acid.borrow().clone();
            let (ts, te) = ts_ref.get();
            let changed = {
                let mut h = hist_ref.borrow_mut();
                let mut d = doc_ref.borrow_mut();
                apply_clip_edit_with_history(
                    &mut h,
                    &mut d,
                    &cid,
                    cs_ref.get(),
                    turned_ref.get(),
                    Some((ts, te)),
                )
            };
            if changed {
                on_doc_changed();
            }
            d_ref.close();
        });
    }

    foot.append(&reset_b);
    foot.append(&spacer);
    foot.append(&cancel_b);
    foot.append(&apply_b);
    root.append(&foot);

    dialog.set_child(Some(&root));
    dialog
}

/// V3 4-Tab AI Settings Dialog (`MCP` | `Chat AI` | `Transcription` | `Voice & Lip-Sync`):
/// - Fixed non-scrolling header with `×` close button + Escape handler
/// - Clean `fal.ai` Voice & Lip-Sync tab (masked vault key, Voice model, Lip-Sync video model,
///   Resolution `480p`/`720p`/`1080p`, Sync Mode `Bounce`/`Loop`/`Cut off`, Video reference setup)
/// - Legacy removed providers (`Gemini TTS`, `ElevenLabs`, `Kokoro`, `Piper`, `HeyGen`,
///   `Electron safeStorage Migration`) completely removed from UI.
pub fn build_ai_settings_dialog(
    vault: Rc<LinuxSecretServiceStore>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    _legacy_bundle: Rc<RefCell<LinuxPreferencesBundle>>,
    mcp_runtime: Rc<RefCell<McpRuntimeController>>,
    config_dir: PathBuf,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let dlg_title = catalog.t_or("editor.providerSettings.title", "AI settings");
    dialog.set_title(&dlg_title);
    dialog.set_content_width(740);
    dialog.set_content_height(680);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    outer.add_css_class("openscreen-modal-card");
    outer.set_margin_top(18);
    outer.set_margin_bottom(18);
    outer.set_margin_start(22);
    outer.set_margin_end(22);
    attach_escape_to_close(&outer, &dialog);

    // Fixed non-scrolling header
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let hdr_txt = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    hdr_txt.set_hexpand(true);
    let title_lbl = gtk4::Label::new(Some(&dlg_title));
    title_lbl.add_css_class("title-2");
    title_lbl.set_xalign(0.0);
    let sub_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.providerSettings.subtitle",
        "Choose a provider. Your keys are stored securely on this computer.",
    )));
    sub_lbl.add_css_class("openscreen-muted");
    sub_lbl.set_wrap(true);
    sub_lbl.set_xalign(0.0);
    hdr_txt.append(&title_lbl);
    hdr_txt.append(&sub_lbl);
    let close_ai = gtk4::Button::new();
    close_ai.add_css_class("flat");
    close_ai.set_valign(gtk4::Align::Start);
    close_ai.set_child(Some(&lucide_image(
        VectorIcon::Close,
        16,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_ai.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    hdr_row.append(&hdr_txt);
    hdr_row.append(&close_ai);
    outer.append(&hdr_row);

    // V3 4-tab bar: MCP | Chat AI | Transcription | Voice & Lip-Sync
    let tabs_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    tabs_bar.add_css_class("openscreen-mode-pill");
    let tab_mcp = gtk4::ToggleButton::with_label("MCP");
    let tab_chat = gtk4::ToggleButton::with_label(if fr { "Chat IA" } else { "Chat AI" });
    let tab_trans = gtk4::ToggleButton::with_label(&catalog.t_or(
        "editor.transcriptionSettings.title",
        "Transcription",
    ));
    let tab_voice = gtk4::ToggleButton::with_label(if fr {
        "Voix & Lip-Sync"
    } else {
        "Voice & Lip-Sync"
    });
    for b in [&tab_mcp, &tab_chat, &tab_trans, &tab_voice] {
        b.set_hexpand(true);
    }
    tab_chat.set_group(Some(&tab_mcp));
    tab_trans.set_group(Some(&tab_mcp));
    tab_voice.set_group(Some(&tab_mcp));
    tab_chat.set_active(true);
    tabs_bar.append(&tab_mcp);
    tabs_bar.append(&tab_chat);
    tabs_bar.append(&tab_trans);
    tabs_bar.append(&tab_voice);
    outer.append(&tabs_bar);

    let tab_stack = gtk4::Stack::new();
    tab_stack.set_vexpand(true);
    tab_stack.set_vhomogeneous(false);

    let wrap_tab = |child: &gtk4::Box| {
        child.set_margin_top(6);
        child.set_margin_bottom(8);
        child.set_margin_end(4);
        let sc = gtk4::ScrolledWindow::new();
        sc.set_vexpand(true);
        sc.set_hscrollbar_policy(gtk4::PolicyType::Never);
        sc.set_child(Some(child));
        sc
    };

    // =========================================================================
    // TAB 1: MCP Server
    // =========================================================================
    let mcp_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let mcp_hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_hdr = gtk4::Label::new(Some(&catalog.t_or("editor.mcpServer.title", "MCP server")));
    mcp_hdr.add_css_class("title-4");
    mcp_hdr.set_xalign(0.0);
    mcp_hdr.set_hexpand(true);
    let cur_mcp = mcp_runtime.borrow().status().clone();
    let status_running = catalog.t_or("editor.mcpServer.statusRunning", "Running");
    let status_off = catalog.t_or("editor.mcpServer.statusOff", "Off");
    let mcp_badge = gtk4::Label::new(Some(if cur_mcp.running {
        &status_running
    } else {
        &status_off
    }));
    mcp_badge.add_css_class(if cur_mcp.running {
        "openscreen-badge-accent"
    } else {
        "openscreen-badge-muted"
    });
    mcp_hdr_row.append(&mcp_hdr);
    mcp_hdr_row.append(&mcp_badge);
    mcp_box.append(&mcp_hdr_row);

    let mcp_desc = gtk4::Label::new(Some(&catalog.t_or(
        "editor.mcpServer.description",
        "Let MCP clients you run yourself, such as Claude Code or Codex, use the AI editing tools on any of your projects.",
    )));
    mcp_desc.add_css_class("caption");
    mcp_desc.add_css_class("openscreen-muted");
    mcp_desc.set_wrap(true);
    mcp_desc.set_xalign(0.0);
    mcp_box.append(&mcp_desc);

    let mcp_en_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_en_lbl = gtk4::Label::new(Some(
        &catalog.t_or("editor.mcpServer.enable", "Enable MCP server"),
    ));
    mcp_en_lbl.set_hexpand(true);
    mcp_en_lbl.set_xalign(0.0);
    let mcp_en_sw = gtk4::Switch::new();
    mcp_en_sw.set_active(settings.borrow().mcp_settings.enabled);
    mcp_en_row.append(&mcp_en_lbl);
    mcp_en_row.append(&mcp_en_sw);

    let mcp_edits_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let mcp_edits_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.mcpServer.allowEdits",
        "Allow MCP clients to edit your projects, record and export",
    )));
    mcp_edits_lbl.set_hexpand(true);
    mcp_edits_lbl.set_wrap(true);
    mcp_edits_lbl.set_xalign(0.0);
    let mcp_edits_sw = gtk4::Switch::new();
    mcp_edits_sw.set_active(settings.borrow().mcp_settings.allow_edits);
    mcp_edits_row.append(&mcp_edits_lbl);
    mcp_edits_row.append(&mcp_edits_sw);

    let mcp_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    mcp_card.add_css_class("openscreen-card");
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

    let regen_tok_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.mcpServer.regenerate",
        "Regenerate token",
    ));
    regen_tok_btn.add_css_class("openscreen-seg-btn");
    regen_tok_btn.set_halign(gtk4::Align::Start);

    let apply_mcp = {
        let rt_ref = Rc::clone(&mcp_runtime);
        let s_ref = Rc::clone(&settings);
        let v_ref = Rc::clone(&vault);
        let dir_ref = config_dir.clone();
        let badge_ref = mcp_badge.clone();
        let info_ref = mcp_info_lbl.clone();
        let cmds_ref = mcp_cmds_lbl.clone();
        let st_run = status_running.clone();
        let st_off = status_off.clone();
        Rc::new(move || {
            let mcp_cfg = s_ref.borrow().mcp_settings.clone();
            let _ = save_persisted_settings(&dir_ref, &s_ref.borrow());
            let token = load_or_create_mcp_token(v_ref.as_ref(), &dir_ref);
            let st = rt_ref.borrow_mut().apply_settings(&mcp_cfg, &token);
            badge_ref.set_text(if st.running { &st_run } else { &st_off });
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

    mcp_card.append(&mcp_info_lbl);
    mcp_card.append(&mcp_cmds_lbl);
    mcp_card.append(&regen_tok_btn);
    mcp_box.append(&mcp_en_row);
    mcp_box.append(&mcp_edits_row);
    mcp_box.append(&mcp_card);
    tab_stack.add_named(&wrap_tab(&mcp_box), Some("mcp"));

    // =========================================================================
    // TAB 2: Chat AI (fal.ai All-in-One + 8 BYOK LLM providers)
    // =========================================================================
    let chat_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let display_order = [
        "fal",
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

    let editor_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    editor_card.add_css_class("openscreen-card");
    let ed_title = gtk4::Label::new(Some(if fr {
        "Configuration du fournisseur"
    } else {
        "Selected Provider Configuration"
    }));
    ed_title.add_css_class("heading");
    ed_title.set_xalign(0.0);

    let key_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.providerSettings.apiKeyLabel",
        "API key",
    )));
    key_lbl.add_css_class("caption");
    key_lbl.set_xalign(0.0);
    let key_entry = gtk4::PasswordEntry::new();
    key_entry.set_show_peek_icon(true);
    key_entry.set_placeholder_text(Some(if fr {
        "Coller la clé API…"
    } else {
        "Paste API key…"
    }));

    let mod_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.providerSettings.modelLabel",
        "Model",
    )));
    mod_lbl.add_css_class("caption");
    mod_lbl.set_xalign(0.0);
    let model_entry = gtk4::Entry::new();
    model_entry.set_placeholder_text(Some("Model ID"));

    let url_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.providerSettings.baseUrlLabel",
        "Base URL",
    )));
    url_lbl.add_css_class("caption");
    url_lbl.set_xalign(0.0);
    let base_url_entry = gtk4::Entry::new();
    base_url_entry.set_placeholder_text(Some(&catalog.t_or(
        "editor.providerSettings.baseUrlHint",
        "Leave empty to use the provider default.",
    )));

    let allow_edits_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let allow_edits_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.providerSettings.allowAgentEdits",
        "Allow agent to edit project",
    )));
    allow_edits_lbl.set_hexpand(true);
    allow_edits_lbl.set_xalign(0.0);
    let allow_edits_sw = gtk4::Switch::new();
    allow_edits_sw.set_active(settings.borrow().llm_config.allow_agent_edits.unwrap_or(true));
    allow_edits_row.append(&allow_edits_lbl);
    allow_edits_row.append(&allow_edits_sw);

    let save_key_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let save_key_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.providerSettings.saveAndUse",
        "Save & use",
    ));
    save_key_btn.add_css_class("openscreen-export-btn");
    let key_status = gtk4::Label::new(None);
    key_status.add_css_class("caption");
    key_status.add_css_class("openscreen-muted");
    save_key_row.append(&save_key_btn);
    save_key_row.append(&key_status);

    editor_card.append(&ed_title);
    editor_card.append(&key_lbl);
    editor_card.append(&key_entry);
    editor_card.append(&mod_lbl);
    editor_card.append(&model_entry);
    editor_card.append(&url_lbl);
    editor_card.append(&base_url_entry);
    editor_card.append(&allow_edits_row);
    editor_card.append(&save_key_row);

    type ProviderCardRow = (&'static str, gtk4::Button, gtk4::Label);
    let provider_cards: Rc<RefCell<Vec<ProviderCardRow>>> = Rc::new(RefCell::new(Vec::new()));
    let pill_connected = format!(
        "✓ {}",
        catalog.t_or("editor.providerSettings.pillConnected", "Connected")
    );
    let pill_apikey = format!(
        "··· {}",
        catalog.t_or("editor.providerSettings.pillApiKey", "API key")
    );

    let load_provider_editor = {
        let vault_ref = Rc::clone(&vault);
        let settings_ref = Rc::clone(&settings);
        let cards_ref = Rc::clone(&provider_cards);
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
            for &(cid, ref btn, _) in cards_ref.borrow().iter() {
                btn.remove_css_class("openscreen-card");
                btn.remove_css_class("openscreen-card-active");
                btn.add_css_class(if cid == pid {
                    "openscreen-card-active"
                } else {
                    "openscreen-card"
                });
            }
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
        let badge = gtk4::Label::new(Some(if has_key {
            &pill_connected
        } else {
            &pill_apikey
        }));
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

        provider_cards
            .borrow_mut()
            .push((pid, card_btn.clone(), badge));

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
        let cards_ref = Rc::clone(&provider_cards);
        let k_ref = key_entry.clone();
        let m_ref = model_entry.clone();
        let u_ref = base_url_entry.clone();
        let edits_sw = allow_edits_sw.clone();
        let st_ref = key_status.clone();
        let dir_ref = config_dir.clone();
        let p_conn = pill_connected.clone();
        let p_key = pill_apikey.clone();
        save_key_btn.connect_clicked(move |_| {
            let pid = sel_ref.borrow().clone();
            let key_val = k_ref.text().trim().to_string();
            let has_key = !key_val.is_empty();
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
                s.llm_config.allow_agent_edits = Some(edits_sw.is_active());
                let _ = save_persisted_settings(&dir_ref, &s);
            }
            for &(cid, _, ref badge) in cards_ref.borrow().iter() {
                if cid == pid {
                    badge.set_text(if has_key { &p_conn } else { &p_key });
                    badge.remove_css_class("openscreen-badge-accent");
                    badge.remove_css_class("openscreen-badge-muted");
                    badge.add_css_class(if has_key {
                        "openscreen-badge-accent"
                    } else {
                        "openscreen-badge-muted"
                    });
                }
            }
            st_ref.set_text(&if fr {
                format!("{pid} enregistré.")
            } else {
                format!("Saved {pid} to system keyring & settings.")
            });
        });
    }

    chat_box.append(&grid);
    chat_box.append(&editor_card);
    tab_stack.add_named(&wrap_tab(&chat_box), Some("chat"));

    // =========================================================================
    // TAB 3: Transcription
    // =========================================================================
    let trans_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let tr_hdr = gtk4::Label::new(Some(&catalog.t_or(
        "editor.transcriptionSettings.title",
        "Transcription",
    )));
    tr_hdr.add_css_class("title-4");
    tr_hdr.set_xalign(0.0);
    trans_box.append(&tr_hdr);

    let tr_hint = gtk4::Label::new(Some(&catalog.t_or(
        "settings.transcript.whisperHint",
        "Transcription runs Whisper locally on your computer.",
    )));
    tr_hint.add_css_class("caption");
    tr_hint.add_css_class("openscreen-muted");
    tr_hint.set_wrap(true);
    tr_hint.set_xalign(0.0);
    trans_box.append(&tr_hint);

    let auto_tr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let auto_tr_lbl = gtk4::Label::new(Some(&catalog.t_or(
        "editor.transcriptionSettings.auto",
        "Transcribe new media automatically",
    )));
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
    trans_box.append(&auto_tr_row);

    let stt_lang_lbl = gtk4::Label::new(Some(&catalog.t_or("settings.language.title", "Language")));
    stt_lang_lbl.add_css_class("heading");
    stt_lang_lbl.set_xalign(0.0);
    trans_box.append(&stt_lang_lbl);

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
    trans_box.append(&stt_lang_dd);

    let stt_probe = probe_stt_runtime(&config_dir.join("models"));
    let stt_probe_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    stt_probe_card.add_css_class("openscreen-card");
    let stt_probe_lbl = gtk4::Label::new(Some(&format!("Whisper runtime: {}", stt_probe.summary)));
    stt_probe_lbl.add_css_class("caption");
    stt_probe_lbl.add_css_class("openscreen-muted");
    stt_probe_lbl.set_xalign(0.0);
    stt_probe_lbl.set_wrap(true);
    stt_probe_card.append(&stt_probe_lbl);
    trans_box.append(&stt_probe_card);
    tab_stack.add_named(&wrap_tab(&trans_box), Some("transcription"));

    // =========================================================================
    // TAB 4: Voice & Lip-Sync (fal.ai unified provider ONLY)
    // =========================================================================
    let voice_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    let voice_hdr = gtk4::Label::new(Some(if fr {
        "Voix et synchronisation labiale · fal.ai"
    } else {
        "Voice & Lip-Sync · fal.ai"
    }));
    voice_hdr.add_css_class("title-4");
    voice_hdr.set_xalign(0.0);
    voice_box.append(&voice_hdr);

    let voice_desc = gtk4::Label::new(Some(if fr {
        "Configurez fal.ai pour le clonage vocal, l'insertion de parole et la synchronisation labiale vidéo."
    } else {
        "Configure fal.ai for voice cloning, speech synthesis, and webcam lip-sync."
    }));
    voice_desc.add_css_class("caption");
    voice_desc.add_css_class("openscreen-muted");
    voice_desc.set_wrap(true);
    voice_desc.set_xalign(0.0);
    voice_box.append(&voice_desc);

    let fal_card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    fal_card.add_css_class("openscreen-card");

    let fal_key_lbl = gtk4::Label::new(Some(if fr {
        "Clé API fal.ai"
    } else {
        "fal.ai API key"
    }));
    fal_key_lbl.add_css_class("heading");
    fal_key_lbl.set_xalign(0.0);
    let fal_key_entry = gtk4::PasswordEntry::new();
    fal_key_entry.set_show_peek_icon(true);
    let fal_present = matches!(
        settings_store::resolve_tts_api_key(vault.as_ref(), "fal"),
        Ok((Some(_), _))
    );
    fal_key_entry.set_placeholder_text(Some(match (fal_present, fr) {
        (true, true) => "Clé fal.ai configurée · saisir pour modifier",
        (false, true) => "Saisir votre clé API fal.ai…",
        (true, false) => "fal.ai key stored · type to replace",
        (false, false) => "Paste your fal.ai API key…",
    }));
    fal_card.append(&fal_key_lbl);
    fal_card.append(&fal_key_entry);

    let cur_audio = settings.borrow().tts_audio_config.clone();

    // Voice model dropdown
    let vm_lbl = gtk4::Label::new(Some(if fr { "Modèle vocal" } else { "Voice model" }));
    vm_lbl.add_css_class("heading");
    vm_lbl.set_xalign(0.0);
    let vm_labels: Vec<&str> = FAL_VOICE_MODELS.iter().map(|&(_, l)| l).collect();
    let vm_dd = gtk4::DropDown::from_strings(&vm_labels);
    let vm_idx = FAL_VOICE_MODELS
        .iter()
        .position(|&(id, _)| id == cur_audio.fal_voice_model)
        .unwrap_or(0);
    vm_dd.set_selected(vm_idx as u32);
    fal_card.append(&vm_lbl);
    fal_card.append(&vm_dd);

    // Lip-Sync video model dropdown
    let vidm_lbl = gtk4::Label::new(Some(if fr {
        "Modèle vidéo Lip-Sync"
    } else {
        "Lip-Sync video model"
    }));
    vidm_lbl.add_css_class("heading");
    vidm_lbl.set_xalign(0.0);
    let vidm_labels: Vec<&str> = FAL_VIDEO_MODELS.iter().map(|&(_, l)| l).collect();
    let vidm_dd = gtk4::DropDown::from_strings(&vidm_labels);
    let vidm_idx = FAL_VIDEO_MODELS
        .iter()
        .position(|&(id, _)| id == cur_audio.fal_video_model)
        .unwrap_or(0);
    vidm_dd.set_selected(vidm_idx as u32);
    fal_card.append(&vidm_lbl);
    fal_card.append(&vidm_dd);

    // Resolution segmented buttons: 480p | 720p | 1080p
    let res_lbl = gtk4::Label::new(Some(if fr { "Résolution" } else { "Resolution" }));
    res_lbl.add_css_class("heading");
    res_lbl.set_xalign(0.0);
    fal_card.append(&res_lbl);
    let res_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let mut res_buttons: Vec<(&'static str, gtk4::ToggleButton)> = Vec::new();
    let mut first_res: Option<gtk4::ToggleButton> = None;
    for &res in FAL_VIDEO_RESOLUTIONS {
        let b = gtk4::ToggleButton::with_label(res);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_res {
            b.set_group(Some(f));
        } else {
            first_res = Some(b.clone());
        }
        if cur_audio.fal_video_resolution.eq_ignore_ascii_case(res) {
            b.set_active(true);
        }
        res_row.append(&b);
        res_buttons.push((res, b));
    }
    fal_card.append(&res_row);

    // Sync Mode segmented buttons: Bounce | Loop | Cut off
    let sm_lbl = gtk4::Label::new(Some(if fr {
        "Mode de synchronisation"
    } else {
        "Sync mode"
    }));
    sm_lbl.add_css_class("heading");
    sm_lbl.set_xalign(0.0);
    fal_card.append(&sm_lbl);
    let sm_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let mut sm_buttons: Vec<(&'static str, gtk4::ToggleButton)> = Vec::new();
    let mut first_sm: Option<gtk4::ToggleButton> = None;
    for &(id, lbl) in FAL_LIPSYNC_MODES {
        let b = gtk4::ToggleButton::with_label(lbl);
        b.add_css_class("openscreen-seg-btn");
        b.set_hexpand(true);
        if let Some(f) = &first_sm {
            b.set_group(Some(f));
        } else {
            first_sm = Some(b.clone());
        }
        if cur_audio.fal_lipsync_mode == id {
            b.set_active(true);
        }
        sm_row.append(&b);
        sm_buttons.push((id, b));
    }
    fal_card.append(&sm_row);

    // Save fal.ai button + status
    let fal_save_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let fal_save_btn = gtk4::Button::with_label(&catalog.t_or(
        "editor.providerSettings.save",
        "Save",
    ));
    fal_save_btn.add_css_class("openscreen-export-btn");
    let fal_status_lbl = gtk4::Label::new(None);
    fal_status_lbl.add_css_class("caption");
    fal_status_lbl.add_css_class("openscreen-muted");
    fal_save_row.append(&fal_save_btn);
    fal_save_row.append(&fal_status_lbl);
    fal_card.append(&fal_save_row);
    voice_box.append(&fal_card);

    // Video reference / Avatar capture card
    let avatar_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    avatar_card.add_css_class("openscreen-card");
    let av_hdr = gtk4::Label::new(Some(if fr {
        "Référence vidéo / Avatar"
    } else {
        "Video reference / Avatar"
    }));
    av_hdr.add_css_class("heading");
    av_hdr.set_xalign(0.0);
    let profile = avatar_store::load_avatar_profile(&config_dir);
    let av_ready = profile.has_voice_sample() && profile.has_video_sample();
    let av_status = gtk4::Label::new(Some(match (av_ready, fr) {
        (true, true) => "Référence vidéo et vocale enregistrée sur cet ordinateur.",
        (false, true) => "Enregistrez un court extrait de 10 s pour activer la synchronisation labiale.",
        (true, false) => "Video & voice reference saved on this computer.",
        (false, false) => "Record a short 10 s reference clip to enable lip-sync generation.",
    }));
    av_status.add_css_class("caption");
    av_status.add_css_class("openscreen-muted");
    av_status.set_wrap(true);
    av_status.set_xalign(0.0);
    let av_btn = gtk4::Button::with_label(if fr {
        "Configurer la référence vidéo (10 s)…"
    } else {
        "Configure video reference (10 s)…"
    });
    av_btn.add_css_class("openscreen-seg-btn");
    av_btn.set_halign(gtk4::Align::Start);
    {
        let cfg = config_dir.clone();
        let store = Rc::clone(&vault);
        let prefs = Rc::clone(&settings);
        let loc = catalog.locale.clone();
        av_btn.connect_clicked(move |button| {
            super::transcript::setup::present(
                button,
                Rc::clone(&store),
                Rc::clone(&prefs),
                cfg.clone(),
                &loc,
            );
        });
    }
    avatar_card.append(&av_hdr);
    avatar_card.append(&av_status);
    avatar_card.append(&av_btn);
    voice_box.append(&avatar_card);

    // Wire Save fal.ai Voice & Lip-Sync settings
    {
        let v_ref = Rc::clone(&vault);
        let s_ref = Rc::clone(&settings);
        let dir_ref = config_dir.clone();
        let key_ref = fal_key_entry.clone();
        let vm_ref = vm_dd.clone();
        let vidm_ref = vidm_dd.clone();
        let st_ref = fal_status_lbl.clone();
        fal_save_btn.connect_clicked(move |_| {
            let key_txt = key_ref.text().trim().to_string();
            if !key_txt.is_empty() {
                let _ = v_ref.set_secret(&tts_secret_account("fal"), &SecretString::new(key_txt));
            }
            let sel_res = res_buttons
                .iter()
                .find(|(_, b)| b.is_active())
                .map(|&(r, _)| r)
                .unwrap_or("720p");
            let sel_mode = sm_buttons
                .iter()
                .find(|(_, b)| b.is_active())
                .map(|&(m, _)| m)
                .unwrap_or("bounce");
            {
                let mut s = s_ref.borrow_mut();
                s.tts_audio_config.fal_voice_model = FAL_VOICE_MODELS
                    .get(vm_ref.selected() as usize)
                    .map(|&(id, _)| id)
                    .unwrap_or("minimax-2.8-hd")
                    .to_string();
                s.tts_audio_config.fal_video_model = FAL_VIDEO_MODELS
                    .get(vidm_ref.selected() as usize)
                    .map(|&(id, _)| id)
                    .unwrap_or("sync-lipsync-v2")
                    .to_string();
                s.tts_audio_config.fal_video_resolution = sel_res.to_string();
                s.tts_audio_config.fal_lipsync_mode = sel_mode.to_string();
                let _ = save_persisted_settings(&dir_ref, &s);
            }
            st_ref.set_text(if fr {
                "Réglages fal.ai enregistrés."
            } else {
                "Saved fal.ai Voice & Lip-Sync settings."
            });
        });
    }

    tab_stack.add_named(&wrap_tab(&voice_box), Some("voice"));
    tab_stack.set_visible_child_name("chat");

    for (tab_btn, name) in [
        (&tab_mcp, "mcp"),
        (&tab_chat, "chat"),
        (&tab_trans, "transcription"),
        (&tab_voice, "voice"),
    ] {
        let st = tab_stack.clone();
        tab_btn.connect_toggled(move |b| {
            if b.is_active() {
                st.set_visible_child_name(name);
            }
        });
    }

    outer.append(&tab_stack);
    dialog.set_child(Some(&outer));
    dialog
}

/// Keyboard Shortcuts Dialog backed directly by `openscreen_app::shortcuts_store::ShortcutMap`.
pub fn build_shortcuts_dialog(
    shortcuts: Rc<RefCell<ShortcutMap>>,
    config_dir: PathBuf,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let fr = catalog.locale.starts_with("fr");
    let dialog = adw::Dialog::new();
    let title = catalog.t_or("shortcuts.title", "Keyboard Shortcuts");
    dialog.set_title(&title);
    dialog.set_content_width(440);
    dialog.set_content_height(680);

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    outer.add_css_class("openscreen-modal-card");
    outer.set_margin_top(18);
    outer.set_margin_bottom(18);
    outer.set_margin_start(20);
    outer.set_margin_end(20);

    let sc_hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    sc_hdr.append(&lucide_image(
        VectorIcon::Keyboard,
        16,
        "#10b981",
        "preferences-desktop-keyboard-shortcuts-symbolic",
    ));
    let sc_title = gtk4::Label::new(Some(&title));
    sc_title.add_css_class("heading");
    sc_title.set_xalign(0.0);
    sc_title.set_hexpand(true);
    let close_sc = gtk4::Button::new();
    close_sc.add_css_class("flat");
    close_sc.set_child(Some(&lucide_image(
        VectorIcon::Close,
        15,
        "#8b95a3",
        "window-close-symbolic",
    )));
    {
        let d_ref = dialog.clone();
        close_sc.connect_clicked(move |_| {
            d_ref.close();
        });
    }
    sc_hdr.append(&sc_title);
    sc_hdr.append(&close_sc);
    outer.append(&sc_hdr);

    let hint = gtk4::Label::new(Some(if fr { "Configurables" } else { "Configurable" }));
    hint.add_css_class("caption");
    hint.add_css_class("heading");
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
                b_ref.set_label(if fr { "Appuyez…" } else { "Press keys…" });
                *cap_ref.borrow_mut() = Some((action, b_ref.clone()));
            });
        }
        buttons_list.borrow_mut().push((action, cap_btn.clone()));
        row.append(&lbl);
        row.append(&cap_btn);
        rows_box.append(&row);
    }

    // Fixed shortcuts section
    let fixed_hdr = gtk4::Label::new(Some(if fr { "Fixes" } else { "Fixed" }));
    fixed_hdr.add_css_class("heading");
    fixed_hdr.set_xalign(0.0);
    fixed_hdr.set_margin_top(10);
    rows_box.append(&fixed_hdr);
    for (name, cap) in [
        (catalog.t_or("common.actions.undo", "Undo"), "Ctrl + Z"),
        (catalog.t_or("common.actions.redo", "Redo"), "Ctrl + Shift + Z"),
        (catalog.t_or("common.actions.save", "Save"), "Ctrl + S"),
    ] {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let l = gtk4::Label::new(Some(&name));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        let k = gtk4::Label::new(Some(cap));
        k.add_css_class("openscreen-keycap");
        row.append(&l);
        row.append(&k);
        rows_box.append(&row);
    }

    // Key capture controller on outer container (Escape closes if not capturing)
    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let cap_ref = Rc::clone(&capturing);
        let draft_ref = Rc::clone(&draft);
        let d_weak = dialog.downgrade();
        key_ctrl.connect_key_pressed(move |_ctrl, keyval, _keycode, state| {
            let active = cap_ref.borrow_mut().take();
            if let Some((action, btn)) = active {
                if keyval != gdk::Key::Escape {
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
                        return gtk4::glib::Propagation::Stop;
                    }
                }
                btn.set_label(&draft_ref.borrow().binding_for(action).format_keycap());
                return gtk4::glib::Propagation::Stop;
            }
            if keyval == gdk::Key::Escape {
                if let Some(d) = d_weak.upgrade() {
                    d.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    outer.add_controller(key_ctrl);

    // Footer: Reset to defaults | Cancel | Save
    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let reset_btn = gtk4::Button::with_label(&catalog.t_or(
        "common.actions.resetToDefault",
        "Reset to defaults",
    ));
    reset_btn.add_css_class("flat");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let cancel_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.cancel", "Cancel"));
    let save_btn = gtk4::Button::with_label(&catalog.t_or("common.actions.save", "Save"));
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

    dialog.set_child(Some(&outer));
    dialog
}

/// Recordings Manager & Diagnostics ZIP Dialog backed by `openscreen_app::recordings_store`.
pub fn build_recordings_manager_dialog(
    config_dir: PathBuf,
    on_open_recording: Rc<dyn Fn(PathBuf)>,
    diag_snapshot: DiagnosticsSnapshot,
    catalog: &LocaleCatalog,
) -> adw::Dialog {
    let dialog = adw::Dialog::new();
    dialog.set_title(&catalog.t_or("editor.recordingsDialog.title", "Manage recordings"));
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
    attach_escape_to_close(&outer, &dialog);

    let rec_dir = default_recordings_dir(&config_dir);
    let dir_lbl = gtk4::Label::new(Some(&format!("{}: {}", catalog.t_or("editor.rec.recordingsFolder", "Folder"), rec_dir.display())));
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
        let empty = gtk4::Label::new(Some(&catalog.t_or(
            "editor.recordingsDialog.empty",
            "No recordings found yet.",
        )));
        empty.add_css_class("openscreen-muted");
        list_box.append(&empty);
    } else {
        let open_txt = catalog.t_or("common.actions.open", "Open");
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

            let open_b = gtk4::Button::with_label(&open_txt);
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

    let diag_btn = gtk4::Button::with_label(&catalog.t_or(
        "common.actions.saveDiagnostics",
        "Save Diagnostics",
    ));
    {
        let cfg_dir = config_dir;
        let st_ref = status_lbl.clone();
        diag_btn.connect_clicked(move |_| {
            let bytes = build_diagnostics_zip_from_snapshot(&diag_snapshot);
            let out_path = cfg_dir.join("openscreen-linux-diagnostics.zip");
            let _ = std::fs::create_dir_all(&cfg_dir);
            match std::fs::write(&out_path, &bytes) {
                Ok(()) => st_ref.set_text(&format!(
                    "Saved diagnostics ZIP ({} bytes) → {}",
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

#[cfg(test)]
mod tests {
    use super::{compute_ratio_crop, render_progress_pct};

    #[test]
    fn export_progress_starts_at_zero_and_waits_for_success_before_100() {
        let mut pct = 0;
        for (frame, expected) in [
            (0, 0),
            (2, 1),
            (90, 50),
            (89, 50),
            (179, 99),
            (180, 99),
            (181, 99),
        ] {
            pct = render_progress_pct(pct, frame, 180);
            assert_eq!(pct, expected, "frame {frame}");
        }
    }

    #[test]
    fn ratio_crop_preserves_target_aspect_inside_source_frame() {
        let r_1_1 = compute_ratio_crop(1920.0, 1080.0, 1.0);
        let eff = (r_1_1.width * 1920.0) / (r_1_1.height * 1080.0);
        assert!((eff - 1.0).abs() < 1e-3);
        assert!((r_1_1.x + r_1_1.width * 0.5 - 0.5).abs() < 1e-6);

        let r_9_16 = compute_ratio_crop(1920.0, 1080.0, 9.0 / 16.0);
        let eff_v = (r_9_16.width * 1920.0) / (r_9_16.height * 1080.0);
        assert!((eff_v - 9.0 / 16.0).abs() < 1e-3);
    }
}
