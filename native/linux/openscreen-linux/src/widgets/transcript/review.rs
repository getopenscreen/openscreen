//! « Générer… » review. Every choice lives in a scratch plan of the shared core:
//! playback and the project only change once the user applies it.
use super::*;
use libadwaita::prelude::{AdwApplicationWindowExt, AdwDialogExt};
use openscreen_core::narration::review::{self as core_review, Choice, Plan};

fn tr(fr: bool, french: &'static str, english: &'static str) -> &'static str {
    if fr {
        french
    } else {
        english
    }
}

pub(super) fn invalidate(p: &Pane, doc: &AxcutDocument) {
    let project = (doc.project.id.clone(), doc.project.created_at.clone());
    if p.project.replace(project.clone()) != project {
        p.plan.take();
        p.switches.set((true, true));
    }
}

pub(super) fn publish(p: &Rc<Pane>, next: AxcutDocument) {
    p.plan.take();
    p.switches.set((true, true));
    let previous = p.doc.replace(next);
    p.history.borrow_mut().push_snapshot("Transcript", previous);
    p.cursor.borrow_mut().after_history();
    p.commit();
}

fn window(p: &Pane) -> Option<gtk4::Window> {
    p.view.root()?.downcast().ok()
}

fn confirm(
    parent: Option<&gtk4::Window>,
    fr: bool,
    title: &str,
    detail: &str,
    yes: &str,
    run: impl FnOnce() + 'static,
) {
    let alert = gtk4::AlertDialog::builder()
        .message(title)
        .detail(detail)
        .cancel_button(0)
        .default_button(0)
        .build();
    alert.set_buttons(&[tr(fr, "Annuler", "Cancel"), yes]);
    alert.choose(parent, gtk4::gio::Cancellable::NONE, move |choice| {
        if matches!(choice, Ok(1)) {
            run()
        }
    });
}

pub(super) fn install(p: &Rc<Pane>) {
    let weak = Rc::downgrade(p);
    p.restore.connect_clicked(move |_| {
        let Some(p) = weak.upgrade().filter(|p| !p.locked()) else {
            return;
        };
        let fr = p.fr();
        if p.doc.borrow().original_narration.is_none() {
            p.message(tr(fr, "Aucune modification à restaurer.", "Nothing to restore."));
            return;
        }
        let weak = Rc::downgrade(&p);
        confirm(
            window(&p).as_ref(),
            fr,
            tr(fr, "Restaurer les originaux ?", "Restore originals?"),
            tr(
                fr,
                "Le script, ses coupes, ses insertions et les prises générées seront remplacés par les prises et transcriptions d’origine.",
                "The script, its cuts, its insertions and the generated takes will be replaced by the original takes and transcripts.",
            ),
            tr(fr, "Restaurer", "Restore"),
            move || {
                let Some(p) = weak.upgrade().filter(|p| !p.locked()) else {
                    return;
                };
                let mut next = p.doc.borrow().clone();
                match core_review::restore(&mut next) {
                    Ok(()) => publish(&p, next),
                    Err(e) => p.message(&e.to_string()),
                }
            },
        );
    });
}

fn dialog(p: &Pane, name: &str, title: &str, size: (i32, i32)) -> (gtk4::Window, gtk4::Box) {
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    area.set_margin_top(16);
    area.set_margin_bottom(16);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let dialog = gtk4::Window::builder()
        .title(title)
        .modal(true)
        .destroy_with_parent(true)
        .default_width(size.0)
        .default_height(size.1)
        .child(&area)
        .build();
    dialog.set_widget_name(name);
    dialog.set_transient_for(window(p).as_ref());
    let keys = gtk4::ShortcutController::new();
    keys.add_shortcut(gtk4::Shortcut::new(
        gtk4::ShortcutTrigger::parse_string("Escape"),
        Some(gtk4::NamedAction::new("window.close")),
    ));
    dialog.add_controller(keys);
    (dialog, area)
}

fn paragraph(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_wrap(true);
    label.set_xalign(0.);
    label.set_max_width_chars(55);
    label
}

fn caption(text: &str) -> gtk4::Label {
    let label = paragraph(text);
    label.add_css_class("caption");
    label.add_css_class("openscreen-muted");
    label
}

fn primary(text: &str) -> gtk4::Button {
    let b = button(text);
    b.remove_css_class("flat");
    b.add_css_class("openscreen-export-btn");
    b
}

