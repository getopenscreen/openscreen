//! Microphone takes. The voice goes in the text, under its own clip, and is
//! never a pill on the timeline.
use anyhow::{Context, Result};
use libadwaita::prelude::{AdwDialogExt, AlertDialogExt};
use openscreen_app::{
    local_stt::hear,
    settings_store::{find_ffmpeg_binary, load_persisted_settings},
};
use openscreen_core::{
    narration::recording::{clock, target, Heard, Place, Target},
    store::next_unique_id,
};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};

use super::*;
use crate::capture::{enumerate_linux_microphones, resolve_effective_recordings_dir};

const RATE: u32 = 48_000;
/// What FFmpeg writes before the first sample.
const HEADER: u64 = 78;

pub(super) struct Take {
    child: Child,
    path: PathBuf,
    target: Target,
    started: Instant,
    before: AxcutDocument,
    keep: bool,
}

impl Drop for Take {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Seconds written so far, and the loudest of the latest samples.
fn measure(path: &Path) -> Option<(f64, f64)> {
    let mut file = fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len().checked_sub(HEADER)?;
    if size < 2 {
        return None;
    }
    let mut tail = vec![0u8; (size.min(16_384) & !1) as usize];
    file.seek(SeekFrom::Start(HEADER + (size & !1) - tail.len() as u64)).ok()?;
    file.read_exact(&mut tail).ok()?;
    let peak = tail
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b).unsigned_abs())
        .max()?;
    Some((size as f64 / (f64::from(RATE) * 2.), f64::from(peak) / 32768.))
}

// Move the paused picture instead of playing the project into the microphone.
fn show(p: &Pane, at: f64) {
    p.audio.set_playing(false, at);
    (p.seek)(at);
}

/// Start at the caret, or at the playhead when nobody is writing. Again to finish.
pub(super) fn toggle(p: &Rc<Pane>) {
    if p.take.borrow().is_some() {
        finish(p);
    } else if !p.locked() {
        let configured_model = load_persisted_settings(&p.settings)
            .tts_audio_config
            .whisper_model;
        if crate::stt_client::needs_whisper_model_download(&p.settings, Some(&configured_model)) {
            let cat = p.catalog.borrow().clone();
            let dlg = crate::widgets::dialogs::build_whisper_download_opt_in_dialog(&cat, false);
            let weak = Rc::downgrade(p);
            dlg.connect_response(None, move |_, resp| {
                if crate::stt_client::WhisperDownloadChoice::from_response(resp)
                    == crate::stt_client::WhisperDownloadChoice::Download
                {
                    if let Some(p) = weak.upgrade().filter(|p| !p.locked()) {
                        crate::stt_client::enable_auto_transcribe_after_download_opt_in(
                            &p.settings,
                        );
                        if let Err(e) = start(&p) {
                            p.message(&e.to_string());
                        }
                    }
                }
            });
            dlg.present(Some(&p.view));
            return;
        }
        if let Err(e) = start(p) {
            p.message(&e.to_string());
        }
    }
}

