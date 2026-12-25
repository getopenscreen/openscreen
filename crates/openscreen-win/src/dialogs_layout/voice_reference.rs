//! The same reference is available to every project, independently of the fal.ai key.
use super::*;
use crate::avatar_store::{avatar_capture_prompt, AVATAR_CAPTURE_TARGET_SEC};

pub(super) fn layout(
    state: &EditorPilotState,
    controls: &mut Vec<PanelControl>,
    x: f32,
    mut y: f32,
    width: f32,
) -> f32 {
    use InspectorControlAction as Action;
    use PanelControlKind as Kind;
    let av = &state.avatar_profile;
    let recording = state.avatar_capture_recording;
    let video = crate::narration_media::saved_video(state).is_some();
    let voice = av.has_voice_sample();
    let saved = video || voice || av.has_portrait();
    let target = AVATAR_CAPTURE_TARGET_SEC as u32;
    let elapsed = state
        .avatar_capture_elapsed_sec
        .clamp(0.0, AVATAR_CAPTURE_TARGET_SEC);
    let fr = state.locale.starts_with("fr");
    let tr = |en: &'static str, fr_text: &'static str| if fr { fr_text } else { en };

    let item = |name: &str, x, y, width, height, label: &str| PanelControl {
        id: format!("dlg.set.av.{name}"),
        rect: RectF {
            x,
            y,
            width,
            height,
        },
        label: label.to_owned(),
        value_label: String::new(),
        kind: Kind::SectionHeader,
        visual: ControlVisual::Default,
        action: Action::None,
        active: false,
        slider_frac: 0.0,
        swatch_colors: None,
    };
    let badge = match (recording, video, voice, saved) {
        (true, ..) => tr("Recording", "Enregistrement"),
        (_, true, true, _) => tr("Video and voice ready", "Vidéo et voix prêtes"),
        (_, true, false, _) => tr("Video ready", "Vidéo prête"),
        (_, false, _, _)
            if crate::narration_media::setup_needed(state)
                == Some(crate::narration_media::Setup::Video) =>
        {
            tr("Video required", "Vidéo requise")
        }
        (_, false, _, true) => tr("Video missing", "Vidéo manquante"),
        _ => tr("Optional", "Facultatif"),
    };
    controls.push(PanelControl {
        active: video && !recording,
        value_label: badge.into(),
        ..item(
            "hdr",
            x,
            y,
            width,
            24.,
            tr("My video reference", "Ma vidéo de référence"),
        )
    });
    y += 32.;
    if state.avatar_capture_error && !recording {
        controls.push(PanelControl {
            visual: ControlVisual::DashedNotice,
            active: true,
            ..item("captureError", x, y, width, 60., &state.avatar_status_msg)
        });
        y += 68.;
    }
    let size = 114.;
    let right = x + size + 14.;
    let w = width - size - 14.;
    controls.push(PanelControl {
        active: recording,
        visual: ControlVisual::ReferenceVideoFrame,
        slider_frac: if recording {
            elapsed / AVATAR_CAPTURE_TARGET_SEC
        } else {
            0.
        },
        value_label: if recording {
            format!("● 0:{:02} / 0:{target:02}", elapsed as u32)
        } else if video {
            "✓".into()
        } else {
            String::new()
        },
        ..item(
            "preview",
            x,
            y,
            size,
            size,
            av.portrait_path.as_deref().unwrap_or_default(),
        )
    });
    let row = y + 80.;
    if recording {
        let prompt = avatar_capture_prompt(&state.locale);
        controls.push(PanelControl {
            visual: ControlVisual::DashedNotice,
            active: true,
            ..item("script", right, y, w, 74., prompt.script)
        });
        controls.push(PanelControl {
            kind: Kind::ActionButton,
            active: true,
            action: Action::AvatarStopGuidedCapture,
            ..item(
                "stop",
                right,
                row,
                w - 110.,
                34.,
                tr("Stop and save", "Terminer et garder"),
            )
        });
        controls.push(PanelControl {
            kind: Kind::PillButton,
            action: Action::AvatarCancelGuidedCapture,
            ..item(
                "cancel",
                right + w - 102.,
                row,
                102.,
                34.,
                tr("Cancel", "Annuler"),
            )
        });
    } else {
        for (id, label, name, fallback, kind, dy) in [
            (
                "camera",
                tr("Camera", "Caméra"),
                state.rec_cam_devices.get(state.rec_cam_device_idx),
                tr("No camera found", "Aucune caméra détectée"),
                DropdownKind::RecCamDevice,
                0.,
            ),
            (
                "mic",
                tr("Microphone", "Micro"),
                state.rec_mic_devices.get(state.rec_mic_device_idx),
                tr("No microphone found", "Aucun micro détecté"),
                DropdownKind::RecMicDevice,
                40.,
            ),
        ] {
            controls.push(PanelControl {
                kind: Kind::PillButton,
                value_label: format!("{} ▾", name.map_or(fallback, String::as_str)),
                active: state.open_dropdown.as_ref().is_some_and(|d| d.kind == kind),
                action: Action::OpenDropdown(kind),
                ..item(id, right, y + dy, w, 34., label)
            });
        }
        let label = if video {
            tr("Re-record", "Refaire la prise")
        } else {
            tr("Record", "Enregistrer")
        };
        let duration = if fr {
            format!("{target} s")
        } else {
            format!("{target}s")
        };
        let extra = if saved { 112. } else { 148. };
        controls.push(PanelControl {
            kind: if video {
                Kind::PillButton
            } else {
                Kind::ActionButton
            },
            active: !video,
            action: Action::AvatarStartGuidedCapture,
            ..item(
                "rec",
                right,
                row,
                w - extra - 8.,
                34.,
                &format!("{label} · {duration}"),
            )
        });
        if saved {
            controls.push(PanelControl {
                kind: Kind::ActionButton,
                visual: ControlVisual::DangerOutline,
                action: Action::AvatarClearProfile,
                ..item(
                    "clear",
                    right + w - extra,
                    row,
                    extra,
                    34.,
                    tr("Delete", "Supprimer"),
                )
            });
        } else {
            controls.push(PanelControl {
                kind: Kind::PillButton,
                action: Action::AvatarImportVoice,
                ..item(
                    "importVoice",
                    right + w - extra,
                    row,
                    extra,
                    34.,
                    tr("Import voice…", "Importer une voix…"),
                )
            });
        }
    }
    y += size + 6.;
    let note = if recording {
        avatar_capture_prompt(&state.locale).instruction
    } else if video {
        tr(
            "Saved on this device and available across projects.",
            "La prise est enregistrée sur cet appareil et disponible dans tous vos projets.",
        )
    } else if saved {
        tr(
            "Your existing files are saved. Record a video for clips without a camera.",
            "Vos fichiers sont conservés. Ajoutez une vidéo pour les clips sans caméra.",
        )
    } else {
        tr(
            "Read a short prompt on camera. Your take is saved on this device.",
            "Lisez un court texte face à la caméra. La prise reste sur cet appareil.",
        )
    };
    controls.push(item("readiness", x, y, width, 20., note));
    y + 30.
}

