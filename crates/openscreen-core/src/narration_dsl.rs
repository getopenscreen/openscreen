//! Edits use Unicode scalar offsets in the current narration sheet (end exclusive).
//! A collapsed target addresses a caret. These commands only edit a project.

use std::ops::Range;

use crate::document::{AxcutClip, AxcutDocument};
use crate::narration::raw;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NarrationTarget {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NarrationMode {
    Insert,
    Overtype,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NarrationLayer {
    Voice,
    Camera,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum NarrationEdit {
    Write {
        target: NarrationTarget,
        mode: NarrationMode,
        text: String,
        /// Allow a single overtype run to use Extend in the same transaction.
        #[serde(default)]
        extend_if_needed: bool,
    },
    Take {
        at_sec: f64,
        mode: NarrationMode,
        duration_sec: f64,
        text: String,
        voice_path: Option<std::path::PathBuf>,
    },
    Erase {
        target: NarrationTarget,
    },
    Cut {
        target: NarrationTarget,
    },
    SetMedia {
        target: NarrationTarget,
        voice: Option<bool>,
        camera: Option<bool>,
    },
    Fill {
        voice: bool,
        camera: bool,
    },
    Restore {
        clip_id: String,
        source_sec: f64,
        layer: NarrationLayer,
    },
    Duplicate {
        clip_id: String,
    },
}

/// Reversible camera layers, bounded to this occurrence's source window.
/// Legacy speech inserts could store the generated webcam directly on
/// the clip without an Avatar track.
pub fn camera_spans(doc: &AxcutDocument, clip: &AxcutClip) -> Vec<Range<f64>> {
    let bounds = clip.source_start_sec..clip.resolved_source_end_sec();
    let track = doc
        .assets
        .iter()
        .find(|asset| asset.id == clip.asset_id)
        .and_then(|asset| asset.camera_track.as_ref());
    let legacy_insert = clip
        .inserted_speech
        .as_ref()
        .is_some_and(|meta| meta.has_generated_webcam())
        && track.is_none_or(|t| t.active_source.is_recorded());
    if legacy_insert {
        return vec![bounds];
    }
    track.map_or_else(Vec::new, |t| t.generated_passages(bounds))
}

/// Source position is the restore key. Raw timeline positions locate
/// the marker even when there is no corresponding word in the transcript.
pub(crate) fn camera_passages(doc: &AxcutDocument) -> Vec<Value> {
    let mut result = Vec::new();
    for clip in &doc.timeline.clips {
        for span in camera_spans(doc, clip) {
            result.push(json!({
                "clipId": clip.id,
                "sourceSec": span.start,
                "startSec": raw(clip, span.start),
                "endSec": raw(clip, span.end)
            }));
        }
    }
    result
}
