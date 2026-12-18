//! Local dictation commits text into the document once. The modal only decides
//! whether to attach the recorded WAV to that same edit.
use super::*;
use crate::audio_wasapi::wasapi::MicrophoneRecorder;
use crate::transcript_ops::ManagedWhisperServer;
use openscreen_core::document::AxcutTimeline;
use openscreen_core::stt::SttTransport;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};

const MAX_INSERT_SEC: f64 = 300.0;
const EPS: f64 = 1e-6;

/// Protect the audio until it is referenced by the document. The file is
/// also discarded when capture, transcription review or window teardown fails.
struct Wave {
    path: PathBuf,
    keep: bool,
}

impl Drop for Wave {
    fn drop(&mut self) {
        if !self.keep {
            if let Err(e) = std::fs::remove_file(&self.path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[narration] failed to discard temporary take: {e}");
                }
            }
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
    result: Receiver<Result<String>>,
}

impl Drop for Recognition {
    fn drop(&mut self) {
        self.worker.cancel.store(true, Ordering::Release);
        // Interrupt an in-flight localhost request instead of waiting for
        // the HTTP timeout when the user cancels or opens another project.
        if let Ok(mut server) = self.worker.server.lock() {
            server.take();
        }
    }
}

// The native and earlier development profiles use the same local Whisper files.
// Prefer the active profile and never move or install a model from a take.
fn model_dir(config: PathBuf) -> PathBuf {
    let installed = |path: &std::path::Path| {
        crate::settings_store::resolve_installed_whisper_model(path, None).is_some()
    };
    if !installed(&config) {
        if let Some(parent) = config.parent() {
            for profile in ["openscreen-dev-main", "openscreen-dev-wt"] {
                let path = parent.join(profile);
                if installed(&path) {
                    return path;
                }
            }
        }
    }
    config
}

impl Recognition {
    fn start(state: &EditorPilotState, path: PathBuf, duration: f64) -> Result<Self> {
        let config_dir = state.settings_dir.clone();
        let model = crate::settings_store::WHISPER_MODEL_SPECS
            .get(state.whisper_model_idx)
            .map(|&(_, hint, _)| format!("{hint}.bin"));
        let lang = state.stt_language.clone();
        let vocab = state.stt_vocabulary.trim().to_owned();
        let (sender, result) = mpsc::channel();
        let worker = Arc::new(Whisper::default());
        let job = Arc::clone(&worker);
        std::thread::Builder::new()
            .name("narration-whisper".into())
            .spawn(move || {
                let recognize = || -> Result<String> {
                    let pcm = crate::audio_wasapi::extract_media_to_16khz_mono_pcm(
                        &path,
                        Some(duration),
                    )?;
                    let server = crate::transcript_ops::spawn_managed_whisper_server(
                        &model_dir(config_dir),
                        model.as_deref(),
                        &job.cancel,
                    )?;
                    let transport = TcpWhisperTransport::new("127.0.0.1", server.port);
                    {
                        let mut slot = job
                            .server
                            .lock()
                            .map_err(|_| anyhow::anyhow!("Whisper stopped"))?;
                        anyhow::ensure!(!job.cancel.load(Ordering::Acquire), "Cancelled");
                        *slot = Some(server);
                    }
                    // Use the same local-only engine, language and vocabulary
                    // as the Transcript panel. Never contact an AI provider.
                    transcribe(&transport, &pcm, &lang, &vocab, &job.cancel)
                };
                let result = recognize();
                if let Ok(mut server) = job.server.lock() {
                    server.take();
                }
                let _ = sender.send(result);
            })?;
        Ok(Self { worker, result })
    }
}

fn transcribe(
    transport: &impl SttTransport,
    pcm: &[f32],
    lang: &str,
    vocab: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let mut phrases = Vec::new();
    for samples in pcm.chunks(90 * 16_000) {
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        let raw = transport.infer(
            &encode_pcm16_wav_bytes(samples, 16_000),
            "take.wav",
            Some(lang),
            (!vocab.is_empty()).then_some(vocab),
        )?;
        let text = if raw.segments.is_empty() {
            raw.text.trim().to_owned()
        } else {
            // Keep Whisper's voice-activity filtering, including genuinely
            // empty results on silence, while allowing text-only responses.
            normalize_whisper_inference(
                PathBuf::new(),
                parse_backend(None),
                raw,
                None,
                Some(samples.len() as f64 / 16_000.0),
                SttTiming::default(),
            )
            .segments
            .into_iter()
            .map(|segment| segment.text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
        };
        if !text.is_empty() {
            phrases.push(text);
        }
    }
    Ok(phrases.join(" "))
}

pub(super) struct Mic {
    project: String,
    timeline: AxcutTimeline,
    at: f64,
    insert: bool,
    began: Instant,
    limit: f64,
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

// A take across contiguous clips is valid, but it must never reach into
// material crossed out by a trim. The bounds use the editor's raw clock.
fn available(timeline: &AxcutTimeline, at: f64, room: f64, insert: bool) -> f64 {
    if !at.is_finite() || at < 0.0 || timeline.clips.is_empty() {
        return 0.0;
    }
    if insert {
        return MAX_INSERT_SEC;
    }
    if !room.is_finite() || room <= 0.0 {
        return 0.0;
    }
    let mut end = at;
    for span in openscreen_core::timeline::kept_raw_spans(&timeline.clips, &timeline.trim_ranges) {
        if span.start_sec > end + EPS {
            break;
        }
        end = end.max(span.end_sec);
    }
    (end - at).min(room)
}

fn playhead(at: f64, insert: bool, elapsed: f64) -> f64 {
    if insert {
        at
    } else {
        at + elapsed
    }
}

fn redraw(ctx: &mut EditorWindowCtx) {
    ctx.layout_dirty = true;
    ctx.needs_render = true;
}

fn status(ctx: &mut EditorWindowCtx, message: impl Into<String>) {
    let message = message.into();
    ctx.state.narration.mic_status = message.clone();
    if ctx.state.dialog != ActiveDialog::NarrationVoice {
        ctx.state.narration.notice = message.clone();
    }
    ctx.state.status_banner = Some(message);
    redraw(ctx);
}

fn stop_listening(ctx: &mut EditorWindowCtx) {
    if ctx.state.narration.listen_until.take().is_some() {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_NODEFAULT);
        }
    }
}

pub(super) fn listen(ctx: &mut EditorWindowCtx) {
    use std::os::windows::ffi::OsStrExt;
    if ctx.state.narration.listen_until.is_some() {
        stop_listening(ctx);
        redraw(ctx);
        return;
    }
    let Some(wav) = ctx
        .narration_mic
        .as_ref()
        .and_then(|take| take.wave.as_ref())
    else {
        return;
    };
    let path: Vec<u16> = wav.path.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe {
        PlaySoundW(
            PCWSTR(path.as_ptr()),
            None,
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok.as_bool() {
        ctx.state.narration.listen_until =
            Some(Instant::now() + Duration::from_secs_f64(ctx.state.narration.elapsed));
        redraw(ctx);
    } else {
        status(
            ctx,
            if ctx.state.locale.starts_with("fr") {
                "Impossible de lire la prise. Vérifiez la sortie audio."
            } else {
                "Cannot play the take. Check your audio output."
            },
        );
    }
}

fn reset(ctx: &mut EditorWindowCtx) {
    stop_listening(ctx);
    let n = &mut ctx.state.narration;
    n.recording = false;
    n.transcribing = false;
    n.take_has_text = false;
    if ctx.state.dialog == ActiveDialog::NarrationVoice {
        ctx.state.dialog = ActiveDialog::None;
    }
    n.mic_status.clear();
    n.elapsed = 0.0;
    ctx.state.rec_mic_level = 0.0;
    ctx.uia_deferred = true;
    redraw(ctx);
}

pub(super) fn start(ctx: &mut EditorWindowCtx, at: f64, room: f64, insert: bool) {
    if ctx.narration_mic.is_some() {
        return;
    }
    let fr = ctx.state.locale.starts_with("fr");
    if ctx.avatar_rec.is_some() || ctx.capture.is_some() {
        status(
            ctx,
            if fr {
                "Arrêtez l’enregistrement en cours avant de dicter."
            } else {
                "Stop the current recording before dictating."
            },
        );
        return;
    }
    let limit = available(&ctx.state.doc.timeline, at, room, insert);
    if limit < 0.06 {
        status(
            ctx,
            if fr {
                "Plage trop courte. Sélectionnez un passage ou passez en Insertion."
            } else {
                "Too little time. Select a passage or switch to Insert."
            },
        );
        return;
    }
    if let Err(error) = preflight_recording_dir(&ctx.state.effective_recordings_dir()) {
        status(ctx, error);
        return;
    }
    // The sample count drives the silent preview, including on machines
    // without an audio output. Pause all playback without changing any gain.
    ctx.state.playing = false;
    ctx.audio_clock.set_playing(false, at);
    if !ctx.audio_clock.is_wasapi_active() {
        if let Ok(mut mixer) = ctx.audio.lock() {
            mixer.clock.playing = false;
        }
    }
    let _ = ctx.mic_ctrl.wait_until_released(Duration::from_millis(250));
    let endpoint = ctx
        .state
        .rec_mic_device_ids
        .get(ctx.state.rec_mic_device_idx)
        .map_or("", String::as_str);
    let recorder = match MicrophoneRecorder::start_narration(endpoint, limit) {
        Ok(recorder) => recorder,
        Err(e) => {
            status(
                ctx,
                if fr {
                    format!("Impossible d’ouvrir le micro. {e}")
                } else {
                    format!("Cannot open microphone. {e}")
                },
            );
            return;
        }
    };
    seek_timeline_lock_free(ctx, at);
    reset(ctx);
    ctx.narration_mic = Some(Mic {
        project: ctx.state.doc.project.id.clone(),
        timeline: ctx.state.doc.timeline.clone(),
        at,
        insert,
        began: Instant::now(),
        limit,
        capture: Some(recorder),
        pending: None,
        wave: None,
        duration: 0.0,
    });
    ctx.state.narration.recording = true;
    ctx.state.narration.notice.clear();
    ctx.state.narration.mic_status = match (fr, insert) {
        (true, true) => "Insertion · image figée",
        (true, false) => "Refrappe · vidéo sans son",
        (false, true) => "Insert · frozen frame",
        (false, false) => "Overtype · muted preview",
    }
    .into();
}

fn transcript_result(ctx: &mut EditorWindowCtx, result: Result<String>) {
    let fr = ctx.state.locale.starts_with("fr");
    let Some(take) = ctx.narration_mic.as_mut() else {
        return;
    };
    ctx.state.narration.transcribing = false;
    let valid = ctx.state.doc.project.id == take.project && ctx.state.doc.timeline == take.timeline;
    if !valid {
        cancel(ctx);
        status(
            ctx,
            if fr {
                "Le montage a changé. La prise n’a pas été appliquée."
            } else {
                "The timeline changed. The take was not applied."
            },
        );
        return;
    }
    let text = result
        .as_ref()
        .map(String::as_str)
        .unwrap_or_default()
        .trim();
    if let Err(e) = result.as_ref() {
        eprintln!("[narration] local transcription failed: {e:#}");
    }
    if !text.is_empty() {
        if let Err(e) =
            ctx.state
                .narration_accept_take(take.at, take.insert, take.duration, text, None)
        {
            let error = format!("{e:#}");
            cancel(ctx);
            status(ctx, error);
            return;
        }
        // The text (including a possible new clip) is now the sole source of
        // truth. Validate the pending WAV against this post-edit timeline.
        take.timeline = ctx.state.doc.timeline.clone();
        ctx.state.narration.take_has_text = true;
        ctx.state.narration.mic_status.clear();
        ctx.last_user_inspector_scroll = None;
        sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
        seek_timeline_lock_free(ctx, ctx.state.timeline_sec);
    } else {
        ctx.state.narration.mic_status = match (fr, result.is_ok()) {
            (true, true) => "Aucune parole reconnue. Vous pouvez garder la voix seule.",
            (true, false) => "Whisper est indisponible. Vous pouvez garder la voix seule.",
            (false, true) => "No speech detected. You can keep the audio alone.",
            (false, false) => "Whisper is unavailable. You can keep the audio alone.",
        }
        .into();
    }
    ctx.state.dialog = ActiveDialog::NarrationVoice;
    ctx.uia_deferred = true;
    redraw(ctx);
}

pub(super) fn stop(ctx: &mut EditorWindowCtx) {
    let Some(mut take) = ctx.narration_mic.take() else {
        return;
    };
    let Some(recorder) = take.capture.take() else {
        ctx.narration_mic = Some(take);
        return;
    };
    let wav = Wave {
        path: ctx
            .state
            .effective_recordings_dir()
            .join(format!("{}.wav", next_unique_id("narration"))),
        keep: false,
    };
    take.duration = match recorder.stop_to_wav_localized(&wav.path, &ctx.state.locale) {
        Ok(duration) => duration,
        Err(e) => {
            seek_timeline_lock_free(ctx, take.at);
            reset(ctx);
            status(ctx, format!("{e:#}"));
            return;
        }
    };
    seek_timeline_lock_free(ctx, playhead(take.at, take.insert, take.duration));
    reset(ctx);
    ctx.state.narration.elapsed = take.duration;
    match Recognition::start(&ctx.state, wav.path.clone(), take.duration) {
        Ok(job) => {
            take.pending = Some(job);
            ctx.state.narration.transcribing = true;
            ctx.state.narration.mic_status = if ctx.state.locale.starts_with("fr") {
                "Transcription locale…"
            } else {
                "Transcribing locally…"
            }
            .into();
        }
        Err(e) => {
            take.wave = Some(wav);
            ctx.narration_mic = Some(take);
            transcript_result(ctx, Err(e));
            return;
        }
    }
    take.wave = Some(wav);
    ctx.narration_mic = Some(take);
}

pub(super) fn tick(ctx: &mut EditorWindowCtx) {
    let Some(take) = ctx.narration_mic.as_ref() else {
        return;
    };
    if ctx.state.doc.project.id != take.project || !ctx.state.narration_panel() {
        cancel(ctx);
        return;
    }
    if ctx
        .state
        .narration
        .listen_until
        .is_some_and(|end| Instant::now() >= end)
    {
        stop_listening(ctx);
        redraw(ctx);
    }
    if ctx.state.playing {
        toggle_play_pause(ctx);
    }
    let Some(take) = ctx.narration_mic.as_mut() else {
        return;
    };
    if let Some(rec) = take.capture.as_ref() {
        let elapsed = rec.captured_sec();
        // Catch a disconnected endpoint even if it stops delivering packets.
        if rec.capture_ended()
            || elapsed >= take.limit - EPS
            || take.began.elapsed().as_secs_f64() > elapsed + 3.0
        {
            stop(ctx);
            return;
        }
        ctx.state.narration.elapsed = elapsed;
        ctx.state.rec_mic_level = rec.level();
        ctx.state.timeline_sec = playhead(take.at, take.insert, elapsed);
        redraw(ctx);
    } else if let Some(job) = take.pending.as_ref() {
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Whisper stopped")),
        };
        take.pending = None;
        transcript_result(ctx, result);
    }
}

pub(super) fn cancel(ctx: &mut EditorWindowCtx) {
    let Some(take) = ctx.narration_mic.take() else {
        return;
    };
    if ctx.state.doc.project.id == take.project {
        seek_timeline_lock_free(ctx, take.at);
    }
    reset(ctx);
}

pub(super) fn accept(ctx: &mut EditorWindowCtx, keep: bool) {
    let Some(take) = ctx.narration_mic.as_mut() else {
        return;
    };
    let Some(wav) = take.wave.as_mut() else {
        return;
    };
    if take.pending.is_some() || ctx.state.dialog != ActiveDialog::NarrationVoice {
        return;
    }
    if ctx.state.doc.project.id != take.project || ctx.state.doc.timeline != take.timeline {
        status(
            ctx,
            if ctx.state.locale.starts_with("fr") {
                "Le montage a changé. Annulez puis recommencez la prise."
            } else {
                "The timeline changed. Cancel and record again."
            },
        );
        return;
    }
    if keep {
        let result = if ctx.state.narration.take_has_text {
            ctx.state
                .keep_recorded_voice(take.at, take.duration, &wav.path)
        } else {
            ctx.state.narration_accept_take(
                take.at,
                take.insert,
                take.duration,
                "",
                Some(&wav.path),
            )
        };
        if let Err(e) = result {
            status(ctx, format!("{e:#}"));
            return;
        }
    }
    wav.keep = keep;
    reset(ctx);
    ctx.narration_mic = None;
    seek_timeline_lock_free(ctx, ctx.state.timeline_sec);
    spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
    sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::AxcutTrimRange;
    use openscreen_core::stt::{EmissionsJson, WhisperInferenceJson};

    struct Local;

    impl SttTransport for Local {
        fn infer(
            &self,
            wav: &[u8],
            filename: &str,
            language: Option<&str>,
            prompt: Option<&str>,
        ) -> Result<WhisperInferenceJson> {
            assert!(wav.starts_with(b"RIFF"));
            assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
            assert_eq!(filename, "take.wav");
            assert_eq!(language, Some("fr"));
            assert_eq!(prompt, Some("OpenScreen"));
            Ok(serde_json::from_str(if wav.len() > 32000 {
                r#"{"segments":[{"text":" Je teste ","start":0.0,"end":1.0}]}"#
            } else {
                r#"{"text":" ma voix. "}"#
            })?)
        }

        fn emissions(
            &self,
            _: &[u8],
            _: &str,
            _: &std::path::Path,
            _: &[(f64, f64)],
        ) -> Result<EmissionsJson> {
            unreachable!("no remote alignment")
        }
    }

    #[test]
    fn recognize_chunks_in_order_and_cancel_without_a_device() {
        let cancelled = AtomicBool::new(false);
        let pcm = vec![0.01; 16_000 * 90 + 100];
        let text = transcribe(&Local, &pcm, "fr", "OpenScreen", &cancelled).unwrap();
        assert_eq!(text, "Je teste ma voix.");
        cancelled.store(true, Ordering::Release);
        assert!(transcribe(&Local, &pcm, "fr", "OpenScreen", &cancelled).is_err());
    }

    #[test]
    fn temporary_audio_survives_only_if_referenced() {
        for keep in [false, true] {
            let path = std::env::temp_dir().join(format!("{}.wav", next_unique_id("mic-test")));
            let wav = Wave {
                path: path.clone(),
                keep,
            };
            crate::audio_wasapi::write_wav_pcm16(&wav.path, 16_000, 1, &[0.2; 4000]).unwrap();
            assert!(wav.path.exists());
            drop(wav);
            assert_eq!(path.exists(), keep);
            if keep {
                std::fs::remove_file(path).unwrap();
            }
        }
    }

    #[test]
    fn overtype_stops_at_selection_or_clip_local_trim_and_insert_stays_frozen() {
        let first = AxcutClip {
            id: "original".into(),
            asset_id: "same".into(),
            source_start_sec: 1.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 4.0,
            word_refs: vec![],
            origin: RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        };
        let copy = AxcutClip {
            id: "copy".into(),
            timeline_start_sec: 4.,
            timeline_end_sec: 8.,
            ..first.clone()
        };
        let timeline = AxcutTimeline {
            clips: vec![first, copy],
            trim_ranges: vec![AxcutTrimRange {
                id: "trim".into(),
                asset_id: "same".into(),
                clip_id: Some("copy".into()),
                start_sec: 2.,
                end_sec: 3.,
                reason: String::new(),
                origin: RegionOrigin::User,
            }],
            ..Default::default()
        };
        assert_eq!(available(&timeline, 0., 8., false), 5.);
        assert_eq!(available(&timeline, 4., 0.75, false), 0.75);
        assert_eq!(available(&timeline, 5., 1., false), 0.);
        assert_eq!(available(&timeline, 8., 0., false), 0.);
        assert_eq!(available(&timeline, 8., 0., true), MAX_INSERT_SEC);
        assert_eq!(playhead(4., false, 0.75), 4.75);
        assert_eq!(playhead(4., true, 0.75), 4.);
    }
}