#[cfg(all(test, windows))]
#[test]
fn voice_lipsync_dialog_scales_with_long_devices() {
    let mut state = EditorPilotState::new(
        create_demo_project_document(),
        crate::theme::ThemeMode::Dark,
        "fr",
    );
    state.dialog = ActiveDialog::Settings;
    state.settings_tab = SettingsTab::VoiceLipSync;
    state.rec_cam_devices = vec!["Logitech StreamCam".into()];
    state.rec_mic_devices = vec!["Default (Microphone (Logitech StreamCam))".into()];
    let gpu = crate::win_gpu::ZeroCopyGpuPipeline::new().unwrap();
    for (name, width, height, dpi, recording) in [
        ("voix-lipsync", 1440, 900, 96., false),
        ("voix-lipsync-prise", 1440, 900, 96., true),
        ("voix-lipsync-dpi", 960, 900, 144., false),
    ] {
        state.avatar_capture_recording = recording;
        state.avatar_capture_elapsed_sec = 6.;
        let (mut pixels, layout) = gpu
            .render_to_bgra_pixels(width, height, dpi, &state)
            .unwrap();
        let pane = layout.dialog_panel.unwrap();
        assert!((pane.x + pane.width) * dpi / 96. <= width as f32);
        if dpi == 96. {
            let body = layout.dialog_body_rect.unwrap();
            let hint = layout
                .dialog_controls
                .iter()
                .find(|c| c.id == "dlg.set.tts.syncHint")
                .unwrap();
            assert!(hint.rect.y + hint.rect.height <= body.y + body.height);
        }
        for ctrl in &layout.dialog_controls {
            assert!(
                ctrl.rect.x >= pane.x && ctrl.rect.x + ctrl.rect.width <= pane.x + pane.width,
                "{}",
                ctrl.id
            );
        }
        assert!(layout
            .dialog_controls
            .iter()
            .any(|c| c.id == "dlg.set.tab.voice" && c.active && c.label == "Voix et lip-sync"));
        if recording {
            assert!(layout
                .dialog_controls
                .iter()
                .any(|c| c.id == "dlg.set.av.preview" && c.value_label.contains("0:10")));
        }
        if let Some(dir) = std::env::var_os("OS_PANEL_QA") {
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            let scale = dpi / 96.;
            let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
            image::imageops::crop_imm(
                &image,
                (pane.x * scale) as u32,
                (pane.y * scale) as u32,
                (pane.width * scale) as u32,
                (pane.height * scale) as u32,
            )
            .to_image()
            .save(std::path::Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
        }
    }
}

#[test]
fn voice_lipsync_reading_text_matches_the_saved_transcript_in_every_locale() {
    use crate::{avatar_store::avatar_capture_script_for_locale, theme::SUPPORTED_LOCALES};
    let mut scripts = std::collections::BTreeSet::new();
    for &locale in SUPPORTED_LOCALES {
        let mut state = EditorPilotState::new(
            create_demo_project_document(),
            crate::theme::ThemeMode::Dark,
            locale,
        );
        state.avatar_capture_recording = true;
        let mut controls = Vec::new();
        layout(&state, &mut controls, 0., 0., 574.);
        let text = controls
            .iter()
            .find(|c| c.id == "dlg.set.av.script")
            .unwrap();
        let hint = controls
            .iter()
            .find(|c| c.id == "dlg.set.av.readiness")
            .unwrap();
        assert_eq!(text.label, avatar_capture_script_for_locale(locale));
        assert_eq!(hint.label, avatar_capture_prompt(locale).instruction);
        assert!(scripts.insert(text.label.clone()), "{locale} used fallback");
        assert!(!text.label.contains(&hint.label));
    }
    for (variant, expected) in [
        ("FR_ca", "fr"),
        ("zh-Hant-HK", "zh-TW"),
        ("PT_br", "pt-BR"),
        ("ja", "ja-JP"),
        ("de-AT", "de"),
        ("", "en"),
    ] {
        assert_eq!(
            avatar_capture_script_for_locale(variant),
            avatar_capture_script_for_locale(expected)
        );
    }
}
