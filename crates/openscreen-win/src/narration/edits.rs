use super::*;
use anyhow::Result;
use openscreen_core::narration::{self, Request, Session};
use std::path::Path;
impl EditorPilotState {
    fn edit_narration<T>(
        &mut self,
        f: impl FnOnce(&mut Session<'_, progress::Progress>) -> Result<T>,
    ) -> Result<T> {
        let mut session = Session::new(&mut self.doc, &mut self.narration, &self.locale);
        session.history = Some(&mut self.history);
        session.timeline_sec = self.timeline_sec;
        let result = f(&mut session);
        if session.changed {
            self.dirty = true;
            self.scene_dirty = true;
            self.playing = false;
        }
        self.timeline_sec = session.timeline_sec;
        if session.placed {
            self.clear_narration_selection();
        }
        result
    }
    pub fn narration_type(&mut self, value: &str) -> Result<()> {
        self.edit_narration(|session| session.narration_type(value))
    }
    pub fn narration_erase(&mut self, back: bool, cut: bool) -> Result<()> {
        self.edit_narration(|session| session.narration_erase(back, cut))
    }
    pub fn narration_accept_take(
        &mut self,
        at: f64,
        insert_mode: bool,
        dt: f64,
        text: &str,
        path: Option<&Path>,
    ) -> Result<()> {
        self.edit_narration(|session| {
            session.narration_accept_take(at, insert_mode, dt, text, path)
        })
    }
    pub(crate) fn keep_recorded_voice(&mut self, at: f64, dt: f64, path: &Path) -> Result<()> {
        self.edit_narration(|session| session.keep_recorded_voice(at, dt, path))
    }
    pub fn narration_requests(&self) -> Vec<Request> {
        narration::requests(&self.doc)
    }
    pub(crate) fn requests_for_sheet(&self, sheet: &Sheet) -> Vec<Request> {
        narration::requests_for_sheet(&self.doc, sheet)
    }
    pub fn narration_shortage(&self) -> f64 {
        narration::shortage(&self.doc, &self.narration)
    }
    pub fn narration_action(&mut self, a: Action) {
        if self.narration.generating() {
            return;
        }
        let s = Sheet::new(&self.doc);
        let result = match a {
            Action::Place(i) => {
                self.narration_place(&s, i, false);
                Ok(())
            }
            Action::Mode(m) => {
                if !self.narration.focused {
                    self.narration_place(&s, s.at_time(self.timeline_sec), false);
                }
                self.narration.switch(m);
                Ok(())
            }
            Action::Generate => {
                if self.narration_shortage() > EPS {
                    self.narration.notice = "Vérifie la durée avant de générer.".into();
                    return;
                }
                self.narration.generation_open = true;
                self.narration.media_status.clear();
                if crate::narration_media::setup_needed(self).is_some() {
                    self.apply_panel_action(
                        crate::ui_model::InspectorControlAction::OpenVoiceSettings,
                    );
                }
                Ok(())
            }
            Action::Configure => {
                self.apply_panel_action(crate::ui_model::InspectorControlAction::OpenVoiceSettings);
                Ok(())
            }
            Action::Cancel => {
                self.narration.generation_open = false;
                Ok(())
            }
            Action::Erase | Action::Cut => {
                if self.narration.selection().is_empty() {
                    let Some(word) = s
                        .piece(self.narration.caret)
                        .filter(|p| a == Action::Cut || !p.gap())
                    else {
                        return;
                    };
                    // A pointer action explicitly targets this word, including
                    // at its leading edge. Keyboard Backspace keeps its own scope.
                    self.narration.anchor = word.range.start;
                    self.narration.caret = word.range.end;
                }
                self.narration_erase(true, a == Action::Cut)
            }

            _ => self.edit_narration(|session| session.apply(&s, a)),
        };
        if let Err(e) = result {
            self.narration.notice = e.to_string();
        }
    }
}
