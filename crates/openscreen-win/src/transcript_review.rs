//! « Générer… » review. Every choice lives in a scratch plan: playback, the
//! timeline and the saved project only change once the user applies it.
use crate::narration_view::{control, offset, reading, rect, Decoration as D};
use crate::ui_model::*;
use anyhow::{Context, Result};
use openscreen_core::{
    document::AxcutDocument,
    narration::review::{self, Choice, Plan},
};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Options,
    Voice,
    Camera,
    Advanced,
    Strategy(bool, bool),
    ChooseVoice(Choice),
    ChooseCamera(Choice),
    Undo,
    SelectAll,
    Recap,
    Reset,
    ConfirmReset,
    Restore,
    ConfirmRestore,
    Back,
    Apply,
    Settings,
}
use Command::*;

#[derive(Debug, Default, PartialEq, Clone, Copy)]
enum Page {
    #[default]
    Recap,
    Advanced,
    ConfirmReset,
    ConfirmRestore,
}

pub struct Review {
    pub plan: Option<Plan>,
    voice: bool,
    camera: bool,
    page: Page,
    /// Per-passage choices replace the two switches until an explicit reset.
    advanced: bool,
    /// The settings opened from this review, which comes back afterwards.
    pub resume: bool,
    anchor: usize,
    caret: usize,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            plan: None,
            voice: true,
            camera: true,
            page: Page::Recap,
            advanced: false,
            resume: false,
            anchor: 0,
            caret: 0,
        }
    }
}

impl Review {
    /// Simple mode always starts from its switches. Advanced choices follow the
    /// text and only the passages that changed lose theirs.
    fn refresh(&mut self, doc: &AxcutDocument) -> Result<()> {
        if self.plan.as_ref().is_some_and(|p| p.source().project.id != doc.project.id) {
            *self = Self::default();
        }
        match &mut self.plan {
            Some(plan) if self.advanced => {
                if plan.source() != doc {
                    plan.rebase(doc)?;
                }
            }
            plan => *plan = Some(Plan::with_strategy(doc, self.voice, self.camera)?),
        }
        Ok(())
    }

