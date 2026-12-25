//! The reviewed batch is a list of choices over an unchanged source document.
//! Playback and the project only see the result once the user applies it.
use super::{edits, requests, silence, source, Piece, Sheet, EPS};
use crate::{
    audio_live::{is_narration, NARRATION},
    document::{AxcutDocument, WordSource},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    #[default]
    Keep,
    Generate,
    Remove,
}
use Choice::*;

/// Voice first, then camera.
pub type Choices = (Choice, Choice);

/// Both relations are evaluated independently: text to voice, voice to camera.
fn gaps(p: &Piece) -> (bool, bool) {
    let speaks = p.audible || p.synth;
    let voice = if p.has_text {
        !p.has_voice && !p.synth
    } else {
        p.audible
    };
    let camera = !p.camera
        && if !p.has_camera {
            speaks
        } else if speaks {
            p.synth || !p.camera_follows
        } else {
            // The filmed face still pronounces the words that were removed.
            p.emptied.is_some()
        };
    (voice, camera)
}

pub fn status(p: &Piece, choices: Choices) -> &'static str {
    match gaps(p) {
        (true, _) => "voiceGap",
        (_, true) => "cameraGap",
        _ if choices != (Keep, Keep) || p.synth || p.camera => "prepared",
        _ => "synced",
    }
}

/// A saved request that never ran counts as a gap: the batch must settle it.
fn choose(p: &Piece, current: Choices, voice_on: bool, camera_on: bool) -> Choices {
    let (gap, camera_gap) = gaps(p);
    let voice_gap = gap || p.synth;
    if !voice_gap && !camera_gap && !p.camera {
        return current;
    }
    let voice = match (voice_gap, voice_on) {
        (false, _) => Keep,
        (true, true) => Generate,
        (true, false) if p.audible || p.synth => Remove,
        _ => Keep,
    };
    let needs_camera = if p.gap() && p.erased.is_some() && p.emptied.is_none() {
        false
    } else if voice == Generate {
        p.has_text || p.has_camera
    } else {
        camera_gap || p.camera || (voice_gap && p.has_camera)
    };
    let camera = match needs_camera {
        true if voice_on && camera_on => Generate,
        true if p.has_camera || p.camera => Remove,
        _ => Keep,
    };
    (voice, camera)
}

fn covers(p: &Piece, selection: &Range<usize>) -> bool {
    selection.start < p.range.end.max(p.range.start + 1) && p.range.start < selection.end
}

#[derive(Clone, Debug)]
pub struct Plan {
    source: AxcutDocument,
    next: AxcutDocument,
    /// One entry per piece of the source. The text is read-only during a review.
    choices: Vec<Choices>,
    past: Vec<Vec<Choices>>,
}

impl Plan {
    pub fn new(source: &AxcutDocument, choices: Option<Vec<Choices>>) -> Result<Self> {
        let sheet = Sheet::new(source);
        let choices = choices.unwrap_or_else(|| vec![(Keep, Keep); sheet.pieces.len()]);
        ensure!(
            choices.len() == sheet.pieces.len(),
            "Transcript changed during review"
        );
        Ok(Self {
            next: apply(source, &sheet, &choices)?,
            source: source.clone(),
            choices,
            past: Vec::new(),
        })
    }

    pub fn with_strategy(source: &AxcutDocument, voice: bool, camera: bool) -> Result<Self> {
        let mut plan = Self::new(source, None)?;
        plan.strategy(voice, camera)?;
        plan.past.clear();
        Ok(plan)
    }

    pub fn source(&self) -> &AxcutDocument {
        &self.source
    }
    pub fn document(&self) -> &AxcutDocument {
        &self.next
    }
    pub fn into_document(mut self) -> AxcutDocument {
        keep_original(&mut self.next, &self.source);
        self.next
    }
    pub fn choices(&self) -> &[Choices] {
        &self.choices
    }

    fn set(&mut self, choices: Vec<Choices>) -> Result<()> {
        if choices != self.choices {
            self.next = apply(&self.source, &Sheet::new(&self.source), &choices)?;
            self.past.push(std::mem::replace(&mut self.choices, choices));
        }
        Ok(())
    }

    /// Only passages out of sync in the playing media are recomputed.
    /// Deliberate retakes of a synchronized passage survive.
    pub fn strategy(&mut self, voice: bool, camera: bool) -> Result<()> {
        let sheet = Sheet::new(&self.source);
        let choices = sheet
            .pieces
            .iter()
            .zip(&self.choices)
            .map(|(p, &current)| choose(p, current, voice, voice && camera))
            .collect();
        self.set(choices)
    }

