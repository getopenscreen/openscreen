//! Shared Voice & Lip-Sync preferences for the editor and Transcript.
use std::{path::Path, process::Command, sync::mpsc, time::Instant};

use anyhow::{ensure, Context, Result};
use libadwaita::{self as adw, prelude::*};
use openscreen_app::{
    avatar_store::{self, avatar_capture_prompt, AVATAR_CAPTURE_TARGET_SEC},
    settings_store::{
        self, PersistedNativeSettings, FAL_LIPSYNC_MODES, FAL_VIDEO_MODELS, FAL_VIDEO_RESOLUTIONS,
        FAL_VOICE_MODELS,
    },
};
use openscreen_core::{
    secrets::{SecretStore, SecretString},
    store::next_unique_id,
};

use super::*;

fn label(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .build()
}

fn chooser(
    root: &gtk4::Box,
    title: &str,
    values: &[(&str, &str)],
    current: &str,
) -> gtk4::DropDown {
    let labels: Vec<_> = values.iter().map(|(_, label)| *label).collect();
    let dropdown = gtk4::DropDown::from_strings(&labels);
    dropdown.set_selected(
        values
            .iter()
            .position(|(id, _)| *id == current)
            .unwrap_or(0) as u32,
    );
    dropdown.set_hexpand(true);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let title = label(title);
    title.set_width_chars(16);
    row.append(&title);
    row.append(&dropdown);
    root.append(&row);
    dropdown
}

