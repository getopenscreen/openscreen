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

use super::*;

pub(super) fn generate(p: &Rc<Pane>) {
    if let Some(cancel) = p.cancel.borrow().as_ref() {
        cancel.store(true, Ordering::Relaxed);
        p.message(if p.fr() {
            "Annulation…"
        } else {
            "Cancelling…"
        });
        return;
    }
    if p.locked() {
        return;
    }
    if p.extend.is_visible() {
        p.message(if p.fr() {
            "Vérifie la durée avant de générer."
        } else {
            "Review the duration before generating."
        });
        return;
    }
    let before = p.doc.borrow().clone();
    let fr = p.fr();
    let profile = avatar_store::load_avatar_profile(&p.settings);
    let inputs = media::Inputs {
        doc: &before,
        settings_dir: &p.settings,
        avatar_profile: &profile,
        audio: settings_store::load_persisted_settings(&p.settings).tts_audio_config,
    };
    let plan = match media::plan(&inputs) {
        Ok(plan) => plan,
        Err(err) => {
            setup_error(p, &err, false);
            return;
        }
    };
    let summary = media::summary(fr, &plan);
    if plan.empty() {
        p.message(&summary);
        return;
    }
    let key = if plan.needs_key() {
        match settings_store::resolve_tts_api_key(p.vault.as_ref(), "fal") {
            Ok((k, _)) => k,
            Err(e) => {
                p.message(&e.to_string());
                return;
            }
        }
    } else {
        None
    };
    if let Err(err) = media::check_setup(&plan, key.is_some()) {
        setup_error(p, &err, key.is_none());
        return;
    }
    let dlg = gtk4::AlertDialog::builder()
        .message(if fr {
            "Générer les médias ?"
        } else {
            "Generate media?"
        })
        .detail(&summary)
        .cancel_button(0)
        .default_button(0)
        .build();
    dlg.set_buttons(if fr {
        &["Retour", "Générer"]
    } else {
        &["Back", "Generate"]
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
            let Some(p) = weak.upgrade() else { return };
            if !matches!(answer, Ok(1)) || p.locked() {
                return;
            }
            let config = p.settings.clone();
            let cancel = Arc::new(AtomicBool::new(false));
            p.cancel.replace(Some(cancel.clone()));
            p.cursor.borrow_mut().generation = Some(());
            p.generate.set_label(if fr { "Annuler" } else { "Cancel" });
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
                p.generate
                    .set_label(if fr { "Générer" } else { "Generate" });
                p.update_controls();
                if cancelled {
                    p.message(if fr {
                        "Génération annulée."
                    } else {
                        "Generation cancelled."
                    });
                } else {
                    match result.and_then(|plan| apply(&p, &before, *plan)) {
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
        },
    );
}

fn setup_error(p: &Pane, error: &anyhow::Error, missing_key: bool) {
    if let Some(issue) = error.downcast_ref::<Setup>() {
        p.message(issue.hint(p.fr(), missing_key));
        (p.open_preferences)();
    } else {
        p.message(&error.to_string())
    }
}

fn apply(p: &Rc<Pane>, before: &AxcutDocument, mut plan: Plan) -> Result<bool> {
    let d = p.doc.borrow();
    let skipped = plan.retain_current(before, &d);
    if plan.empty() {
        return Ok(false);
    }
    let next = media::apply(d.clone(), &plan)?;
    drop(d);
    let previous = p.doc.replace(next);
    p.history
        .borrow_mut()
        .push_snapshot("Generate narration", previous);
    p.cursor.borrow_mut().after_history();
    p.commit();
    Ok(!skipped)
}