fn start(p: &Rc<Pane>) -> Result<()> {
    let target = {
        let doc = p.doc.borrow();
        target(&doc, &p.cursor.borrow(), p.playhead.get().unwrap_or_else(|| p.audio.read_heard_state().0)).context(
            if doc.timeline.clips.is_empty() {
                if p.fr() {
                    "Ajoutez d’abord un clip."
                } else {
                    "Add a clip first."
                }
            } else if p.fr() {
                "Pas de temps disponible ici. Faites clic droit → Insérer un clip."
            } else {
                "No time left here. Right-click → Insert clip."
            },
        )?
    };
    let settings = load_persisted_settings(&p.settings);
    let prefs = &settings.recording_prefs;
    let folder = settings.recordings_dir.as_deref().or(prefs.recordings_dir.as_deref());
    let dir = resolve_effective_recordings_dir(&p.settings, folder);
    fs::create_dir_all(&dir)?;
    let path = dir.join(next_unique_id("narration")).with_extension("wav");
    // The microphone chosen in the recorder, as long as it is still plugged in.
    let mic = prefs
        .mic_device_id
        .as_deref()
        .filter(|id| enumerate_linux_microphones().iter().any(|m| m.node_name == *id))
        .unwrap_or("default");
    let child = Command::new(find_ffmpeg_binary().context("FFmpeg is missing")?)
        .args(["-hide_banner", "-loglevel", "error", "-f", "pulse", "-i", mic, "-ac", "1", "-af"])
        // Stop on the sample: a late timer must not spill into the next words.
        .arg(format!(
            "aresample={RATE},atrim=end_sample={},asetpts=N/SR/TB",
            (target.limit * f64::from(RATE)).floor()
        ))
        .args(["-flush_packets", "1", "-c:a", "pcm_s16le", "-t"])
        .arg(format!("{:.6}", target.limit))
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    show(p, target.at);
    let hint = match (target.place == Place::Over, p.fr()) {
        (true, true) => "La vidéo défile sans son pendant que vous parlez.",
        (true, false) => "The video plays silently while you speak.",
        (false, true) => "Votre voix aura son propre clip, sur une image fixe.",
        (false, false) => "Your voice gets its own clip, on a still frame.",
    };
    p.message(hint);
    {
        let mut cursor = p.cursor.borrow_mut();
        cursor.mode = Mode::Overtype;
        cursor.recording = Some(0.);
    }
    let before = p.doc.borrow().clone();
    let project = before.project.id.clone();
    p.take.replace(Some(Take { child, path, target, started, before, keep: false }));
    p.update_controls();
    let weak = Rc::downgrade(p);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let (heard, ended, at) = {
            let mut guard = p.take.borrow_mut();
            let Some(t) = guard.as_mut().filter(|t| t.started == started) else {
                return glib::ControlFlow::Break;
            };
            let heard = measure(&t.path);
            let at = t.target.playhead(heard.map_or(0., |h| h.0).min(t.target.limit));
            (heard, !matches!(t.child.try_wait(), Ok(None)), at)
        };
        let silent = heard.is_none();
        if silent && (ended || started.elapsed().as_secs() >= 3) {
            cancel(&p);
            p.message(if p.fr() {
                "Micro indisponible. Vérifiez le périphérique et ses autorisations."
            } else {
                "Microphone unavailable. Check the device and its permissions."
            });
            return glib::ControlFlow::Break;
        }
        if p.doc.borrow().project.id != project {
            cancel(&p);
            return glib::ControlFlow::Break;
        }
        // Catch a disconnected device even if it just stops sending sound.
        let stalled = started.elapsed().as_secs_f64() > heard.map_or(0., |h| h.0) + 3.;
        if ended || stalled || !p.view.is_mapped() {
            finish(&p);
            return glib::ControlFlow::Break;
        }
        let (seconds, peak) = heard.unwrap_or_default();
        p.cursor.borrow_mut().recording = Some(seconds);
        p.progress_bar.set_fraction(peak.sqrt().min(1.));
        let title = if p.fr() { "Enregistrement" } else { "Recording" };
        p.progress_bar.set_text(Some(&format!("{title} · {}", clock(seconds, p.fr()))));
        show(&p, at);
        glib::ControlFlow::Continue
    });
    Ok(())
}

pub(super) fn cancel(p: &Rc<Pane>) {
    if let Some(stop) = p.cancel.borrow_mut().take() {
        stop.store(true, Ordering::Relaxed);
    }
    let project = p.doc.borrow().project.id.clone();
    let at = p.take.borrow_mut().take().filter(|t| t.before.project.id == project).map(|t| t.target.at);
    if let Some(at) = at {
        show(p, at);
    }
    idle(p);
}

fn idle(p: &Rc<Pane>) {
    {
        let mut n = p.cursor.borrow_mut();
        n.recording = None;
        n.transcribing = false;
    }
    p.message("");
    p.update_controls();
}

/// The length of the finished take and its words. Without a working speech
/// engine the voice is still worth keeping, so that error comes back apart.
fn listen(take: &mut Take, config: &Path, stop: &AtomicBool) -> Result<(f64, Result<Option<Vec<Heard>>>)> {
    take.child.wait()?;
    let (seconds, _) = measure(&take.path).context("No microphone signal")?;
    let vocabulary = take.before.project.vocabulary.as_deref().unwrap_or_default();
    Ok((seconds, hear(config, &take.path, vocabulary, stop)))
}

