//! Transcribe a clip locally without altering unrelated occurrences.
use anyhow::{ensure, Context, Result};
use libadwaita::prelude::{AdwDialogExt, AlertDialogExt};
use openscreen_app::{
    settings_store::{find_ffmpeg_binary, load_persisted_settings},
    transcript_ops::spawn_managed_whisper_server,
};
use openscreen_core::{
    document::AxcutTranscript,
    store::next_unique_id,
    stt::TcpWhisperTransport,
};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

use super::*;

struct FileGuard(PathBuf);
impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn cancel(p: &Rc<Pane>) {
    if let Some(c) = p.cancel.borrow_mut().take() {
        c.store(true, Ordering::Relaxed);
    }
    p.message("");
    p.update_controls();
}
struct Source {
    before: AxcutDocument,
    id: String,
    path: PathBuf,
    duration: Option<f64>,
}

pub(super) fn start(p: &Rc<Pane>) {
    if p.locked() {
        return;
    }
    let s = p.snapshot();
    let d = p.doc.borrow();
    let Some(c) = s.untranscribed(&d) else {
        return;
    };
    let Some(asset) = d.assets.iter().find(|a| a.id == c.asset_id) else {
        return;
    };
    let src = Source {
        before: d.clone(),
        id: c.id.clone(),
        path: asset.original_path.clone().into(),
        duration: asset.duration_sec,
    };
    drop(d);
    let configured_model = load_persisted_settings(&p.settings)
        .tts_audio_config
        .whisper_model;
    if crate::stt_client::needs_whisper_model_download(&p.settings, Some(&configured_model)) {
        let cat = p.catalog.borrow().clone();
        let dlg = crate::widgets::dialogs::build_whisper_download_opt_in_dialog(&cat, false);
        let weak = Rc::downgrade(p);
        let src_slot = RefCell::new(Some(src));
        dlg.connect_response(None, move |_, resp| {
            if crate::stt_client::WhisperDownloadChoice::from_response(resp)
                == crate::stt_client::WhisperDownloadChoice::Download
            {
                if let (Some(p), Some(src)) = (weak.upgrade(), src_slot.borrow_mut().take()) {
                    crate::stt_client::enable_auto_transcribe_after_download_opt_in(&p.settings);
                    recognize(&p, src);
                }
            }
        });
        dlg.present(Some(&p.view));
        return;
    }
    recognize(p, src);
}

fn infer(src: &Source, config: &Path, lang: &str, stop: &AtomicBool) -> Result<AxcutTranscript> {
    let Source {
        before,
        id,
        path,
        duration,
    } = src;
    let temp = FileGuard(
        config
            .join(next_unique_id("transcribe"))
            .with_extension("wav"),
    );
    if openscreen_app::take_sounds::echo_cancellation_enabled(before) {
        let _ = openscreen_app::aec_cache::ensure_aec_ready_for_doc(before, || {
            stop.load(Ordering::Relaxed)
        });
    }
    let speech = openscreen_app::take_sounds::speech_source(path)?;
    let ok = Command::new(find_ffmpeg_binary().context("FFmpeg is missing")?)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(speech)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
        .arg(&temp.0)
        .status()?;
    ensure!(ok.success(), "No usable audio in this clip");
    let path = &temp.0;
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
        *duration,
    )?;
    ensure!(!transcript.words.is_empty(), "No speech detected");
    Ok(transcript)
}

fn recognize(p: &Rc<Pane>, src: Source) {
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
    p.update_controls();
    let (tx, rx) = mpsc::channel();
    let weak = Rc::downgrade(p);
    let worker_stop = stop.clone();
    std::thread::spawn(move || {
        let result = infer(&src, &config, &lang, &worker_stop);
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
        p.message("");
        p.update_controls();
        if let Err(e) = result.and_then(|(src, tr)| accept(&p, src, tr)) {
            p.message(&e.to_string());
        }
        glib::ControlFlow::Break
    });
}

fn accept(p: &Rc<Pane>, src: Source, mut tr: AxcutTranscript) -> Result<()> {
    let Source { before, id, .. } = src;
    let mut d = p.doc.borrow().clone();
    ensure!(
        openscreen_app::narration_media::same_target(&before, &d, &id),
        "Clip changed while transcribing."
    );
    let clip = d.timeline.clips.iter().find(|c| c.id == id).context("Clip removed")?;
    tr.asset_id.clone_from(&clip.asset_id);
    openscreen_app::local_stt::apply_recognition(&mut d, tr, Some(&id))?;
    let prev = p.doc.replace(d);
    p.history.borrow_mut().push_snapshot("Transcribe", prev);
    p.commit();
    Ok(())
}
