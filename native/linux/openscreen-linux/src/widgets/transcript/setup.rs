//! Inline 10-second presenter video & voice reference widget for Voice & Lip-Sync settings
//! (aligned 1-to-1 with Windows `dialogs_layout::voice_reference` and macOS `NarrationSettingsView`).
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use libadwaita::{self as adw, prelude::*};
use openscreen_app::{
    avatar_store::{self, avatar_capture_prompt, AVATAR_CAPTURE_TARGET_SEC},
    settings_store,
};
use openscreen_core::store::next_unique_id;

use super::*;

fn caption_label(text: &str) -> gtk4::Label {
    let lbl = gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .build();
    lbl.add_css_class("caption");
    lbl.add_css_class("openscreen-muted");
    lbl
}

fn device_row(title: &str, labels: &[String], empty_fallback: &str) -> (gtk4::Box, gtk4::DropDown) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let lbl = gtk4::Label::builder()
        .label(title)
        .xalign(0.0)
        .width_chars(12)
        .build();
    lbl.add_css_class("caption");
    lbl.add_css_class("openscreen-muted");
    let display: Vec<&str> = if labels.is_empty() {
        vec![empty_fallback]
    } else {
        labels.iter().map(String::as_str).collect()
    };
    let dd = gtk4::DropDown::from_strings(&display);
    dd.set_hexpand(true);
    dd.set_sensitive(!labels.is_empty());
    dd.set_cursor_from_name(Some("pointer"));
    row.append(&lbl);
    row.append(&dd);
    (row, dd)
}

struct CaptureControl {
    child: Mutex<Option<Child>>,
    cancelled: AtomicBool,
}

impl CaptureControl {
    fn new() -> Self {
        Self {
            child: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        }
    }

    fn stop_and_save(&self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(child) = guard.as_mut() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(b"q\n");
                    let _ = stdin.flush();
                }
            }
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.child.lock() {
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }
    }
}