pub(in crate::widgets) fn present(
    parent: &impl IsA<gtk4::Widget>,
    vault: Rc<LinuxSecretServiceStore>,
    settings: Rc<RefCell<PersistedNativeSettings>>,
    config: PathBuf,
    locale: &str,
) {
    let fr = locale.starts_with("fr");
    let title = if fr {
        "Voix et synchronisation labiale"
    } else {
        "Voice & Lip-Sync"
    };
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(554);
    dialog.set_content_height(580);
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 9);
    root.set_margin_start(20);
    root.set_margin_end(20);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    let hdr = label(title);
    hdr.add_css_class("title-3");
    root.append(&hdr);
    let key = gtk4::PasswordEntry::new();
    key.set_show_peek_icon(true);
    let present = matches!(
        settings_store::resolve_tts_api_key(vault.as_ref(), "fal"),
        Ok((Some(_), _))
    );
    key.set_placeholder_text(Some(match (present, fr) {
        (true, true) => "Clé fal.ai configurée · saisir pour modifier",
        (false, true) => "Clé API fal.ai",
        (true, false) => "fal.ai configured · type to change",
        (false, false) => "fal.ai API key",
    }));
    root.append(&key);
    let audio = settings.borrow().tts_audio_config.clone();
    let voice = chooser(
        &root,
        if fr { "Voix" } else { "Voice" },
        FAL_VOICE_MODELS,
        &audio.fal_voice_model,
    );
    let camera = chooser(&root, "Lip-sync", FAL_VIDEO_MODELS, &audio.fal_video_model);
    let sizes: Vec<_> = FAL_VIDEO_RESOLUTIONS.iter().map(|v| (*v, *v)).collect();
    let size = chooser(
        &root,
        if fr { "Résolution" } else { "Resolution" },
        &sizes,
        &audio.fal_video_resolution,
    );
    let mode = chooser(
        &root,
        if fr {
            "Si la voix dépasse"
        } else {
            "Longer speech"
        },
        FAL_LIPSYNC_MODES,
        &audio.fal_lipsync_mode,
    );

    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let avatar = label(if fr { "Mon avatar" } else { "My avatar" });
    avatar.add_css_class("heading");
    root.append(&avatar);
    let prompt = avatar_capture_prompt(locale);
    root.append(&label(prompt.instruction));
    root.append(&label(prompt.script));
    let cameras = crate::webcam::enumerate_v4l2_devices();
    let microphones = crate::capture::enumerate_linux_microphones();
    let video_labels: Vec<_> = cameras.iter().map(|v| ("", v.name.as_str())).collect();
    let video = chooser(
        &root,
        if fr { "Caméra" } else { "Camera" },
        &video_labels,
        "",
    );
    let mut mic_labels = vec![("", if fr { "Par défaut" } else { "System default" })];
    mic_labels.extend(
        microphones
            .iter()
            .map(|m| (m.node_name.as_str(), m.display_name.as_str())),
    );
    let mic = chooser(
        &root,
        if fr { "Micro" } else { "Microphone" },
        &mic_labels,
        "",
    );
    let profile = avatar_store::load_avatar_profile(&config);
    let ready = profile.has_voice_sample() && profile.has_video_sample();
    let ok = if fr {
        "Avatar enregistré sur cet ordinateur."
    } else {
        "Avatar saved on this computer."
    };
    let status = label(if ready { ok } else { "" });
    status.add_css_class("caption");
    let action_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let record = gtk4::Button::with_label(if fr {
        "Enregistrer 10 s"
    } else {
        "Record 10 s"
    });
    record.set_sensitive(!cameras.is_empty());
    let delete = gtk4::Button::with_label(if fr { "Supprimer" } else { "Delete" });
    delete.set_sensitive(
        profile.has_video_sample() || profile.has_voice_sample() || profile.has_portrait(),
    );
    if cameras.is_empty() {
        root.append(&label(if fr {
            "Aucune caméra accessible. Vérifiez le branchement et les autorisations."
        } else {
            "No camera available. Check the connection and permissions."
        }));
    }
    let save = gtk4::Button::with_label(if fr {
        "Enregistrer les réglages"
    } else {
        "Save settings"
    });
    save.add_css_class("suggested-action");
    save.set_hexpand(true);
    action_row.append(&record);
    action_row.append(&delete);
    action_row.append(&save);
    root.append(&status);
    root.append(&action_row);
    crate::theme::apply_interactive_cursors(&root);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .min_content_height(0)
        .child(&root)
        .build();
    dialog.set_child(Some(&scroll));

    let target = config.clone();
    let state = status.clone();
    delete.connect_clicked(move |button| {
        let confirm = gtk4::AlertDialog::builder()
            .message(if fr {
                "Supprimer votre avatar de cet ordinateur ?"
            } else {
                "Delete your avatar from this computer?"
            })
            .cancel_button(0)
            .default_button(0)
            .build();
        confirm.set_buttons(if fr {
            &["Annuler", "Supprimer"]
        } else {
            &["Cancel", "Delete"]
        });
        let owner = button
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok());
        let target = target.clone();
        let state = state.clone();
        let button = button.clone();
        confirm.choose(
            owner.as_ref(),
            gtk4::gio::Cancellable::NONE,
            move |result| {
                if matches!(result, Ok(1)) {
                    match avatar_store::clear_avatar_profile(&target) {
                        Ok(_) => {
                            state.set_text("");
                            button.set_sensitive(false);
                        }
                        Err(e) => state.set_text(&e.to_string()),
                    }
                }
            },
        );
    });
    let target = config.clone();
    let state = status.clone();
    let owner = dialog.downgrade();
    record.connect_clicked(move |button| {
        let Some(camera) = cameras.get(video.selected() as usize) else {
            return;
        };
        let Some(owner) = owner.upgrade() else { return };
        let camera = camera.path.clone();
        let input = mic
            .selected()
            .checked_sub(1)
            .and_then(|i| microphones.get(i as usize))
            .map(|m| m.node_name.clone())
            .unwrap_or_else(|| "default".into());
        let target = target.clone();
        let (tx, rx) = mpsc::channel();
        owner.set_can_close(false);
        action_row.set_sensitive(false);
        let started = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(record_sample(&target, &camera, &input, prompt.script, fr));
        });
        let state = state.clone();
        let row = action_row.clone();
        let delete = delete.clone();
        button.grab_focus();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    state.set_text(ok);
                    delete.set_sensitive(true);
                }
                Ok(Err(err)) => state.set_text(&format!("{err:#}")),
                Err(mpsc::TryRecvError::Disconnected) => state.set_text(if fr {
                    "Enregistrement interrompu."
                } else {
                    "Recording interrupted."
                }),
                Err(mpsc::TryRecvError::Empty) => {
                    let seconds = started
                        .elapsed()
                        .as_secs()
                        .min(AVATAR_CAPTURE_TARGET_SEC as u64);
                    state.set_text(&format!("●  {seconds} / {AVATAR_CAPTURE_TARGET_SEC} s"));
                    return glib::ControlFlow::Continue;
                }
            }
            row.set_sensitive(true);
            owner.set_can_close(true);
            glib::ControlFlow::Break
        });
    });
    let owner = dialog.downgrade();
    save.connect_clicked(move |_| {
        let update = || -> Result<()> {
            let mut next = settings.borrow().clone();
            let audio = &mut next.tts_audio_config;
            audio.fal_voice_model = FAL_VOICE_MODELS[voice.selected() as usize].0.into();
            audio.fal_video_model = FAL_VIDEO_MODELS[camera.selected() as usize].0.into();
            audio.fal_video_resolution = FAL_VIDEO_RESOLUTIONS[size.selected() as usize].into();
            audio.fal_lipsync_mode = FAL_LIPSYNC_MODES[mode.selected() as usize].0.into();
            if !key.text().trim().is_empty() {
                vault.set_secret(
                    &settings_store::tts_secret_account("fal"),
                    &SecretString::new(key.text().trim().to_owned()),
                )?;
            }
            settings_store::save_persisted_settings(&config, &next)?;
            settings.replace(next);
            Ok(())
        };
        match update() {
            Err(e) => status.set_text(&e.to_string()),
            Ok(()) => {
                if let Some(owner) = owner.upgrade() {
                    owner.close();
                }
            }
        }
    });
    crate::theme::present_responsive_dialog(&dialog, parent);
}

/// Capture video and audio simultaneously in an isolated workspace. A device
/// failure or silent track must not replace the previous reusable sample.
fn record_sample(config: &Path, camera: &Path, mic: &str, script: &str, fr: bool) -> Result<()> {
    let ffmpeg = settings_store::find_ffmpeg_binary().context("FFmpeg is missing")?;
    let dir = config.join(next_unique_id("avatar-take"));
    std::fs::create_dir_all(&dir)?;
    let video = dir.join("sample.mp4");
    let audio = dir.join("sample.wav");
    let portrait = dir.join("sample.png");
    let result = (|| {
        let duration = AVATAR_CAPTURE_TARGET_SEC.to_string();
        let capture = Command::new("timeout")
            .arg("30s")
            .arg(&ffmpeg)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "v4l2",
                "-i",
            ])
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
            .output()?;
        ensure!(
            capture.status.success(),
            "{} {}",
            if fr {
                "Échec de la caméra ou du micro."
            } else {
                "Camera or microphone failed."
            },
            String::from_utf8_lossy(&capture.stderr)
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