    /// None leaves a row alone, which is how a mixed selection starts.
    pub fn choose(
        &mut self,
        selection: Range<usize>,
        voice: Option<Choice>,
        camera: Option<Choice>,
    ) -> Result<()> {
        let sheet = Sheet::new(&self.source);
        let mut choices = self.choices.clone();
        for (p, choice) in sheet.pieces.iter().zip(&mut choices) {
            if !covers(p, &selection) {
                continue;
            }
            let removed = choice.0 == Remove;
            choice.0 = voice.unwrap_or(choice.0);
            choice.1 = match camera {
                _ if choice.0 == Remove => Remove,
                Some(camera) => camera,
                // Bringing the voice back also releases the camera it locked.
                None if removed => Keep,
                None => choice.1,
            };
        }
        self.set(choices)
    }

    /// The voice and camera choice the whole selection shares, or none when mixed.
    pub fn chosen(&self, selection: Range<usize>) -> (Option<Choice>, Option<Choice>) {
        let sheet = Sheet::new(&self.source);
        let found: Vec<_> = sheet
            .pieces
            .iter()
            .zip(&self.choices)
            .filter(|(p, _)| covers(p, &selection))
            .map(|(_, c)| *c)
            .collect();
        let same = |layer: fn(&(Choice, Choice)) -> Choice| {
            let first = found.first().map(layer)?;
            found.iter().all(|c| layer(c) == first).then_some(first)
        };
        (same(|c| c.0), same(|c| c.1))
    }

    /// Which layers play somewhere in the selection: voice, then camera.
    /// Without one, "keep" reads as staying without it and nothing is removable.
    pub fn present(&self, selection: Range<usize>) -> (bool, bool) {
        Sheet::new(&self.source)
            .pieces
            .iter()
            .filter(|p| covers(p, &selection))
            .fold((false, false), |(v, c), p| {
                (v || p.audible, c || p.has_camera)
            })
    }

    /// Choices apply to whole words, so a selection always covers them. A plain
    /// click targets the marked passage under it, otherwise a single word.
    pub fn pick(&self, selection: Range<usize>) -> Range<usize> {
        let at = selection.start;
        if !selection.is_empty() {
            return Sheet::new(&self.source)
                .pieces
                .iter()
                .filter(|p| covers(p, &selection))
                .map(|p| p.range.clone())
                .reduce(|a, b| a.start..b.end)
                .unwrap_or(at..at);
        }
        self.marks()
            .into_iter()
            .map(|(range, _)| range)
            .find(|range| range.contains(&at))
            .or_else(|| Sheet::new(&self.source).piece(at).map(|p| p.range.clone()))
            .unwrap_or(at..at)
    }

    pub fn undo(&mut self) -> Result<bool> {
        let Some(choices) = self.past.pop() else {
            return Ok(false);
        };
        self.next = apply(&self.source, &Sheet::new(&self.source), &choices)?;
        self.choices = choices;
        Ok(true)
    }

    /// Follow an edit of the source. Untouched passages keep their choice,
    /// a passage whose words or timing changed loses the obsolete one.
    pub fn rebase(&mut self, source: &AxcutDocument) -> Result<()> {
        let key = |doc: &AxcutDocument, sheet: &Sheet, p: &Piece| {
            let clip = &doc.timeline.clips[p.clip];
            (
                clip.id.clone(),
                (super::source(clip, p.time.start) * 1000.).round() as i64,
                (super::source(clip, p.time.end) * 1000.).round() as i64,
                sheet.slice(p.range.clone()),
            )
        };
        let old = Sheet::new(&self.source);
        let kept: std::collections::HashMap<_, _> = old
            .pieces
            .iter()
            .zip(&self.choices)
            .map(|(p, c)| (key(&self.source, &old, p), *c))
            .collect();
        let sheet = Sheet::new(source);
        let choices = sheet
            .pieces
            .iter()
            .map(|p| kept.get(&key(source, &sheet, p)).copied().unwrap_or_default())
            .collect();
        *self = Self::new(source, Some(choices))?;
        Ok(())
    }