/// Builds the inline `My video reference` (`Ma vidéo de référence`) 10-second capture card
/// embedded directly at the top of AI Settings → Voice & Lip-Sync.
pub(in crate::widgets) fn build_inline_reference_card(
    dialog: &adw::Dialog,
    config_dir: PathBuf,
    locale: &str,
) -> gtk4::Box {
    let fr = locale.starts_with("fr");
    let target_sec = AVATAR_CAPTURE_TARGET_SEC as u32;
    let prompt = avatar_capture_prompt(locale);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    card.add_css_class("openscreen-card");

    // Header row: "My video reference" + status pill
    let hdr_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let hdr_lbl = gtk4::Label::builder()
        .label(if fr {
            "Ma vidéo de référence"
        } else {
            "My video reference"
        })
        .xalign(0.0)
        .hexpand(true)
        .build();
    hdr_lbl.add_css_class("heading");

    let badge = gtk4::Label::new(None);
    badge.add_css_class("openscreen-badge");
    hdr_row.append(&hdr_lbl);
    hdr_row.append(&badge);
    card.append(&hdr_row);

    // Error banner (hidden unless a capture/import error occurs)
    let error_lbl = gtk4::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    error_lbl.add_css_class("caption");
    error_lbl.add_css_class("error");
    card.append(&error_lbl);

    // Main horizontal layout: 114x114 preview on left, controls / recording prompt on right
    let main_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);

    // Square 114x114 preview frame
    let preview_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    preview_box.set_size_request(114, 114);
    preview_box.set_halign(gtk4::Align::Start);
    preview_box.set_valign(gtk4::Align::Start);
    preview_box.set_vexpand(false);
    preview_box.add_css_class("openscreen-card");

    let preview_stack = gtk4::Stack::new();
    preview_stack.set_size_request(106, 106);

    let empty_preview = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    empty_preview.set_halign(gtk4::Align::Center);
    empty_preview.set_valign(gtk4::Align::Center);
    empty_preview.append(&gtk4::Image::from_icon_name("camera-video-symbolic"));
    empty_preview.append(&caption_label(if fr {
        "Aucune vidéo"
    } else {
        "No video"
    }));
    preview_stack.add_named(&empty_preview, Some("empty"));

    let portrait_pic = gtk4::Picture::new();
    portrait_pic.set_size_request(106, 106);
    portrait_pic.set_content_fit(gtk4::ContentFit::Cover);
    preview_stack.add_named(&portrait_pic, Some("portrait"));

    let rec_preview = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    rec_preview.set_halign(gtk4::Align::Center);
    rec_preview.set_valign(gtk4::Align::Center);
    let rec_timer_lbl = gtk4::Label::new(Some(&format!("● 0:00 / 0:{target_sec:02}")));
    rec_timer_lbl.add_css_class("caption");
    let rec_progress = gtk4::ProgressBar::new();
    rec_progress.set_size_request(92, -1);
    rec_preview.append(&gtk4::Image::from_icon_name("media-record-symbolic"));
    rec_preview.append(&rec_timer_lbl);
    rec_preview.append(&rec_progress);
    preview_stack.add_named(&rec_preview, Some("recording"));

    preview_box.append(&preview_stack);
    main_row.append(&preview_box);

    // Right column switches cleanly between idle controls and inline 10s recording prompt
    let right_stack = gtk4::Stack::new();
    right_stack.set_hexpand(true);

    // --- Idle controls ---
    let idle_col = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let cameras = Rc::new(crate::webcam::enumerate_v4l2_devices());
    let microphones = Rc::new(crate::capture::enumerate_linux_microphones());
    let cam_labels: Vec<String> = cameras.iter().map(|c| c.name.clone()).collect();
    let mut mic_labels = vec![if fr {
        "Par défaut".to_string()
    } else {
        "System default".to_string()
    }];
    mic_labels.extend(microphones.iter().map(|m| m.display_name.clone()));

    let (cam_row, cam_dd) = device_row(
        if fr { "Caméra" } else { "Camera" },
        &cam_labels,
        if fr {
            "Aucune caméra détectée"
        } else {
            "No camera found"
        },
    );
    let (mic_row, mic_dd) = device_row(
        if fr { "Micro" } else { "Microphone" },
        &mic_labels,
        if fr {
            "Aucun micro détecté"
        } else {
            "No microphone found"
        },
    );
    idle_col.append(&cam_row);
    idle_col.append(&mic_row);

    let idle_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let record_btn = gtk4::Button::new();
    record_btn.set_hexpand(true);
    record_btn.set_sensitive(!cameras.is_empty());
    record_btn.set_cursor_from_name(Some("pointer"));

    let import_btn = gtk4::Button::with_label(if fr {
        "Importer une voix…"
    } else {
        "Import voice…"
    });
    import_btn.add_css_class("openscreen-seg-btn");
    import_btn.set_cursor_from_name(Some("pointer"));

    let delete_btn = gtk4::Button::with_label(if fr { "Supprimer" } else { "Delete" });
    delete_btn.add_css_class("destructive-action");
    delete_btn.set_cursor_from_name(Some("pointer"));

    idle_actions.append(&record_btn);
    idle_actions.append(&import_btn);
    idle_actions.append(&delete_btn);
    idle_col.append(&idle_actions);
    right_stack.add_named(&idle_col, Some("idle"));

    // --- Recording inline prompt + Stop & Save / Cancel ---
    let rec_col = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let script_lbl = gtk4::Label::builder()
        .label(prompt.script)
        .xalign(0.0)
        .wrap(true)
        .build();
    script_lbl.add_css_class("openscreen-card");
    rec_col.append(&script_lbl);

    let rec_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let stop_save_btn = gtk4::Button::with_label(if fr {
        "Terminer et garder"
    } else {
        "Stop and save"
    });
    stop_save_btn.add_css_class("openscreen-export-btn");
    stop_save_btn.set_hexpand(true);
    stop_save_btn.set_cursor_from_name(Some("pointer"));
    let cancel_rec_btn = gtk4::Button::with_label(if fr { "Annuler" } else { "Cancel" });
    cancel_rec_btn.add_css_class("openscreen-seg-btn");
    cancel_rec_btn.set_cursor_from_name(Some("pointer"));
    rec_actions.append(&stop_save_btn);
    rec_actions.append(&cancel_rec_btn);
    rec_col.append(&rec_actions);
    right_stack.add_named(&rec_col, Some("recording"));

    main_row.append(&right_stack);
    card.append(&main_row);

    // Footer helper note
    let note_lbl = caption_label("");
    card.append(&note_lbl);

    // Shared UI refresh closure
    let refresh_ui: Rc<dyn Fn(bool)> = {
        let cfg = config_dir.clone();
        let badge = badge.clone();
        let preview_stack = preview_stack.clone();
        let portrait_pic = portrait_pic.clone();
        let right_stack = right_stack.clone();
        let record_btn = record_btn.clone();
        let import_btn = import_btn.clone();
        let delete_btn = delete_btn.clone();
        let note_lbl = note_lbl.clone();
        let instruction = prompt.instruction.to_string();
        Rc::new(move |recording: bool| {
            let prof = avatar_store::load_avatar_profile(&cfg);
            let has_video = prof.has_video_sample();
            let has_voice = prof.has_voice_sample();
            let has_any = has_video || has_voice || prof.has_portrait();

            badge.remove_css_class("openscreen-badge-accent");
            badge.remove_css_class("openscreen-badge-muted");
            if recording {
                badge.set_text(if fr {
                    "Enregistrement"
                } else {
                    "Recording"
                });
                badge.add_css_class("openscreen-badge-accent");
                preview_stack.set_visible_child_name("recording");
                right_stack.set_visible_child_name("recording");
                note_lbl.set_text(&instruction);
                return;
            }

            right_stack.set_visible_child_name("idle");
            let badge_txt = match (has_video, has_voice, has_any) {
                (true, true, _) => {
                    badge.add_css_class("openscreen-badge-accent");
                    if fr {
                        "Vidéo et voix prêtes"
                    } else {
                        "Video and voice ready"
                    }
                }
                (true, false, _) => {
                    badge.add_css_class("openscreen-badge-accent");
                    if fr { "Vidéo prête" } else { "Video ready" }
                }
                (false, _, true) => {
                    badge.add_css_class("openscreen-badge-muted");
                    if fr {
                        "Vidéo manquante"
                    } else {
                        "Video missing"
                    }
                }
                _ => {
                    badge.add_css_class("openscreen-badge-muted");
                    if fr { "Facultatif" } else { "Optional" }
                }
            };
            badge.set_text(badge_txt);

            if let Some(p_path) = prof.portrait_path.as_deref() {
                if Path::new(p_path).is_file() {
                    portrait_pic.set_filename(Some(p_path));
                    preview_stack.set_visible_child_name("portrait");
                } else {
                    preview_stack.set_visible_child_name("empty");
                }
            } else {
                preview_stack.set_visible_child_name("empty");
            }

            record_btn.remove_css_class("openscreen-export-btn");
            record_btn.remove_css_class("openscreen-seg-btn");
            if has_video {
                record_btn.set_label(&if fr {
                    format!("Refaire la prise · {target_sec} s")
                } else {
                    format!("Re-record · {target_sec}s")
                });
                record_btn.add_css_class("openscreen-seg-btn");
            } else {
                record_btn.set_label(&if fr {
                    format!("Enregistrer · {target_sec} s")
                } else {
                    format!("Record · {target_sec}s")
                });
                record_btn.add_css_class("openscreen-export-btn");
            }

            import_btn.set_visible(!has_any);
            delete_btn.set_visible(has_any);

            let note = if has_video {
                if fr {
                    "La prise est enregistrée sur cet appareil et disponible dans tous vos projets."
                } else {
                    "Saved on this device and available across projects."
                }
            } else if has_any {
                if fr {
                    "Vos fichiers sont conservés. Ajoutez une vidéo pour les clips sans caméra."
                } else {
                    "Your existing files are saved. Record a video for clips without a camera."
                }
            } else if fr {
                "Lisez un court texte face à la caméra. La prise reste sur cet appareil."
            } else {
                "Read a short prompt on camera. Your take is saved on this device."
            };
            note_lbl.set_text(note);
        })
    };
    refresh_ui(false);

    let active_capture: Rc<RefCell<Option<Arc<CaptureControl>>>> = Rc::new(RefCell::new(None));

    // Wire Record · 10s
    {
        let cameras = Rc::clone(&cameras);
        let microphones = Rc::clone(&microphones);
        let cam_dd = cam_dd.clone();
        let mic_dd = mic_dd.clone();
        let cfg = config_dir.clone();
        let owner = dialog.downgrade();
        let refresh = Rc::clone(&refresh_ui);
        let active_cap = Rc::clone(&active_capture);
        let err_lbl = error_lbl.clone();
        let timer_lbl = rec_timer_lbl.clone();
        let progress = rec_progress.clone();
        let script = prompt.script.to_string();
        record_btn.connect_clicked(move |_| {
            let Some(camera) = cameras.get(cam_dd.selected() as usize) else {
                return;
            };
            let cam_path = camera.path.clone();
            let mic_node = mic_dd
                .selected()
                .checked_sub(1)
                .and_then(|i| microphones.get(i as usize))
                .map(|m| m.node_name.clone())
                .unwrap_or_else(|| "default".into());

            err_lbl.set_visible(false);
            err_lbl.set_text("");
            timer_lbl.set_text(&format!("● 0:00 / 0:{target_sec:02}"));
            progress.set_fraction(0.0);
            refresh(true);

            let ctrl = Arc::new(CaptureControl::new());
            *active_cap.borrow_mut() = Some(Arc::clone(&ctrl));
            if let Some(d) = owner.upgrade() {
                d.set_can_close(false);
            }

            let (tx, rx) = mpsc::channel();
            let target_dir = cfg.clone();
            let script_str = script.clone();
            let worker_ctrl = Arc::clone(&ctrl);
            let started = Instant::now();
            std::thread::spawn(move || {
                let res = record_sample_controlled(
                    &target_dir,
                    &cam_path,
                    &mic_node,
                    &script_str,
                    fr,
                    &worker_ctrl,
                );
                let _ = tx.send(res);
            });

            let refresh_done = Rc::clone(&refresh);
            let err_done = err_lbl.clone();
            let timer_done = timer_lbl.clone();
            let prog_done = progress.clone();
            let active_done = Rc::clone(&active_cap);
            let owner_done = owner.clone();
            let ctrl_done = Arc::clone(&ctrl);
            glib::timeout_add_local(Duration::from_millis(120), move || {
                match rx.try_recv() {
                    Ok(Ok(())) => {
                        err_done.set_visible(false);
                    }
                    Ok(Err(err)) => {
                        if !ctrl_done.cancelled.load(Ordering::SeqCst) {
                            err_done.set_text(&format!("{err:#}"));
                            err_done.set_visible(true);
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if !ctrl_done.cancelled.load(Ordering::SeqCst) {
                            err_done.set_text(if fr {
                                "Enregistrement interrompu."
                            } else {
                                "Recording interrupted."
                            });
                            err_done.set_visible(true);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        let target_f64 = f64::from(AVATAR_CAPTURE_TARGET_SEC);
                        let sec = started.elapsed().as_secs_f64().min(target_f64);
                        timer_done.set_text(&format!("● 0:{:02} / 0:{target_sec:02}", sec as u32));
                        prog_done.set_fraction((sec / target_f64).clamp(0.0, 1.0));
                        return glib::ControlFlow::Continue;
                    }
                }
                *active_done.borrow_mut() = None;
                if let Some(d) = owner_done.upgrade() {
                    d.set_can_close(true);
                }
                refresh_done(false);
                glib::ControlFlow::Break
            });
        });
    }

    // Wire Stop & Save and Cancel buttons
    {
        let active_cap = Rc::clone(&active_capture);
        stop_save_btn.connect_clicked(move |_| {
            if let Some(ctrl) = active_cap.borrow().as_ref() {
                ctrl.stop_and_save();
            }
        });
    }
    {
        let active_cap = Rc::clone(&active_capture);
        cancel_rec_btn.connect_clicked(move |_| {
            if let Some(ctrl) = active_cap.borrow().as_ref() {
                ctrl.cancel();
            }
        });
    }

    // Wire Import voice…
    {
        let cfg = config_dir.clone();
        let refresh = Rc::clone(&refresh_ui);
        let err_lbl = error_lbl.clone();
        import_btn.connect_clicked(move |btn| {
            let chooser = gtk4::FileDialog::builder()
                .title(if fr {
                    "Importer un échantillon vocal"
                } else {
                    "Import voice sample"
                })
                .modal(true)
                .build();
            let filter = gtk4::FileFilter::new();
            filter.set_name(Some("Audio / Video"));
            for pat in ["*.wav", "*.mp3", "*.m4a", "*.mp4", "*.mov", "*.ogg", "*.flac"] {
                filter.add_pattern(pat);
            }
            let list = gtk4::gio::ListStore::new::<gtk4::FileFilter>();
            list.append(&filter);
            chooser.set_filters(Some(&list));

            let parent_win = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let cfg_c = cfg.clone();
            let refresh_c = Rc::clone(&refresh);
            let err_c = err_lbl.clone();
            chooser.open(parent_win.as_ref(), gtk4::gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        match avatar_store::import_avatar_voice_sample(&cfg_c, &path, None) {
                            Ok(_) => {
                                err_c.set_visible(false);
                                refresh_c(false);
                            }
                            Err(e) => {
                                err_c.set_text(&format!("{e:#}"));
                                err_c.set_visible(true);
                            }
                        }
                    }
                }
            });
        });
    }

    // Wire Delete with confirmation
    {
        let cfg = config_dir.clone();
        let refresh = Rc::clone(&refresh_ui);
        let err_lbl = error_lbl.clone();
        delete_btn.connect_clicked(move |btn| {
            let confirm = gtk4::AlertDialog::builder()
                .message(if fr {
                    "Supprimer votre vidéo de référence de cet appareil ?"
                } else {
                    "Delete your video reference from this device?"
                })
                .cancel_button(0)
                .default_button(0)
                .build();
            confirm.set_buttons(if fr {
                &["Annuler", "Supprimer"]
            } else {
                &["Cancel", "Delete"]
            });
            let owner = btn.root().and_then(|r| r.downcast::<gtk4::Window>().ok());
            let cfg_c = cfg.clone();
            let refresh_c = Rc::clone(&refresh);
            let err_c = err_lbl.clone();
            confirm.choose(owner.as_ref(), gtk4::gio::Cancellable::NONE, move |result| {
                if matches!(result, Ok(1)) {
                    match avatar_store::clear_avatar_profile(&cfg_c) {
                        Ok(_) => {
                            err_c.set_visible(false);
                            refresh_c(false);
                        }
                        Err(e) => {
                            err_c.set_text(&format!("{e:#}"));
                            err_c.set_visible(true);
                        }
                    }
                }
            });
        });
    }

    card
}