/// The advanced plan follows the text. Simple mode restarts from its switches.
fn current(p: &Pane) -> anyhow::Result<Plan> {
    let doc = p.doc.borrow();
    if let Some(plan) = p.plan.borrow_mut().as_mut() {
        if *plan.source() != *doc {
            plan.rebase(&doc)?;
        }
        return Ok(plan.clone());
    }
    let (voice, camera) = p.switches.get();
    Plan::with_strategy(&doc, voice, camera)
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    Nothing,
    Apply,
    Settings,
}

/// What applying the plan would do, and the only button able to do it.
fn outcome(p: &Pane, fr: bool) -> (String, &'static str, Next) {
    let apply = tr(fr, "Appliquer", "Apply");
    let generate = tr(fr, "Générer", "Generate");
    let plan = match current(p) {
        Ok(plan) => plan,
        Err(e) => return (e.to_string(), apply, Next::Nothing),
    };
    let summary = plan.summary(fr);
    if plan.is_empty() {
        return (summary, apply, Next::Nothing);
    }
    match media::prepare(p, plan.document()) {
        Ok((jobs, _)) if jobs.empty() => (summary, apply, Next::Apply),
        Ok((jobs, _)) => (
            format!("{summary}\n{}", media::summary(fr, &jobs)),
            generate,
            Next::Apply,
        ),
        Err(e) => match media::setup_hint(fr, &e) {
            Some(hint) => (
                format!("{summary}\n{hint}"),
                tr(fr, "Ouvrir les paramètres", "Open settings"),
                Next::Settings,
            ),
            None => (e.to_string(), generate, Next::Nothing),
        },
    }
}

pub(super) fn open(p: &Rc<Pane>) {
    if media::cancel(p) || p.locked() {
        return;
    }
    let fr = p.fr();
    let advanced = p.plan.borrow().is_some();
    let (dlg, area) = dialog(
        p,
        "transcript-review",
        tr(fr, "Finaliser les modifications", "Finalize changes"),
        (480, -1),
    );
    let summary = paragraph("");
    summary.set_widget_name("transcript-summary");
    let apply = primary("");
    apply.set_widget_name("transcript-apply");
    let next = Rc::new(Cell::new(Next::Nothing));
    let refresh = {
        let (p, summary, apply, next) = (
            Rc::downgrade(p),
            summary.clone(),
            apply.clone(),
            Rc::clone(&next),
        );
        Rc::new(move || {
            let Some(p) = p.upgrade() else { return };
            let (text, label, action) = outcome(&p, fr);
            summary.set_text(&text);
            apply.set_label(label);
            apply.set_sensitive(action != Next::Nothing);
            next.set(action);
        })
    };

    if !advanced {
        switches(p, &area, fr, refresh.clone());
    }
    area.append(&caption(if advanced {
        tr(fr, "Préparation avancée", "Advanced choices")
    } else {
        tr(fr, "Passages à modifier", "Passages to change")
    }));
    area.append(&summary);
    let edit = button(if advanced {
        tr(
            fr,
            "Modifier la préparation avancée",
            "Edit advanced choices",
        )
    } else {
        tr(
            fr,
            "Contrôle avancé des voix et caméras",
            "Advanced voice and camera control",
        )
    });
    edit.set_widget_name("transcript-advanced");
    area.append(&edit);
    {
        let (weak, dlg) = (Rc::downgrade(p), dlg.downgrade());
        edit.connect_clicked(move |_| {
            let (Some(p), Some(dlg)) = (weak.upgrade(), dlg.upgrade()) else {
                return;
            };
            match current(&p) {
                Ok(plan) => {
                    p.plan.replace(Some(plan));
                    dlg.close();
                    edit_plan(&p);
                }
                Err(e) => p.message(&e.to_string()),
            }
        });
    }
    if advanced {
        let reset = button(tr(fr, "Revenir au mode simple…", "Return to simple mode…"));
        reset.set_widget_name("transcript-reset");
        area.append(&reset);
        let (weak, dlg) = (Rc::downgrade(p), dlg.downgrade());
        reset.connect_clicked(move |_| {
            let Some(parent) = dlg.upgrade() else { return };
            let (weak, dlg) = (weak.clone(), dlg.clone());
            confirm(
                Some(&parent),
                fr,
                tr(fr, "Revenir au mode simple ?", "Return to simple mode?"),
                tr(
                    fr,
                    "Les choix par passage seront remplacés par les réglages simples.",
                    "Per-passage choices will be replaced by the simple settings.",
                ),
                tr(fr, "Réinitialiser mes choix", "Reset my choices"),
                move || {
                    if let (Some(p), Some(dlg)) = (weak.upgrade(), dlg.upgrade()) {
                        p.plan.take();
                        p.switches.set((true, true));
                        dlg.close();
                        open(&p);
                    }
                },
            );
        });
    }

    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    footer.set_homogeneous(true);
    let cancel = button(tr(fr, "Annuler", "Cancel"));
    cancel.set_widget_name("transcript-cancel");
    footer.append(&cancel);
    footer.append(&apply);
    area.append(&footer);
    {
        let dlg = dlg.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dlg) = dlg.upgrade() {
                dlg.close()
            }
        });
    }
    {
        let (weak, dlg) = (Rc::downgrade(p), dlg.downgrade());
        apply.connect_clicked(move |_| {
            let (Some(p), Some(dlg)) = (weak.upgrade(), dlg.upgrade()) else {
                return;
            };
            if p.locked() {
                return;
            }
            dlg.close();
            match (next.get(), current(&p)) {
                (Next::Settings, _) => {
                    // Closing the settings returns to the summary, unless they opened something else.
                    let weak = weak.clone();
                    (p.open_preferences)().connect_closed(move |_| {
                        let weak = weak.clone();
                        glib::idle_add_local_once(move || {
                            let Some(p) = weak.upgrade() else { return };
                            let window = p.view.root().and_downcast::<libadwaita::ApplicationWindow>();
                            if window.is_some_and(|w| w.visible_dialog().is_none()) {
                                open(&p);
                            }
                        });
                    });
                }
                (Next::Apply, Ok(plan)) => media::generate(&p, plan.into_document()),
                (_, Err(e)) => p.message(&e.to_string()),
                _ => {}
            }
        });
    }
    refresh();
    dlg.present();
}

