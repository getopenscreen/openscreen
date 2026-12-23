//! One explicit confirmation, one cancellable worker, one undo snapshot.
use super::*;
use crate::{
    avatar_store,
    narration::progress::{Progress, Update},
    narration_media as media,
};
use openscreen_app::{narration_generate, narration_media::Plan};
use std::sync::mpsc::{self, Receiver, TryRecvError};

enum Event {
    Progress(Update),
    Done(Result<Box<Plan>>),
}

pub(super) struct Generation {
    before: AxcutDocument,
    prepared: Option<AxcutDocument>,
    cancel: Arc<AtomicBool>,
    events: Receiver<Event>,
}

impl Drop for Generation {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn status(ctx: &mut EditorWindowCtx, message: impl Into<String>) {
    let msg = message.into();
    ctx.state.narration.media_status = msg.clone();
    ctx.state.status_banner = Some(msg);
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    ctx.uia_deferred = true;
}

pub(super) fn start(ctx: &mut EditorWindowCtx) {
    let state = &ctx.state;
    if ctx.narration_generation.is_some()
        || state.narration.generating()
    {
        return;
    }
    ctx.state
        .refresh_credential_statuses(open_native_vault().as_ref());
    let state = &ctx.state;
    let plan = match media::review(state) {
        Err(e) if e.is::<media::Setup>() => {
            return narration_input::review_command(ctx, crate::transcript_review::Command::Settings);
        }
        Ok(p) if p.empty() => {
            if let Some(plan) = ctx.state.transcript_review.plan.take() {
                ctx.state.commit_transcript_review(plan.into_document(), "Apply transcript changes");
            }
            return;
        }
        Err(e) => return status(ctx, e.to_string()),
        Ok(p) => p,
    };
    let progress = Progress::new(!plan.voices.is_empty(), plan.pending_camera_count() > 0);
    let config = state.settings_dir.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let (sender, events) = mpsc::channel();
    let launched = std::thread::Builder::new()
        .name("narration-media".into())
        .spawn(move || {
            let result = (|| {
                let key = if plan.needs_key() {
                    let vault = open_native_vault();
                    resolve_tts_api_key(vault.as_ref(), "fal")?.0
                } else {
                    None
                };
                narration_generate::run(
                    &config,
                    plan,
                    &stop,
                    |update| {
                        let _ = sender.send(Event::Progress(update));
                    },
                    key.as_ref(),
                )
            })();
            let _ = sender.send(Event::Done(result.map(Box::new)));
        });
    if let Err(e) = launched {
        return status(ctx, format!("Démarrage impossible. {e}"));
    }
    ctx.narration_generation = Some(Generation {
        before: ctx.state.doc.clone(),
        prepared: ctx.state.transcript_review.plan.as_ref().map(|p| p.document().clone()),
        cancel,
        events,
    });
    ctx.state.dialog = ActiveDialog::None;
    ctx.state.narration.blur();
    ctx.state.narration.generation = Some(progress);
    ctx.state.narration.media_status.clear();
    ctx.layout_dirty = true;
    ctx.needs_render = true;
    ctx.uia_deferred = true;
}

pub(super) fn cancel(ctx: &mut EditorWindowCtx) {
    if let Some(job) = &ctx.narration_generation {
        job.cancel.store(true, Ordering::Relaxed);
        if let Some(p) = &mut ctx.state.narration.generation {
            p.update(Update::Cancel);
        }
        ctx.layout_dirty = true;
        ctx.needs_render = true;
    }
}

pub(super) fn tick(ctx: &mut EditorWindowCtx) {
    let Some(job) = &ctx.narration_generation else {
        return;
    };
    // Opening another project (including a copy with the same project ID)
    // replaces the editor. Drop its predecessor's receiver and signal stop.
    if !ctx.state.narration.generating() || ctx.state.doc.project.id != job.before.project.id {
        ctx.narration_generation = None;
        ctx.state.narration.generation = None;
        return;
    }
    // Live drags and colour pickers own a pre-gesture document for undo.
    // Let them commit first so mouse-up cannot roll back a finished render.
    if ctx.state.active_drag.is_some() || ctx.state.color_picker.is_some() {
        return;
    }
    let event = match job.events.try_recv() {
        Ok(e) => e,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            Event::Done(Err(anyhow::anyhow!("La génération a été interrompue.")))
        }
    };
    if let Event::Progress(msg) = event {
        if ctx
            .state
            .narration
            .generation
            .as_mut()
            .is_some_and(|p| p.update(msg))
        {
            ctx.layout_dirty = true;
            ctx.needs_render = true;
            ctx.uia_deferred = true;
        }
        return;
    }
    let Event::Done(done) = event else {
        unreachable!()
    };
    let mut job = ctx.narration_generation.take().unwrap();
    ctx.state.narration.generation = None;
    if job.cancel.load(Ordering::Relaxed) {
        return status(
            ctx,
            "Génération annulée. Les médias prêts restent en cache.",
        );
    }
    let fr = ctx.state.locale.starts_with("fr");
    match done.and_then(|plan| {
        if let Some(prepared) = job.prepared.take() {
            anyhow::ensure!(ctx.state.doc == job.before, "Project changed during generation; results kept in cache.");
            let next = openscreen_app::narration_media::apply(prepared, &plan)?;
            ctx.state.commit_transcript_review(next, "Generate narration media");
            return Ok(media::RenderOutcome { applied: true, skipped: false });
        }
        media::commit_render(&mut ctx.state, &job.before, *plan)
    }) {
        Ok(outcome) => {
            ctx.state.avatar_profile = avatar_store::load_avatar_profile(&ctx.state.settings_dir);
            if outcome.applied {
                ctx.gpu.reset_compositor_session();
                ctx.cam_sidebar_path = None;
                spawn_decode_audio_for_doc_opts(&ctx.state.doc, &ctx.audio, false);
                sync_audio_settings_to_mixer(&ctx.state, &ctx.audio);
                ctx.audio_clock.request_seek(ctx.state.timeline_sec);
            }
            status(ctx, outcome.message(fr));
        }
        Err(e) if e.is::<media::Setup>() => {
            ctx.state
                .refresh_credential_statuses(open_native_vault().as_ref());
            // Report the issue without opening a settings modal over other work.
            let setup = e.downcast_ref::<media::Setup>().unwrap();
            status(ctx, media::hint(*setup, &ctx.state));
        }
        Err(e) => status(ctx, format!("{e:#}")),
    }
}
