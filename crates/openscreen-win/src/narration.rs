//! Native shell bindings to the shared transcript editor.
use crate::ui_model::{EditorPilotState, EditorWorkspaceMode, InspectorFacet, TranscriptSubtab};
pub use openscreen_core::narration::{
    raw, source, Action, Mode, Piece, RestoreKind, Sheet, VoiceRestore, EPS,
};
pub type Editor = openscreen_core::narration::Editor<Option<progress::Progress>>;
mod edits;
pub(crate) mod progress;
#[cfg(test)]
mod tests;
impl EditorPilotState {
    pub fn open_narration_at_playhead(&mut self) {
        self.selected_id = None;
        self.selected_inserted_clip_id = None;
        self.focused_input = None;
        self.transcript_insert_open = false;
        self.inspector_open = true;
        self.facet = InspectorFacet::Transcript;
        self.transcript_subtab = TranscriptSubtab::Transcript;
        if self.narration_panel() {
            let sheet = Sheet::new(&self.doc);
            self.narration_place(&sheet, sheet.at_time(self.timeline_sec), false);
            self.narration.menu_dismissed = true;
        }
    }

    pub fn narration_tools_available(&self) -> bool {
        let n = &self.narration;
        !n.recording && !n.transcribing && !n.generation_open && !n.generating()
    }

    pub fn narration_panel(&self) -> bool {
        self.mode == EditorWorkspaceMode::Edit
            && self.facet == InspectorFacet::Transcript
            && self.inspector_open
            && self
                .selected_id
                .as_ref()
                .is_none_or(|id| self.doc.timeline.clips.iter().any(|clip| &clip.id == id))
            && self.transcript_subtab == TranscriptSubtab::Transcript
            && !self.doc.timeline.clips.is_empty()
            && !self.transcript_insert_open
            && !self.transcript_insert_busy
            && self.focused_input != Some(crate::ui_model::InputFocusTarget::InsertedClipEditText)
    }
    pub fn narration_place(&mut self, sheet: &Sheet, index: usize, extend: bool) {
        self.timeline_sec = self.narration.place(sheet, index, extend);
        self.playing = false;
        self.clear_narration_selection();
    }
    fn clear_narration_selection(&mut self) {
        self.focused_input = None;
        self.selected_id = None;
        self.selected_transcript_word_id = None;
        self.transcript_prose_selected_ids.clear();
    }
    pub fn narration_target(&self, s: &Sheet) -> (f64, f64, bool) {
        self.narration.target(s, self.timeline_sec)
    }
}
