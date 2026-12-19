//! Both toolbar clicks and keyboard shortcuts feed the same undoable edits.
use std::{
    cell::RefCell,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context, Result};
use gtk4::{gdk, gio, glib, prelude::*};
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;
use openscreen_app::{
    auto_zoom::plan_auto_zooms_from_cursor_json,
    media_probe::probe_media_metadata,
    recordings_store::default_recordings_dir,
    settings_store::{find_ffmpeg_binary, resolve_ffmpeg_executable},
    transcript_ops::{build_transcript_words, cut_fillers, cut_silences},
};
use openscreen_core::{
    commands::{apply_command_raw, DocumentCommand},
    document::{
        AssetKind, AudioTrackKind, AxcutAsset, AxcutAssetAudio, AxcutDocument, AxcutRange,
        LayoutPreset, ZoomFocusMode,
    },
    layout_regions::add_layout_change,
    store::next_unique_id,
    timeline::pills::sync_speed_cache,
};

use super::TimelineEdit;
use crate::capture::{cursor_sidecar_path_for, enumerate_linux_microphones};
use crate::theme::apply_interactive_cursors;

const VOICEOVER_SAMPLE_RATE: u32 = 48_000;
const VOICEOVER_CHANNELS: u8 = 1;
const WAV_HEADER_MIN_BYTES: u64 = 44;

#[derive(Clone, Copy)]
pub enum Tool {
    Audio,
    RecordVoiceover,
    Speed,
    Layout,
    AutoZoom,
    SmartCuts,
    AutoFocus,
    ClearTimeline,
}

pub type ToolCallback = Rc<dyn Fn(Tool, f64)>;