fn finish(p: &Rc<Pane>) {
    let Some(mut take) = p.take.borrow_mut().take() else {
        return;
    };
    show(p, take.target.at);
    if let Some(mut stdin) = take.child.stdin.take() {
        let _ = stdin.write_all(b"q\n");
    }
    let stop = Arc::new(AtomicBool::new(false));
    p.cancel.replace(Some(stop.clone()));
    {
        let mut n = p.cursor.borrow_mut();
        n.recording = None;
        n.transcribing = true;
    }
    p.message(if p.fr() { "Transcription de votre voix…" } else { "Turning your voice into text…" });
    p.update_controls();
    let (tx, rx) = mpsc::channel();
    let (config, halt) = (p.settings.clone(), stop.clone());
    std::thread::spawn(move || {
        let result = listen(&mut take, &config, &halt);
        let _ = tx.send((take, result));
    });
    let weak = Rc::downgrade(p);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        let Some(p) = weak.upgrade() else {
            stop.store(true, Ordering::Relaxed);
            return glib::ControlFlow::Break;
        };
        if stop.load(Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        let (take, result) = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(_) => {
                cancel(&p);
                return glib::ControlFlow::Break;
            }
        };
        p.cancel.borrow_mut().take();
        idle(&p);
        match result {
            Ok((seconds, words)) => place(&p, take, seconds, words),
            Err(_) => p.message(if p.fr() {
                "Aucun son reçu. Rebranchez le micro ou choisissez une autre entrée."
            } else {
                "No microphone audio received. Reconnect the microphone or select another input."
            }),
        }
        glib::ControlFlow::Break
    });
}

fn place(p: &Rc<Pane>, mut take: Take, seconds: f64, words: Result<Option<Vec<Heard>>>) {
    if p.doc.borrow().project.id != take.before.project.id {
        return;
    }
    let words = match words {
        Ok(None) => {
            p.message(if p.fr() {
                "Micro muet ou trop faible. Activez-le, augmentez le volume ou changez de micro."
            } else {
                "Microphone silent or too quiet. Unmute it, raise the input level or choose another mic."
            });
            return;
        }
        Ok(Some(words)) => Ok(words),
        Err(e) => Err(e),
    };
    // A voice is not something to record twice: the file outlives any failure.
    take.keep = true;
    let same = p.doc.borrow().timeline == take.before.timeline;
    let note = match &words {
        Err(e) => {
            eprintln!("[transcript] local transcription failed: {e:#}");
            Some((
                "Voix ajoutée sans texte : la transcription locale n’est pas disponible.",
                "Voice added without text: local transcription is not available.",
            ))
        }
        Ok(words) if words.is_empty() => Some((
            "Voix ajoutée sans texte : aucune parole reconnue.",
            "Voice added without text: no speech was recognized.",
        )),
        Ok(_) => None,
    };
    let mut error = Some("The timeline changed".to_owned());
    if same {
        error = None;
        p.edit(|session, _| {
            session
                .record_voice(&take.target, seconds, &words.unwrap_or_default(), &take.path)
                .inspect_err(|e| error = Some(format!("{e:#}")))
        });
    }
    if let Some(error) = error {
        p.message(&format!("{error} · {}", take.path.display()));
    } else if let Some((fr, en)) = note {
        p.message(if p.fr() { fr } else { en });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_reports_its_length_and_level_while_it_grows() {
        let path = std::env::temp_dir().join(next_unique_id("take-level"));
        fs::write(&path, vec![0u8; HEADER as usize]).unwrap();
        assert_eq!(measure(&path), None);
        let mut data = vec![0u8; HEADER as usize];
        data.extend((0..RATE).flat_map(|_| 16_384i16.to_le_bytes()));
        data.push(1); // a sample still being written
        fs::write(&path, &data).unwrap();
        let (seconds, peak) = measure(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!((seconds - 1.).abs() < 0.001 && (peak - 0.5).abs() < 0.001);
    }
}
