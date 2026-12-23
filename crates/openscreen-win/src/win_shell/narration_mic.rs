//! Microphone takes of the Transcript tab. The voice goes in the text and
//! stays there, under its own clip. It is never a pill on the timeline.
use super::*;
use crate::audio_wasapi::wasapi::MicrophoneRecorder;
use crate::transcript_ops::ManagedWhisperServer;
use openscreen_core::document::AxcutTimeline;
use openscreen_core::narration::recording::{recognize, target, Heard, Place, Target};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The file is discarded unless the document refers to it.
struct Wave {
    path: PathBuf,
    keep: bool,
}

impl Drop for Wave {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Default)]
struct Whisper {
    cancel: AtomicBool,
    server: Mutex<Option<ManagedWhisperServer>>,
}

struct Recognition {
    worker: Arc<Whisper>,
    result: Receiver<Result<Vec<Heard>>>,
}

impl Drop for Recognition {
    fn drop(&mut self) {
        self.worker.cancel.store(true, Ordering::Release);
        // Interrupt a request in flight instead of waiting for its timeout.
        if let Ok(mut server) = self.worker.server.lock() {
            server.take();
        }
    }
}

impl Recognition {
    fn start(state: &EditorPilotState, path: PathBuf, duration: f64) -> Result<Self> {
        let config_dir = state.settings_dir.clone();
        let model = openscreen_core::stt::WHISPER_DOWNLOAD_CATALOG
            .get(state.whisper_model_idx)
            .map(|entry| entry.target_filename.to_string());
        let language = state.stt_language.clone();
        let vocabulary = state.stt_vocabulary.clone();
        let (sender, result) = mpsc::channel();
        let worker = Arc::new(Whisper::default());
        let job = Arc::clone(&worker);
        std::thread::Builder::new()
            .name("narration-whisper".into())
            .spawn(move || {
                let run = || -> Result<Vec<Heard>> {
                    let pcm = crate::audio_wasapi::extract_media_to_16khz_mono_pcm(&path, Some(duration))?;
                    let server = crate::transcript_ops::spawn_managed_whisper_server(
                        &config_dir,
                        model.as_deref(),
                        &job.cancel,
                    )?;
                    let transport = TcpWhisperTransport::new("127.0.0.1", server.port);
                    if let Ok(mut slot) = job.server.lock() {
                        *slot = Some(server);
                    }
                    recognize(&transport, &pcm, &language, &vocabulary, &job.cancel)
                };
                let result = run();
                if let Ok(mut server) = job.server.lock() {
                    server.take();
                }
                let _ = sender.send(result);
            })?;
        Ok(Self { worker, result })
    }
}

pub(super) struct Mic {
    project: String,
    timeline: AxcutTimeline,
    target: Target,
    began: Instant,
    capture: Option<MicrophoneRecorder>,
    pending: Option<Recognition>,
    wave: Option<Wave>,
    duration: f64,
}

impl Drop for Mic {
    fn drop(&mut self) {
        if let Some(rec) = self.capture.take() {
            rec.cancel();
        }
    }
}