    /// Settings opened from the review lead back to it.
    pub fn after(&mut self, closed: ActiveDialog) -> ActiveDialog {
        if std::mem::take(&mut self.resume) && closed == ActiveDialog::Settings {
            ActiveDialog::TranscriptReview
        } else {
            ActiveDialog::None
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn reset_to_recap(&mut self) {
        self.page = Page::Recap;
    }

    pub fn reading(&self) -> bool {
        self.page == Page::Advanced
    }

    pub fn select(&mut self, at: usize, extend: bool) {
        self.caret = at;
        if !extend {
            self.anchor = at;
        }
    }

    /// A plain click picks the whole passage, a drag the words it touched.
    pub fn release(&mut self) {
        if let Some(plan) = &self.plan {
            let picked = plan.pick(self.selection());
            (self.anchor, self.caret) = (picked.start, picked.end);
        }
    }
}

impl EditorPilotState {
    pub fn open_transcript_review(&mut self) -> Result<()> {
        self.transcript_review.refresh(&self.doc)?;
        self.transcript_review.page = Page::Recap;
        self.transcript_review.resume = false;
        self.dialog = ActiveDialog::TranscriptReview;
        Ok(())
    }

    pub fn apply_review_command(&mut self, cmd: Command) -> Result<()> {
        if cmd == Restore {
            self.transcript_review.page = Page::ConfirmRestore;
            self.dialog = ActiveDialog::TranscriptReview;
            return Ok(());
        }
        if self.transcript_review.page == Page::ConfirmRestore {
            match cmd {
                ConfirmRestore => {
                    let mut next = self.doc.clone();
                    review::restore(&mut next)?;
                    self.commit_transcript_review(next, "Restore original transcript");
                    return Ok(());
                }
                Back => {
                    self.transcript_review.page = Page::Recap;
                    self.dialog = ActiveDialog::None;
                    return Ok(());
                }
                _ => {}
            }
        }
        self.transcript_review.refresh(&self.doc)?;
        let r = &mut self.transcript_review;
        let (selection, reading) = (r.selection(), r.reading());
        let plan = r.plan.as_mut().context("Missing review")?;
        match cmd {
            Voice if !r.advanced => {
                r.voice = !r.voice;
                r.camera &= r.voice;
                return r.refresh(&self.doc);
            }
            Camera if !r.advanced && r.voice => {
                r.camera = !r.camera;
                return r.refresh(&self.doc);
            }
            Advanced => {
                r.advanced = true;
                r.page = Page::Advanced;
                (r.anchor, r.caret) = (0, 0);
                self.dialog_scroll_y = 0.;
            }
            Strategy(voice, camera) if r.advanced => plan.strategy(voice, camera)?,
            ChooseVoice(choice) if reading => plan.choose(selection, Some(choice), None)?,
            ChooseCamera(choice) if reading => plan.choose(selection, None, Some(choice))?,
            Undo if reading => {
                plan.undo()?;
            }
            SelectAll if reading => {
                r.anchor = 0;
                r.caret = self.transcript_projection.get(&self.doc, self.scene_dirty).sheet.text.len();
            }
            Recap => r.page = Page::Recap,
            Reset if r.advanced => r.page = Page::ConfirmReset,
            ConfirmReset if r.page == Page::ConfirmReset => {
                r.page = Page::Recap;
                r.advanced = false;
                (r.voice, r.camera) = (true, true);
                return r.refresh(&self.doc);
            }
            // Escape closes the passage menu before it leaves the page.
            Back if reading && !selection.is_empty() => r.anchor = r.caret,
            Back if matches!(r.page, Page::ConfirmReset | Page::Advanced) => r.page = Page::Recap,
            Back => self.dialog = ActiveDialog::None,
            _ => {}
        }
        Ok(())
    }

    pub fn commit_transcript_review(&mut self, next: AxcutDocument, title: &'static str) {
        self.dialog = ActiveDialog::None;
        self.transcript_review = Review::default();
        if next == self.doc {
            return;
        }
        let old = std::mem::replace(&mut self.doc, next);
        self.history.push_snapshot(title, old);
        self.narration.after_history();
        self.dirty = true;
        self.scene_dirty = true;
        self.playing = false;
    }
}

pub fn title(state: &EditorPilotState) -> &'static str {
    let (fr, en) = match state.transcript_review.page {
        Page::Advanced => ("Contrôle avancé", "Advanced control"),
        Page::ConfirmReset => ("Revenir au mode simple ?", "Return to simple mode?"),
        Page::ConfirmRestore => ("Restaurer les originaux ?", "Restore originals?"),
        Page::Recap => ("Finaliser les modifications", "Finalize changes"),
    };
    if state.locale.starts_with("fr") { fr } else { en }
}

/// Panel, scrollable text frame with its full height, and every control.
pub type Dialog = (RectF, Option<(RectF, f32)>, Vec<PanelControl>);

fn button(id: &str, r: RectF, label: &str, on: bool, cmd: Option<Command>) -> PanelControl {
    let action = cmd.map_or(InspectorControlAction::None, InspectorControlAction::TranscriptReview);
    control(&format!("tr.review.{id}"), r, label, D::Tool, on, action)
}

fn text(id: &str, r: RectF, label: impl Into<String>, dec: D) -> PanelControl {
    control(&format!("tr.review.{id}"), r, label, dec, false, InspectorControlAction::None)
}

fn primary(id: &str, r: RectF, label: &str, cmd: Option<Command>) -> PanelControl {
    let mut c = button(id, r, label, cmd.is_some(), cmd);
    if cmd.is_some() {
        c.visual = ControlVisual::Narration(D::Primary);
    }
    c
}

pub fn dialog(state: &EditorPilotState, width: f32, height: f32) -> Dialog {
    let r = &state.transcript_review;
    if r.page == Page::Advanced {
        return advanced(state, width, height);
    }
    let fr = state.locale.starts_with("fr");
    let tr = |f: &'static str, e: &'static str| if fr { f } else { e };
    let confirm = matches!(r.page, Page::ConfirmReset | Page::ConfirmRestore);
    let w = 480_f32.min(width - 24.);
    let h = if confirm { 200. } else if r.advanced { 300. } else { 370. };
    let panel = rect((width - w) * 0.5, ((height - h) * 0.5).max(4.), w, h);
    let (x, inner) = (panel.x + 24., w - 48.);
    let half = (inner - 10.) * 0.5;
    let foot = panel.y + h - 56.;
    let mut list = vec![button("back", rect(x, foot, half, 36.), tr("Annuler", "Cancel"), false, Some(Back))];
    let next = rect(x + half + 10., foot, half, 36.);
    if confirm {
        let restore = r.page == Page::ConfirmRestore;
        let note = if restore {
            tr(
                "Le script, ses coupes, ses insertions et les prises générées seront remplacés par les prises et transcriptions d’origine.",
                "The script, its cuts, its insertions and the generated takes will be replaced by the original takes and transcripts.",
            )
        } else {
            tr(
                "Les choix par passage seront remplacés par les réglages simples.",
                "Per-passage choices will be replaced by the simple settings.",
            )
        };
        list.push(text("warning", rect(x, panel.y + 58., inner, 72.), note, D::Note));
        list.push(if restore {
            primary("confirm", next, tr("Restaurer", "Restore"), Some(ConfirmRestore))
        } else {
            primary("confirm", next, tr("Réinitialiser mes choix", "Reset my choices"), Some(ConfirmReset))
        });
        return (panel, None, list);
    }
    let mut y = panel.y + 58.;
    if !r.advanced {
        let mut switch = |id: &str, label: &str, hint: &str, on: bool, cmd: Option<Command>| {
            let mut c = button(id, rect(x, y, inner, 30.), label, on, cmd);
            c.kind = PanelControlKind::ToggleRow;
            c.visual = ControlVisual::Default;
            list.push(c);
            list.push(text(&format!("{id}.hint"), rect(x, y + 28., inner, 18.), hint, D::Hint));
            y += 58.;
        };
        switch(
            "voice",
            tr("Générer les voix", "Generate voices"),
            if r.voice {
                tr("Créer ou synchroniser les voix avec le texte.", "Create voices or sync them with the text.")
            } else {
                tr("Supprimer les voix décalées et leurs caméras.", "Remove mismatched voices and their cameras.")
            },
            r.voice,
            Some(Voice),
        );
        switch(
            "camera",
            tr("Générer les caméras", "Generate cameras"),
            if !r.voice {
                tr("Désactivé avec la voix. Les caméras concernées seront retirées.", "Off with the voice. Affected cameras will be removed.")
            } else if r.camera {
                tr("Ajouter ou synchroniser les caméras avec la voix.", "Add cameras or sync them with the voice.")
            } else {
                tr("Supprimer les caméras décalées.", "Remove out-of-sync cameras.")
            },
            r.camera,
            r.voice.then_some(Camera),
        );
    }
    let (summary, label, cmd) = outcome(state, fr);
    list.push(text("scope", rect(x, y, inner, 18.), if r.advanced {
        tr("Préparation avancée", "Advanced choices")
    } else {
        tr("Passages à modifier", "Passages to change")
    }, D::Heading));
    list.push(text("summary", rect(x, y + 20., inner, 54.), summary, D::Note));
    y += 82.;
    if r.advanced {
        list.push(button("advanced", rect(x, y, inner, 30.), tr("Modifier la préparation avancée", "Edit advanced choices"), false, Some(Advanced)));
        list.push(button("reset", rect(x, y + 36., inner, 30.), tr("Revenir au mode simple…", "Return to simple mode…"), false, Some(Reset)));
    } else {
        list.push(button("advanced", rect(x, y, inner, 30.), tr("Contrôle avancé des voix et caméras", "Advanced voice and camera control"), false, Some(Advanced)));
    }
    list.push(primary("apply", next, label, cmd));
    (panel, None, list)
}

/// What applying the plan would do, and the only button able to do it.
fn outcome(state: &EditorPilotState, fr: bool) -> (String, &'static str, Option<Command>) {
    let tr = |f: &'static str, e: &'static str| if fr { f } else { e };
    let Some(plan) = &state.transcript_review.plan else {
        return (String::new(), tr("Appliquer", "Apply"), None);
    };
    let mut summary = plan.summary(fr);
    if plan.is_empty() {
        return (summary, tr("Appliquer", "Apply"), None);
    }
    match crate::narration_media::review(state) {
        Ok(jobs) if jobs.empty() => (summary, tr("Appliquer", "Apply"), Some(Apply)),
        Ok(jobs) => {
            summary.push('\n');
            summary.push_str(&crate::narration_media::summary(state, &jobs));
            (summary, tr("Générer", "Generate"), Some(Apply))
        }
        Err(e) => match e.downcast_ref::<crate::narration_media::Setup>() {
            Some(issue) => (
                format!("{summary}\n{}", crate::narration_media::hint(*issue, state)),
                tr("Ouvrir les paramètres", "Open settings"),
                Some(Settings),
            ),
            None => (e.to_string(), tr("Générer", "Generate"), None),
        },
    }
}

/// The text is read-only here: going back to the transcript is how one edits it.
fn advanced(state: &EditorPilotState, width: f32, height: f32) -> Dialog {
    let r = &state.transcript_review;
    let fr = state.locale.starts_with("fr");
    let tr = |f: &'static str, e: &'static str| if fr { f } else { e };
    let w = 820_f32.min(width - 24.);
    let x = (width - w) * 0.5 + 24.;
    let inner = w - 48.;
    let marks = r.plan.as_ref().map(Plan::marks).unwrap_or_default();
    // The text decides the height: no empty area under a short transcript.
    let (mut prose, bottom) = reading(state, x, inner - 8., 0., &marks);
    let content = bottom + 8.;
    let h = (content + 82. + 130.).clamp(340., 680.).min(height - 24.);
    let panel = rect(x - 24., (height - h) * 0.5, w, h);
    let mut list = Vec::new();
    for (i, (status, label)) in [
        ("voiceGap", tr("Voix à revoir", "Voice to review")),
        ("cameraGap", tr("Caméra à revoir", "Camera to review")),
        ("prepared", tr("Préparé", "Prepared")),
    ].into_iter().enumerate() {
        list.push(text(&format!("legend.{i}"), rect(x + i as f32 * 150., panel.y + 54., 146., 20.), label, D::Legend(status)));
    }

    let tools = panel.y + h - 118.;
    let frame = rect(x - 6., panel.y + 82., inner + 12., tools - panel.y - 94.);
    let scroll = state.dialog_scroll_y.clamp(0., (content - frame.height).max(0.));
    for c in &mut prose {
        c.rect.y += frame.y - scroll;
    }
    let selection = r.selection();
    let selected: Vec<RectF> = prose.iter()
        .filter(|c| offset(c).is_some_and(|at| at < selection.end && at + c.label.chars().count().max(1) > selection.start))
        .map(|c| c.rect)
        .filter(|c| c.y + c.height > frame.y && c.y < frame.y + frame.height)
        .collect();
    list.extend(prose);

    list.push(text("all", rect(x, tools, inner, 18.), tr("Traiter tous les passages désynchronisés", "Handle every out-of-sync passage"), D::Heading));
    let third = (inner - 16.) / 3.;
    for (i, (label, voice, camera)) in [
        (tr("Supprimer voix et caméra", "Remove voice and camera"), false, false),
        (tr("Générer la voix seule", "Generate voice only"), true, false),
        (tr("Générer voix et caméra", "Generate voice and camera"), true, true),
    ].into_iter().enumerate() {
        list.push(button(&format!("all.{i}"), rect(x + i as f32 * (third + 8.), tools + 22., third, 32.), label, false, Some(Strategy(voice, camera))));
    }
    let back = 230_f32.min(inner);
    list.push(primary("recap", rect(x + inner - back, panel.y + h - 48., back, 34.), tr("Retour au récapitulatif", "Back to summary"), Some(Recap)));

    if let (Some(plan), Some(first), Some(last), false) =
        (&r.plan, selected.first(), selected.last(), state.narration.dragging)
    {
        let size = (inner.min(470.), 112.);
        let limit = panel.y + h - size.1 - 6.;
        let below = last.y + last.height + 5.;
        let above = first.y - size.1 - 5.;
        let top = if below <= limit { below } else if above >= panel.y + 6. { above } else { limit };
        let left = last.x.min(x + inner - size.0);
        passage_menu(&mut list, plan, selection, rect(left, top, size.0, size.1), fr);
    }
    (panel, Some((frame, content)), list)
}

/// Voice and camera of the selected passage, floating right next to it.
fn passage_menu(list: &mut Vec<PanelControl>, plan: &Plan, selection: Range<usize>, r: RectF, fr: bool) {
    let tr = |f: &'static str, e: &'static str| if fr { f } else { e };
    let (voice, camera) = plan.chosen(selection.clone());
    let (has_voice, has_camera) = plan.present(selection);
    let locked = voice == Some(Choice::Remove);
    list.push(text(MENU, r, "", D::Menu));
    list.push(text("selection", rect(r.x + 10., r.y + 8., r.width - 20., 18.), if locked {
        tr("Supprimer la voix retire aussi la caméra du passage.", "Removing the voice also removes the camera.")
    } else if voice.is_none() || camera.is_none() {
        tr("Sélection mixte. Les lignes sans choix ne changent pas.", "Mixed selection. Rows without a choice stay as they are.")
    } else {
        tr("Passage sélectionné", "Selected passage")
    }, D::Heading));
    let third = (r.width - 32.) / 3.;
    let mut line = |id: &str, y: f32, on: Option<Choice>, present: bool, locked: bool, labels: [&str; 4], cmd: fn(Choice) -> Command| {
        let [keep, without, generate, remove] = labels;
        let keep = match (on, present) {
            (None, _) => tr("Ne pas modifier", "Leave as is"),
            (_, true) => keep,
            _ => without,
        };
        for (i, (choice, label, enabled)) in [
            (Choice::Keep, keep, !locked),
            (Choice::Generate, generate, !locked),
            (Choice::Remove, remove, present && !locked),
        ].into_iter().enumerate() {
            let cell = rect(r.x + 10. + i as f32 * (third + 6.), r.y + y, third, 32.);
            list.push(button(&format!("{id}.{i}"), cell, label, on == Some(choice), enabled.then(|| cmd(choice))));
        }
    };
    line("voice", 32., voice, has_voice, false, [
        tr("Garder la voix", "Keep voice"), tr("Rester sans voix", "Stay without voice"),
        tr("Générer la voix", "Generate voice"), tr("Supprimer la voix", "Remove voice"),
    ], ChooseVoice);
    line("camera", 70., camera, has_camera, locked, [
        tr("Garder la caméra", "Keep camera"), tr("Rester sans caméra", "Stay without camera"),
        tr("Générer la caméra", "Generate camera"), tr("Supprimer la caméra", "Remove camera"),
    ], ChooseCamera);
}

const MENU: &str = "menu";

/// The floating menu owns the clicks above the text it covers.
pub fn over_menu(controls: &[PanelControl], x: f32, y: f32) -> bool {
    controls.iter().any(|c| c.visual == ControlVisual::Narration(D::Menu) && c.rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    fn editor() -> EditorPilotState {
        EditorPilotState::new(create_demo_project_document(), ThemeMode::Dark, "fr")
    }
    fn find<'a>(list: &'a [PanelControl], id: &str) -> &'a PanelControl {
        list.iter().find(|c| c.id == format!("tr.review.{id}")).unwrap_or_else(|| panic!("{id}"))
    }