pub fn tool_callback(
    parent: &impl IsA<gtk4::Window>,
    edit: Rc<dyn Fn(TimelineEdit)>,
) -> ToolCallback {
    let parent = parent.as_ref().clone();
    Rc::new(move |tool, sec| match tool {
        Tool::Audio => {
            let parent = parent.clone();
            let edit = Rc::clone(&edit);
            glib::spawn_future_local(async move {
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("Music and sound effects"));
                filter.add_mime_type("audio/*");
                let chooser = gtk4::FileDialog::builder()
                    .title("Import music or a sound effect")
                    .default_filter(&filter)
                    .build();
                let file = match chooser.open_future(Some(&parent)).await {
                    Ok(file) => file,
                    Err(e)
                        if e.matches(gtk4::DialogError::Dismissed)
                            || e.matches(gtk4::DialogError::Cancelled) =>
                    {
                        return
                    }
                    Err(e) => {
                        show_error(&parent, &e.to_string());
                        return;
                    }
                };
                let Some(path) = file.path() else {
                    show_error(&parent, "Choose a local audio file.");
                    return;
                };
                // Probing can launch FFmpeg. Keep the GTK event loop free.
                let result = gio::spawn_blocking(move || probe_audio(&path)).await;
                match result {
                    Ok(Ok(asset)) => edit(TimelineEdit::ImportAudio(sec, Box::new(asset))),
                    Ok(Err(err)) => show_error(&parent, &err.to_string()),
                    Err(_) => show_error(&parent, "Could not read the audio file."),
                }
            });
        }
        Tool::RecordVoiceover => {
            open_voiceover_dialog(&parent, sec, Rc::clone(&edit));
        }
        Tool::Layout => {
            let edit = Rc::clone(&edit);
            let dialog = adw::Dialog::new();
            dialog.set_title("Change layout here");
            dialog.set_content_width(340);

            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
            card.add_css_class("openscreen-modal-card");
            card.set_margin_top(18);
            card.set_margin_bottom(18);
            card.set_margin_start(20);
            card.set_margin_end(20);

            let title = gtk4::Label::new(Some("Change layout here"));
            title.add_css_class("title-4");
            title.set_xalign(0.0);
            card.append(&title);

            let presets = [
                (LayoutPreset::PictureInPicture, "Picture in picture"),
                (LayoutPreset::DualFrame, "Dual frame"),
                (LayoutPreset::VerticalStack, "Vertical stack"),
                (LayoutPreset::CameraOnly, "Camera only"),
                (LayoutPreset::NoWebcam, "No webcam"),
            ];
            for (preset, label) in presets {
                let b = gtk4::Button::with_label(label);
                b.add_css_class("openscreen-seg-btn");
                let edit_c = Rc::clone(&edit);
                let dlg = dialog.clone();
                b.connect_clicked(move |_| {
                    dlg.close();
                    edit_c(TimelineEdit::Layout(sec, preset));
                });
                card.append(&b);
            }

            let cancel = gtk4::Button::with_label("Cancel");
            cancel.add_css_class("flat");
            {
                let dlg = dialog.clone();
                cancel.connect_clicked(move |_| {
                    dlg.close();
                });
            }
            card.append(&cancel);

            let esc = gtk4::EventControllerKey::new();
            {
                let dlg = dialog.downgrade();
                esc.connect_key_pressed(move |_, keyval, _, _| {
                    if keyval == gdk::Key::Escape {
                        if let Some(d) = dlg.upgrade() {
                            d.close();
                        }
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
            }
            card.add_controller(esc);

            apply_interactive_cursors(&card);
            dialog.set_child(Some(&card));
            dialog.present(Some(&parent));
        }
        Tool::ClearTimeline => {
            let dlg = gtk4::AlertDialog::builder()
                .message("Clear timeline?")
                .detail(
                    "Remove all zooms, trims, speeds, annotations and layout changes. Clips, audio and captions stay.",
                )
                .cancel_button(0)
                .default_button(0)
                .build();
            dlg.set_buttons(&["Cancel", "Clear timeline"]);
            let edit = Rc::clone(&edit);
            dlg.choose(Some(&parent), gio::Cancellable::NONE, move |answer| {
                if matches!(answer, Ok(1)) {
                    edit(TimelineEdit::ClearTimeline);
                }
            });
        }
        Tool::Speed => edit(TimelineEdit::Speed(sec)),
        Tool::AutoZoom => edit(TimelineEdit::AutoZoom),
        Tool::SmartCuts => edit(TimelineEdit::SmartCuts),
        Tool::AutoFocus => edit(TimelineEdit::AutoFocus),
    })
}

#[derive(Clone, Copy)]
enum RecorderStopMode {
    FfmpegStdinQ,
    SigInt,
}

struct VoiceoverTake {
    child: Child,
    stop_mode: RecorderStopMode,
    backend: &'static str,
    path: PathBuf,
    started_at: Instant,
    cleanup_on_drop: bool,
}

impl VoiceoverTake {
    fn cancel_and_cleanup(mut self) {
        self.cleanup_on_drop = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.path);
    }

    fn stop_and_build_asset(mut self) -> Result<AxcutAsset> {
        self.cleanup_on_drop = false;
        match self.stop_mode {
            RecorderStopMode::FfmpegStdinQ => {
                if let Some(mut stdin) = self.child.stdin.take() {
                    let _ = stdin.write_all(b"q\n");
                    let _ = stdin.flush();
                }
            }
            RecorderStopMode::SigInt => {
                let pid = self.child.id() as libc::pid_t;
                // SAFETY: sending SIGINT to our own child process (`pw-record`/`arecord`) so it
                // flushes and finalizes the RIFF/WAV header cleanly before exiting.
                unsafe {
                    libc::kill(pid, libc::SIGINT);
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }

        let size = fs::metadata(&self.path)
            .map(|m| m.len())
            .unwrap_or(0);
        if size <= WAV_HEADER_MIN_BYTES {
            let _ = fs::remove_file(&self.path);
            bail!("No audio was recorded. Check your microphone in Device settings and try again.");
        }

        let fallback_dur =
            (size - WAV_HEADER_MIN_BYTES) as f64 / (f64::from(VOICEOVER_SAMPLE_RATE) * 2.0);
        let probed = probe_media_metadata(&self.path);
        let duration_sec = probed
            .as_ref()
            .and_then(|m| m.duration_sec)
            .filter(|d| d.is_finite() && *d > 0.05)
            .unwrap_or(fallback_dur);
        if duration_sec < 0.08 {
            let _ = fs::remove_file(&self.path);
            bail!("Voiceover recording is too short.");
        }
        let audio = probed.and_then(|m| m.audio).or_else(|| {
            Some(AxcutAssetAudio {
                codec: "pcm_s16le".into(),
                sample_rate: VOICEOVER_SAMPLE_RATE,
                channels: u32::from(VOICEOVER_CHANNELS),
            })
        });
        let total_sec = duration_sec.max(0.0).round() as u64;
        let mins = total_sec / 60;
        let rem = total_sec % 60;
        Ok(AxcutAsset {
            id: next_unique_id("voiceover"),
            label: format!("Voiceover ({mins}:{rem:02})"),
            kind: AssetKind::Audio,
            original_path: self.path.to_string_lossy().into_owned(),
            proxy_path: None,
            waveform_path: None,
            duration_sec: Some(duration_sec),
            size_bytes: Some(size),
            video: None,
            audio,
            transcription_failure: None,
            camera_track: None,
        })
    }
}

impl Drop for VoiceoverTake {
    fn drop(&mut self) {
        if self.cleanup_on_drop {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn fallback_config_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("openscreen");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".config").join("openscreen");
    }
    std::env::temp_dir().join("openscreen")
}

fn spawn_voiceover_capture(device_node: Option<&str>) -> Result<VoiceoverTake> {
    let dir = default_recordings_dir(&fallback_config_dir()).join("voiceovers");
    fs::create_dir_all(&dir).context("Could not create voiceover recordings folder.")?;
    let path = dir.join(format!("{}.wav", next_unique_id("voiceover")));
    let selected_dev = device_node
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));

    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let has_pipewire = runtime_dir
        .as_ref()
        .is_some_and(|d| d.join("pipewire-0").exists());
    let has_pulse = std::env::var_os("PULSE_SERVER").is_some()
        || runtime_dir
            .as_ref()
            .is_some_and(|d| d.join("pulse/native").exists());

    // 1. Prefer native PipeWire (`pw-record`) when PipeWire daemon is active.
    if has_pipewire {
        let mut cmd = Command::new("pw-record");
        cmd.args([
            "--rate",
            &VOICEOVER_SAMPLE_RATE.to_string(),
            "--channels",
            &VOICEOVER_CHANNELS.to_string(),
            "--format",
            "s16",
        ]);
        if let Some(dev) = selected_dev {
            cmd.args(["--target", dev]);
        }
        cmd.arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Ok(child) = cmd.spawn() {
            return Ok(VoiceoverTake {
                child,
                stop_mode: RecorderStopMode::SigInt,
                backend: "PipeWire",
                path,
                started_at: Instant::now(),
                cleanup_on_drop: true,
            });
        }
    }

    // 2. FFmpeg PipeWire-Pulse / PulseAudio or ALSA capture.
    if let Some(ffmpeg) = resolve_ffmpeg_executable().or_else(find_ffmpeg_binary) {
        let (input_fmt, input_dev, backend) = if has_pulse || has_pipewire {
            ("pulse", selected_dev.unwrap_or("default"), "PipeWire/Pulse")
        } else {
            ("alsa", "default", "ALSA")
        };
        let mut cmd = Command::new(ffmpeg);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            input_fmt,
            "-i",
            input_dev,
            "-ac",
            &VOICEOVER_CHANNELS.to_string(),
            "-ar",
            &VOICEOVER_SAMPLE_RATE.to_string(),
            "-flush_packets",
            "1",
            "-c:a",
            "pcm_s16le",
            "-y",
        ])
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        if let Ok(child) = cmd.spawn() {
            return Ok(VoiceoverTake {
                child,
                stop_mode: RecorderStopMode::FfmpegStdinQ,
                backend,
                path,
                started_at: Instant::now(),
                cleanup_on_drop: true,
            });
        }
    }

    // 3. Direct ALSA `arecord` fallback.
    let mut arecord = Command::new("arecord");
    arecord
        .args([
            "-q",
            "-f",
            "S16_LE",
            "-r",
            &VOICEOVER_SAMPLE_RATE.to_string(),
            "-c",
            &VOICEOVER_CHANNELS.to_string(),
            "-t",
            "wav",
        ])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Ok(child) = arecord.spawn() {
        return Ok(VoiceoverTake {
            child,
            stop_mode: RecorderStopMode::SigInt,
            backend: "ALSA",
            path,
            started_at: Instant::now(),
            cleanup_on_drop: true,
        });
    }

    bail!(
        "No PipeWire (pw-record), FFmpeg, or ALSA (arecord) microphone recorder is available."
    )
}

