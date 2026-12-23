//! Transcribe a clip locally without altering unrelated occurrences.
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
    let src = Source {
        before: d.clone(),
        id: c.id.clone(),
        path: asset.original_path.clone().into(),
        duration: asset.duration_sec,
    };
    drop(d);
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
    Ok(())
}