    #[test]
    fn restore_needs_confirmation_and_is_itself_undoable() {
        let mut state = editor();
        let initial = state.doc.clone();
        state.doc.original_narration = serde_json::to_string(&initial).ok().map(Into::into);
        state.doc.transcripts[0].words[0].text = "Correction".into();
        let before = state.doc.clone();
        state.apply_review_command(Restore).unwrap();
        assert_eq!(state.doc, before);
        state.apply_review_command(Back).unwrap();
        assert_eq!(state.dialog, ActiveDialog::None);
        assert_eq!(state.doc, before);
        state.apply_review_command(Restore).unwrap();
        state.apply_review_command(ConfirmRestore).unwrap();
        assert_eq!(state.doc.transcripts, initial.transcripts);
        assert!(state.undo().is_some());
        assert_eq!(state.doc, before);
        assert!(state.redo().is_some());
        assert_eq!(state.doc.transcripts, initial.transcripts);
    }

    #[test]
    fn linked_switches_only_prepare_a_scratch_document() {
        let mut state = editor();
        let original = state.doc.clone();
        state.open_transcript_review().unwrap();
        assert_eq!(state.dialog, ActiveDialog::TranscriptReview);
        state.apply_review_command(Voice).unwrap();
        state.apply_review_command(Camera).unwrap();
        let (_, _, list) = dialog(&state, 1280., 720.);
        assert!(!find(&list, "voice").active && !find(&list, "camera").active);
        assert_eq!(find(&list, "camera").action, InspectorControlAction::None);
        state.apply_review_command(Back).unwrap();
        assert_eq!(state.doc, original);
        assert_eq!(state.dialog, ActiveDialog::None);
    }