/// Two linked switches. Without a voice there is nothing for a camera to follow.
fn switches(p: &Rc<Pane>, area: &gtk4::Box, fr: bool, refresh: Rc<dyn Fn()>) {
    let group = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let row = |name: &str, title: &str, on: bool| {
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let label = gtk4::Label::new(Some(title));
        label.set_hexpand(true);
        label.set_xalign(0.);
        let switch = gtk4::Switch::builder()
            .active(on)
            .valign(gtk4::Align::Center)
            .build();
        switch.set_widget_name(name);
        switch.update_property(&[gtk4::accessible::Property::Label(title)]);
        line.append(&label);
        line.append(&switch);
        let hint = caption("");
        group.append(&line);
        group.append(&hint);
        (switch, hint)
    };
    let (on, camera_on) = p.switches.get();
    let voice = row(
        "transcript-review-voice",
        tr(fr, "Générer les voix", "Generate voices"),
        on,
    );
    let camera = row(
        "transcript-review-camera",
        tr(fr, "Générer les caméras", "Generate cameras"),
        camera_on,
    );
    area.append(&group);
    let sync = {
        let weak = Rc::downgrade(p);
        let (voice, camera) = (voice.clone(), camera.clone());
        Rc::new(move || {
            let Some(p) = weak.upgrade() else { return };
            let on = voice.0.is_active();
            camera.0.set_sensitive(on);
            if !on && camera.0.is_active() {
                // Emits its own change, which lands back here.
                camera.0.set_active(false);
                return;
            }
            p.switches.set((on, camera.0.is_active()));
            voice.1.set_text(if on {
                tr(
                    fr,
                    "Créer ou synchroniser les voix avec le texte.",
                    "Create voices or sync them with the text.",
                )
            } else {
                tr(
                    fr,
                    "Supprimer les voix décalées et leurs caméras.",
                    "Remove mismatched voices and their cameras.",
                )
            });
            camera.1.set_text(if !on {
                tr(
                    fr,
                    "Désactivé avec la voix. Les caméras concernées seront retirées.",
                    "Off with the voice. Affected cameras will be removed.",
                )
            } else if camera.0.is_active() {
                tr(
                    fr,
                    "Ajouter ou synchroniser les caméras avec la voix.",
                    "Add cameras or sync them with the voice.",
                )
            } else {
                tr(
                    fr,
                    "Supprimer les caméras décalées.",
                    "Remove out-of-sync cameras.",
                )
            });
            refresh();
        })
    };
    for switch in [&voice.0, &camera.0] {
        let sync = Rc::clone(&sync);
        switch.connect_active_notify(move |_| sync());
    }
    sync();
}

const CHOICES: [Choice; 3] = [Choice::Keep, Choice::Generate, Choice::Remove];

