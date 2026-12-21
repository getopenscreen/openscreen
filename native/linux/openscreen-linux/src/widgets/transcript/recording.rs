//! GTK microphone and local STT. Capture never starts transcription from an
//! unrelated occurrence and never creates a detached voiceover pill.
use anyhow::{ensure, Context, Result};
use openscreen_app::{
    narration_clips::isolate_clip, settings_store::find_ffmpeg_binary,
    transcript_ops::spawn_managed_whisper_server,
};
use openscreen_core::{
    document::AxcutTranscript,
    store::next_unique_id,
    stt::{merge_preserved_word_edits, TcpWhisperTransport},
    timeline::sync_clip_words,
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

struct FileGuard(PathBuf);
impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct Take {
    child: Child,
    file: FileGuard,
    at: f64,
    insert: bool,
    started: Instant,
    limit: f64,
    before: AxcutDocument,
}
impl Drop for Take {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn measure(path: &Path) -> Option<(f64, f64)> {
    let mut f = fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size <= 78 {
        return None;
    }
    let mut chunk = vec![0u8; (size - 78).min(8192) as usize];
    f.seek(SeekFrom::End(-(chunk.len() as i64))).ok()?;
    f.read_exact(&mut chunk).ok()?;
    let peak = chunk
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p).unsigned_abs())
        .max()?;
    Some((
        (size - 78) as f64 / (f64::from(SAMPLE_RATE) * 2.),
        peak as f64 / 32768.,
    ))
}

const SAMPLE_RATE: u32 = 16_000;

// Pulse timestamps may drift by a few milliseconds. Limit the PCM itself,
// otherwise a take ending on a join can add a second track to the next clip.
fn capture_samples(limit: f64) -> u64 {
    (limit * f64::from(SAMPLE_RATE)).floor() as u64
}

fn preview_position(at: f64, insert: bool, captured: f64, limit: f64) -> f64 {
    if insert {
        at
    } else {
        at + captured.min(limit)
    }
}

// Seek the paused transport instead of playing the source into the mic.
// No global output or project gain changes need to be reverted on cancellation.
fn silent_seek(p: &Pane, at: f64) {
    p.audio.set_playing(false, at);
    (p.seek)(at);
}

fn start(p: &Rc<Pane>) -> Result<()> {
    let (at, room, insert) = p
        .cursor
        .borrow()
        .target(&p.snapshot(), p.audio.read_heard_state().0);
    ensure!(
        !p.snapshot().pieces.is_empty(),
        "Choose a clip before recording."
    );
    let limit =
        openscreen_core::narration::recording_limit(&p.doc.borrow().timeline, at, room, insert);
    ensure!(
        limit >= 0.06,
        "{}",
        if p.fr() {
            "Passage trop court. Sélectionnez une plage plus longue ou passez en Insertion."
        } else {
            "Too little time. Select a longer passage or switch to Insert."
        }
    );
    let dir = p.settings.join("narration-takes");
    fs::create_dir_all(&dir)?;
    let file = FileGuard(dir.join(next_unique_id("voice")).with_extension("wav"));
    let child = Command::new(find_ffmpeg_binary().context("FFmpeg is missing")?)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "pulse",
            "-i",
            "default",
            "-ac",
            "1",
            "-af",
        ])
        .arg(format!(
            "aresample={SAMPLE_RATE},atrim=end_sample={},asetpts=N/SR/TB",
            capture_samples(limit)
        ))
        .args(["-flush_packets", "1", "-c:a", "pcm_s16le", "-t"])
        .arg(format!("{limit:.6}"))
        .arg(&file.0)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    p.recording.replace(Some(Take {
        child,
        file,
        at,
        insert,
        started,
        limit,
        before: p.doc.borrow().clone(),
    }));
    p.cursor.borrow_mut().recording = true;
    silent_seek(p, at);
    p.mic.set_icon_name("media-playback-stop-symbolic");
    p.message(if p.fr() {
        "Ouverture du micro…"
    } else {
        "Starting microphone…"
    });
    p.update_controls();
    let weak = Rc::downgrade(p);
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let mut guard = p.recording.borrow_mut();
        let Some(t) = guard.as_mut() else {
            return glib::ControlFlow::Break;
        };
        if t.started != started {
            return glib::ControlFlow::Break;
        }
        let level = measure(&t.file.0);
        let state = t.child.try_wait();
        // FFmpeg stops at the sample boundary, even if the UI timer runs late.
        if matches!(&state, Ok(Some(status)) if status.success()) && level.is_some() {
            drop(guard);
            toggle(&p);
            return glib::ControlFlow::Break;
        }
        if !matches!(state, Ok(None)) || (level.is_none() && started.elapsed().as_secs_f64() > 4.0)
        {
            drop(guard);
            cancel(&p);
            p.message(if p.fr() {
                "Micro indisponible. Vérifie le périphérique et ses autorisations."
            } else {
                "Microphone unavailable. Check your input device and permissions."
            });
            return glib::ControlFlow::Break;
        }
        drop(guard);
        let (sec, peak) = level.unwrap_or_default();
        let position = preview_position(at, insert, sec, limit);
        if !insert || p.audio.read_heard_state().1 {
            silent_seek(&p, position);
        }
        let bars = (peak.sqrt() * 16.).round() as usize;
        p.message(&format!(
            "●  {sec:.1} s   {}{}",
            "▮".repeat(bars),
            "·".repeat(16 - bars)
        ));
        glib::ControlFlow::Continue
    });
    Ok(())
}