    /// One mark per continuous passage, separators included.
    pub fn marks(&self) -> Vec<(Range<usize>, &'static str)> {
        let sheet = Sheet::new(&self.next);
        let mut marks: Vec<(usize, Range<usize>, &'static str)> = Vec::new();
        for (p, choice) in sheet.pieces.iter().zip(&self.choices) {
            let status = status(p, *choice);
            let end = (p.range.start + p.letters.max(1)).min(sheet.text.len());
            match marks.last_mut() {
                Some((clip, range, last))
                    if *clip == p.clip && *last == status && range.end + 1 >= p.range.start =>
                {
                    range.end = end
                }
                _ => marks.push((p.clip, p.range.start..end, status)),
            }
        }
        marks
            .into_iter()
            .filter(|m| m.2 != "synced")
            .map(|(_, range, status)| (range, status))
            .collect()
    }

    pub fn needs_generation(&self) -> bool {
        requests(&self.next).iter().any(|r| r.voice || r.camera)
    }
    pub fn is_empty(&self) -> bool {
        self.next == self.source && !self.needs_generation()
    }

    pub fn summary(&self, fr: bool) -> String {
        let sheet = Sheet::new(&self.source);
        let (mut passages, mut total, mut removed) = (0, 0., 0.);
        let mut previous = None;
        for (p, &choice) in sheet.pieces.iter().zip(&self.choices) {
            let current = (choice != (Keep, Keep)).then_some((p.clip, choice));
            let length = p.time.end - p.time.start;
            if current.is_some() {
                passages += usize::from(current != previous);
                total += length;
                if choice.0 == Remove || (choice.1 == Remove && p.has_camera) {
                    removed += length;
                }
            }
            previous = current;
        }
        let sec = |t: f64| {
            let text = format!("{t:.1} s");
            if fr { text.replace('.', ",") } else { text }
        };
        if passages == 0 {
            return if fr { "Aucune opération à appliquer." } else { "Nothing to apply." }.into();
        }
        let plural = if passages > 1 { "s" } else { "" };
        let mut text = format!("{passages} passage{plural} · {}", sec(total));
        if removed > 0. {
            text.push_str(&if fr {
                format!("\nSuppression sur {} · sources conservées", sec(removed))
            } else {
                format!("\nRemoval over {} · source files kept", sec(removed))
            });
        }
        text
    }
}

fn apply(source_doc: &AxcutDocument, sheet: &Sheet, choices: &[Choices]) -> Result<AxcutDocument> {
    let mut next = source_doc.clone();
    let mut touched = std::collections::BTreeSet::new();
    for (p, &(voice, camera)) in sheet.pieces.iter().zip(choices) {
        if (voice, camera) == (Keep, Keep) {
            continue;
        }
        let clip = &source_doc.timeline.clips[p.clip];
        let (a, b) = (source(clip, p.time.start), source(clip, p.time.end));
        if b <= a + EPS {
            continue;
        }
        // A blank has nothing to pronounce: generating its voice means silence.
        if voice == Remove || (voice == Generate && !p.has_text) {
            silence(&mut next, &clip.id, a, b);
        }
        // A blank loses its camera, unless the lip-sync around it goes on through the pause.
        if camera == Remove || (camera == Generate && p.emptied.is_some()) {
            let asset = crate::narration_clips::isolate_clip(&mut next, &clip.id)?;
            if let Some(track) = next
                .assets
                .iter_mut()
                .find(|a| a.id == asset)
                .and_then(|a| a.camera_track.as_mut())
            {
                let span = p.emptied.as_ref().unwrap_or(&p.time);
                let span = source(clip, span.start)..source(clip, span.end);
                if camera == Generate { track.rest_camera(span) } else { track.exclude_camera(span) }
            }
        }
        let Some(id) = p.word.as_ref().filter(|_| p.has_text) else {
            continue;
        };
        let word = edits::transcript(&mut next, &clip.id)?
            .words
            .iter_mut()
            .find(|w| w.id == *id)
            .context("Transcript changed during review")?;
        match voice {
            Keep => {}
            Generate => {
                word.keep_voice = false;
                word.source = Some(WordSource::Retake);
            }
            Remove => {
                word.keep_voice = true;
                word.source = Some(WordSource::Script);
            }
        }
        // A new voice would otherwise bring its camera along unasked.
        word.camera_requested = Some(camera == Generate);
        touched.insert(&clip.id);
    }
    for id in touched {
        edits::sync(&mut next, id)?;
    }
    Ok(next)
}

/// The first transcript edit saves what « Restaurer les originaux » brings back.
pub(super) fn keep_original(doc: &mut AxcutDocument, before: &AxcutDocument) {
    if doc.original_narration.is_none() && doc != before {
        doc.original_narration = serde_json::to_string(before).ok().map(Into::into);
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn restore(doc: &mut AxcutDocument) -> Result<()> {
    let saved = doc.original_narration.as_deref().context("Nothing to restore")?;
    let original: AxcutDocument = serde_json::from_str(saved)?;
    ensure!(doc.project.id == original.project.id, "Different project");
    // Do not roll back unrelated tracks or replace files from another project.
    ensure!(
        original
            .timeline
            .clips
            .iter()
            .all(|c| doc.timeline.clips.iter().any(|d| d.id == c.id)),
        "Original clips changed"
    );
    let original_source_names: std::collections::BTreeSet<&str> = original
        .timeline
        .clips
        .iter()
        .filter_map(|c| original.assets.iter().find(|a| a.id == c.asset_id))
        .map(|a| file_name(&a.original_path))
        .collect();
    ensure!(
        doc.timeline.clips.iter().all(|c| {
            original.timeline.clips.iter().any(|d| d.id == c.id)
                || c.is_synth_speech()
                || original
                    .timeline
                    .clips
                    .iter()
                    .any(|d| d.asset_id == c.asset_id)
                || doc
                    .assets
                    .iter()
                    .find(|a| a.id == c.asset_id)
                    .is_some_and(|a| original_source_names.contains(file_name(&a.original_path)))
        }),
        "New footage added"
    );
    let mut next = doc.clone();
    for old in &original.assets {
        if let Some(asset) = next.assets.iter_mut().find(|a| a.id == old.id) {
            ensure!(
                file_name(&asset.original_path) == file_name(&old.original_path),
                "Source changed"
            );
            // The project may have moved with its files since the originals were kept.
            let current = asset
                .camera_track
                .take()
                .map(|c| c.recorded_source_path.unwrap_or(c.source_path));
            asset.camera_track.clone_from(&old.camera_track);
            if let (Some(camera), Some(path)) = (&mut asset.camera_track, current) {
                if file_name(&path) == file_name(&camera.source_path) {
                    camera.source_path = path;
                }
            }
        } else if let Some(isolated) = next
            .assets
            .iter()
            .find(|a| file_name(&a.original_path) == file_name(&old.original_path))
            .cloned()
        {
            // Recover original asset metadata if `isolate_clip` detached it under a derived ID.
            let mut restored = old.clone();
            restored.original_path = isolated.original_path;
            if let (Some(camera), Some(cur_cam)) = (&mut restored.camera_track, isolated.camera_track)
            {
                let cur_path = cur_cam.recorded_source_path.unwrap_or(cur_cam.source_path);
                if file_name(&cur_path) == file_name(&camera.source_path) {
                    camera.source_path = cur_path;
                }
            }
            next.assets.push(restored);
        }
    }
    for old in &original.timeline.clips {
        ensure!(
            next.assets.iter().any(|a| a.id == old.asset_id),
            "Original source unavailable"
        );
    }
    let mut clips = original.timeline.clips.clone();
    for clip in &mut clips {
        if let Some(current) = next.timeline.clips.iter().find(|c| c.id == clip.id) {
            clip.crop_region.clone_from(&current.crop_region);
            clip.rotation = current.rotation;
        }
    }
    // Sounds moved with the footage when clips were inserted: they move back with it.
    for t in next.audio_tracks.iter_mut().filter(|t| !is_narration(t)) {
        let inserted = next.timeline.clips.iter().filter(|c| clips.iter().all(|d| d.id != c.id));
        let shift: f64 = inserted
            .filter(|c| c.is_synth_speech())
            .map(|c| (t.start_ms / 1000.).min(c.timeline_end_sec) - c.timeline_start_sec)
            .map(|sec| sec.max(0.) * 1000.)
            .sum();
        t.start_ms -= shift;
        t.end_ms -= shift;
    }
    next.timeline.clips = clips;
    next.timeline
        .erased_narration
        .clone_from(&original.timeline.erased_narration);
    next.timeline
        .trim_ranges
        .retain(|r| r.reason != "Transcript cut");
    next.timeline.trim_ranges.extend(
        original
            .timeline
            .trim_ranges
            .iter()
            .filter(|r| r.reason == "Transcript cut")
            .cloned(),
    );
    next.timeline.mute_ranges.retain(|r| r.reason != NARRATION);
    next.timeline.mute_ranges.extend(
        original
            .timeline
            .mute_ranges
            .iter()
            .filter(|r| r.reason == NARRATION)
            .cloned(),
    );
    next.audio_tracks.retain(|t| !is_narration(t));
    next.audio_tracks.extend(
        original
            .audio_tracks
            .iter()
            .filter(|t| is_narration(t))
            .cloned(),
    );
    next.transcripts.clone_from(&original.transcripts);
    next.transcript.clone_from(&original.transcript);
    crate::stt::follow_voice(&mut next);
    *doc = next;
    Ok(())
}