/// The text is read-only here: going back to the transcript is how one edits it.
struct Advanced {
    pane: std::rc::Weak<Pane>,
    fr: bool,
    view: gtk4::TextView,
    shown: RefCell<writing::Projection>,
    heading: gtk4::Label,
    menu: gtk4::Popover,
    pressed: std::cell::Cell<bool>,
    voice: [gtk4::ToggleButton; 3],
    camera: [gtk4::ToggleButton; 3],
}

impl Advanced {
    fn selection(&self) -> std::ops::Range<usize> {
        let shown = self.shown.borrow();
        self.view
            .buffer()
            .selection_bounds()
            .map_or(0..0, |(a, b)| {
                shown.logical(a.offset() as usize)..shown.logical(b.offset() as usize)
            })
    }

    fn change(&self, run: impl FnOnce(&mut Plan) -> anyhow::Result<()>) {
        let Some(p) = self.pane.upgrade() else { return };
        let result = p.plan.borrow_mut().as_mut().map_or(Ok(()), run);
        self.refresh();
        if let Err(e) = result {
            self.heading.set_text(&e.to_string());
        }
    }

    fn refresh(&self) {
        let Some(p) = self.pane.upgrade() else { return };
        let plan = p.plan.borrow();
        let Some(plan) = plan.as_ref() else { return };
        writing::render(
            &self.view,
            &self.shown,
            &Sheet::new(plan.source()),
            plan.source(),
        );
        let buffer = self.view.buffer();
        let shown = self.shown.borrow();
        // Read only: no trash to make room for.
        buffer.remove_tag_by_name("undo-cut", &buffer.start_iter(), &buffer.end_iter());
        for (range, status) in plan.marks() {
            buffer.apply_tag_by_name(
                status,
                &buffer.iter_at_offset(shown.visual(range.start) as i32),
                &buffer.iter_at_offset(shown.before(range.end) as i32),
            );
        }
        drop(shown);
        self.show_choices(plan);
    }

    fn choices(&self) {
        // Rendering moves the marks while the plan is already borrowed.
        let Some(p) = self.pane.upgrade() else { return };
        if let Ok(plan) = p.plan.try_borrow() {
            if let (Some(plan), Ok(_)) = (plan.as_ref(), self.shown.try_borrow()) {
                self.show_choices(plan);
            }
        };
    }

    fn show_choices(&self, plan: &Plan) {
        let fr = self.fr;
        let selection = self.selection();
        let (voice, camera) = plan.chosen(selection.clone());
        let (has_voice, has_camera) = plan.present(selection.clone());
        let locked = voice == Some(Choice::Remove);
        self.heading.set_text(if locked {
            tr(
                fr,
                "Supprimer la voix retire aussi la caméra du passage.",
                "Removing the voice also removes the camera.",
            )
        } else if voice.is_none() || camera.is_none() {
            tr(
                fr,
                "Sélection mixte. Les lignes sans choix ne changent pas.",
                "Mixed selection. Rows without a choice stay as they are.",
            )
        } else {
            tr(fr, "Passage sélectionné", "Selected passage")
        });
        let line =
            |buttons: &[gtk4::ToggleButton; 3], value, present, locked: bool, keep, without| {
                buttons[0].set_label(match (value, present) {
                    (None, _) => tr(fr, "Ne pas modifier", "Leave as is"),
                    (Some(_), false) => without,
                    _ => keep,
                });
                for (b, choice) in buttons.iter().zip(CHOICES) {
                    b.set_active(value == Some(choice));
                    b.set_sensitive(!locked && (choice != Choice::Remove || present));
                }
            };
        line(
            &self.voice,
            voice,
            has_voice,
            false,
            tr(fr, "Garder la voix", "Keep voice"),
            tr(fr, "Rester sans voix", "Stay without voice"),
        );
        line(
            &self.camera,
            camera,
            has_camera,
            locked,
            tr(fr, "Garder la caméra", "Keep camera"),
            tr(fr, "Rester sans caméra", "Stay without camera"),
        );
        self.place_menu();
    }