pub(super) fn cancel(p: &Rc<Pane>) {
    if let Some(t) = p.recording.borrow_mut().take() {
        silent_seek(p, t.at);
    }
    if let Some(c) = p.cancel.borrow_mut().take() {
        c.store(true, Ordering::Relaxed);
    }
    p.cursor.borrow_mut().recording = false;
    p.cursor.borrow_mut().transcribing = false;
    p.mic.set_icon_name("audio-input-microphone-symbolic");
    p.message("");
    p.update_controls();
}
pub(super) fn toggle(p: &Rc<Pane>) {
    if p.cursor.borrow().transcribing {
        cancel(p);
        return;
    }
    if p.recording.borrow().is_none() {
        if !p.locked() {
            if let Err(e) = start(p) {
                p.message(&e.to_string())
            }
        }
        return;
    }
    let Some(mut take) = p.recording.borrow_mut().take() else {
        return;
    };
    silent_seek(p, take.at);
    p.cursor.borrow_mut().recording = false;
    let input = take.child.stdin.take();
    if let Some(mut stdin) = input {
        let _ = stdin.write_all(b"q\n");
    }
    recognize(p, Source::Mic(take));
}

enum Source {
    Mic(Take),
    Clip {
        before: AxcutDocument,
        id: String,
        path: PathBuf,
        duration: Option<f64>,
    },
}

pub(super) fn transcribe(p: &Rc<Pane>) {
    if p.locked() {
        return;
    }
    let s = p.snapshot();
    let d = p.doc.borrow();
    let Some(c) = s
        .piece(p.cursor.borrow().caret)
        .and_then(|piece| d.timeline.clips.get(piece.clip))
    else {
        p.message(if p.fr() {
            "Choisis un clip."
        } else {
            "Choose a clip."
        });
        return;
    };
    let Some(asset) = d.assets.iter().find(|a| a.id == c.asset_id) else {
        return;
    };
    let src = Source::Clip {
        before: d.clone(),
        id: c.id.clone(),
        path: asset.original_path.clone().into(),
        duration: asset.duration_sec,
    };
    drop(d);
    recognize(p, src);
}

fn infer(
    src: &mut Source,
    config: &Path,
    lang: &str,
    stop: &AtomicBool,
) -> Result<AxcutTranscript> {
    let temp;
    let (path, id, duration, before) = match src {
        Source::Mic(t) => {
            ensure!(t.child.wait()?.success(), "Microphone capture failed");
            let (dt, _) = measure(&t.file.0).context("No microphone signal")?;
            let dt = dt.min(t.limit);
            ensure!(dt >= 0.06, "Recording is too short");
            (&t.file.0, "recording", Some(dt), &t.before)
        }
        Source::Clip {
            before,
            id,
            path,
            duration,
        } => {
            temp = FileGuard(
                config
                    .join(next_unique_id("transcribe"))
                    .with_extension("wav"),
            );
            let ok = Command::new(find_ffmpeg_binary().context("FFmpeg is missing")?)
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
                .arg(path)
                .args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
                .arg(&temp.0)
                .status()?;
            ensure!(ok.success(), "No usable audio in this clip");
            (&temp.0, id.as_str(), *duration, &*before)
        }
    };
    ensure!(!stop.load(Ordering::Relaxed), "Cancelled");
    let server = spawn_managed_whisper_server(config, None, stop)?;
    let transport = TcpWhisperTransport::new("127.0.0.1", server.port);
    let transcript = crate::stt_client::transcribe_wav_to_axcut(
        &transport,
        id,
        &fs::read(path)?,
        &path.to_string_lossy(),
        (!lang.trim().is_empty() && !lang.eq_ignore_ascii_case("auto")).then_some(lang.trim()),
        before.project.vocabulary.as_deref(),
        duration,
    )?;
    ensure!(!transcript.words.is_empty(), "No speech detected");
    Ok(transcript)
}

