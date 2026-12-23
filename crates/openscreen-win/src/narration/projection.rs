//! A read-only view reused by the writing panel and speech guide on playback.
//! The editor's scene lifecycle invalidates it on edits, undo and project load.
use super::Sheet;
use openscreen_core::{document::AxcutDocument, narration::SpeechSpan};
use std::{
    cell::RefCell,
    sync::{Arc, OnceLock},
};

#[derive(Default)]
pub(crate) struct Cache(RefCell<Option<Arc<Projection>>>);

pub(crate) struct Projection {
    pub sheet: Sheet,
    speech: OnceLock<Vec<SpeechSpan>>,
}

impl Projection {
    pub fn speech(&self) -> &[SpeechSpan] {
        self.speech.get_or_init(|| self.sheet.speech_preview())
    }
}

impl Cache {
    pub fn get(&self, doc: &AxcutDocument, scene_dirty: bool) -> Arc<Projection> {
        let mut current = self.0.borrow_mut();
        if scene_dirty {
            *current = None;
        }
        current
            .get_or_insert_with(|| {
                Arc::new(Projection {
                    sheet: Sheet::new(doc),
                    speech: OnceLock::new(),
                })
            })
            .clone()
    }
}

#[test]
fn scrubbing_reuses_the_guide_until_the_scene_changes() {
    let cache = Cache::default();
    let doc = openscreen_core::document::create_empty_document("qa", "qa", "2026-01-01T00:00:00Z");
    let first = cache.get(&doc, true);
    for _ in 0..120 {
        assert!(std::sync::Arc::ptr_eq(&first, &cache.get(&doc, false)));
    }
    assert!(!std::sync::Arc::ptr_eq(&first, &cache.get(&doc, true)));
}