/// Capture video and audio simultaneously in an isolated workspace. A device
/// failure, cancel, or silent track must not replace the previous reusable sample.
fn record_sample_controlled(
    config: &Path,
    camera: &Path,
    mic: &str,
    script: &str,
    fr: bool,
    ctrl: &CaptureControl,
) -> Result<()> {
    let ffmpeg = settings_store::find_ffmpeg_binary().context("FFmpeg is missing")?;
    let dir = config.join(next_unique_id("avatar-take"));
    std::fs::create_dir_all(&dir)?;
    let video = dir.join("sample.mp4");
    let audio = dir.join("sample.wav");
    let portrait = dir.join("sample.png");
    let result = (|| {
        let duration = AVATAR_CAPTURE_TARGET_SEC.to_string();
        let child = Command::new(&ffmpeg)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .args(["-hide_banner", "-loglevel", "error", "-f", "v4l2", "-i"])
            .arg(camera)
            .args([
                "-f",
                "pulse",
                "-i",
                mic,
                "-t",
                &duration,
                "-map",
                "0:v:0",
                "-c:v",
                "libopenh264",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "4M",
                "-movflags",
                "+faststart",
            ])
            .arg(&video)
            .args([
                "-t",
                &duration,
                "-map",
                "1:a:0",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&audio)
            .spawn()?;

        {
            let mut guard = ctrl.child.lock().unwrap();
            *guard = Some(child);
        }

        let output = loop {
            if let Ok(mut guard) = ctrl.child.lock() {
                if let Some(ch) = guard.as_mut() {
                    if ch.try_wait()?.is_some() {
                        let ch = guard.take().unwrap();
                        break ch.wait_with_output()?;
                    }
                } else {
                    anyhow::bail!("Capture interrupted");
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        };

        ensure!(!ctrl.cancelled.load(Ordering::SeqCst), "Capture cancelled");
        ensure!(
            output.status.success(),
            "{} {}",
            if fr {
                "Échec de la caméra ou du micro."
            } else {
                "Camera or microphone failed."
            },
            String::from_utf8_lossy(&output.stderr)
        );
        let wav = std::fs::read(&audio)?;
        ensure!(
            audible(&wav),
            "{}",
            if fr {
                "Aucun son détecté. Vérifiez le micro."
            } else {
                "No sound detected. Check the microphone."
            }
        );
        let frame = Command::new(ffmpeg)
            .args(["-nostdin", "-loglevel", "error", "-ss", "0.5", "-i"])
            .arg(&video)
            .args(["-frames:v", "1"])
            .arg(&portrait)
            .output()?;
        ensure!(
            frame.status.success(),
            "{}",
            String::from_utf8_lossy(&frame.stderr)
        );
        let png = std::fs::read(&portrait)?;
        avatar_store::save_avatar_capture_bundle(config, Some(&png), &audio, script, Some(&video))?;
        Ok(())
    })();
    for file in [audio, video, portrait] {
        let _ = std::fs::remove_file(file);
    }
    let _ = std::fs::remove_dir(dir);
    result
}

fn audible(wav: &[u8]) -> bool {
    // At least 100 ms of speech above -48 dBFS, ignoring the WAV header.
    wav.get(1024..).is_some_and(|samples| {
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|s| i16::from_le_bytes(**s).unsigned_abs() > 130)
            .nth(1599)
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_empty_silent_or_single_click_samples() {
        assert!(!super::audible(&[]));
        let mut bytes = vec![0; 32000];
        assert!(!super::audible(&bytes));
        bytes[3000..3010].fill(32);
        assert!(!super::audible(&bytes));
        bytes[3000..9000].fill(32);
        assert!(super::audible(&bytes));
    }
}