    /// Right under the selection, or above it when there is no room left.
    fn place_menu(&self) {
        let Some((start, end)) = self.view.buffer().selection_bounds() else {
            return self.menu.popdown();
        };
        if self.pressed.get() {
            return;
        }
        let (first, last) = (self.view.iter_location(&start), self.view.iter_location(&end));
        let left = if first.y() == last.y() { first.x() } else { self.view.left_margin() };
        let visible = self.view.visible_rect();
        let top = last.y().max(visible.y());
        let bottom = (last.y() + last.height()).min(visible.y() + visible.height());
        if bottom <= top {
            return self.menu.popdown();
        }
        let (x, y) = self.view.buffer_to_window_coords(gtk4::TextWindowType::Widget, left, top);
        self.menu.set_pointing_to(Some(&gdk::Rectangle::new(
            x,
            y,
            (last.x() - left).max(1),
            bottom - top,
        )));
        self.menu.popup();
    }

    /// Choices apply to whole words: show exactly what they will change.
    fn pick(&self, at: std::ops::Range<usize>) {
        let Some(p) = self.pane.upgrade() else { return };
        let range = {
            let (plan, shown) = (p.plan.borrow(), self.shown.borrow());
            let Some(plan) = plan.as_ref() else { return };
            let r = plan.pick(at);
            shown.visual(r.start)..shown.before(r.end)
        };
        let b = self.view.buffer();
        b.select_range(
            &b.iter_at_offset(range.start as i32),
            &b.iter_at_offset(range.end as i32),
        );
    }
}

