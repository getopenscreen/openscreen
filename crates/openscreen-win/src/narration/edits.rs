use super::*;
use anyhow::Result;
use openscreen_core::narration::{self, Request, Session};
use std::path::Path;
impl EditorPilotState {
    fn edit_narration<T>(
        &mut self,
        f: impl FnOnce(&mut Session<'_, progress::Progress>) -> Result<T>,
    ) -> Result<T> {
        if self.narration.focused {
            let sheet = Sheet::new(&self.doc);
            self.narration.follow_time(&sheet, self.timeline_sec);
        }
        let mut session = Session::new(&mut self.doc, &mut self.narration, &self.locale);
        session.history = Some(&mut self.history);
        session.timeline_sec = self.timeline_sec;
        let result = f(&mut session);
        let changed = session.changed;
        if changed {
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
    pub fn write_script(&mut self, value: &str) -> Result<()> {
        self.edit_narration(|session| session.write_script(value))
    }
    pub fn erase_script(&mut self, back: bool) -> Result<()> {
        self.edit_narration(|session| session.erase_script(back))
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
    pub fn record_voice(
        &mut self,
        target: &narration::recording::Target,
        seconds: f64,
        heard: &[narration::recording::Heard],
        wav: &Path,
    ) -> Result<()> {
        self.edit_narration(|session| session.record_voice(target, seconds, heard, wav))
    }
    pub fn narration_requests(&self) -> Vec<Request> {
        narration::requests(&self.doc)
    }
    pub fn narration_shortage(&self) -> f64 {
        narration::shortage(&self.doc, &self.narration)
    }
    pub fn narration_action(&mut self, a: Action) {
        if !self.narration_tools_available() {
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
            Action::Generate => self.open_transcript_review(),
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