fn redraw(ctx: &mut EditorWindowCtx) {
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn say(ctx: &mut EditorWindowCtx, fr: &str, en: &str) {
    ctx.state.narration.notice = if ctx.state.locale.starts_with("fr") { fr } else { en }.into();
    redraw(ctx);
}

fn reset(ctx: &mut EditorWindowCtx) {
    ctx.state.narration.recording = None;
    ctx.state.narration.transcribing = false;
    ctx.state.narration.media_status.clear();
    ctx.state.rec_mic_level = 0.0;
    ctx.uia_deferred = true;
    redraw(ctx);
}

/// Start at the caret, or at the playhead when nobody is writing.
pub(super) fn start(ctx: &mut EditorWindowCtx) {
    if ctx.narration_mic.is_some() || ctx.state.narration.generating() {
        return;
    }
    if ctx.avatar_rec.is_some() || ctx.capture.is_some() {
        return say(
            ctx,
            "Arrêtez l’autre enregistrement avant d’enregistrer votre voix.",
            "Stop the other recording before recording your voice.",
        );
    }
    let Some(target) = target(&ctx.state.doc, &ctx.state.narration, ctx.state.timeline_sec) else {
        return if ctx.state.doc.timeline.clips.is_empty() {
            say(ctx, "Ajoutez d’abord un clip.", "Add a clip first.")
        } else {
            say(
                ctx,
                "Pas de temps disponible ici. Faites clic droit → Insérer un clip.",
                "No time left here. Right-click → Insert clip.",
            )
        };
    };
    if let Err(error) = preflight_recording_dir(&ctx.state.effective_recordings_dir()) {
        ctx.state.narration.notice = error;
        return redraw(ctx);
    }
    // Everything stays paused: the microphone must not pick up the project.
    ctx.state.playing = false;
    seek_timeline_lock_free(ctx, target.at);
    ctx.audio_clock.set_playing(false, target.at);
    ctx.mic_ctrl.set_desired(None);
    let _ = ctx.mic_ctrl.wait_until_released(Duration::from_millis(250));
    let endpoint = ctx
        .state
        .rec_mic_device_ids
        .get(ctx.state.rec_mic_device_idx)
        .map_or("", String::as_str);
    let recorder = match MicrophoneRecorder::start_narration(endpoint, target.limit) {
        Ok(recorder) => recorder,
        Err(e) => {
            return say(
                ctx,
                &format!("Impossible d’ouvrir le micro. {e}"),
                &format!("Cannot open the microphone. {e}"),
            )
        }
    };
    let fr = ctx.state.locale.starts_with("fr");
    ctx.state.narration.media_status = match (target.place == Place::Over, fr) {
        (true, true) => "La vidéo défile sans son pendant que vous parlez.",
        (true, false) => "The video plays silently while you speak.",
        (false, true) => "Votre voix aura son propre clip, sur une image fixe.",
        (false, false) => "Your voice gets its own clip, on a still frame.",
    }
    .into();
    ctx.narration_mic = Some(Mic {
        project: ctx.state.doc.project.id.clone(),
        timeline: ctx.state.doc.timeline.clone(),
        target,
        began: Instant::now(),
        capture: Some(recorder),
        pending: None,
        wave: None,
        duration: 0.0,
    });
    ctx.state.narration.mode = crate::narration::Mode::Overtype;
    ctx.state.narration.notice.clear();
    ctx.state.narration.recording = Some(0.0);
    ctx.uia_deferred = true;
    redraw(ctx);
}

pub(super) fn stop(ctx: &mut EditorWindowCtx) {
    let Some(take) = ctx.narration_mic.as_mut() else {
        return;
    };
    let Some(recorder) = take.capture.take() else {
        return;
    };
    let wave = Wave {
        path: ctx
            .state
            .effective_recordings_dir()
            .join(format!("{}.wav", next_unique_id("narration"))),
        keep: false,
    };
    match recorder.stop_to_wav_localized(&wave.path, &ctx.state.locale) {
        Ok(duration) => take.duration = duration,
        Err(e) => {
            cancel(ctx);
            ctx.state.narration.notice = format!("{e:#}");
            return;
        }
    }
    let job = Recognition::start(&ctx.state, wave.path.clone(), take.duration);
    take.wave = Some(wave);
    reset(ctx);
    match job {
        Ok(job) => {
            if let Some(take) = ctx.narration_mic.as_mut() {
                take.pending = Some(job);
            }
            ctx.state.narration.transcribing = true;
        }
        Err(e) => finish(ctx, Err(e)),
    }
}

fn finish(ctx: &mut EditorWindowCtx, result: Result<Vec<Heard>>) {
    let Some(mut take) = ctx.narration_mic.take() else {
        return;
    };
    let Some(mut wave) = take.wave.take() else {
        return;
    };
    reset(ctx);
    let failed = result
        .as_ref()
        .err()
        .inspect(|e| eprintln!("[narration] local transcription failed: {e:#}"))
        .is_some();
    let heard = result.unwrap_or_default();
    if ctx.state.doc.project.id != take.project {
        return;
    }
    let placed = if ctx.state.doc.timeline == take.timeline {
        ctx.state.record_voice(&take.target, take.duration, &heard, &wave.path)
    } else {
        Err(anyhow::anyhow!("The timeline changed"))
    };
    // A voice is not something to record twice: the file outlives any failure.
    wave.keep = true;
    if let Err(e) = placed {
        let path = wave.path.display();
        return say(
            ctx,
            &format!("La voix n’a pas pu être placée ({e:#}). Elle reste dans {path}"),
            &format!("The voice could not be placed ({e:#}). It is still in {path}"),
        );
    }
    ctx.last_user_inspector_scroll = None;
    narration_input::sync(ctx, true);
    if failed {
        say(
            ctx,
            "Voix ajoutée sans texte : la transcription locale n’est pas disponible.",
            "Voice added without text: local transcription is not available.",
        );
    } else if heard.is_empty() {
        say(
            ctx,
            "Voix ajoutée sans texte : aucune parole reconnue.",
            "Voice added without text: no speech was recognized.",
        );
    }
}

pub(super) fn tick(ctx: &mut EditorWindowCtx) {
    let Some(take) = ctx.narration_mic.as_ref() else {
        return;
    };
    if ctx.state.doc.project.id != take.project {
        return cancel(ctx);
    }
    if let Some(rec) = take.capture.as_ref() {
        let elapsed = rec.captured_sec();
        // Catch a disconnected device even if it just stops sending sound.
        if rec.capture_ended()
            || elapsed >= take.target.limit - 1e-6
            || take.began.elapsed().as_secs_f64() > elapsed + 3.0
            || !ctx.state.narration_panel()
        {
            return stop(ctx);
        }
        let level = rec.level().sqrt();
        ctx.state.timeline_sec = take.target.playhead(elapsed);
        ctx.state.narration.recording = Some(elapsed);
        ctx.state.rec_mic_level = level;
        redraw(ctx);
    } else if let Some(job) = take.pending.as_ref() {
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Whisper stopped")),
        };
        finish(ctx, result);
    }
}

pub(super) fn cancel(ctx: &mut EditorWindowCtx) {
    let Some(take) = ctx.narration_mic.take() else {
        return;
    };
    if ctx.state.doc.project.id == take.project {
        seek_timeline_lock_free(ctx, take.target.at);
    }
    reset(ctx);
}