fn recognize(p: &Rc<Pane>, mut src: Source) {
    p.cursor.borrow_mut().transcribing = true;
    p.update_controls();
    p.mic.set_sensitive(true);
    p.mic.set_icon_name("process-stop-symbolic");
    p.message(if p.fr() {
        "Transcription locale…"
    } else {
        "Transcribing locally…"
    });
    let config = p.settings.clone();
    let lang = openscreen_app::settings_store::load_persisted_settings(&config)
        .tts_audio_config
        .stt_language;
    let stop = Arc::new(AtomicBool::new(false));
    p.cancel.replace(Some(stop.clone()));
    let (tx, rx) = mpsc::channel();
    let weak = Rc::downgrade(p);
    let worker_stop = stop.clone();
    std::thread::spawn(move || {
        let result = infer(&mut src, &config, &lang, &worker_stop);
        let _ = tx.send(result.map(|tr| (src, tr)));
    });
    glib::timeout_add_local(Duration::from_millis(80), move || {
        let Some(p) = weak.upgrade() else {
            stop.store(true, Ordering::Relaxed);
            return glib::ControlFlow::Break;
        };
        if stop.load(Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(_) => Err(anyhow::anyhow!("Transcription interrupted")),
        };
        p.cancel.borrow_mut().take();
        p.cursor.borrow_mut().transcribing = false;
        p.mic.set_icon_name("audio-input-microphone-symbolic");
        p.message("");
        p.update_controls();
        if let Err(e) = result.and_then(|(src, tr)| accept(&p, src, tr)) {
            p.message(&e.to_string());
        }
        glib::ControlFlow::Break
    });
}

fn accept(p: &Rc<Pane>, src: Source, mut tr: AxcutTranscript) -> Result<()> {
    match src {
        Source::Clip { before, id, .. } => {
            let mut d = p.doc.borrow().clone();
            ensure!(
                openscreen_app::narration_media::same_target(&before, &d, &id),
                "Clip changed while transcribing."
            );
            let asset = isolate_clip(&mut d, &id)?;
            tr.asset_id = asset.clone();
            if let Some(prev) = d.transcripts.iter().find(|t| t.asset_id == asset) {
                merge_preserved_word_edits(prev, &mut tr);
            }
            if let Some(c) = d.timeline.clips.iter_mut().find(|c| c.id == id) {
                sync_clip_words(c, &tr);
            }
            d.transcripts.retain(|t| t.asset_id != asset);
            if d.transcript.as_ref().is_some_and(|t| t.asset_id == asset) {
                d.transcript = Some(tr.clone());
            }
            d.transcripts.push(tr);
            let prev = p.doc.replace(d);
            p.history.borrow_mut().push_snapshot("Transcribe", prev);
            p.commit();
        }
        Source::Mic(mut t) => {
            ensure!(
                p.doc.borrow().timeline == t.before.timeline,
                "Timeline changed while recording."
            );
            let dt = measure(&t.file.0).context("No audio")?.0.min(t.limit);
            let text = tr
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let mut accepted = false;
            p.edit(|tx, _| {
                tx.narration_accept_take(t.at, t.insert, dt, &text, None)?;
                accepted = true;
                Ok(())
            });
            if !accepted {
                return Ok(());
            }
            let dlg = gtk4::AlertDialog::builder()
                .message(if p.fr() {
                    "Garder la voix enregistrée ?"
                } else {
                    "Keep the recorded voice?"
                })
                .detail(&text)
                .cancel_button(0)
                .default_button(1)
                .build();
            dlg.set_buttons(if p.fr() {
                &["Texte seul", "Garder la voix"]
            } else {
                &["Text only", "Keep voice"]
            });
            let parent = p
                .view
                .root()
                .and_then(|w| w.downcast::<gtk4::Window>().ok());
            let weak = Rc::downgrade(p);
            dlg.choose(
                parent.as_ref(),
                gtk4::gio::Cancellable::NONE,
                move |answer| {
                    if let Some(p) = weak.upgrade() {
                        if matches!(answer, Ok(1)) {
                            p.edit(|tx, _| {
                                tx.keep_recorded_voice(t.at, dt, &t.file.0)?;
                                t.file.0.clear();
                                Ok(())
                            });
                        }
                    }
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{capture_samples, preview_position};

    #[test]
    fn overtype_stops_at_the_core_passage_boundary() {
        let room = 6.0;
        assert_eq!(capture_samples(room), 96_000);
        assert_eq!(preview_position(18.0, false, 1.5, room), 19.5);
        assert_eq!(preview_position(18.0, false, 6.2, room), 24.0);
        assert_eq!(capture_samples(6.001875), 96_030);
        assert_eq!(capture_samples(0.06001), 960);
    }

    #[test]
    fn insert_at_end_keeps_the_last_frame_during_recording() {
        assert_eq!(preview_position(38.0, true, 4.0, 300.0), 38.0);
    }
}