fn edit_plan(p: &Rc<Pane>) {
    let fr = p.fr();
    let (dlg, area) = dialog(
        p,
        "transcript-editor",
        tr(fr, "Contrôle avancé", "Advanced control"),
        (850, -1),
    );
    let view = writing::surface();
    view.set_widget_name("transcript-selection");
    view.set_cursor_visible(false);
    let buffer = view.buffer();
    buffer.set_enable_undo(false);
    let legend = gtk4::Label::new(None);
    legend.set_xalign(0.);
    let mut markup = Vec::new();
    for (name, color, label) in [
        (
            "voiceGap",
            "#f5a454",
            tr(fr, "Voix à revoir", "Voice to review"),
        ),
        (
            "cameraGap",
            "#bd98ff",
            tr(fr, "Caméra à revoir", "Camera to review"),
        ),
        ("prepared", "#73afff", tr(fr, "Préparé", "Prepared")),
    ] {
        let tag = gtk4::TextTag::builder()
            .name(name)
            .underline(gtk4::pango::Underline::Single)
            .build();
        tag.set_underline_rgba(gdk::RGBA::parse(color).ok().as_ref());
        buffer.tag_table().add(&tag);
        markup.push(format!(
            "<span foreground=\"{color}\">━</span> {label}"
        ));
    }
    legend.set_markup(&markup.join("      "));
    area.append(&legend);
    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .min_content_height(150)
        .max_content_height(420)
        .child(&view)
        .build();
    // The text only knows its wrapped height once it is laid out.
    let weak = scroll.downgrade();
    scroll.vadjustment().connect_upper_notify(move |text| {
        let height = (text.upper() as i32).min(420);
        if let Some(scroll) = weak.upgrade().filter(|s| height > s.min_content_height()) {
            scroll.set_min_content_height(height);
        }
    });
    area.append(&scroll);
    area.append(&caption(tr(
        fr,
        "Traiter tous les passages désynchronisés",
        "Handle every out-of-sync passage",
    )));
    let all = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    all.set_homogeneous(true);
    area.append(&all);

    let heading = caption("");
    let rows = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    rows.append(&heading);
    let line = |name: &str, labels: [&str; 3]| {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.set_homogeneous(true);
        rows.append(&row);
        let mut i = 0;
        labels.map(|label| {
            let b = new_toggle(label);
            b.set_widget_name(&format!("transcript-{name}-{i}"));
            i += 1;
            row.append(&b);
            b
        })
    };
    let voice = line(
        "voice",
        [
            tr(fr, "Garder la voix", "Keep voice"),
            tr(fr, "Générer la voix", "Generate voice"),
            tr(fr, "Supprimer la voix", "Remove voice"),
        ],
    );
    let camera = line(
        "camera",
        [
            tr(fr, "Garder la caméra", "Keep camera"),
            tr(fr, "Générer la caméra", "Generate camera"),
            tr(fr, "Supprimer la caméra", "Remove camera"),
        ],
    );
    // The text keeps the keyboard while the menu follows its selection.
    let menu = gtk4::Popover::builder()
        .autohide(false)
        .position(gtk4::PositionType::Bottom)
        .child(&rows)
        .build();
    menu.set_widget_name("transcript-passage-menu");
    menu.set_parent(&view);
    let back = primary(tr(fr, "Retour au récapitulatif", "Back to summary"));
    back.set_widget_name("transcript-return");
    back.set_halign(gtk4::Align::End);
    area.append(&back);

    let ui = Rc::new(Advanced {
        pane: Rc::downgrade(p),
        fr,
        view,
        shown: RefCell::default(),
        heading,
        menu,
        pressed: Default::default(),
        voice,
        camera,
    });
    for (label, voice, camera) in [
        (
            tr(fr, "Supprimer voix et caméra", "Remove voice and camera"),
            false,
            false,
        ),
        (
            tr(fr, "Générer la voix seule", "Generate voice only"),
            true,
            false,
        ),
        (
            tr(fr, "Générer voix et caméra", "Generate voice and camera"),
            true,
            true,
        ),
    ] {
        let b = button(label);
        let weak = Rc::downgrade(&ui);
        b.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.change(|plan| plan.strategy(voice, camera));
            }
        });
        all.append(&b);
    }
    for (buttons, is_voice) in [(&ui.voice, true), (&ui.camera, false)] {
        for (b, choice) in buttons.iter().zip(CHOICES) {
            let weak = Rc::downgrade(&ui);
            // `clicked` only follows the user. set_active() from refresh stays silent.
            b.connect_clicked(move |_| {
                let Some(ui) = weak.upgrade() else { return };
                let selection = ui.selection();
                ui.change(|plan| {
                    plan.choose(
                        selection,
                        is_voice.then_some(choice),
                        (!is_voice).then_some(choice),
                    )
                });
            });
        }
    }
    {
        let weak = Rc::downgrade(&ui);
        buffer.connect_mark_set(move |b, _, mark| {
            if *mark == b.get_insert() || *mark == b.selection_bound() {
                if let Some(ui) = weak.upgrade() {
                    ui.choices()
                }
            }
        });
        // A plain click picks the whole passage, a drag the words it touched.
        let click = gtk4::GestureClick::new();
        let weak = Rc::downgrade(&ui);
        click.connect_released(move |_, _, x, y| {
            let Some(ui) = weak.upgrade() else { return };
            let b = ui.view.buffer();
            let (x, y) =
                ui.view
                    .window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
            let Some(at) = ui
                .view
                .iter_at_location(x, y)
                .filter(|_| !b.has_selection())
            else {
                return;
            };
            let at = ui.shown.borrow().logical(at.offset() as usize);
            ui.pick(at..at);
        });
        ui.view.add_controller(click);
        // The text view claims a drag for itself, so watch the raw button.
        let raw = gtk4::EventControllerLegacy::new();
        raw.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(&ui);
        raw.connect_event(move |_, event| {
            let Some(ui) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match event.event_type() {
                gdk::EventType::ButtonPress => {
                    ui.pressed.set(true);
                    ui.menu.popdown();
                }
                gdk::EventType::ButtonRelease => {
                    ui.pressed.set(false);
                    let weak = Rc::downgrade(&ui);
                    glib::idle_add_local_once(move || {
                        let Some(ui) = weak.upgrade() else { return };
                        let selection = ui.selection();
                        if !selection.is_empty() {
                            ui.pick(selection);
                            ui.place_menu();
                        }
                    });
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        ui.view.add_controller(raw);
        if let Some(scroll) = ui.view.vadjustment() {
            let weak = Rc::downgrade(&ui);
            scroll.connect_value_changed(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.place_menu()
                }
            });
        }
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(&ui);
        keys.connect_key_pressed(move |_, key, _, mods| {
            // Escape closes the menu before it leaves the window.
            if let Some(ui) = weak.upgrade().filter(|ui| key == gdk::Key::Escape && ui.menu.is_visible()) {
                let b = ui.view.buffer();
                b.place_cursor(&b.iter_at_mark(&b.get_insert()));
                return glib::Propagation::Stop;
            }
            if key != gdk::Key::z || !mods.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            if let Some(ui) = weak.upgrade() {
                ui.change(|plan| plan.undo().map(drop));
            }
            glib::Propagation::Stop
        });
        dlg.add_controller(keys);
        let dlg = dlg.downgrade();
        back.connect_clicked(move |_| {
            if let Some(dlg) = dlg.upgrade() {
                dlg.close()
            }
        });
    }
    ui.refresh();
    let weak = Rc::downgrade(p);
    // The handler owns the controller for as long as the window lives.
    dlg.connect_close_request(move |_| {
        ui.menu.unparent();
        if let Some(p) = weak.upgrade() {
            open(&p)
        }
        glib::Propagation::Proceed
    });
    dlg.present();
}