    #[test]
    fn returning_from_advanced_hides_both_switches_until_explicit_reset() {
        let mut state = editor();
        state.open_transcript_review().unwrap();
        state.apply_review_command(Advanced).unwrap();
        state.apply_review_command(Recap).unwrap();
        let toggles = |state: &EditorPilotState| dialog(state, 1280., 720.).2.iter()
            .filter(|c| c.kind == PanelControlKind::ToggleRow).count();
        assert_eq!(toggles(&state), 0);
        state.apply_review_command(Reset).unwrap();
        state.apply_review_command(Back).unwrap();
        assert!(state.transcript_review.advanced);
        state.apply_review_command(Reset).unwrap();
        state.apply_review_command(ConfirmReset).unwrap();
        assert!(!state.transcript_review.advanced);
        assert_eq!(toggles(&state), 2);
    }

    #[test]
    fn advanced_text_is_read_only_and_its_choices_lock_the_camera() {
        let mut state = editor();
        let original = state.doc.clone();
        state.open_transcript_review().unwrap();
        state.apply_review_command(Advanced).unwrap();
        let (panel, body, list) = dialog(&state, 960., 640.);
        let (body, _) = body.unwrap();
        assert!(list.iter().filter(|c| c.id.starts_with("tr.adv.")).all(|c| c.action == InspectorControlAction::None));
        assert!(!list.iter().any(|c| c.id.starts_with("tr.review.voice.")));
        assert!(!over_menu(&list, body.x + 20., body.y + 20.));
        let inside = |outer: RectF, c: &PanelControl| c.rect.x >= outer.x && c.rect.y >= outer.y
            && c.rect.x + c.rect.width <= outer.x + outer.width + 0.1 && c.rect.y + c.rect.height <= outer.y + outer.height + 0.1;
        for c in list.iter().filter(|c| c.id.starts_with("tr.review.")) {
            assert!(inside(panel, c), "{}", c.id);
            assert!(c.rect.y + c.rect.height <= body.y || c.rect.y >= body.y + body.height, "{}", c.id);
        }
        // One click targets a passage, then removing its voice takes the camera along.
        let first = list.iter().find_map(|c| crate::narration_view::offset(c).filter(|_| !c.label.trim().is_empty())).unwrap();
        state.transcript_review.select(first, false);
        state.transcript_review.release();
        assert!(!state.transcript_review.selection().is_empty());
        state.apply_review_command(ChooseVoice(Choice::Remove)).unwrap();
        let (panel, _, list) = dialog(&state, 960., 640.);
        // The menu sits right under the passage and never hides it.
        let menu = find(&list, "menu");
        let words: Vec<_> = list.iter().filter(|c| offset(c).is_some_and(|at| state.transcript_review.selection().contains(&at))).collect();
        assert!(inside(panel, menu) && !words.is_empty());
        let end = words.iter().map(|c| c.rect.y + c.rect.height).fold(0., f32::max);
        assert!(menu.rect.y >= end && menu.rect.y < end + 10.);
        assert!(["voice.0", "camera.2", "selection"].iter().all(|id| inside(menu.rect, find(&list, id))));
        assert!(over_menu(&list, menu.rect.x + 3., menu.rect.y + 3.));
        assert!(find(&list, "voice.2").active && find(&list, "camera.2").active);
        assert!((0..3).all(|i| find(&list, &format!("camera.{i}")).action == InspectorControlAction::None));
        assert!(list.iter().any(|c| matches!(c.visual, ControlVisual::Narration(D::Mark(_)))));
        state.apply_review_command(Undo).unwrap();
        assert!(!find(&dialog(&state, 960., 640.).2, "voice.2").active);
        // A drag that stops inside a word takes the whole word.
        state.transcript_review.select(first + 1, false);
        state.transcript_review.select(first + 2, true);
        state.transcript_review.release();
        assert_eq!(state.transcript_review.selection().start, first);
        state.apply_review_command(Back).unwrap();
        assert!(state.transcript_review.selection().is_empty() && state.transcript_review.reading());
        assert_eq!(state.doc, original);
    }