fn measure_wav_progress(path: &Path) -> Option<(f64, f64)> {
    let mut f = fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size <= WAV_HEADER_MIN_BYTES {
        return None;
    }
    let data_bytes = size - WAV_HEADER_MIN_BYTES;
    let chunk_len = data_bytes.min(8192) as usize;
    let mut chunk = vec![0u8; chunk_len];
    f.seek(SeekFrom::End(-(chunk_len as i64))).ok()?;
    f.read_exact(&mut chunk).ok()?;
    let peak = chunk
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p).unsigned_abs())
        .max()
        .unwrap_or(0);
    let secs = data_bytes as f64 / (f64::from(VOICEOVER_SAMPLE_RATE) * 2.0);
    Some((secs, (f64::from(peak) / 32768.0).clamp(0.0, 1.0)))
}

fn open_voiceover_dialog(parent: &gtk4::Window, sec: f64, edit: Rc<dyn Fn(TimelineEdit)>) {
    let dialog = adw::Dialog::new();
    dialog.set_title("Record Voiceover");
    dialog.set_content_width(380);

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.add_css_class("openscreen-modal-card");
    card.set_margin_top(18);
    card.set_margin_bottom(18);
    card.set_margin_start(20);
    card.set_margin_end(20);

    let title = gtk4::Label::new(Some("Record Voiceover"));
    title.add_css_class("title-4");
    title.set_xalign(0.0);
    card.append(&title);

    let mins = (sec.max(0.0) / 60.0).floor() as u64;
    let rem = sec.max(0.0) - (mins as f64) * 60.0;
    let subtitle = gtk4::Label::new(Some(&format!(
        "Narrate from {mins}:{rem:04.1} — adds a voiceover track to the timeline."
    )));
    subtitle.add_css_class("caption");
    subtitle.add_css_class("openscreen-muted");
    subtitle.set_wrap(true);
    subtitle.set_xalign(0.0);
    card.append(&subtitle);

    // Real PipeWire / PulseAudio microphone selector
    let devices = enumerate_linux_microphones();
    let mut dev_labels = vec!["System Default Microphone".to_string()];
    let mut dev_nodes: Vec<Option<String>> = vec![None];
    for dev in &devices {
        dev_labels.push(dev.ui_label(false));
        dev_nodes.push(Some(dev.node_name.clone()));
    }
    let label_refs: Vec<&str> = dev_labels.iter().map(String::as_str).collect();
    let mic_dd = gtk4::DropDown::from_strings(&label_refs);
    mic_dd.set_hexpand(true);
    let dev_nodes = Rc::new(dev_nodes);
    card.append(&mic_dd);

    let level_bar = gtk4::ProgressBar::new();
    level_bar.add_css_class("openscreen-vu-bar");
    level_bar.set_fraction(0.0);
    card.append(&level_bar);

    let status_lbl = gtk4::Label::new(Some("Ready to record"));
    status_lbl.add_css_class("caption");
    status_lbl.add_css_class("monospace");
    status_lbl.set_xalign(0.0);
    status_lbl.set_wrap(true);
    card.append(&status_lbl);

    let action_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    action_row.set_halign(gtk4::Align::End);
    let cancel_btn = gtk4::Button::with_label("Cancel");
    cancel_btn.add_css_class("flat");
    let rec_btn = gtk4::Button::with_label("Start Recording");
    rec_btn.add_css_class("openscreen-export-btn");
    action_row.append(&cancel_btn);
    action_row.append(&rec_btn);
    card.append(&action_row);

    let active_take: Rc<RefCell<Option<VoiceoverTake>>> = Rc::new(RefCell::new(None));

    // Toggle Start Recording <-> Stop & Add
    {
        let take_slot = Rc::clone(&active_take);
        let nodes_ref = Rc::clone(&dev_nodes);
        let dd_ref = mic_dd.clone();
        let st_ref = status_lbl.clone();
        let bar_ref = level_bar.clone();
        let btn_ref = rec_btn.clone();
        let cancel_ref = cancel_btn.clone();
        let dlg_ref = dialog.clone();
        let parent_ref = parent.clone();
        let edit_ref = Rc::clone(&edit);

        rec_btn.connect_clicked(move |_| {
            let existing = take_slot.borrow_mut().take();
            if let Some(take) = existing {
                // Stop recording and attach audio asset asynchronously so UI never stalls.
                btn_ref.set_sensitive(false);
                cancel_ref.set_sensitive(false);
                st_ref.set_text("Finalizing voiceover…");
                let dlg_done = dlg_ref.clone();
                let parent_done = parent_ref.clone();
                let edit_done = Rc::clone(&edit_ref);
                let st_done = st_ref.clone();
                let btn_done = btn_ref.clone();
                let cancel_done = cancel_ref.clone();
                let dd_done = dd_ref.clone();
                glib::spawn_future_local(async move {
                    let result = gio::spawn_blocking(move || take.stop_and_build_asset()).await;
                    match result {
                        Ok(Ok(asset)) => {
                            dlg_done.close();
                            edit_done(TimelineEdit::ImportVoiceover(sec, Box::new(asset)));
                        }
                        Ok(Err(err)) => {
                            dd_done.set_sensitive(true);
                            btn_done.remove_css_class("openscreen-danger-btn");
                            btn_done.add_css_class("openscreen-export-btn");
                            btn_done.set_label("Start Recording");
                            btn_done.set_sensitive(true);
                            cancel_done.set_sensitive(true);
                            st_done.set_text(&err.to_string());
                            show_error(&parent_done, &err.to_string());
                        }
                        Err(_) => {
                            dlg_done.close();
                            show_error(&parent_done, "Voiceover finalization failed.");
                        }
                    }
                });
                return;
            }

            let selected_node = nodes_ref
                .get(dd_ref.selected() as usize)
                .and_then(Option::as_deref);
            match spawn_voiceover_capture(selected_node) {
                Ok(take) => {
                    let started_at = take.started_at;
                    let backend = take.backend;
                    *take_slot.borrow_mut() = Some(take);
                    dd_ref.set_sensitive(false);
                    btn_ref.remove_css_class("openscreen-export-btn");
                    btn_ref.add_css_class("openscreen-danger-btn");
                    btn_ref.set_label("Stop & Add");
                    st_ref.set_text(&format!("● Recording ({backend}) · 0:00.0"));

                    let take_poll = Rc::clone(&take_slot);
                    let st_poll = st_ref.clone();
                    let bar_poll = bar_ref.clone();
                    let btn_poll = btn_ref.clone();
                    let dd_poll = dd_ref.clone();
                    glib::timeout_add_local(Duration::from_millis(80), move || {
                        let mut guard = take_poll.borrow_mut();
                        let Some(t) = guard.as_mut() else {
                            return glib::ControlFlow::Break;
                        };
                        if t.started_at != started_at {
                            return glib::ControlFlow::Break;
                        }
                        let exited = matches!(t.child.try_wait(), Ok(Some(_)));
                        if !exited {
                            let (elapsed, peak) = measure_wav_progress(&t.path)
                                .unwrap_or_else(|| (t.started_at.elapsed().as_secs_f64(), 0.0));
                            let m = (elapsed / 60.0).floor() as u64;
                            let s = elapsed - (m as f64) * 60.0;
                            bar_poll.set_fraction(peak.sqrt().clamp(0.0, 1.0));
                            st_poll
                                .set_text(&format!("● Recording ({}) · {m}:{s:04.1}", t.backend));
                            return glib::ControlFlow::Continue;
                        }
                        if let Some(dead) = guard.take() {
                            dead.cancel_and_cleanup();
                        }
                        dd_poll.set_sensitive(true);
                        btn_poll.remove_css_class("openscreen-danger-btn");
                        btn_poll.add_css_class("openscreen-export-btn");
                        btn_poll.set_label("Start Recording");
                        bar_poll.set_fraction(0.0);
                        st_poll.set_text("Microphone unavailable. Check input device.");
                        glib::ControlFlow::Break
                    });
                }
                Err(err) => {
                    st_ref.set_text(&err.to_string());
                }
            }
        });
    }

    {
        let take_cancel = Rc::clone(&active_take);
        let dlg = dialog.clone();
        cancel_btn.connect_clicked(move |_| {
            if let Some(take) = take_cancel.borrow_mut().take() {
                take.cancel_and_cleanup();
            }
            dlg.close();
        });
    }

    {
        let take_close = Rc::clone(&active_take);
        dialog.connect_closed(move |_| {
            if let Some(take) = take_close.borrow_mut().take() {
                take.cancel_and_cleanup();
            }
        });
    }

    let esc = gtk4::EventControllerKey::new();
    {
        let dlg = dialog.downgrade();
        esc.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                if let Some(d) = dlg.upgrade() {
                    d.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    card.add_controller(esc);

    apply_interactive_cursors(&card);
    dialog.set_child(Some(&card));
    dialog.present(Some(parent));
}

fn show_error(parent: &gtk4::Window, message: &str) {
    let dlg = adw::Dialog::new();
    dlg.set_title("OpenScreen");
    dlg.set_content_width(360);
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    card.add_css_class("openscreen-modal-card");
    card.set_margin_top(18);
    card.set_margin_bottom(18);
    card.set_margin_start(20);
    card.set_margin_end(20);
    let lbl = gtk4::Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    let ok = gtk4::Button::with_label("OK");
    ok.add_css_class("openscreen-seg-btn");
    ok.set_halign(gtk4::Align::End);
    {
        let d = dlg.clone();
        ok.connect_clicked(move |_| {
            d.close();
        });
    }
    card.append(&lbl);
    card.append(&ok);
    apply_interactive_cursors(&card);
    dlg.set_child(Some(&card));
    dlg.present(Some(parent));
}

fn probe_audio(path: &Path) -> Result<AxcutAsset> {
    let meta = probe_media_metadata(path).context("Could not read the audio file.")?;
    ensure!(meta.has_audio, "Choose a file with an audio stream.");
    Ok(AxcutAsset {
        id: next_unique_id("audio"),
        label: path
            .file_name()
            .context("Missing file name.")?
            .to_string_lossy()
            .into_owned(),
        kind: AssetKind::Audio,
        original_path: path.to_string_lossy().into_owned(),
        proxy_path: None,
        waveform_path: None,
        duration_sec: meta.duration_sec,
        size_bytes: fs::metadata(path).ok().map(|m| m.len()),
        video: None,
        audio: meta.audio,
        transcription_failure: None,
        camera_track: None,
    })
}

fn end_at(doc: &AxcutDocument, sec: f64, duration: f64) -> Result<f64> {
    let last = doc.timeline.clips.last().context("Add footage first.")?;
    ensure!(
        sec.is_finite() && sec >= 0. && sec < last.timeline_end_sec,
        "Place the playhead before the end of the video."
    );
    Ok((sec + duration).min(last.timeline_end_sec))
}

pub(super) fn import_audio(doc: &mut AxcutDocument, sec: f64, asset: AxcutAsset) -> Result<()> {
    attach_audio_with_kind(doc, sec, &asset, AudioTrackKind::Music)?;
    doc.assets.push(asset);
    Ok(())
}

pub(super) fn import_voiceover(doc: &mut AxcutDocument, sec: f64, asset: AxcutAsset) -> Result<()> {
    attach_audio_with_kind(doc, sec, &asset, AudioTrackKind::Voiceover)?;
    doc.assets.push(asset);
    Ok(())
}

pub(crate) fn attach_audio(doc: &mut AxcutDocument, sec: f64, asset: &AxcutAsset) -> Result<()> {
    attach_audio_with_kind(doc, sec, asset, AudioTrackKind::Music)
}

fn attach_audio_with_kind(
    doc: &mut AxcutDocument,
    sec: f64,
    asset: &AxcutAsset,
    kind: AudioTrackKind,
) -> Result<()> {
    let duration = asset
        .duration_sec
        .filter(|d| d.is_finite() && *d > 0.)
        .context("Could not read the audio duration.")?;
    let end = end_at(doc, sec, duration)?;
    apply_command_raw(
        doc,
        DocumentCommand::AddAudioTrack {
            asset_id: asset.id.clone(),
            start_ms: sec * 1000.,
            end_ms: end * 1000.,
            kind,
            gain_db: 0.,
            label: Some(asset.label.clone()),
        },
    )?;
    Ok(())
}

pub(super) fn speed(doc: &mut AxcutDocument, sec: f64) -> Result<()> {
    let mut end = end_at(doc, sec, 1.5)?;
    for r in &doc.timeline.speed_ranges {
        ensure!(
            sec < r.start_sec || sec >= r.end_sec,
            "There is already a speed change here."
        );
        if r.start_sec > sec {
            end = end.min(r.start_sec);
        }
    }
    doc.timeline.speed_ranges.push(AxcutRange {
        start_sec: sec,
        end_sec: end,
        reason: "1.50×".into(),
    });
    doc.timeline
        .speed_ranges
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    sync_speed_cache(doc);
    Ok(())
}

pub(super) fn change_layout(
    doc: &AxcutDocument,
    sec: f64,
    preset: LayoutPreset,
) -> Result<AxcutDocument> {
    end_at(doc, sec, 0.)?;
    let next = add_layout_change(doc, sec, preset);
    ensure!(
        next.layout_regions != doc.layout_regions,
        "This layout is already active here."
    );
    Ok(next)
}

pub(super) fn auto_zoom(doc: &mut AxcutDocument) -> Result<()> {
    let before = doc.zoom_ranges.len();
    for clip in &doc.timeline.clips {
        let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) else {
            continue;
        };
        let path = cursor_sidecar_path_for(Path::new(&asset.original_path));
        let duration = (clip.timeline_end_sec - clip.timeline_start_sec) * 1000.0;
        for zoom in plan_auto_zooms_from_cursor_json(
            &path,
            duration,
            &clip.id,
            clip.timeline_start_sec,
            clip.source_start_sec,
        ) {
            if !doc
                .zoom_ranges
                .iter()
                .any(|z| z.start_ms < zoom.end_ms && z.end_ms > zoom.start_ms)
            {
                doc.zoom_ranges.push(zoom);
            }
        }
    }
    ensure!(
        before < doc.zoom_ranges.len(),
        "No new click clusters found in cursor recordings."
    );
    doc.zoom_ranges
        .sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    Ok(())
}

pub(super) fn smart_cuts(doc: &mut AxcutDocument) -> Result<usize> {
    ensure!(
        !build_transcript_words(doc, "recording").is_empty(),
        "Transcribe a clip first to run Smart cuts."
    );
    let silences = cut_silences(doc, 0.7);
    let fillers = cut_fillers(doc);
    let total = silences + fillers;
    ensure!(total > 0, "No silences or filler words found to cut.");
    Ok(total)
}

pub(super) fn auto_focus(doc: &mut AxcutDocument) -> Result<()> {
    ensure!(!doc.zoom_ranges.is_empty(), "Add a zoom region first.");
    ensure!(
        doc.zoom_ranges
            .iter()
            .any(|z| z.focus_mode != Some(ZoomFocusMode::Auto)),
        "All zoom regions already use auto-focus."
    );
    for zoom in &mut doc.zoom_ranges {
        zoom.focus_mode = Some(ZoomFocusMode::Auto);
    }
    Ok(())
}

pub(super) fn has_clearable_timeline_regions(doc: &AxcutDocument) -> bool {
    !doc.zoom_ranges.is_empty()
        || !doc.annotations.is_empty()
        || !doc.timeline.speed_ranges.is_empty()
        || !doc.timeline.trim_ranges.is_empty()
        || !doc.timeline.mute_ranges.is_empty()
        || doc.layout_regions.as_ref().is_some_and(|r| !r.is_empty())
        || doc
            .legacy_editor
            .as_ref()
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("cameraFullscreenRegions"))
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
}

pub(super) fn clear_timeline(doc: &mut AxcutDocument) -> Result<()> {
    ensure!(
        has_clearable_timeline_regions(doc),
        "Timeline has no edits to clear."
    );
    doc.zoom_ranges.clear();
    doc.annotations.clear();
    doc.timeline.speed_ranges.clear();
    doc.timeline.trim_ranges.clear();
    doc.timeline.mute_ranges.clear();
    doc.layout_regions = None;
    if let Some(obj) = doc.legacy_editor.as_mut().and_then(|v| v.as_object_mut()) {
        obj.remove("cameraFullscreenRegions");
    }
    // Never wipe `doc.audio_tracks`, clips, transcripts, or captions (v2.5.0 AUD-4 parity).
    sync_speed_cache(doc);
    Ok(())
}
