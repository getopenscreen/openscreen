//! Plan and confirm once. The shared worker owns provider access and caching.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

use anyhow::Result;
use openscreen_app::{
    avatar_store,
    narration_generate::{self, Update},
    narration_media::{self as media, Plan, Setup},
    settings_store,
};

use openscreen_core::secrets::SecretString;

use super::*;
pub(super) use media::summary;

/// Stop a running batch. True when there was one.
pub(super) fn cancel(p: &Pane) -> bool {
    let running = p.cursor.borrow().generating();
    if running {
        if let Some(cancel) = p.cancel.borrow().as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
        p.message(if p.fr() {
            "Annulation…"
        } else {
            "Cancelling…"
        });
    }
    running
}

/// The jobs a document needs and the key to run them, without side effects.
pub(super) fn prepare(p: &Pane, doc: &AxcutDocument) -> Result<(Plan, Option<SecretString>)> {
    let profile = avatar_store::load_avatar_profile(&p.settings);
    let plan = media::plan(&media::Inputs {
        doc,
        settings_dir: &p.settings,
        avatar_profile: &profile,
        audio: settings_store::load_persisted_settings(&p.settings).tts_audio_config,
    })?;
    let key = if plan.needs_key() {
        settings_store::resolve_tts_api_key(p.vault.as_ref(), "fal")?.0
    } else {
        None
    };
    media::check_setup(&plan, key.is_some())?;
    Ok((plan, key))
}

pub(super) fn generate(p: &Rc<Pane>, prepared: AxcutDocument) {
    if p.locked() {
        return;
    }
    let (plan, key) = match prepare(p, &prepared) {
        Ok(ready) => ready,
        Err(e) => {
            p.message(&e.to_string());
            return;
        }
    };
    if plan.empty() {
        review::publish(p, prepared);
        return;
    }
    let before = p.doc.borrow().clone();
    let fr = p.fr();
    let weak = Rc::downgrade(p);
    let config = p.settings.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    p.cancel.replace(Some(cancel.clone()));
    p.cursor.borrow_mut().generation = Some(());
    p.message(if fr {
        "Préparation…"
    } else {
        "Preparing…"
    });
    p.update_controls();
    enum Event {
        Progress(Update),
        Done(Result<Box<Plan>>),
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = narration_generate::run(
            &config,
            plan,
            &cancel,
            |event| {
                let _ = tx.send(Event::Progress(event));
            },
            key.as_ref(),
        );
        let _ = tx.send(Event::Done(result.map(Box::new)));
    });
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let Some(p) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let result = loop {
            match rx.try_recv() {
                Ok(Event::Progress(Update::Task(task, i, count))) => {
                    p.message(&format!("{} · {i}/{count}", task.stage().label(fr)))
                }
                Ok(Event::Progress(Update::Remote(_))) => p.message(if fr {
                    "Traitement en cours chez fal.ai…"
                } else {
                    "Processing with fal.ai…"
                }),
                Ok(Event::Progress(Update::Cancel)) => {
                    p.message(if fr { "Annulation…" } else { "Cancelling…" })
                }
                Ok(Event::Done(result)) => break result,
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(_) => break Err(anyhow::anyhow!("Generation interrupted")),
            }
        };
        let cancelled = p
            .cancel
            .borrow_mut()
            .take()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        p.cursor.borrow_mut().generation = None;
        p.update_controls();
        if cancelled {
            p.message(if fr {
                "Génération annulée."
            } else {
                "Generation cancelled."
            });
        } else {
            match result.and_then(|plan| apply(&p, &before, &prepared, *plan)) {
                Ok(true) => p.message(if fr {
                    "Médias appliqués."
                } else {
                    "Media applied."
                }),
                Ok(false) => p.message(if fr {
                    "Les clips modifiés ont été ignorés."
                } else {
                    "Changed clips were skipped."
                }),
                Err(e) => p.message(&e.to_string()),
            }
        }
        glib::ControlFlow::Break
    });
}

pub(super) fn setup_hint(fr: bool, error: &anyhow::Error) -> Option<&'static str> {
    error
        .downcast_ref::<Setup>()
        .map(|issue| issue.hint(fr, *issue == Setup::Key))
}

fn apply(
    p: &Rc<Pane>,
    before: &AxcutDocument,
    prepared: &AxcutDocument,
    plan: Plan,
) -> Result<bool> {
    // The provider ran against the staged document. Never overwrite newer edits.
    if *p.doc.borrow() != *before {
        return Ok(false);
    }
    let next = media::apply(prepared.clone(), &plan)?;
    review::publish(p, next);
    Ok(true)
}