    #[test]
    fn a_later_edit_keeps_advanced_choices_of_the_other_passages() {
        let mut state = editor();
        state.open_transcript_review().unwrap();
        state.apply_review_command(Advanced).unwrap();
        state.apply_review_command(SelectAll).unwrap();
        state.apply_review_command(ChooseVoice(Choice::Remove)).unwrap();
        state.doc.transcripts[0].words[0].text = "Correction".into();
        state.scene_dirty = true;
        state.open_transcript_review().unwrap();
        let plan = state.transcript_review.plan.as_ref().unwrap();
        assert_eq!(plan.source(), &state.doc);
        assert!(plan.choices().iter().any(|c| c.0 == Choice::Keep));
        assert!(plan.choices().iter().any(|c| c.0 == Choice::Remove));
    }

    #[test]
    fn confirm_restore_works_even_with_stale_plan_from_other_project() {
        let mut state = editor();
        // Prime `transcript_review.plan` with project A, then load project B.
        state.open_transcript_review().unwrap();
        let mut doc_b = state.doc.clone();
        doc_b.project.id = "proj_other_b".into();
        let original_word = doc_b.transcripts[0].words[0].text.clone();
        doc_b.original_narration = serde_json::to_string(&doc_b).ok().map(Into::into);
        doc_b.transcripts[0].words[0].text = "Modifie".into();
        state.doc = doc_b;
        state.scene_dirty = true;

        state.apply_review_command(Restore).unwrap();
        assert_eq!(state.transcript_review.page, Page::ConfirmRestore);
        assert_eq!(state.dialog, ActiveDialog::TranscriptReview);

        state.apply_review_command(ConfirmRestore).unwrap();
        assert_eq!(state.dialog, ActiveDialog::None);
        assert_eq!(state.doc.transcripts[0].words[0].text, original_word);
    }
}
