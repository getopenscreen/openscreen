use super::recording::{retime, Heard};
use super::*;
use crate::narration_clips::{grow_hold, insert_hold, isolate_clip};
use crate::store::next_unique_id as uid;
use anyhow::{bail, ensure, Result};
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Debug)]
pub(super) struct Run {
    clip: String,
    segment: String,
    hold: bool,
    multi: Option<Range<f64>>,
    room: f64,
    touched: Instant,
}

pub(super) fn estimate(text: &str) -> f64 {
    let count = text.split_whitespace().count();
    // One space only separates two words. Every other one is a longer pause.
    let blanks = text.chars().filter(|c| c.is_whitespace()).count();
    let pause = blanks - blanks.min(count.saturating_sub(1));
    if count == 0 {
        return 0.1 * pause.max(4) as f64;
    }
    0.4 * count as f64 + 0.1 * pause.saturating_sub(1) as f64 + text.matches(['.', ',', '?', '!', '…']).count() as f64 * 0.2
}

pub(super) fn transcript<'a>(doc: &'a mut AxcutDocument, id: &str) -> Result<&'a mut AxcutTranscript> {
    let aid = isolate_clip(doc, id)?;
    if !doc.transcripts.iter().any(|t| t.asset_id == aid) {
        let seed = doc
            .transcript
            .as_ref()
            .filter(|t| t.asset_id == aid)
            .cloned()
            .unwrap_or_else(|| AxcutTranscript {
                asset_id: aid.clone(),
                language: "auto".into(),
                source_dsl_path: None,
                source_json_path: None,
                segments: vec![],
                words: vec![],
            });
        doc.transcripts.push(seed);
    }
    let tr = doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == aid)
        .unwrap();
    // Importers may supply segments only. Materialize their original timings
    // once on the isolated occurrence before the first local word edit.
    if tr.words.is_empty() {
        for seg in &mut tr.segments {
            if seg.kind == TranscriptSegmentKind::Silence {
                continue;
            }
            let terms = seg.text.split_whitespace().collect::<Vec<_>>();
            let step = (seg.end_sec - seg.start_sec) / terms.len().max(1) as f64;
            seg.word_ids.clear();
            for (i, s) in terms.iter().enumerate() {
                let key = format!("{}_w{}", seg.id, i);
                seg.word_ids.push(key.clone());
                tr.words.push(AxcutWord {
                    fragment_of: None,
                    keep_voice: false,
                    camera_requested: None,
                    id: key,
                    segment_id: seg.id.clone(),
                    text: s.to_string(),
                    start_sec: seg.start_sec + step * i as f64,
                    end_sec: seg.start_sec + step * (i + 1) as f64,
                    original_text: None,
                    source: Some(WordSource::Asr),
                });
            }
        }
    }
    Ok(tr)
}

pub(super) fn clip(doc: &AxcutDocument, id: &str) -> Result<AxcutClip> {
    doc.timeline
        .clips
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Clip introuvable"))
}

pub(super) fn sync(doc: &mut AxcutDocument, id: &str) -> Result<()> {
    let c = clip(doc, id)?;
    let stale_seg_ids: Vec<String>;
    let updated_tr: AxcutTranscript;
    {
        let tr = doc
            .transcripts
            .iter_mut()
            .find(|t| t.asset_id == c.asset_id)
            .unwrap();
        let prev_seg_texts: std::collections::HashMap<String, String> = tr
            .segments
            .iter()
            .map(|s| (s.id.clone(), s.text.clone()))
            .collect();
        tr.words.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        // Rebuild contiguous segments in timeline order. Editing in the middle of
        // a cue leaves two disjoint runs, never one segment spanning the new cue.
        let mut seen = std::collections::HashSet::new();
        let mut previous = None;
        let mut segments = Vec::<AxcutTranscriptSegment>::new();
        let mut prior_word = None;
        for w in &mut tr.words {
            if previous.as_ref() != Some(&w.segment_id) {
                previous = Some(w.segment_id.clone());
                let id = if seen.insert(w.segment_id.clone()) {
                    w.segment_id.clone()
                } else {
                    uid("seg")
                };
                segments.push(AxcutTranscriptSegment {
                    id,
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: w.start_sec,
                    end_sec: w.end_sec,
                    text: String::new(),
                    word_ids: Vec::new(),
                });
            }
            let seg = segments.last_mut().unwrap();
            w.segment_id.clone_from(&seg.id);
            if seg.word_ids.is_empty() {
                prior_word = None;
            }
            w.append_text(&mut seg.text, prior_word);
            seg.end_sec = w.end_sec;
            seg.word_ids.push(w.id.clone());
            prior_word = Some(&*w);
        }
        stale_seg_ids = prev_seg_texts
            .into_iter()
            .filter(|(seg_id, old_text)| {
                !segments
                    .iter()
                    .any(|s| s.id == *seg_id && s.text == *old_text)
            })
            .map(|(seg_id, _)| seg_id)
            .collect();
        tr.segments = segments;
        updated_tr = tr.clone();
    }
    let target = doc.timeline.clips.iter_mut().find(|v| v.id == id).unwrap();
    crate::timeline::sync_clip_words(target, &updated_tr);
    if doc
        .transcript
        .as_ref()
        .is_some_and(|t| t.asset_id == c.asset_id)
    {
        doc.transcript = Some(updated_tr);
    }
    if !stale_seg_ids.is_empty() {
        if let Some(translations) = doc
            .legacy_editor
            .as_mut()
            .and_then(|v| v.get_mut("captionTranslations"))
            .and_then(|v| v.as_object_mut())
        {
            for tr in translations.values_mut() {
                if let Some(by_asset) = tr.get_mut("byAsset").and_then(|v| v.as_object_mut()) {
                    if let Some(seg_map) = by_asset
                        .get_mut(&c.asset_id)
                        .and_then(|v| v.as_object_mut())
                    {
                        for seg_id in &stale_seg_ids {
                            seg_map.remove(seg_id);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// Older projects may have saved only the last deleted letter in text.
// original_text is the transcript that still corresponds to the recording.
fn original_text(w: &mut AxcutWord) {
    if let Some(text) = w.original_text.take().filter(|v| !v.is_empty()) {
        w.text = text;
        if matches!(w.source, Some(WordSource::Synth | WordSource::Retake)) {
            w.source = Some(WordSource::User);
        }
    }
}

fn restore_original_words(
    sheet: &Sheet,
    doc: &mut AxcutDocument,
    host: &AxcutClip,
    mut span: Range<f64>,
) -> Result<()> {
    let overlaps = |w: &AxcutWord, r: &Range<f64>| {
        w.start_sec < r.end - EPS && w.end_sec > r.start + EPS && sheet.word_visible(host, w)
    };
    let originals: Vec<_> = doc
        .timeline
        .erased_narration
        .iter()
        .filter(|e| is_original(host, e))
        .map(|e| &e.word)
        .collect();
    // A replacement may join words or cross a visual wrap. Never restore half
    // of an original or leave a fragment of a replacement on the next line.
    let live = doc
        .transcripts
        .iter()
        .find(|t| t.asset_id == host.asset_id)
        .map_or(&[][..], |t| t.words.as_slice());
    loop {
        let before = span.clone();
        for w in originals.iter().copied().chain(live) {
            if overlaps(w, &span) {
                span.start = span.start.min(w.start_sec).max(host.source_start_sec);
                span.end = span.end.max(w.end_sec).min(host.resolved_source_end_sec());
            }
        }
        if span == before {
            break;
        }
    }
    let affected = |e: &ErasedNarration| is_original(host, e) && overlaps(&e.word, &span);
    let mut saved: Vec<_> = doc
        .timeline
        .erased_narration
        .iter()
        .filter(|e| affected(e))
        .cloned()
        .collect();
    let tr = transcript(doc, &host.id)?;
    tr.words.retain_mut(|w| {
        if !overlaps(w, &span) {
            return true;
        }
        if saved
            .iter()
            .any(|e| e.word.start_sec < w.end_sec - EPS && e.word.end_sec > w.start_sec + EPS)
        {
            return false;
        }
        // Compatibility with a partial edit made before snapshots existed.
        if !host.is_synth_speech() {
            original_text(w);
        }
        true
    });
    for e in &mut saved {
        e.word.start_sec = e.word.start_sec.max(host.source_start_sec);
        e.word.end_sec = e.word.end_sec.min(host.resolved_source_end_sec());
        original_text(&mut e.word);
        tr.words.push(e.word.clone());
    }
    remove_rendered_voice(sheet, doc, host, span.clone());
    // Keep references alive until replacement tracks have been detached.
    for e in saved {
        restore_erased_audio(doc, host, e);
    }
    doc.timeline.erased_narration.retain(|e| !affected(e));
    sync(doc, &host.id)
}

/// The recorded text typed again in its own place is the recording again.
pub(super) fn take_back(doc: &mut AxcutDocument, id: &str) -> Result<()> {
    let mut erased = std::mem::take(&mut doc.timeline.erased_narration);
    let tr = transcript(doc, id)?;
    let count = erased.len();
    erased.retain(|e| {
        let same = |w: &&mut AxcutWord| {
            w.text == e.word.text
                && (w.start_sec - e.word.start_sec).abs() < 1e-6
                && (w.end_sec - e.word.end_sec).abs() < 1e-6
        };
        let plain = e.clip_id == id && e.takes.is_empty() && e.previous_mutes.is_empty() && e.audio_end_sec.is_none();
        let Some(word) = tr.words.iter_mut().find(same).filter(|_| plain) else { return true };
        *word = e.word.clone();
        false
    });
    let changed = erased.len() < count;
    doc.timeline.erased_narration = erased;
    if changed { sync(doc, id) } else { Ok(()) }
}

fn remove_rendered_voice(
    sheet: &Sheet,
    doc: &mut AxcutDocument,
    host: &AxcutClip,
    span: Range<f64>,
) {
    let index = doc.timeline.clips.iter().position(|c| c.id == host.id);
    for piece in sheet
        .pieces
        .iter()
        .filter(|p| p.generated && Some(p.clip) == index)
    {
        let start = span.start.max(source(host, piece.time.start));
        let end = span.end.min(source(host, piece.time.end));
        if end > start + EPS {
            restore_voice(doc, &host.id, start, end);
        }
    }
}

/// Removing a trim or an inserted hold restores the original token and ID.
/// Keep distinct edits and any boundary still needed by another trim.
pub(crate) fn rejoin_word_fragments(doc: &mut AxcutDocument, id: &str) -> Result<()> {
    let c = clip(doc, id)?;
    let Some(tr) = doc.transcripts.iter().find(|t| t.asset_id == c.asset_id) else {
        return Ok(());
    };
    if !tr.words.iter().any(|w| w.fragment_of.is_some()) {
        return Ok(());
    }
    let cuts: Vec<_> = doc.timeline.trim_ranges.iter()
        .filter(|cut| trim_applies_to_clip(cut, &c))
        .collect();
    let mut words = Vec::<AxcutWord>::with_capacity(tr.words.len());
    for w in &tr.words {
        if let Some(left) = words.last_mut().filter(|left| {
            w.continues(left)
                && left.source == w.source
                && left.original_text == w.original_text
                && left.keep_voice == w.keep_voice
                && left.camera_requested == w.camera_requested
                && left.start_sec + EPS >= c.source_start_sec
                && w.end_sec <= c.resolved_source_end_sec() + EPS
                && !cuts.iter().any(|t| {
                    t.start_sec < w.end_sec - EPS && t.end_sec > left.start_sec + EPS
                })
        }) {
            left.text.push_str(&w.text);
            left.end_sec = w.end_sec;
        } else {
            words.push(w.clone());
        }
    }
    if words.len() != tr.words.len() {
        transcript(doc, id)?.words = words;
        sync(doc, id)?;
    }
    Ok(())
}

fn split_at(tr: &mut AxcutTranscript, at: f64, preserve_token: bool) {
    let Some(w) = tr
        .words
        .iter_mut()
        .find(|w| w.start_sec + EPS < at && at < w.end_sec - EPS)
    else {
        return;
    };
    let n = w.text.chars().count();
    let part = (((at - w.start_sec) / (w.end_sec - w.start_sec)) * n as f64).round() as usize;
    if part == 0 {
        w.start_sec = at;
        return;
    }
    if part >= n {
        w.end_sec = at;
        return;
    }
    let mut right = w.clone();
    right.text = w.text.split_off(w.text.char_indices().nth(part).unwrap().0);
    if preserve_token {
        right.fragment_of = Some(w.fragment_of.clone().unwrap_or_else(|| w.id.clone()));
    }
    right.id = uid("word");
    right.start_sec = at;
    w.end_sec = at;
    tr.words.push(right);
}

// Snapshot only the source of a new edit. Extending an in-progress draft
// must never make the first character into a new source transcript.
pub(super) fn remember_span(doc: &mut AxcutDocument, host: &AxcutClip, span: Range<f64>) -> Result<()> {
    let words: Vec<_> = transcript(doc, &host.id)?
        .words
        .iter()
        .filter(|w| w.start_sec < span.end - EPS && w.end_sec > span.start + EPS)
        .cloned()
        .collect();
    if !words.is_empty() {
        let group = uid("replace");
        for word in words {
            remember_word(doc, host, &group, word);
        }
    }
    Ok(())
}

// Replace one local interval. The screen duration is never inferred from
// the number of characters left in the transcript.
pub(super) fn write(
    doc: &mut AxcutDocument,
    id: &str,
    span: Range<f64>,
    value: &str,
    kind: WordSource,
    original: Option<String>,
) -> Result<String> {
    ensure!(span.end > span.start + EPS, "Plage trop courte");
    // Original microphone words live in the timed snapshot, never in the
    // script being written. Plain typing is undoable via editor history.
    let original = original.filter(|_| {
        !doc.timeline
            .clips
            .iter()
            .any(|c| c.id == id && c.is_synth_speech())
    });
    let tr = transcript(doc, id)?;
    split_at(tr, span.start, false);
    split_at(tr, span.end, false);
    tr.words
        .retain(|w| w.end_sec <= span.start + EPS || w.start_sec >= span.end - EPS);
    let segment = uid("narration");
    if !value.is_empty() {
        let n = value.chars().count().max(1) as f64;
        let time = |i: usize| span.start + (span.end - span.start) * i as f64 / n;
        let mut start = 0;
        // Keep user whitespace and newlines without creating zero-length words.
        // One space between tokens is represented by Sheet::push.
        let mut words = value.char_indices().peekable();
        let mut byte = 0;
        let mut nonspace = false;
        while let Some((i, ch)) = words.next() {
            nonspace |= !ch.is_whitespace();
            let last = words.peek().is_none();
            let boundary = nonspace
                && ch == ' '
                && words.peek().is_some_and(|(_, next)| !next.is_whitespace());
            if !last && !boundary {
                continue;
            }
            let next = i + ch.len_utf8();
            let end = start + value[byte..next].chars().count();
            let text = value[byte..if last { next } else { i }].to_owned();
            tr.words.push(AxcutWord {
                fragment_of: None,
                keep_voice: false,
                camera_requested: None,
                id: uid("word"),
                segment_id: segment.clone(),
                start_sec: time(start),
                end_sec: time(end),
                text,
                source: Some(kind),
                original_text: original.clone(),
            });
            start = end;
            byte = next;
            nonspace = false;
        }
    }
    sync(doc, id)?;
    Ok(segment)
}

pub(super) fn insert(doc: &mut AxcutDocument, host: &AxcutClip, at: f64, seconds: f64) -> Result<String> {
    let t = source(host, at);
    if t > host.source_start_sec + EPS && t < host.resolved_source_end_sec() - EPS {
        let tr = transcript(doc, &host.id)?;
        split_at(tr, t, true);
        sync(doc, &host.id)?;
    }
    insert_hold(doc, &host.id, t, seconds)
}

/// Borrow just the document and cursor. Headless edits need neither a window nor a GPU.
pub struct Session<'a, G = ()> {
    pub doc: &'a mut AxcutDocument,
    pub narration: &'a mut Editor<Option<G>>,
    pub timeline_sec: f64,
    pub locale: &'a str,
    pub history: Option<&'a mut crate::commands::CommandHistory>,
    pub changed: bool,
    pub placed: bool,
}
impl<'a, G> Session<'a, G> {
    pub fn new(
        doc: &'a mut AxcutDocument,
        narration: &'a mut Editor<Option<G>>,
        locale: &'a str,
    ) -> Self {
        Self {
            doc,
            narration,
            locale,
            timeline_sec: 0.,
            history: None,
            changed: false,
            placed: false,
        }
    }
    fn narration_place(&mut self, sheet: &Sheet, index: usize, extend: bool) {
        self.timeline_sec = self.narration.place(sheet, index, extend);
        self.placed = true;
    }
}
pub(super) fn set_caret<G>(state: &mut Session<'_, G>, at: usize) {
    let s = Sheet::new(state.doc);
    let n = &mut state.narration;
    n.anchor = at.min(s.text.len());
    n.caret = n.anchor;
    n.edge = Edge::None;
    n.follow = true;
    n.focused = true;
    state.timeline_sec = s.at(n.caret);
}

// Each occurrence has already been isolated by write(). The recorded interval
// now lies on the final timeline, even if inserting the take split its host.
fn attach_recorded_voice(doc: &mut AxcutDocument, at: f64, dt: f64, path: &Path, skip: f64) -> Result<()> {
    let stop = at + dt;
    let parts: Vec<_> = doc
        .timeline
        .clips
        .iter()
        .filter(|c| c.timeline_end_sec > at + EPS && c.timeline_start_sec < stop - EPS)
        .map(|c| {
            let a = at.max(c.timeline_start_sec);
            (
                c.id.clone(),
                c.asset_id.clone(),
                source(c, a),
                source(c, stop.min(c.timeline_end_sec)),
                ((a - at + skip) * 1000.).round() as u64,
            )
        })
        .collect();
    ensure!(!parts.is_empty(), "Plage de narration introuvable");
    for (id, asset, start, end, offset) in parts {
        let mut updated_legacy = None;
        if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == asset) {
            let mut changed = false;
            for word in &mut tr.words {
                if word.start_sec >= start - EPS
                    && word.end_sec <= end + EPS
                    && word.source == Some(WordSource::Synth)
                {
                    word.source = Some(WordSource::User);
                    changed = true;
                }
            }
            if changed {
                updated_legacy = Some(tr.clone());
            }
        }
        if let Some(tr) = updated_legacy {
            if doc.transcript.as_ref().is_some_and(|t| t.asset_id == asset) {
                doc.transcript = Some(tr);
            }
        }
        bind_take(doc, &id, start, end, path, offset)?;
    }
    Ok(())
}

impl<G> Session<'_, G> {
    pub(super) fn commit_narration(&mut self, mut doc: AxcutDocument, label: &str, group: bool) {
        review::keep_original(&mut doc, self.doc);
        let prev = std::mem::replace(self.doc, doc);
        if !group {
            if let Some(history) = &mut self.history {
                history.push_snapshot(label, prev);
            }
        }
        self.changed = true;
        self.narration.notice.clear();
        self.narration.media_status.clear();
        self.narration.typing = None;
    }

    pub fn narration_accept_take(
        &mut self,
        at: f64,
        insert_mode: bool,
        dt: f64,
        text: &str,
        path: Option<&Path>,
    ) -> Result<()> {
        self.accept_take(at, insert_mode, dt, text, path, &[], 0.)
    }

    /// `heard` times the words of `text`, one for one. Without it they are
    /// spread over the take. `skip` is what an earlier part of `path` already plays.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn accept_take(
        &mut self,
        at: f64,
        insert_mode: bool,
        dt: f64,
        text: &str,
        path: Option<&Path>,
        heard: &[Heard],
        skip: f64,
    ) -> Result<()> {
        ensure!(
            dt.is_finite() && dt > EPS && (!text.trim().is_empty() || path.is_some()),
            "Prise vide"
        );
        let mut doc = self.doc.clone();
        ensure!(
            at.is_finite()
                && at >= 0.
                && at
                    <= self
                        .doc
                        .timeline
                        .clips
                        .last()
                        .map_or(0., |c| c.timeline_end_sec)
                        + EPS,
            "Position hors du montage"
        );
        let kind = if path.is_some() {
            WordSource::User
        } else {
            WordSource::Synth
        };
        if insert_mode {
            let c = doc
                .timeline
                .clips
                .iter()
                .find(|c| at < c.timeline_end_sec - EPS)
                .or_else(|| doc.timeline.clips.last())
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Aucun clip"))?;
            let id = insert(&mut doc, &c, at, dt)?;
            write(&mut doc, &id, 0.0..dt, text, kind, None)?;
            retime(&mut doc, &id, 0.0..dt, 0.0, heard)?;
        } else {
            let stop = at + dt;
            ensure!(
                !self
                    .doc
                    .timeline
                    .trim_ranges
                    .iter()
                    .filter_map(|t| crate::timeline::trim_to_timeline_span(
                        t,
                        &self.doc.timeline.clips
                    ))
                    .any(|t| t.start_sec < stop - EPS && t.end_sec > at + EPS),
                "La prise traverse une coupe."
            );
            ensure!(
                stop <= doc.timeline.clips.last().map_or(0., |c| c.timeline_end_sec) + EPS,
                "La prise dépasse le montage"
            );
            let words = text.split_whitespace().collect::<Vec<_>>();
            let mut last = 0;
            for c in self
                .doc
                .timeline
                .clips
                .iter()
                .filter(|c| c.timeline_end_sec > at + EPS && c.timeline_start_sec < stop - EPS)
            {
                let a = at.max(c.timeline_start_sec);
                let b = stop.min(c.timeline_end_sec);
                let i = if heard.is_empty() {
                    (((b - at) / dt * words.len() as f64).round() as usize).min(words.len())
                } else if b >= stop - EPS {
                    words.len()
                } else {
                    heard.partition_point(|w| (w.start + w.end) / 2.0 < b - at)
                };
                let (x, y) = (source(c, a), source(c, b));
                remember_span(&mut doc, c, x..y)?;
                write(&mut doc, &c.id, x..y, &words[last..i].join(" "), kind, None)?;
                if !heard.is_empty() {
                    retime(&mut doc, &c.id, x..y, a - at, &heard[last..i])?;
                }
                last = i;
            }
        }
        if let Some(wav) = path {
            attach_recorded_voice(&mut doc, at, dt, wav, skip)?;
        }
        self.commit_narration(doc, "Narration", false);
        let sheet = Sheet::new(self.doc);
        self.narration_place(&sheet, sheet.at_time(at), false);
        Ok(())
    }

    fn replace_across_clips(&mut self, span: Range<f64>, text: &str, group: bool) -> Result<()> {
        let mut doc = self.doc.clone();
        let duration = span.end - span.start;
        let terms = text.split_inclusive(' ').collect::<Vec<_>>();
        let mut consumed = 0;
        let mut run = None;
        for c in self.doc.timeline.clips.iter().filter(|c| {
            c.timeline_end_sec > span.start + EPS && c.timeline_start_sec < span.end - EPS
        }) {
            let from = span.start.max(c.timeline_start_sec);
            let to = span.end.min(c.timeline_end_sec);
            let next = (((to - span.start) / duration * terms.len() as f64).round() as usize)
                .min(terms.len());
            let mut chunk = terms[consumed..next].concat();
            if next < terms.len() {
                chunk.truncate(chunk.trim_end_matches(' ').len());
            }
            let (a, b) = (source(c, from), source(c, to));
            if self
                .narration
                .typing
                .as_ref()
                .and_then(|run| run.multi.as_ref())
                != Some(&span)
            {
                remember_span(&mut doc, c, a..b)?;
            }
            let seg = write(&mut doc, &c.id, a..b, &chunk, WordSource::Synth, None)?;
            if !chunk.is_empty() {
                run = Some(Run {
                    clip: c.id.clone(),
                    segment: seg,
                    hold: false,
                    multi: Some(span.clone()),
                    room: duration,
                    touched: Instant::now(),
                });
            }
            consumed = next;
        }
        let Some(run) = run else {
            bail!("Sélection vide")
        };
        let next = Sheet::new(&doc);
        let at = next
            .pieces
            .iter()
            .rev()
            .find(|p| p.time.start >= span.start - EPS && p.time.end <= span.end + EPS && !p.gap())
            .map_or(0, |p| p.range.end);
        self.commit_narration(doc, "Edit across clips", group);
        self.narration.typing = Some(run);
        set_caret(self, at);
        Ok(())
    }

    pub fn narration_type(&mut self, value: &str) -> Result<()> {
        if self.narration.generating() || value.is_empty() {
            return Ok(());
        }
        let s = Sheet::new(self.doc);
        let r = self.narration.selection();
        let p = s
            .piece(r.start)
            .ok_or_else(|| anyhow::anyhow!("Aucun clip"))?;
        let c = &self.doc.timeline.clips[p.clip];
        let mut doc = self.doc.clone();
        let mut run = None;
        let mut group = false;
        let caret;
        let continuation = self
            .narration
            .typing
            .as_ref()
            .filter(|_| r.is_empty())
            .and_then(|run| {
                let host = clip(self.doc, &run.clip).ok()?;
                let seg = self
                    .doc
                    .transcripts
                    .iter()
                    .find(|t| t.asset_id == host.asset_id)?
                    .segments
                    .iter()
                    .find(|v| v.id == run.segment)?;
                Some((run, host, seg))
            });
        if let Some((old, host, seg)) = continuation {
            group = old.touched.elapsed().as_millis() < 1200;
            if let Some(span) = &old.multi {
                let mut text = s
                    .pieces
                    .iter()
                    .filter(|p| {
                        !p.gap() && p.time.start >= span.start - EPS && p.time.end <= span.end + EPS
                    })
                    .map(|p| s.slice(p.range.clone()))
                    .collect::<Vec<_>>()
                    .join(" ");
                text.push_str(value);
                return self.replace_across_clips(span.clone(), &text, group);
            }
            // The caret can sit before the retained suffix of a corrected word.
            // Sheet offsets count characters, whereas insert_str takes a byte index.
            let first = s.at_time(raw(&host, seg.start_sec));
            let mut text = seg.text.clone();
            let pos = text
                .char_indices()
                .nth(r.start.saturating_sub(first))
                .map_or(text.len(), |(i, _)| i);
            text.insert_str(pos, value);
            let current = seg.end_sec - seg.start_sec;
            let need = estimate(&text);
            let dt = if old.hold {
                current.max(need)
            } else {
                current.max(need.min(old.room))
            };
            if old.hold && dt > current + EPS {
                grow_hold(&mut doc, &host.id, dt)?;
            }
            let word = self
                .doc
                .transcripts
                .iter()
                .find(|t| t.asset_id == host.asset_id)
                .unwrap()
                .words
                .iter()
                .find(|w| w.segment_id == seg.id)
                .unwrap();
            let id = write(
                &mut doc,
                &host.id,
                seg.start_sec..seg.start_sec + dt,
                &text,
                word.source.unwrap_or(WordSource::User),
                word.original_text.clone(),
            )?;
            run = Some(Run {
                segment: id,
                touched: Instant::now(),
                ..old.clone()
            });
            caret = r.start + value.chars().count();
        } else if self.narration.mode == Mode::Insert {
            let at = s.at(r.start);
            let dt = estimate(value);
            let id = insert(&mut doc, c, at, dt)?;
            let seg = write(&mut doc, &id, 0.0..dt, value, WordSource::Synth, None)?;
            let next = Sheet::new(&doc);
            let first = next
                .pieces
                .iter()
                .find(|q| doc.timeline.clips[q.clip].id == id)
                .ok_or_else(|| anyhow::anyhow!("Insertion introuvable"))?;
            caret = first.range.start + value.chars().count();
            run = Some(Run {
                clip: id,
                segment: seg,
                hold: true,
                multi: None,
                room: dt,
                touched: Instant::now(),
            });
        } else if !r.is_empty() || p.gap() {
            let (at, room, _) = self.narration.target(&s, self.timeline_sec);
            if r.is_empty() && p.gap() && room <= EPS {
                return Ok(());
            } else {
                ensure!(room > EPS, "Plage déjà coupée ou sans durée");
                let duration = if !r.is_empty() {
                    room
                } else {
                    estimate(value).max(2.).min(room)
                };
                if at + duration > c.timeline_end_sec + EPS {
                    return self.replace_across_clips(at..at + duration, value, false);
                }
                // Each transcript word gets a separator on screen and in captions.
                // Rewrite touched words as a whole so surviving letters never become
                // separate timed words around a replacement.
                let mut span = r.clone();
                if !r.is_empty() {
                    if p.range.contains(&r.start) {
                        span.start = p.range.start;
                    }
                    if let Some(q) = s.piece(r.end) {
                        if q.clip == p.clip
                            && !q.gap()
                            && q.range.start < r.end
                            && q.range.contains(&r.end)
                        {
                            span.end = q.range.end;
                        }
                    }
                }
                let prefix = s.slice(span.start..r.start);
                let suffix = s.slice(r.end..span.end);
                let text = format!("{prefix}{value}{suffix}");
                let from = s.at(span.start);
                let start = source(c, from);
                let end = if span.is_empty() {
                    start + duration
                } else {
                    source(c, s.at(span.end))
                };
                remember_span(&mut doc, c, start..end)?;
                let original = (!p.gap()).then(|| s.slice(span.clone()));
                let kind = if !p.has_text || p.synth || c.is_synth_speech() {
                    WordSource::Synth
                } else {
                    WordSource::User
                };
                let seg = write(&mut doc, &c.id, start..end, &text, kind, original)?;
                run = Some(Run {
                    clip: c.id.clone(),
                    segment: seg,
                    hold: false,
                    multi: None,
                    room: if r.is_empty() { room } else { end - start },
                    touched: Instant::now(),
                });
                let next = Sheet::new(&doc);
                caret = next.at_time(from) + (r.start - span.start) + value.chars().count();
            }
        } else {
            let p_idx = s.index(r.start);
            let step = value.chars().count();
            let clip_limit_raw = s
                .cut_between(p.time.start, c.timeline_end_sec)
                .map_or(c.timeline_end_sec, |cut| cut.start);
            let clip_limit_src = source(c, clip_limit_raw);

            // Overtype character-by-character across words within the same clip.
            // Never stop on segment_id or synth differences; stop only at clip
            // boundaries or cuts so subsequent words in the clip are overwritten
            // in place and never shifted right.
            let mut last_idx = p_idx;
            let mut combined: Vec<char> = s.text[p.range.clone()].to_vec();
            let lo = r.start.saturating_sub(p.range.start).min(combined.len());

            let next_word_in_clip = |after_idx: usize| -> Option<usize> {
                let prev = &s.pieces[after_idx];
                for (offset, cand) in s.pieces[after_idx + 1..].iter().enumerate() {
                    if cand.clip != p.clip {
                        return None;
                    }
                    if s.cut_between(prev.time.end, cand.time.start).is_some() {
                        return None;
                    }
                    if !cand.gap() {
                        return Some(after_idx + 1 + offset);
                    }
                }
                None
            };

            while lo + step > combined.len() {
                let Some(next_idx) = next_word_in_clip(last_idx) else {
                    break;
                };
                if s.pieces[last_idx + 1..next_idx].iter().any(Piece::gap) {
                    break;
                }
                last_idx = next_idx;
                combined.push(' ');
                combined.extend_from_slice(&s.text[s.pieces[last_idx].range.clone()]);
            }

            let kind = if c.is_synth_speech() || !p.has_text || p.synth {
                WordSource::Synth
            } else {
                WordSource::User
            };

            let original_span_text = |end_idx: usize| -> String {
                if end_idx == p_idx {
                    if let Some(existing) = self
                        .doc
                        .transcripts
                        .iter()
                        .find(|t| t.asset_id == c.asset_id)
                        .and_then(|t| t.words.iter().find(|w| Some(&w.id) == p.word.as_ref()))
                        .and_then(|w| w.original_text.clone())
                    {
                        return existing;
                    }
                }
                let mut out = String::new();
                for piece in &s.pieces[p_idx..=end_idx] {
                    if piece.gap() {
                        continue;
                    }
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&s.slice(piece.range.clone()));
                }
                out
            };

            let start = source(c, p.time.start);

            // If we stopped before an intra-clip silence gap with another word
            // ahead in the same clip, expand into the silence while it fits;
            // otherwise bridge across the gap and overwrite following words.
            let mut expanded_stop: Option<f64> = None;
            if lo + step > combined.len() {
                if let Some(next_idx) = next_word_in_clip(last_idx) {
                    let barrier_src = source(c, s.pieces[next_idx].time.start);
                    let cur_stop = source(c, s.pieces[last_idx].time.end);
                    let mut cand = combined.clone();
                    let hi = (lo + step).min(cand.len());
                    cand.splice(lo..hi, value.chars());
                    let cand_str: String = cand.iter().collect();
                    let need = estimate(&cand_str).max(cand_str.chars().count() as f64 * 0.08);
                    if barrier_src > cur_stop + EPS && start + need <= barrier_src + EPS {
                        expanded_stop = Some(cur_stop.max(start + need).min(barrier_src));
                    } else {
                        while lo + step > combined.len() {
                            let Some(nw_idx) = next_word_in_clip(last_idx) else {
                                break;
                            };
                            last_idx = nw_idx;
                            combined.push(' ');
                            combined.extend_from_slice(&s.text[s.pieces[last_idx].range.clone()]);
                        }
                    }
                }
            }

            let last = &s.pieces[last_idx];
            let stop = expanded_stop.unwrap_or_else(|| source(c, last.time.end));

            if lo + step <= combined.len() || expanded_stop.is_some() {
                let hi = (lo + step).min(combined.len());
                combined.splice(lo..hi, value.chars());
                let updated: String = combined.iter().collect();
                remember_span(&mut doc, c, start..stop)?;
                write(
                    &mut doc,
                    &c.id,
                    start..stop,
                    &updated,
                    kind,
                    Some(original_span_text(last_idx)),
                )?;
                caret = p.range.start + lo + step;
            } else {
                // Fixed footage can absorb trailing silence but never grows implicitly.
                let mut cand = combined.clone();
                let hi = (lo + step).min(cand.len());
                cand.splice(lo..hi, value.chars());
                let cand_str: String = cand.iter().collect();
                let need = estimate(&cand_str).max(cand_str.chars().count() as f64 * 0.08);
                let trailing_room = clip_limit_src - stop;

                if trailing_room > EPS && start + need <= clip_limit_src + EPS {
                    let new_stop = stop.max(start + need).min(clip_limit_src);
                    remember_span(&mut doc, c, start..new_stop)?;
                    write(
                        &mut doc,
                        &c.id,
                        start..new_stop,
                        &cand_str,
                        kind,
                        Some(original_span_text(last_idx)),
                    )?;
                    caret = p.range.start + lo + step;
                } else {
                    let rem = combined.len().saturating_sub(lo);
                    let split_byte = value
                        .char_indices()
                        .nth(rem)
                        .map_or(value.len(), |(i, _)| i);
                    let in_clip = &value[..split_byte];
                    let mut overflow = &value[split_byte..];

                    if !in_clip.is_empty() {
                        combined.splice(lo..combined.len(), in_clip.chars());
                        let updated: String = combined.iter().collect();
                        remember_span(&mut doc, c, start..stop)?;
                        write(
                            &mut doc,
                            &c.id,
                            start..stop,
                            &updated,
                            kind,
                            Some(original_span_text(last_idx)),
                        )?;
                    }
                    if let Some(stripped) = overflow.strip_prefix(' ') {
                        if !stripped.trim().is_empty() {
                            overflow = stripped;
                        }
                    }

                    let next = Sheet::new(&doc);
                    if let Some(q) = next.pieces.iter().find(|q| q.time.start >= clip_limit_raw - EPS) {
                        let mut cursor = Editor::<Option<()>>::default();
                        cursor.place(&next, q.range.start, false);
                        Session::new(&mut doc, &mut cursor, self.locale).narration_type(overflow)?;
                        caret = cursor.caret;
                        run = cursor.typing;
                    } else if in_clip.is_empty() {
                        return Ok(());
                    } else {
                        caret = next.text.len();
                    }
                }
            }
        }
        self.commit_narration(doc, "Edit transcript", group);
        self.narration.typing = run;
        set_caret(self, caret);
        Ok(())
    }
    pub fn narration_erase(&mut self, back: bool, cut: bool) -> Result<()> {
        if self.narration.generating() {
            return Ok(());
        }
        let s = Sheet::new(self.doc);
        if s.pieces.is_empty() {
            return Ok(());
        }
        let mut r = self.narration.selection();
        let single = r.is_empty();
        // Keep typing in the same take after fixing a typo. In particular,
        // backspacing inside a new hold may not create a second hold.
        let editing = if single && back && !cut {
            self.narration.typing.clone()
        } else {
            None
        };
        let mut target = None;
        if single {
            let at = s.index(r.start);
            if cut {
                let found = if back {
                    (0..=at).rev().find(|&i| {
                        let p = &s.pieces[i];
                        p.gap() || p.range.start < r.start
                    })
                } else {
                    Some(at)
                };
                let Some(i) = found else { return Ok(()) };
                target = Some(i);
                r = s.pieces[i].range.clone();
            } else {
                let p = &s.pieces[at];
                if back && r.start > p.range.start {
                    r.start -= 1;
                } else if !back && r.end < p.range.end {
                    r.end += 1;
                } else {
                    // Les séparateurs matérialisent la frontière de deux plages.
                    // Les franchir ne supprime jamais les images sous le curseur.
                    let to = if back {
                        r.start.saturating_sub(1)
                    } else {
                        (r.start + 1).min(s.text.len())
                    };
                    self.narration_place(&s, to, false);
                    return Ok(());
                }
            }
        }
        let mut doc = self.doc.clone();
        let mut cut_ranges: Vec<(usize, Range<f64>)> = Vec::new();
        let mut touched = std::collections::BTreeSet::new();
        let mut caret_time = s.at(r.start);
        let group = uid("erase");
        for (i, p) in s.pieces.iter().enumerate() {
            let lo = r.start.max(p.range.start);
            let hi = r.end.min(p.range.end);
            let includes_gap = p.gap() && r.contains(&p.range.start);
            if target.is_some_and(|j| j != i) || (target.is_none() && !includes_gap && lo >= hi) {
                continue;
            }
            let c = &self.doc.timeline.clips[p.clip];
            if cut {
                let (a, b) = if p.gap() || single {
                    (p.time.start, p.time.end)
                } else {
                    (p.time_at(lo), p.time_at(hi))
                };
                let (a, b) = (source(c, a), source(c, b));
                if b - a <= EPS {
                    continue;
                }
                if let Some((_, span)) = cut_ranges.last_mut().filter(|(ci, _)| *ci == p.clip) {
                    span.end = b;
                } else {
                    cut_ranges.push((p.clip, a..b));
                }
            } else if !p.gap() {
                let id = p.word.as_deref().unwrap();
                let tr = transcript(&mut doc, &c.id)?;
                let Some(idx) = tr.words.iter().position(|w| w.id == id) else {
                    continue;
                };
                let mut txt = s.text[p.range.clone()].to_vec();
                txt.drain(lo - p.range.start..hi - p.range.start);
                let before = tr.words[idx].clone();
                if txt.iter().all(|ch| ch.is_whitespace()) {
                    tr.words.remove(idx);
                    // Remember the interval across adjacent words, including the
                    // sound between them. Never bridge a cut, an explicit
                    // gap, a partial next word or an occurrence boundary.
                    let b = s.pieces.get(i + 1)
                        .filter(|next| {
                            next.clip == p.clip
                                && !next.gap()
                                && r.end >= next.range.end
                                && s.cut_between(p.time.end, next.time.start).is_none()
                        })
                        .map_or(before.end_sec, |next| source(c, next.time.start).max(before.end_sec))
                        .min(c.resolved_source_end_sec());
                    media::remember_audio_span(&mut doc, c, &group, before, b);
                    caret_time = caret_time.min(p.time.start);
                } else {
                    let w = &mut tr.words[idx];
                    if !c.is_synth_speech() && w.original_text.is_none() {
                        w.original_text = Some(w.text.clone());
                    }
                    w.text = txt.into_iter().collect();
                    remember_word(&mut doc, c, &group, before);
                }
                touched.insert(c.id.clone());
            }
        }
        for id in touched {
            sync(&mut doc, &id)?;
        }
        for (i, span) in cut_ranges {
            let c = &self.doc.timeline.clips[i];
            // Partition a word at the exact selection before marking it. The
            // middle and both surviving sides then share native caption timing.
            for x in [span.start, span.end] {
                if s.pieces.iter().any(|q| {
                    q.clip == i
                        && !q.gap()
                        && q.time.start + EPS < raw(c, x)
                        && raw(c, x) < q.time.end - EPS
                }) {
                    split_at(transcript(&mut doc, &c.id)?, x, true);
                    sync(&mut doc, &c.id)?;
                }
            }
            doc.timeline.trim_ranges.push(AxcutTrimRange {
                id: uid("trim"),
                asset_id: doc.timeline.clips[i].asset_id.clone(),
                clip_id: Some(c.id.clone()),
                start_sec: span.start,
                end_sec: span.end,
                reason: "Transcript cut".into(),
                origin: RegionOrigin::User,
            });
        }
        if doc == *self.doc {
            return Ok(());
        }
        self.commit_narration(
            doc,
            if cut {
                "Cut transcript"
            } else {
                "Erase narration"
            },
            false,
        );
        let next = Sheet::new(self.doc);
        let at = if cut && back && single {
            // A collapsed cut may now point at an empty gap in the next clip.
            // Backspace continues to the left of the splice, never into that gap.
            next.pieces
                .iter()
                .rev()
                .find(|p| p.time.end <= caret_time + EPS)
                .map_or(0, |p| p.range.end)
        } else if cut || next.text.len() + r.len() != s.text.len() {
            next.at_time(caret_time)
        } else {
            r.start
        };
        let mode = self.narration.mode;
        self.narration_place(&next, at, false);
        if let Some(run) = editing {
            if let Ok(host) = clip(self.doc, &run.clip) {
                if let Some(seg) = self
                    .doc
                    .transcripts
                    .iter()
                    .find(|tr| tr.asset_id == host.asset_id)
                    .and_then(|tr| tr.segments.iter().find(|seg| seg.id == run.segment))
                {
                    self.narration.mode = mode;
                    self.narration.typing = Some(run);
                    if next.text.len() + r.len() == s.text.len() {
                        // Deleting one letter inside a correction keeps its suffix to the right.
                        return Ok(());
                    }
                    let end = raw(&host, seg.end_sec);
                    if let Some(last) = next
                        .pieces
                        .iter()
                        .rev()
                        .find(|p| !p.gap() && (p.time.end - end).abs() < EPS)
                    {
                        set_caret(self, last.range.end);
                    }
                }
            }
        }
        Ok(())
    }

    fn restore_cut(&mut self, start: f64) -> Result<()> {
        use crate::timeline::{pills, scope_asset_trims};
        let mut doc = self.doc.clone();
        // A legacy asset-wide trim must first become one trim per occurrence.
        // Then remove exactly the connected pill shown on the main timeline.
        let legacy: std::collections::BTreeSet<_> = doc
            .timeline
            .trim_ranges
            .iter()
            .filter(|t| t.clip_id.is_none())
            .map(|t| t.asset_id.clone())
            .collect();
        for asset in legacy {
            scope_asset_trims(&mut doc, &asset);
        }
        let Some(pill) = pills::trim_pills(&doc)
            .into_iter()
            .find(|g| (g.start - start).abs() < EPS)
        else {
            return Ok(());
        };
        if let Some(id) = pill.ids.first() {
            if pills::remove_trim_pill(&mut doc, id) {
                self.commit_narration(doc, "Restore transcript cut", false);
                let sheet = Sheet::new(self.doc);
                self.narration_place(&sheet, sheet.at_time(start), false);
                self.narration.menu_dismissed = true;
            }
        }
        Ok(())
    }

    fn restore_row(&mut self, sheet: &Sheet, id: &str, span: Range<f64>) -> Result<()> {
        let host = clip(self.doc, id)?;
        let span =
            span.start.max(host.source_start_sec)..span.end.min(host.resolved_source_end_sec());
        if span.end <= span.start + EPS {
            return Ok(());
        }
        let visible = sheet.pieces.iter().filter(|p| {
            self.doc.timeline.clips[p.clip].id == host.id
                && p.time.start < raw(&host, span.end) - EPS
                && p.time.end > raw(&host, span.start) + EPS
        });
        let Some(action) = VoiceRestore::for_words(visible) else {
            return Ok(());
        };
        let mut doc = self.doc.clone();
        let label = match action {
            VoiceRestore::Original => {
                restore_original_words(sheet, &mut doc, &host, span.clone())?;
                "Restore original narration"
            }
            VoiceRestore::RemoveGenerated => {
                remove_rendered_voice(sheet, &mut doc, &host, span.clone());
                "Remove generated voice"
            }
        };
        self.commit_narration(doc, label, false);
        let sheet = Sheet::new(self.doc);
        self.narration_place(&sheet, sheet.at_time(raw(&host, span.start)), false);
        self.narration.menu_dismissed = true;
        Ok(())
    }

    fn restore_camera(&mut self, id: &str, span: Range<f64>) -> Result<()> {
        let c = clip(self.doc, id)?;
        let mut doc = self.doc.clone();
        let asset_id = isolate_clip(&mut doc, id)?;
        let asset = doc
            .assets
            .iter_mut()
            .find(|a| a.id == asset_id)
            .ok_or_else(|| anyhow::anyhow!("Source caméra absente."))?;
        let bounds = c.source_start_sec..c.resolved_source_end_sec();
        ensure!(
            span.start >= bounds.start - EPS
                && span.end <= bounds.end + EPS
                && span.end > span.start,
            "Passage caméra invalide."
        );
        let inserted = c
            .inserted_speech
            .as_ref()
            .is_some_and(|m| m.has_generated_webcam());
        if let Some(cam) = &mut asset.camera_track {
            let legacy_insert = inserted && cam.active_source == CameraTrackSource::Recorded;
            ensure!(
                legacy_insert || cam.generated_passages(bounds.clone()).contains(&span),
                "Le passage caméra a changé."
            );
            if legacy_insert || !cam.restore_camera_passage(bounds, &span) {
                asset.camera_track = None;
            }
        } else if !inserted {
            return Ok(());
        }
        if let Some(meta) = doc
            .timeline
            .clips
            .iter_mut()
            .find(|c| c.id == id)
            .and_then(|c| c.inserted_speech.as_mut())
        {
            meta.animated_webcam_path = asset
                .camera_track
                .as_ref()
                .filter(|t| t.active_source == CameraTrackSource::Avatar)
                .map(|t| t.source_path.clone());
            meta.webcam_mode = if meta.has_generated_webcam() {
                InsertedWebcamMode::AnimatePip
            } else {
                InsertedWebcamMode::HideWebcam
            };
        }
        validate_document(&doc)?;
        self.commit_narration(doc, "Restore original camera", false);
        let sheet = Sheet::new(self.doc);
        self.narration_place(&sheet, sheet.at_time(raw(&c, span.start)), false);
        self.narration.menu_dismissed = true;
        Ok(())
    }

    pub fn narration_shortage(&self) -> f64 {
        shortage(self.doc, self.narration)
    }
    fn extend_narration(&mut self) -> Result<()> {
        let missing = self.narration_shortage();
        let Some(run) = &self.narration.typing else {
            return Ok(());
        };
        if missing <= EPS {
            return Ok(());
        }
        let c = clip(self.doc, &run.clip)?;
        let tr = self
            .doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == c.asset_id)
            .unwrap();
        let Some(seg) = tr.segments.iter().find(|v| v.id == run.segment) else {
            return Ok(());
        };
        let text = seg.text.clone();
        let (start, end) = (seg.start_sec, seg.end_sec);
        let terms = text.split_whitespace().collect::<Vec<_>>();
        ensure!(!terms.is_empty(), "Écris le passage à prolonger.");
        let count = ((terms.len() as f64 * (end - start) / estimate(&text)).floor() as usize)
            .min(terms.len() - 1);
        let mut doc = self.doc.clone();
        write(
            &mut doc,
            &c.id,
            start..end,
            &terms[..count].join(" "),
            WordSource::Synth,
            None,
        )?;
        let id = insert(&mut doc, &c, raw(&c, end), missing)?;
        write(
            &mut doc,
            &id,
            0.0..missing,
            &terms[count..].join(" "),
            WordSource::Synth,
            None,
        )?;
        self.commit_narration(doc, "Extend narration", false);
        let s = Sheet::new(self.doc);
        set_caret(self, s.at_time(raw(&c, end) + missing - EPS * 2.));
        Ok(())
    }

    // Commands express a desired state. UI clicks toggle that state. Neither
    // should requeue an unchanged recording on a mixed selection.
    pub fn set_media(
        &mut self,
        sheet: &Sheet,
        voice: Option<bool>,
        camera: Option<bool>,
    ) -> Result<()> {
        if let Some(requested) = voice {
            self.set_voice(sheet, Some(requested))?;
        }
        if let Some(requested) = camera {
            let current = Sheet::new(self.doc);
            let range = current.camera_target(self.narration.selection());
            ensure!(
                current.selected_words(range).next().is_some(),
                "Select speech to change the camera"
            );
            self.choose_media(&current, Action::RetakeCamera, Some(requested))?;
        }
        Ok(())
    }
    fn retake(&mut self, s: &Sheet) -> Result<()> {
        self.set_voice(s, None)
    }
    fn set_voice(&mut self, s: &Sheet, requested: Option<bool>) -> Result<()> {
        let r = self.narration.selection();
        let Some(selected) = s.voice_choice(r.clone()) else {
            bail!("Sélectionne le texte à reprendre.");
        };
        let mut doc = self.doc.clone();
        let mut touched = std::collections::BTreeSet::new();
        let enabled = requested.map_or(selected, |v| !v);
        for p in s.selected_words(r) {
            let c = &self.doc.timeline.clips[p.clip];
            if enabled && p.generated {
                restore_voice(
                    &mut doc,
                    &c.id,
                    source(c, p.time.start),
                    source(c, p.time.end),
                );
            }
            // Mixed selection: already rendered or pending words stay intact.
            if !enabled && (p.synth || p.generated) {
                continue;
            }
            // An explicit Keep on a new script word means keep its silence.
            // Preserve the provenance of untouched recorded words.
            let keep_silence = requested == Some(false) && !p.has_voice && !p.keep_voice;
            if enabled && !p.synth && !p.generated && !keep_silence {
                continue;
            }
            let tr = transcript(&mut doc, &c.id)?;
            if let Some(w) = tr.words.iter_mut().find(|w| Some(&w.id) == p.word.as_ref()) {
                w.keep_voice = enabled;
                w.source = Some(if enabled {
                    WordSource::User
                } else {
                    WordSource::Retake
                });
                touched.insert(c.id.clone());
            }
        }
        for id in touched {
            sync(&mut doc, &id)?;
        }
        self.commit_narration(doc, "Voice choice", false);
        Ok(())
    }

    fn prepare_media(&mut self, sheet: &Sheet, action: Action) -> Result<()> {
        self.choose_media(sheet, action, None)
    }
    fn choose_media(
        &mut self,
        sheet: &Sheet,
        action: Action,
        requested: Option<bool>,
    ) -> Result<()> {
        let local = action == Action::RetakeCamera;
        let voice = matches!(action, Action::CompleteVoice | Action::ReincludeVoice);
        let fr = self.locale.starts_with("fr");
        let target = sheet.camera_target(self.narration.selection());
        let enabled = local
            && requested.map_or_else(
                || sheet.selected_words(target.clone()).all(|p| p.camera),
                |v| !v,
            );
        let mut by_clip =
            std::collections::BTreeMap::<usize, std::collections::HashSet<&str>>::new();
        for p in sheet.pieces.iter().filter(|p| p.has_text) {
            let Some(word) = p.word.as_deref() else {
                continue;
            };
            let add = match action {
                Action::RetakeCamera => p.range.end > target.start && p.range.start < target.end,
                Action::CompleteVoice => p.needs_voice(),
                Action::CompleteCamera => p.needs_camera(),
                Action::ReincludeVoice => p.skipped_voice(),
                Action::ReincludeCamera => p.skipped_camera(),
                _ => unreachable!(),
            };
            if add {
                by_clip.entry(p.clip).or_default().insert(word);
            }
        }
        let count = by_clip.len();
        if count == 0 {
            if !local {
                let skipped = sheet.pieces.iter().any(|piece| {
                    if voice {
                        piece.skipped_voice()
                    } else {
                        piece.skipped_camera()
                    }
                });
                let empty = !sheet.pieces.iter().any(|p| p.has_text);
                self.narration.media_status = match (fr, voice) {
                    (true, _) if empty => "Écris ou transcris un passage pour commencer.",
                    (false, _) if empty => "Write or transcribe a passage first.",
                    (true, true) if skipped => "Voix inchangée. Les passages exclus restent muets.",
                    (true, false) if skipped => {
                        "Caméra inchangée. Les passages exclus restent sans caméra."
                    }
                    (false, true) if skipped => "Voice unchanged. Excluded passages stay silent.",
                    (false, false) if skipped => "No camera added. Excluded passages were skipped.",
                    (true, true) => "Chaque passage a déjà une voix ou attend sa génération.",
                    (true, false) => "Chaque passage a déjà une caméra ou attend sa génération.",
                    (false, true) => "Every passage has a voice or is queued for generation.",
                    (false, false) => "Every passage has a camera or is queued for generation.",
                }
                .into();
            }
            return Ok(());
        }
        let mut doc = self.doc.clone();
        for (i, ids) in by_clip {
            let id = self.doc.timeline.clips[i].id.as_str();
            let tr = transcript(&mut doc, id)?;
            for w in tr.words.iter_mut().filter(|w| ids.contains(w.id.as_str())) {
                if voice {
                    w.keep_voice = false;
                    w.source = Some(WordSource::Retake);
                } else {
                    w.camera_requested = Some(!enabled);
                }
            }
            sync(&mut doc, id)?;
        }
        self.commit_narration(
            doc,
            if voice {
                "Complete speech"
            } else {
                "Camera choice"
            },
            false,
        );
        if !local {
            let track = match (fr, voice) {
                (true, true) => "Voix",
                (false, true) => "Voice",
                (true, false) => "Caméra",
                (false, false) => "Camera",
            };
            let clips = if count == 1 { "clip" } else { "clips" };
            self.narration.media_status = if fr {
                format!("{track} à générer sur {count} {clips} · « Générer » pour vérifier")
            } else {
                format!("{track} requested for {count} {clips} · Select Generate to review.")
            };
        }
        Ok(())
    }

    pub fn apply(&mut self, s: &Sheet, a: Action) -> Result<()> {
        match a {
            Action::CompleteVoice
            | Action::CompleteCamera
            | Action::ReincludeVoice
            | Action::ReincludeCamera
            | Action::RetakeCamera => self.prepare_media(s, a),
            Action::Retake => self.retake(s),
            Action::RestoreRow { clip_id, span } => self.restore_row(s, &clip_id, span),
            Action::RestoreCut { start } => self.restore_cut(start),
            Action::RemoveVoice(id) => {
                let mut doc = self.doc.clone();
                recording::remove_voice(&mut doc, &id);
                self.commit_narration(doc, "Remove added voice", false);
                Ok(())
            }
            Action::RestoreCamera { clip_id, span } => self.restore_camera(&clip_id, span),
            Action::Extend => self.extend_narration(),
            _ => Ok(()),
        }
    }
}
pub fn requests(doc: &AxcutDocument) -> Vec<Request> {
    requests_for_sheet(doc, &Sheet::new(doc))
}
pub fn requests_for_sheet(doc: &AxcutDocument, s: &Sheet) -> Vec<Request> {
    let mut result: Vec<Request> = Vec::new();
    let mut last_take = None;
    let mut continuation = false;
    for p in &s.pieces {
        let c = &doc.timeline.clips[p.clip];
        if !p.has_text {
            continuation = false;
            continue;
        }
        let (start, end) = (source(c, p.time.start), source(c, p.time.end));
        let take = p.take;
        let text = s.slice(p.range.clone());
        let voice = p.synth;
        if let Some(r) = result.last_mut().filter(|r| {
            continuation
                && r.clip_id == c.id
                && r.voice == voice
                && r.camera == p.camera
                && r.has_voice == p.has_voice
                && r.missing_voice == p.needs_voice()
                && r.missing_camera == p.needs_camera()
                // A sentence without a voice is said in one go, even over the silent end of a take.
                && (take == last_take || !p.has_voice)
                && start - r.end < 0.30
                && s.cut_between(raw(c, r.end), p.time.start).is_none()
        }) {
            r.end = end;
            r.text.push(' ');
            r.text.push_str(&text);
        } else {
            result.push(Request {
                clip_id: c.id.clone(),
                start,
                end,
                text,
                voice,
                camera: p.camera,
                missing_camera: p.needs_camera(),
                missing_voice: p.needs_voice(),
                has_voice: p.has_voice,
            });
        }
        continuation = true;
        last_take = take;
    }
    result
}

pub fn shortage<G>(doc: &AxcutDocument, editor: &Editor<Option<G>>) -> f64 {
    let Some(run) = &editor.typing else {
        return 0.;
    };
    if run.hold || run.multi.is_some() {
        return 0.;
    }
    let Some(c) = doc.timeline.clips.iter().find(|c| c.id == run.clip) else {
        return 0.;
    };
    let Some(tr) = doc.transcripts.iter().find(|tr| tr.asset_id == c.asset_id) else {
        return 0.;
    };
    if !tr.words.iter().any(|w| {
        w.segment_id == run.segment
            && matches!(
                w.source,
                Some(WordSource::Synth | WordSource::Retake | WordSource::User)
            )
    }) {
        return 0.;
    }
    tr.segments
        .iter()
        .find(|s| s.id == run.segment)
        .map_or(0., |s| (estimate(&s.text) - run.room).max(0.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::narration::review::{self, status, Choice, Plan};

    fn filmed(words: &[WordSpec<'_>]) -> AxcutDocument {
        let mut doc = make_narrated_doc(&[("host", words.last().unwrap().2, words)]);
        doc.assets[0].camera_track = Some(AxcutCameraTrack {
            visible: true,
            source_path: "camera.mp4".into(),
            ..Default::default()
        });
        doc
    }
    fn retype(doc: &mut AxcutDocument, index: usize, text: &str) {
        let mut editor = Editor::<Option<()>>::default();
        let sheet = Sheet::new(doc);
        let range = sheet.pieces[index].range.clone();
        editor.place(&sheet, range.start, false);
        editor.caret = range.end;
        let mut session = Session::new(doc, &mut editor, "fr");
        if text.is_empty() {
            session.erase_script(true).unwrap();
        } else {
            session.write_script(text).unwrap();
        }
    }
    fn states(doc: &AxcutDocument) -> Vec<&'static str> {
        Sheet::new(doc).pieces.iter().map(|p| status(p, Default::default())).collect()
    }
    /// What the provider returns, without calling it.
    fn render(doc: &AxcutDocument) -> AxcutDocument {
        let mut next = doc.clone();
        for r in requests(doc).iter().filter(|r| r.voice) {
            let path = format!("{}.wav", r.text);
            super::super::attach(&mut next, &r.clip_id, r.start..r.end, path.as_ref(), 0, crate::audio_live::GENERATED_NARRATION).unwrap();
            for w in &mut transcript(&mut next, &r.clip_id).unwrap().words {
                if w.source == Some(WordSource::Retake) { w.source = Some(WordSource::User); }
            }
        }
        next
    }

    #[test]
    fn typing_prepares_nothing_and_a_correction_reopens_the_gap() {
        let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., 2.)]);
        assert_eq!(states(&doc), ["synced", "synced"]);
        retype(&mut doc, 1, "gamma");
        assert_eq!(states(&doc), ["synced", "voiceGap"]);
        assert!(requests(&doc).iter().all(|r| !r.voice && !r.camera));
        // Voice only stays purple before and after it is rendered (P01).
        let plan = Plan::with_strategy(&doc, true, false).unwrap();
        assert_eq!(plan.choices()[1], (Choice::Generate, Choice::Remove));
        let mut keep = Plan::new(&doc, None).unwrap();
        keep.choose(plan_range(&doc, 1), Some(Choice::Generate), None).unwrap();
        assert_eq!(keep.marks()[0].1, "cameraGap");
        let mut done = render(keep.document());
        assert_eq!(states(&done), ["synced", "cameraGap"]);
        // The words now match the take, until they are corrected again (P03).
        retype(&mut done, 1, "delta");
        assert_eq!(states(&done), ["synced", "voiceGap"]);
        // Typing the recorded word again is no gap at all.
        retype(&mut doc, 1, "beta");
        assert_eq!(states(&doc), ["synced", "synced"]);
    }
    fn plan_range(doc: &AxcutDocument, index: usize) -> Range<usize> {
        Sheet::new(doc).pieces[index].range.clone()
    }

    #[test]
    fn a_short_pause_keeps_the_camera_and_a_long_one_loses_it() {
        use crate::narration::{hide_long_pauses, resting_pauses};
        // "beta" is erased between two corrected words. It leaves a pause of `length`.
        let planned = |length: f64, edit: &dyn Fn(&mut AxcutDocument)| {
            let b = 1. + length;
            let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., b), ("gamma", b, b + 1.)]);
            // From the end, since a blank is several pieces.
            for (i, text) in [(2, "delta"), (1, ""), (0, "omega")] {
                retype(&mut doc, i, text);
            }
            edit(&mut doc);
            Plan::with_strategy(&doc, true, true).unwrap().into_document()
        };
        let ms = |r: &Range<f64>| ((r.start * 1000.).round() / 1000., (r.end * 1000.).round() / 1000.);
        let kept = |doc: &AxcutDocument| resting_pauses(doc).iter().map(|(_, r)| ms(r)).collect::<Vec<_>>();
        let hidden = |asset: &AxcutAsset| {
            asset.camera_track.as_ref().unwrap().excluded_camera.iter().map(ms).collect::<Vec<_>>()
        };
        let short = planned(3., &|_| {});
        assert_eq!(kept(&short), [(1., 4.)]);
        // Until the lip-sync exists, the camera is hidden there.
        assert_eq!(hidden(&short.assets[0]), [(1., 4.)]);
        assert_eq!(kept(&planned(6., &|_| {})), []);
        // What counts is the time that is seen.
        let fast = |doc: &mut AxcutDocument| {
            doc.timeline.speed_ranges = serde_json::from_value(serde_json::json!([
                {"id": "s", "startSec": 1.0, "endSec": 7.0, "speed": 2.0, "origin": "user", "reason": ""}
            ])).unwrap();
        };
        assert_eq!(kept(&planned(6., &fast)), [(1., 7.)]);
        // A camera the user removed stays away.
        let mut removed = short.clone();
        removed.assets[0].camera_track.as_mut().unwrap().exclude_camera(1.0..4.0);
        assert_eq!(kept(&removed), []);
        // The end of a clip, followed by one with a camera, then without, then by nothing.
        let ends = |next: Option<bool>| {
            let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., 3.)]);
            if let Some(camera) = next {
                let mut other = filmed(&[("delta", 0., 1.)]);
                (other.assets[0].id, other.timeline.clips[0].id) = ("b".into(), "second".into());
                other.timeline.clips[0].asset_id = "b".into();
                (other.timeline.clips[0].timeline_start_sec, other.timeline.clips[0].timeline_end_sec) = (3., 4.);
                other.transcripts[0].asset_id = "b".into();
                if !camera { other.assets[0].camera_track = None; }
                doc.assets.append(&mut other.assets);
                doc.timeline.clips.append(&mut other.timeline.clips);
                doc.transcripts.append(&mut other.transcripts);
            }
            retype(&mut doc, 1, "");
            retype(&mut doc, 0, "omega");
            // The next clip is left as it is: the strategy would give it a camera.
            let range = Sheet::new(&doc).pieces.iter().filter(|p| p.clip == 0).map(|p| p.range.clone())
                .reduce(|a, b| a.start..b.end).unwrap();
            let mut plan = Plan::new(&doc, None).unwrap();
            plan.choose(range, Some(Choice::Generate), Some(Choice::Generate)).unwrap();
            kept(&plan.into_document())
        };
        assert_eq!(ends(Some(true)), [(1., 3.)]);
        assert_eq!(ends(Some(false)), []);
        assert_eq!(ends(None), [(1., 3.)]);
        // An inserted clip that just got its camera: only its long pause loses it.
        let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., 2.)]);
        let id = insert_hold(&mut doc, "host", 1., 12.).unwrap();
        for (a, b) in [(0., 1.), (3., 4.), (10., 12.)] {
            write(&mut doc, &id, a..b, "mot", WordSource::Script, None).unwrap();
        }
        let hold = clip(&doc, &id).unwrap();
        let asset = doc.assets.iter_mut().find(|a| a.id == hold.asset_id).unwrap();
        asset.camera_track = Some(AxcutCameraTrack { visible: true, source_path: "sync.mp4".into(), ..Default::default() });
        assert_eq!(kept(&doc), [(1., 3.)]);
        hide_long_pauses(&mut doc, &id).unwrap();
        let hold = clip(&doc, &id).unwrap();
        let asset = doc.assets.iter().find(|a| a.id == hold.asset_id).unwrap();
        assert_eq!(hidden(asset), [(4., 10.)]);
        crate::document::validate_document(&doc).unwrap();
    }

    #[test]
    fn a_blank_keeps_its_media_until_the_batch_is_applied() {
        let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., 2.)]);
        retype(&mut doc, 1, "");
        assert_eq!(states(&doc), ["synced", "voiceGap"]);
        for on in [true, false] {
            let next = Plan::with_strategy(&doc, on, on).unwrap().into_document();
            assert_eq!(states(&next), ["synced", "synced"]);
            assert!(!next.timeline.mute_ranges.is_empty());
            assert!(requests(&next).iter().all(|r| !r.voice && !r.camera));
        }
        let silent = {
            let mut plan = Plan::new(&doc, None).unwrap();
            plan.choose(plan_range(&doc, 1), Some(Choice::Generate), None).unwrap();
            plan.into_document()
        };
        assert_eq!(states(&silent), ["synced", "cameraGap"]);
    }

    #[test]
    fn local_choices_lock_the_camera_and_survive_until_their_text_changes() {
        let mut doc = filmed(&[("alpha", 0., 1.), ("beta", 1., 2.), ("gamma", 2., 3.)]);
        retype(&mut doc, 1, "delta");
        let mut plan = Plan::with_strategy(&doc, true, true).unwrap();
        let (first, second) = (plan_range(&doc, 0), plan_range(&doc, 1));
        // A deliberate camera retake on a synced passage survives a strategy (P07).
        plan.choose(first.clone(), None, Some(Choice::Generate)).unwrap();
        plan.strategy(false, false).unwrap();
        assert_eq!(plan.choices(), [(Choice::Keep, Choice::Generate), (Choice::Remove, Choice::Remove), (Choice::Keep, Choice::Keep)]);
        assert_eq!(plan.chosen(first.start..second.end), (None, None));
        // Choosing one layer of a mixed selection leaves the other one open.
        plan.choose(first.start..second.end, Some(Choice::Generate), None).unwrap();
        assert_eq!(plan.chosen(first.start..second.end), (Some(Choice::Generate), None));
        plan.undo().unwrap();
        // Removing the voice always removes the camera (P16).
        plan.choose(second.clone(), None, Some(Choice::Generate)).unwrap();
        assert_eq!(plan.choices()[1], (Choice::Remove, Choice::Remove));
        plan.choose(second.clone(), Some(Choice::Keep), Some(Choice::Keep)).unwrap();
        assert_eq!(plan.choices()[1], (Choice::Keep, Choice::Keep));
        assert!(plan.undo().unwrap());
        assert_eq!(plan.choices()[1].0, Choice::Remove);
        // Only the passage that changed loses its choice (T10).
        retype(&mut doc, 1, "omega");
        plan.rebase(&doc).unwrap();
        assert_eq!(plan.choices()[0], (Choice::Keep, Choice::Generate));
        assert_eq!(plan.choices()[1], (Choice::Keep, Choice::Keep));
        // Nothing to do on a synced script (P12).
        let clean = filmed(&[("alpha", 0., 1.)]);
        assert!(Plan::with_strategy(&clean, true, true).unwrap().is_empty());
    }

    #[test]
    fn complete_voice_picks_up_typed_and_edited_words_on_recorded_clips() {
        let mut doc = make_narrated_doc(&[("clip_a", 6.0, &[("hola", 0.5, 1.0), ("mundo", 3.5, 4.0)])]);
        let tr = doc.transcripts.first_mut().unwrap();
        // Simulate a newly typed phrase in a silent gap (not from recording, clip has audio).
        tr.words.push(AxcutWord {
            id: "typed_1".into(),
            segment_id: tr.segments[0].id.clone(),
            start_sec: 1.5,
            end_sec: 2.5,
            text: "playa".into(),
            source: Some(WordSource::User),
            original_text: None,
            fragment_of: None,
            keep_voice: false,
            camera_requested: None,
        });
        // Simulate an edited/rewritten recorded word (original_text != text).
        tr.words[0].original_text = Some("original".into());
        tr.words[0].keep_voice = false;
        // Explicitly excluded word must remain skipped.
        tr.words[1].original_text = Some("original2".into());
        tr.words[1].keep_voice = true;
        tr.segments[0].word_ids = tr.words.iter().map(|w| w.id.clone()).collect();
        doc.timeline.clips[0].word_refs.push("typed_1".into());

        let sheet = Sheet::new(&doc);
        let typed_piece = sheet.pieces.iter().find(|p| p.word.as_deref() == Some("typed_1")).unwrap();
        assert!(!typed_piece.has_voice, "newly typed word on recorded clip must not claim has_voice");
        assert!(typed_piece.needs_voice(), "newly typed word must be eligible for + Voice");

        let edited_piece = sheet.pieces.iter().find(|p| p.word.as_deref() == Some("clip_a_w0")).unwrap();
        assert!(edited_piece.needs_voice(), "edited recorded word must be eligible for + Voice");

        let excluded_piece = sheet.pieces.iter().find(|p| p.word.as_deref() == Some("clip_a_w1")).unwrap();
        assert!(!excluded_piece.needs_voice(), "keep_voice=true must remain excluded");

        let mut editor = Editor::default();
        let mut session = Session::<()>::new(&mut doc, &mut editor, "en");
        session.apply(&sheet, Action::CompleteVoice).unwrap();
        assert!(session.changed, "+ Voice must queue eligible typed/edited words");
    }

    #[test]
    fn recorded_camera_does_not_hide_excluded_voice_retakes_from_reinclude() {
        let mut doc = make_narrated_doc(&[(
            "clip", 6.0,
            &[("bonjour", 0.0, 0.5), ("original", 1.0, 1.5), ("madame", 2.0, 2.5),
              ("correction", 3.0, 3.5), ("encore", 4.0, 4.5)],
        )]);
        doc.assets[0].camera_track = Some(AxcutCameraTrack {
            source_path: "webcam.mp4".into(),
            visible: true,
            ..Default::default()
        });
        let words = &mut doc.transcripts[0].words;
        for i in [0, 2, 4] {
            words[i].source = Some(WordSource::Retake);
            words[i].camera_requested = Some(false);
        }
        words[2].original_text = Some("monsieur".into());
        words[3].source = Some(WordSource::User);
        words[3].keep_voice = true;
        words[3].camera_requested = Some(false);
        let sheet = Sheet::new(&doc);
        assert_eq!(sheet.pieces.iter().filter(|p| p.skipped_camera()).count(), 3);
        assert!(!sheet.pieces.iter().any(|p| p.needs_camera()));
        let mut editor = Editor::default();
        let mut session = Session::<()>::new(&mut doc, &mut editor, "fr");
        session.apply(&sheet, Action::CompleteCamera).unwrap();
        assert!(!session.changed, "ordinary fill must respect explicit exclusions");
        session.apply(&sheet, Action::ReincludeCamera).unwrap();
        assert!(session.changed);
        let plan = requests(&doc);
        assert_eq!(plan.iter().filter(|r| r.voice && r.camera).count(), 3);
        assert!(plan.iter().all(|r| r.voice == r.camera));
        assert_eq!(doc.transcripts[0].words[1].camera_requested, None);
        assert_eq!(doc.transcripts[0].words[3].camera_requested, Some(false));
    }

    #[test]
    fn repeat_fill_names_the_exclusions_without_editing_them() {
        let sheet = Sheet {
            text: vec!['a'],
            pieces: vec![Piece {
                clip: 0,
                letters: 1,
                range: 0..1,
                time: 0.0..1.0,
                word: Some("word".into()),
                has_text: true,
                erased: None,
                emptied: None,
                edited: false,
                synth: false,
                take: None,
                generated: false,
                has_voice: false, audible: false, camera_follows: true,
                keep_voice: true,
                has_camera: false,
                camera: false,
                camera_opt_out: true,
            }],
            ..Default::default()
        };
        let mut doc = crate::document::create_empty_document("qa", "QA", "2026-01-01T00:00:00Z");
        let mut editor = Editor::default();
        for (locale, term) in [("en", "Excluded"), ("fr", "exclus")] {
            for action in [Action::CompleteVoice, Action::CompleteCamera] {
                let mut session = Session::<()>::new(&mut doc, &mut editor, locale);
                session.apply(&sheet, action).unwrap();
                assert!(!session.changed);
                assert!(session.narration.media_status.contains(term));
            }
        }
    }

    type WordSpec<'a> = (&'a str, f64, f64);
    #[test]
    fn review_preserves_neighbours_and_restores_original_tracks() {
        let mut doc = make_narrated_doc(&[("host", 4., &[("alpha",0.,1.),("beta",1.,2.),("gamma",2.,3.)])]);
        doc.assets[0].camera_track=Some(AxcutCameraTrack {visible:true,source_path:"camera.mp4".into(),..Default::default()});
        let original=doc.clone();
        let selection=Sheet::new(&doc).pieces.iter().find(|p|p.time.start==1.).unwrap().range.clone();
        let mut plan=Plan::new(&doc,None).unwrap();
        plan.choose(selection,Some(Choice::Remove),None).unwrap();
        doc=plan.into_document();
        let track=doc.assets[0].camera_track.as_ref().unwrap();
        assert!(track.camera_at(0.99).is_some());
        assert!(track.camera_at(1.).is_none());
        assert!(track.camera_at(2.).is_some());
        assert_eq!(doc.timeline.mute_ranges.len(),1);
        assert!(requests(&doc).iter().all(|r|!r.voice&&!r.camera));
        // The originals are part of the project, so they survive a reopening.
        doc=serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        review::restore(&mut doc).unwrap();
        let mut moved=doc.clone();
        moved.assets[0].original_path=format!("D:\\moved\\{}",moved.assets[0].original_path);
        moved.assets[0].camera_track.as_mut().unwrap().source_path="/moved/camera.mp4".into();
        review::restore(&mut moved).unwrap();
        assert_eq!(moved.assets[0].camera_track.as_ref().unwrap().source_path,"/moved/camera.mp4");
        assert!(doc.original_narration.take().is_some());
        assert_eq!(doc,original);
    }

    #[test]
    fn review_three_strategies_share_one_voice_camera_dependency() {
        let mut original=make_narrated_doc(&[("host",4.,&[("hello",0.,1.),("edited",1.,2.)])]);
        original.assets[0].camera_track=Some(AxcutCameraTrack {visible:true,source_path:"camera.mp4".into(),..Default::default()});
        original.transcripts[0].words[1].original_text=Some("old".into());
        for (voice,camera) in [(false,false),(false,true),(true,false),(true,true)] {
            let doc=Plan::with_strategy(&original,voice,camera).unwrap().into_document();
            let requests=requests(&doc);
            let r=requests.iter().find(|r|r.text.contains("edited")).unwrap();
            assert_eq!((r.voice,r.camera),(voice,voice&&camera));
            let track=doc.assets[0].camera_track.as_ref().unwrap();
            assert!(track.camera_at(0.5).is_some());
            assert_eq!(track.camera_at(1.5).is_some(),voice&&camera);
            assert_eq!(doc.timeline.mute_ranges.is_empty(),voice);
        }
    }

    #[test]
    fn a_recorded_voice_fills_free_time_then_goes_on_in_a_clip() {
        use super::recording::{target, Heard, Place};
        let original = make_narrated_doc(&[("one", 6., &[("hello", 0., 1.)]), ("two", 4., &[("end", 3., 4.)])]);
        let heard = |text: &str, start: f64| Heard { text: text.into(), start, end: start + 0.4 };
        let wav = Path::new("take.wav");
        let words = |doc: &AxcutDocument| {
            let sheet = Sheet::new(doc);
            sheet
                .pieces
                .iter()
                .filter(|p| !p.gap())
                .map(|p| (sheet.slice(p.range.clone()).trim().to_owned(), (p.time.start * 10.).round() / 10.))
                .collect::<Vec<_>>()
        };
        let mut history = crate::commands::CommandHistory::default();
        let mut editor = Editor::<Option<()>>::default();

        // 1. In a silence the voice uses the free time, then continues on a still frame.
        let mut doc = original.clone();
        let t = target(&doc, &editor, 2.5).unwrap();
        assert_eq!((t.at, t.room, &t.place), (2.5, 3.5, &Place::Over));
        assert_eq!((t.playhead(1.), t.playhead(9.)), (3.5, 6.));
        let mut s = Session::new(&mut doc, &mut editor, "en");
        s.history = Some(&mut history);
        s.record_voice(&t, 5., &[heard("my", 0.5), heard("voice", 3.8)], wav).unwrap();
        assert_eq!(
            words(&doc),
            [("hello".into(), 0.), ("my".into(), 3.), ("voice".into(), 6.3), ("end".into(), 10.5)]
        );
        assert_eq!(doc.timeline.clips.len(), 3);
        let offsets: Vec<_> = doc.audio_tracks.iter().map(|t| (t.start_ms.round(), t.offset_ms)).collect();
        assert!(offsets.contains(&(2500., 0)) && offsets.contains(&(6000., 3500)), "{offsets:?}");
        crate::document::validate_document(&doc).unwrap();
        assert!(requests(&doc).iter().all(|r| !r.voice));
        history.undo(&mut doc).unwrap();
        assert_eq!(doc, original);

        // 2. In front of a word there is no free time: the voice gets its own clip.
        editor.blur();
        let s0 = Sheet::new(&doc);
        let end_piece = s0.pieces.iter().find(|p| s0.slice(p.range.clone()) == "end").unwrap();
        editor.place(&s0, end_piece.range.start, false);
        let t = target(&doc, &editor, 9.).unwrap();
        assert_eq!((t.at, &t.place), (9., &Place::Insert));
        Session::new(&mut doc, &mut editor, "en")
            .record_voice(&t, 1., &[heard("done", 0.1)], wav)
            .unwrap();
        assert_eq!(words(&doc), [("hello".into(), 0.), ("done".into(), 9.1), ("end".into(), 10.)]);
        doc = original.clone();

        // 3. A selection is replaced, however short the voice.
        let s0 = Sheet::new(&doc);
        editor.place(&s0, s0.pieces[0].range.start, false);
        editor.caret = s0.pieces[0].range.end;
        let t = target(&doc, &editor, 0.).unwrap();
        assert_eq!((t.at, t.replaces, t.room, &t.place), (0., 1., 6., &Place::Over));
        Session::new(&mut doc, &mut editor, "en")
            .record_voice(&t, 0.6, &[heard("hi", 0.1)], wav)
            .unwrap();
        assert_eq!(words(&doc), [("hi".into(), 0.1), ("end".into(), 9.)]);
        doc = original.clone();

        // 4. At the very end of the timeline the voice gets a clip after it.
        editor.blur();
        assert_eq!(target(&doc, &editor, 10.0).unwrap().place, Place::Insert);

        // 5. Insert mode (Right-click -> Insert clip) skips the free time,
        //    shifts later music, and a take alone in that hold gives it its length.
        doc.audio_tracks = serde_json::from_value(serde_json::json!([
            {"id": "m", "assetId": "a", "kind": "music", "startMs": 9500.0, "endMs": 9900.0,
             "sourceStartSec": 0.0, "sourceEndSec": 0.4, "durationSec": 0.4},
        ]))
        .unwrap();
        let music = |d: &AxcutDocument| d.audio_tracks.iter().find(|t| t.id == "m").unwrap().start_ms;
        let s0 = Sheet::new(&doc);
        let end_piece = s0.pieces.iter().find(|p| s0.slice(p.range.clone()) == "end").unwrap();
        editor.place(&s0, end_piece.range.start, false);
        editor.switch(Mode::Insert);
        let t = target(&doc, &editor, 9.5).unwrap();
        assert_eq!((t.at, &t.place), (9., &Place::Insert));
        assert_eq!(t.playhead(1.), 9.);
        Session::new(&mut doc, &mut editor, "en").record_voice(&t, 2., &[heard("new", 0.2)], wav).unwrap();
        assert_eq!(editor.mode, Mode::Overtype);
        assert_eq!(words(&doc), [("hello".into(), 0.), ("new".into(), 9.2), ("end".into(), 11.)]);
        assert_eq!(music(&doc), 11500.);
        editor.blur();
        let t = target(&doc, &editor, 9.5).unwrap();
        assert!(matches!(t.place, Place::Hold(_)));
        // 6. Inside that clip, a take acts as typing does: "new" (9.2 to 11) stays.
        //    In front of it, the voice fills the free time, then the clip grows.
        let inserted = doc.clone();
        let mut t = t;
        (t.at, t.room) = (9., 0.2);
        Session::new(&mut doc, &mut editor, "en")
            .record_voice(&t, 1., &[heard("so", 0.1)], Path::new("again.wav"))
            .unwrap();
        assert_eq!(
            words(&doc),
            [("hello".into(), 0.), ("so".into(), 9.1), ("new".into(), 10.), ("end".into(), 11.8)]
        );
        assert_eq!(music(&doc), 12300.);
        let mut takes: Vec<_> = doc.audio_tracks.iter().filter(|t| t.id != "m")
            .map(|t| (t.start_ms.round(), t.end_ms.round(), t.offset_ms)).collect();
        takes.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(takes, [(9000., 10000., 0), (10000., 11800., 200)]);
        crate::document::validate_document(&doc).unwrap();
        // A selection is replaced, and the clip takes the length that is left.
        doc = inserted;
        let s0 = Sheet::new(&doc);
        let new = s0.pieces.iter().find(|p| s0.slice(p.range.clone()) == "new").unwrap();
        editor.place(&s0, new.range.start, false);
        editor.caret = new.range.end;
        let t = target(&doc, &editor, 9.2).unwrap();
        Session::new(&mut doc, &mut editor, "en")
            .record_voice(&t, 1., &[heard("newer", 0.)], Path::new("again.wav"))
            .unwrap();
        assert_eq!(words(&doc), [("hello".into(), 0.), ("newer".into(), 9.), ("end".into(), 10.)]);
        crate::document::validate_document(&doc).unwrap();
        crate::narration::review::restore(&mut doc).unwrap();
        assert_eq!(music(&doc), 9500.);
    }

    type ClipSpec<'a> = (&'a str, f64, &'a [WordSpec<'a>]);

    fn make_narrated_doc(clips_spec: &[ClipSpec<'_>]) -> AxcutDocument {
        let mut doc = crate::document::create_empty_document("ovt", "Overtype", "2026-01-01T00:00:00Z");
        let mut t_cursor = 0.0;
        for (idx, (clip_id, dur, words_spec)) in clips_spec.iter().enumerate() {
            let asset_id = format!("asset_{idx}");
            doc.assets.push(AxcutAsset {
                id: asset_id.clone(),
                kind: AssetKind::Video,
                label: asset_id.clone(),
                original_path: format!("/tmp/{asset_id}.mp4"),
                proxy_path: None,
                waveform_path: None,
                duration_sec: Some(*dur),
                size_bytes: None,
                video: Some(AxcutAssetVideo {
                    codec: "h264".into(),
                    width: 1920,
                    height: 1080,
                    fps: 30.0,
                }),
                audio: Some(AxcutAssetAudio {
                    codec: "aac".into(),
                    sample_rate: 48_000,
                    channels: 2,
                }),
                transcription_failure: None,
                camera_track: None,
            });
            let mut words = Vec::new();
            let mut segments = Vec::new();
            let mut word_refs = Vec::new();
            for (wi, (text, ws, we)) in words_spec.iter().enumerate() {
                let wid = format!("{clip_id}_w{wi}");
                let sid = format!("{clip_id}_s{wi}");
                word_refs.push(wid.clone());
                words.push(AxcutWord {
                    id: wid.clone(),
                    segment_id: sid.clone(),
                    start_sec: *ws,
                    end_sec: *we,
                    text: (*text).to_string(),
                    original_text: None,
                    source: Some(WordSource::Asr),
                    camera_requested: None,
                    keep_voice: false,
                    fragment_of: None,
                });
                segments.push(AxcutTranscriptSegment {
                    id: sid,
                    kind: TranscriptSegmentKind::Speech,
                    start_sec: *ws,
                    end_sec: *we,
                    text: (*text).to_string(),
                    word_ids: vec![wid],
                });
            }
            let tr = AxcutTranscript {
                asset_id: asset_id.clone(),
                language: "en".into(),
                source_dsl_path: None,
                source_json_path: None,
                segments,
                words,
            };
            doc.transcripts.push(tr.clone());
            if idx == 0 {
                doc.project.primary_asset_id = Some(asset_id.clone());
                doc.transcript = Some(tr);
            }
            doc.timeline.clips.push(AxcutClip {
                id: (*clip_id).to_string(),
                asset_id,
                source_start_sec: 0.0,
                source_end_sec: Some(*dur),
                timeline_start_sec: t_cursor,
                timeline_end_sec: t_cursor + *dur,
                word_refs,
                origin: RegionOrigin::User,
                reason: String::new(),
                crop_region: None,
                rotation: None,
                inserted_speech: None,
                sound: None,
            });
            t_cursor += *dur;
        }
        doc
    }

    #[test]
    fn overtype_char_by_char_across_multiple_words_never_shifts_following_words_right() {
        // Each initial ASR word sits in its own segment_id to exercise the old
        // Bug A failure mode where crossing word 1 -> word 2 broke and shifted right.
        let mut doc = make_narrated_doc(&[(
            "clip_1",
            3.0,
            &[
                ("Hello", 0.0, 1.0),
                ("world", 1.0, 2.0),
                ("today", 2.0, 3.0),
            ],
        )]);
        let mut editor = Editor::<Option<()>>::default();
        let initial_sheet = Sheet::new(&doc);
        let initial_len = initial_sheet.text.len();
        assert_eq!(
            initial_sheet.text.iter().collect::<String>(),
            "Hello world today"
        );
        editor.place(&initial_sheet, 0, false);
        editor.switch(Mode::Overtype);

        // Type "Greetings " (10 chars) one character at a time: overwrites "Hello worl"
        // while keeping "d today" anchored at the exact same offsets (never shifted right).
        for ch in "Greetings ".chars() {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session.narration_type(&ch.to_string()).unwrap();
        }

        let after = Sheet::new(&doc);
        let text: String = after.text.iter().collect();
        assert_eq!(text.chars().count(), initial_len);
        assert_eq!(text, "Greetings d today");
        assert_eq!(editor.mode, Mode::Overtype);
        assert_eq!(doc.timeline.clips.len(), 1);
        // Overwritten words are marked User so plain typing never queues paid TTS
        // while shortage() still tracks them (until user explicitly toggles Voice/Retake).
        let clip_asset = &doc.timeline.clips[0].asset_id;
        let tr = doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == *clip_asset)
            .unwrap();
        let greetings = tr.words.iter().find(|w| w.text == "Greetings").unwrap();
        assert_eq!(greetings.source, Some(WordSource::User));
        // Untouched word "today" remains Asr and at its original timing.
        let today = tr.words.iter().find(|w| w.text == "today").unwrap();
        assert_eq!(today.source, Some(WordSource::Asr));
        assert!((today.start_sec - 2.0).abs() < 1e-6);
        assert!((today.end_sec - 3.0).abs() < 1e-6);
    }

    #[test]
    fn script_keeps_silence_when_explicitly_requested_before_first_generation() {
        let mut doc = make_narrated_doc(&[("host", 2., &[("alpha",0.,1.)])]);
        let mut editor = Editor::<Option<()>>::default();
        editor.place(&Sheet::new(&doc),0,false);
        editor.switch(Mode::Insert);
        Session::new(&mut doc,&mut editor,"fr").write_script("Test").unwrap();
        let sheet=Sheet::new(&doc);
        let target = sheet.pieces.iter().find(|p| sheet.slice(p.range.clone())=="Test").unwrap();
        assert!(!target.synth);
        editor.place(&sheet,target.range.start,false);
        editor.caret=target.range.end;
        Session::new(&mut doc,&mut editor,"fr").set_media(&sheet,Some(false),Some(false)).unwrap();
        let sheet=Sheet::new(&doc);
        let first = sheet.pieces.iter().find(|p| sheet.slice(p.range.clone())=="Test").unwrap();
        assert!(first.skipped_voice() && first.skipped_camera());
    }

    #[test]
    fn a_clip_inserted_beside_a_word_never_joins_it() {
        let mut doc = make_narrated_doc(&[("host", 3., &[("alpha",0.,1.),("bravo",1.,2.)])]);
        let mut editor = Editor::<Option<()>>::default();
        editor.place(&Sheet::new(&doc),0,false);
        editor.caret=5;
        editor.anchor=5;
        for word in ["Salut", "encore"] {
            editor.switch(Mode::Insert);
            Session::new(&mut doc,&mut editor,"fr").write_script(word).unwrap();
        }
        assert!(Sheet::new(&doc).writing_text().starts_with("alpha Salut encore bravo"), "{}", Sheet::new(&doc).writing_text());
    }

    #[test]
    fn one_cut_keeps_all_words_across_occurrences_without_editable_offsets() {
        let mut doc=make_narrated_doc(&[("a",1.,&[("bonjour",0.,1.)]),("b",1.,&[("monde",0.,1.)])]);
        let mut editor=Editor::<Option<()>>::default();
        let sheet=Sheet::new(&doc);
        editor.place(&sheet,0,false);
        editor.caret=sheet.text.len();
        Session::new(&mut doc,&mut editor,"fr").narration_erase(true,true).unwrap();
        let sheet=Sheet::new(&doc);
        assert!(sheet.pieces.is_empty());
        assert_eq!(sheet.cuts.len(),1);
        assert_eq!(sheet.cut_text(0),"bonjour monde");
    }

    #[test]
    fn script_crosses_a_cut_without_editing_neighbours() {
        let mut doc = make_narrated_doc(&[("host", 3., &[("alpha",0.,1.),("beta",1.,2.),("gamma",2.,3.)])]);
        let mut editor = Editor::<Option<()>>::default();
        let s = Sheet::new(&doc);
        editor.place(&s, s.pieces[1].range.start,false);
        editor.caret = s.pieces[1].range.end;
        Session::new(&mut doc,&mut editor,"fr").narration_erase(true,true).unwrap();
        let original = doc.clone();
        let s = Sheet::new(&doc);
        assert_eq!(s.cut_text(0),"beta");
        editor.place(&s,s.pieces[1].range.start,false);
        Session::new(&mut doc,&mut editor,"fr").erase_script(true).unwrap();
        assert_eq!(doc,original);
        assert_eq!(editor.caret,s.pieces[0].range.end);
    }

    /// Type or erase one key at a time, as a person does. `<` is Backspace.
    fn keys(doc: &mut AxcutDocument, editor: &mut Editor<Option<()>>, sec: &mut f64, keys: &str) {
        for ch in keys.chars() {
            let mut s = Session::new(doc, editor, "fr");
            s.timeline_sec = *sec;
            if ch == '<' {
                s.erase_script(true).unwrap();
            } else {
                s.write_script(&ch.to_string()).unwrap();
            }
            *sec = s.timeline_sec;
            crate::document::validate_document(doc).unwrap();
        }
    }

    fn said(doc: &AxcutDocument) -> Vec<(usize, String, i64, i64)> {
        let s = Sheet::new(doc);
        s.pieces
            .iter()
            .filter(|p| !p.gap())
            .map(|p| {
                let ms = |t: f64| (t * 1000.).round() as i64;
                (p.clip, s.slice(p.range.clone()), ms(p.time.start), ms(p.time.end))
            })
            .collect()
    }

    fn typed(words: &[WordSpec<'_>], length: f64, after: &str, input: &str) -> (AxcutDocument, usize) {
        let mut doc = make_narrated_doc(&[("host", length, words)]);
        let mut editor = Editor::<Option<()>>::default();
        let s = Sheet::new(&doc);
        let at = s.writing_text().find(after).unwrap() + after.chars().count();
        let mut sec = editor.place(&s, at, false);
        keys(&mut doc, &mut editor, &mut sec, input);
        (doc, editor.caret)
    }

    #[test]
    fn a_deleted_letter_leaves_its_time_and_typing_it_again_changes_nothing() {
        let words: &[WordSpec<'_>] = &[("chocolat,", 0., 0.8), ("tout", 0.8, 1.2)];
        let (doc, _) = typed(words, 1.2, "chocolat", "<");
        assert_eq!(said(&doc), [(0, "chocola,".into(), 0, 700), (0, "tout".into(), 800, 1200)]);
        let s = Sheet::new(&doc);
        assert!(s.pieces.iter().any(|p| p.gap() && (p.time.start - 0.7).abs() < 1e-6), "the void is visible");
        let (doc, caret) = typed(words, 1.2, "chocolat", "<t");
        assert_eq!(said(&doc), [(0, "chocolat,".into(), 0, 800), (0, "tout".into(), 800, 1200)]);
        assert_eq!((caret, doc.timeline.clips.len()), (8, 1));
        // The head of a word too, without splitting it in two.
        let (doc, _) = typed(&[("bonjour", 0., 0.7), ("tout", 0.7, 1.1)], 1.1, "b", "<B");
        assert_eq!(said(&doc), [(0, "Bonjour".into(), 0, 700), (0, "tout".into(), 700, 1100)]);
    }

    /// Whatever the word, its pace and its neighbours.
    fn retype_every_word(doc: &AxcutDocument) {
        let sheet = Sheet::new(doc);
        let state = |doc: &AxcutDocument| {
            let sheet = Sheet::new(doc);
            let voices: Vec<_> = sheet.pieces.iter().map(|p| (p.edited, p.has_voice, p.audible, p.erased.is_some())).collect();
            (said(doc), doc.timeline.clips.len(), sheet.writing_text(), voices, doc.timeline.erased_narration.len())
        };
        for piece in sheet.pieces.iter().filter(|p| !p.gap()) {
            for end in piece.range.start + 1..=piece.range.end {
                for count in 1..=end - piece.range.start {
                    let (mut doc, before) = (doc.clone(), state(doc));
                    let mut editor = Editor::<Option<()>>::default();
                    let mut sec = editor.place(&sheet, end, false);
                    let gone: String = sheet.text[end - count..end].iter().collect();
                    keys(&mut doc, &mut editor, &mut sec, &("<".repeat(count) + &gone));
                    assert_eq!(state(&doc), before, "{gone:?} retyped in {:?}", sheet.slice(piece.range.clone()));
                }
            }
        }
    }

    #[test]
    fn typing_removed_letters_again_gives_the_recording_back() {
        // Real words, from very fast to very slow, touching or not.
        retype_every_word(&make_narrated_doc(&[(
            "host",
            6.,
            &[
                ("voit", 0.55, 0.77),
                ("comment", 0.77, 1.09),
                ("on", 1.09, 1.19),
                ("s'il", 1.36, 1.56),
                ("y", 1.56, 1.58),
                ("a", 1.58, 1.6),
                ("l'enregistrement.", 1.6, 2.38),
                ("Donc", 4.5, 5.69),
            ],
        )]));
        // Any project: RETYPE=project.openscreen cargo test typing_removed
        if let Ok(path) = std::env::var("RETYPE") {
            retype_every_word(&serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
        }
        // Only text beyond the word needs a clip.
        let fast: &[WordSpec<'_>] = &[("comment", 0., 0.32), ("on", 0.32, 0.42)];
        let (doc, _) = typed(fast, 0.42, "comment", "s");
        assert_eq!(said(&doc)[0], (0, "comments".into(), 0, 320));
        let (doc, _) = typed(fast, 0.42, "comment", " donc");
        assert_eq!((said(&doc)[0].clone(), doc.timeline.clips.len()), ((0, "comment".into(), 0, 320), 3));
    }

    #[test]
    fn a_pause_inside_a_recorded_word_becomes_free_time() {
        let words: &[WordSpec<'_>] = &[("fin.", 0., 1.1), ("Donc", 1.1, 3.6), ("après", 3.6, 4.)];
        let mut doc = make_narrated_doc(&[("host", 4., words)]);
        for w in &mut doc.transcripts[0].words {
            w.source = Some(WordSource::Asr);
        }
        // Edited before its silences were known, so its originals still cover them.
        let mut history = crate::commands::CommandHistory::new(10);
        let mut old = doc.clone();
        old.original_narration = serde_json::to_string(&doc).ok().map(Into::into);
        history.push_snapshot("edit", old.clone());
        let path = doc.assets.iter().find(|a| a.id == doc.timeline.clips[0].asset_id).unwrap();
        doc.voice_spans = [(path.effective_audio_source_path().to_owned(), vec![(0., 1.16), (3.3, 4.)])].into();
        old.voice_spans.clone_from(&doc.voice_spans);
        assert!(crate::stt::follow_voice(&mut doc));
        assert!(!crate::stt::follow_voice(&mut doc), "nothing left to do");
        let donc = (0, "Donc".to_owned(), 3300, 3600);
        assert_eq!(said(&doc)[..2], [(0, "fin.".into(), 0, 1160), donc.clone()]);
        // Nothing brings the pause back into the word.
        review::restore(&mut old).unwrap();
        assert_eq!(said(&old)[1], donc);
        let mut undone = doc.clone();
        history.undo(&mut undone).unwrap();
        assert_eq!(said(&undone)[1], donc);
        let reopened: AxcutDocument = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(reopened, doc);
        // Before the full stop, a word uses the pause behind it too.
        let (mut end, mut editor) = (doc.clone(), Editor::<Option<()>>::default());
        let mut sec = editor.place(&Sheet::new(&end), 3, false);
        keys(&mut end, &mut editor, &mut sec, " bonjour");
        assert!(Sheet::new(&end).writing_text().starts_with("fin bonjour."), "{}", Sheet::new(&end).writing_text());
        assert_eq!((end.timeline.clips.len(), said(&end)[2].clone()), (1, donc));
        // Typing there fills the pause. It opens no clip.
        let mut editor = Editor::<Option<()>>::default();
        let mut sec = editor.place(&Sheet::new(&doc), 4, false);
        keys(&mut doc, &mut editor, &mut sec, " voici la suite");
        assert_eq!((doc.timeline.clips.len(), said(&doc).len()), (1, 6));
        assert_eq!(said(&doc)[4], (0, "Donc".into(), 3300, 3600));
    }

    #[test]
    fn a_silence_is_selected_and_crossed_as_a_whole() {
        let doc = make_narrated_doc(&[("host", 6., &[("alpha", 0., 1.), ("bravo", 3.4, 4.)])]);
        let s = Sheet::new(&doc);
        let (gap, bravo) = (s.unit(20), s.pieces.iter().find(|p| s.slice(p.range.clone()) == "bravo").unwrap().range.clone());
        assert_eq!((gap.start, bravo.start - gap.end), (6, 0));
        assert_eq!((s.unit(gap.start), s.unit(gap.end - 1), s.unit(2)), (gap.clone(), gap.clone(), 0..5));
        assert_eq!([s.jump(2, false), s.jump(gap.start, false), s.jump(gap.start + 9, false)], [gap.start, bravo.start, bravo.start]);
        assert_eq!([s.jump(bravo.start + 2, true), s.jump(bravo.start, true), s.jump(gap.start, true)], [bravo.start, gap.start, 0]);
        assert_eq!((s.jump(bravo.end + 1, false), s.jump(0, true)), (s.text.len(), 0));
        assert_eq!(s.copied(0..s.text.len()), "alpha\nbravo");
    }

    #[test]
    fn restore_succeeds_after_split_insertion_and_remove_voice_camera() {
        let mut doc = make_narrated_doc(&[("host", 6., &[("alpha", 0., 1.), ("bravo", 1.2, 2.2)])]);
        doc.assets[0].camera_track = Some(
            serde_json::from_value(serde_json::json!({
                "sourcePath": "/tmp/host-cam.mp4",
                "width": 1280,
                "height": 720
            }))
            .unwrap(),
        );
        let original_clips = doc.timeline.clips.clone();
        let original_text = Sheet::new(&doc).writing_text();
        let mut editor = Editor::<Option<()>>::default();
        let mut sec = editor.place(&Sheet::new(&doc), 5, false);
        // Insertion inside a single clip splits it into 2 clips sharing asset_0 + a synth hold.
        keys(&mut doc, &mut editor, &mut sec, " extra long inserted words here");
        assert!(doc.timeline.clips.len() >= 3);
        let full_len = Sheet::new(&doc).text.len();
        let mut plan = review::Plan::with_strategy(&doc, false, false).unwrap();
        plan.choose(0..full_len, Some(review::Choice::Remove), Some(review::Choice::Remove))
            .unwrap();
        let applied = plan.into_document();
        // Removing camera on a split clip isolates its asset under a new derived ID.
        assert!(applied.timeline.clips.iter().any(|c| {
            !c.is_synth_speech() && !original_clips.iter().any(|o| o.asset_id == c.asset_id)
        }));
        let mut restored = applied;
        review::restore(&mut restored).unwrap();
        assert_eq!(restored.timeline.clips.len(), original_clips.len());
        assert_eq!(Sheet::new(&restored).writing_text(), original_text);
        assert!(restored.assets[0]
            .camera_track
            .as_ref()
            .unwrap()
            .excluded_camera
            .is_empty());
    }

    #[test]
    fn restore_succeeds_after_duplicated_clip_isolation_and_rejects_new_footage() {
        let mut doc = make_narrated_doc(&[("host", 4., &[("one", 0., 1.), ("two", 1.1, 2.1)])]);
        let mut dup = doc.timeline.clips[0].clone();
        dup.id = "clip_dup".into();
        dup.timeline_start_sec = 4.0;
        dup.timeline_end_sec = 8.0;
        doc.timeline.clips.push(dup);
        let original_count = doc.timeline.clips.len();

        let mut editor = Editor::<Option<()>>::default();
        let mut sec = editor.place(&Sheet::new(&doc), 3, false);
        keys(&mut doc, &mut editor, &mut sec, " edited");
        assert!(doc.timeline.clips[0].asset_id != doc.timeline.clips[1].asset_id);

        let mut ok_doc = doc.clone();
        review::restore(&mut ok_doc).unwrap();
        assert_eq!(ok_doc.timeline.clips.len(), original_count);

        // Adding genuinely new footage from another file must still be rejected.
        let mut extra_asset = doc.assets[0].clone();
        extra_asset.id = "asset_extra".into();
        extra_asset.original_path = "/tmp/other_broll.mp4".into();
        doc.assets.push(extra_asset);
        let mut extra_clip = doc.timeline.clips[0].clone();
        extra_clip.id = "clip_extra".into();
        extra_clip.asset_id = "asset_extra".into();
        extra_clip.timeline_start_sec = 9.0;
        extra_clip.timeline_end_sec = 11.0;
        doc.timeline.clips.push(extra_clip);
        let err = review::restore(&mut doc).unwrap_err();
        assert!(err.to_string().contains("New footage added"), "{err:#}");
    }

    #[test]
    fn a_transcription_is_offered_once() {
        let offered = |doc: &AxcutDocument| Sheet::new(doc).untranscribed(doc).is_some();
        let edit = |doc: &mut AxcutDocument, op: serde_json::Value| {
            crate::narration::edit(doc, serde_json::from_value(op).unwrap()).unwrap();
        };
        let erase = |doc: &mut AxcutDocument| {
            let end = Sheet::new(doc).text.len();
            edit(doc, serde_json::json!({ "op": "erase", "target": { "start": 0, "end": end } }));
            assert!(Sheet::new(doc).pieces.iter().all(|p| p.gap()));
            // As the project reopens.
            *doc = serde_json::from_str(&serde_json::to_string(doc).unwrap()).unwrap();
        };
        for language in ["fr", "auto"] {
            let mut doc = make_narrated_doc(&[("host", 4., &[("Bonjour", 0., 1.), ("Marie", 2., 3.)])]);
            doc.transcripts[0].language = language.into();
            for w in &mut doc.transcripts[0].words {
                w.source = Some(WordSource::Asr);
            }
            assert!(!offered(&doc));
            erase(&mut doc);
            assert!(!offered(&doc), "{language}: the text was erased on purpose");
        }
        // Text typed over a recording nobody transcribed does not count.
        let mut doc = make_narrated_doc(&[("host", 4., &[])]);
        (doc.transcript, doc.transcripts) = (None, vec![]);
        assert!(offered(&doc));
        edit(&mut doc, serde_json::json!({ "op": "write", "target": { "start": 0, "end": 0 }, "mode": "overtype", "text": "essai" }));
        assert!(!offered(&doc));
        erase(&mut doc);
        assert!(offered(&doc));
    }

    #[test]
    fn an_erased_passage_leaves_neither_voice_nor_camera_behind() {
        // The recognition starts the first word late, and leaves holes between the others.
        let words: &[WordSpec<'_>] = &[
            ("Avant", 0., 1.), ("Salut", 2.8, 3.), ("voilà", 3.1, 3.5), ("Donc", 5., 5.6), ("fin", 5.7, 6.), ("après", 8., 9.),
        ];
        let voice = [(0., 1.), (2.3, 3.62), (5., 6.), (8., 9.)];
        let mut doc = make_narrated_doc(&[("host", 9., words)]);
        for w in &mut doc.transcripts[0].words {
            w.source = Some(WordSource::Asr);
        }
        let id = doc.timeline.clips[0].asset_id.clone();
        let asset = doc.assets.iter_mut().find(|a| a.id == id).unwrap();
        asset.camera_track = Some(crate::document::AxcutCameraTrack {
            source_path: "face.mp4".into(), visible: true, ..Default::default()
        });
        doc.voice_spans = [(asset.effective_audio_source_path().to_owned(), voice.to_vec())].into();
        assert!(crate::stt::follow_voice(&mut doc));
        assert!(!crate::stt::follow_voice(&mut doc), "nothing left to do");
        // Erases the words from one to another, applies, and lists what is left every 10 ms.
        let left = |from: &str, to: &str| {
            let mut doc = doc.clone();
            let sheet = Sheet::new(&doc);
            let find = |s: &str| sheet.pieces.iter().find(|p| sheet.slice(p.range.clone()) == s).unwrap().range.clone();
            crate::narration::edit(&mut doc, serde_json::from_value(serde_json::json!({
                "op": "erase", "target": { "start": find(from).start, "end": find(to).end } })).unwrap()).unwrap();
            let doc = review::Plan::with_strategy(&doc, true, true).unwrap().into_document();
            assert!(!review::Plan::with_strategy(&doc, true, true).unwrap().needs_generation());
            let camera = doc.assets.iter().find(|a| a.id == doc.timeline.clips[0].asset_id).unwrap().camera_track.clone().unwrap();
            let muted = |t: f64| doc.timeline.mute_ranges.iter().any(|m| m.start_sec <= t && t < m.end_sec);
            let times: Vec<_> = (0..900).map(|i| i as f64 / 100. + 0.005).collect();
            let heard: Vec<_> = times.iter().filter(|t| voice.iter().any(|v| v.0 <= **t && **t < v.1) && !muted(**t)).copied().collect();
            let seen: Vec<_> = times.iter().filter(|t| camera.camera_at(**t).is_some()).copied().collect();
            (heard, seen)
        };
        let (heard, seen) = left("Salut", "fin");
        assert!(heard.iter().chain(&seen).all(|t| *t < 1. || *t > 8.), "{heard:?} {seen:?}");
        assert_eq!((heard.len(), seen.len()), (200, 200), "the kept words stay whole");
        // The rest of a replaced text is shorter than a pause: the picture goes on after it.
        let mut face = crate::document::AxcutCameraTrack { source_path: "face.mp4".into(), visible: true, ..Default::default() };
        face.recorded_source_path = Some("face.mp4".into());
        face.exclude_camera(4.0..4.43);
        let passage = crate::camera::CameraPassage { span: 4.0..4.38, path: "new.mp4".into(), offset_ms: 0, voice: None };
        face.apply_camera_passages(0.0..9., vec![passage], 640, 480);
        assert_eq!([4.37, 4.4, 4.44].map(|t| face.camera_at(t).map(|c| c.path)), [Some("new.mp4"), Some("face.mp4"), Some("face.mp4")]);
        // Only what was erased goes with its silence.
        assert_eq!(left("Salut", "Salut").1.len(), 900 - 210);
    }

    #[test]
    fn typing_never_removes_the_next_text_and_opens_a_clip_without_free_time() {
        // A spelling correction fits in the time of its word.
        let words: &[WordSpec<'_>] = &[("chocolat", 0., 0.8), ("tout", 0.8, 1.2)];
        let (doc, _) = typed(words, 1.2, "chocolat", "ine");
        assert_eq!(said(&doc), [(0, "chocolatine".into(), 0, 800), (0, "tout".into(), 800, 1200)]);
        // A new word between two touching words has no time of its own.
        let (doc, caret) = typed(words, 1.2, "chocolat", " noir et");
        assert_eq!(Sheet::new(&doc).writing_text(), "chocolat noir et tout");
        assert_eq!((doc.timeline.clips.len(), caret), (3, 16));
        assert_eq!(said(&doc)[0], (0, "chocolat".into(), 0, 800));
        assert_eq!(said(&doc).last().unwrap(), &(2, "tout".into(), 1600, 2000));
        // Emptying that clip removes it, and the recording is whole again.
        let (doc, _) = typed(words, 1.2, "chocolat", " noir<<<<");
        assert_eq!((doc.timeline.clips.len(), Sheet::new(&doc).writing_text()), (1, "chocolat tout".into()));
        // At the end of the last clip, the text goes on in a clip after it.
        let (doc, _) = typed(words, 1.2, "tout", " va");
        assert_eq!(Sheet::new(&doc).writing_text().trim_end(), "chocolat tout  va");
        assert_eq!(doc.timeline.clips.len(), 2);
    }

    #[test]
    fn typing_fills_a_deleted_word_then_a_clip() {
        let words: &[WordSpec<'_>] = &[("un", 0., 0.2), ("bon", 0.2, 0.6), ("tout", 0.6, 1.)];
        let (doc, _) = typed(words, 1., "bon", "<<<beau");
        assert_eq!(said(&doc)[1..], [(0, "beau".into(), 200, 600), (0, "tout".into(), 600, 1000)]);
        assert_eq!(doc.timeline.clips.len(), 1);
        // Erased voice shows as a coming silence, a flat guide, until something takes its place.
        let (gone, _) = typed(words, 1., "bon", "<<<");
        let guide = speech_preview(&gone);
        assert_eq!(guide.len(), 1, "{guide:?}");
        assert!(guide[0].levels.iter().all(|v| *v == 0.) && (guide[0].start_sec - 0.2).abs() < 0.01, "{guide:?}");
        // The same word again is the recording again, whatever its pace.
        let (again, _) = typed(words, 1., "bon", "<<<bon");
        assert!(speech_preview(&again).is_empty());
        // Every letter of a silence is a place for the caret, and text starts right there.
        let words2: &[WordSpec<'_>] = &[("bon", 0., 0.4), ("tout", 2.4, 2.8)];
        let mut doc = make_narrated_doc(&[("host", 2.8, words2)]);
        let sheet = Sheet::new(&doc);
        let (first, last) = (sheet.at_time(0.4), sheet.at_time(2.4));
        let times: Vec<f64> = (first..=last).map(|i| sheet.at(i)).collect();
        assert!(times.windows(2).all(|t| t[1] - t[0] > 0.05 && t[1] - t[0] < 0.1), "{times:?}");
        assert!((first..=last).all(|i| sheet.at_time(sheet.at(i)) == i));
        let mut editor = Editor::<Option<()>>::default();
        let at = sheet.at_time(1.51);
        let mut sec = editor.place(&sheet, at, false);
        let start = sec;
        assert!((start - 1.51).abs() < 0.09);
        keys(&mut doc, &mut editor, &mut sec, "oui");
        let typed_at = said(&doc)[1].clone();
        assert_eq!((typed_at.1.as_str(), typed_at.2), ("oui", (start * 1000.).round() as i64));
        assert_eq!(doc.timeline.clips.len(), 1);
        // Letters typed in a silence and removed again leave nothing behind.
        let pause: &[WordSpec<'_>] = &[("bon", 0., 0.4), ("tout", 2.4, 2.8)];
        let (none, _) = typed(pause, 2.8, "bon", " oui<<<");
        assert_eq!(none.timeline.clips.len(), 1);
        assert_eq!(none.timeline.erased_narration, [], "{:?}", speech_preview(&none));
        assert_eq!(said(&again), said(&make_narrated_doc(&[("host", 1., words)])));
        let (doc, _) = typed(words, 1., "bon", "<<<beau chocolat");
        assert_eq!(said(&doc)[..2], [(0, "un".into(), 0, 200), (0, "beau".into(), 200, 520)]);
        assert_eq!(said(&doc)[2].1, "chocolat");
        assert_eq!(said(&doc)[3].1, "tout");
        assert!(said(&doc)[2].0 > 0);
        // Selecting then typing is the same thing.
        let mut doc = make_narrated_doc(&[("host", 1., words)]);
        let mut editor = Editor::<Option<()>>::default();
        let mut sec = 0.2;
        editor.place(&Sheet::new(&doc), 3, false);
        editor.caret = 6;
        keys(&mut doc, &mut editor, &mut sec, "beau");
        assert_eq!(said(&doc)[1..], [(0, "beau".into(), 200, 600), (0, "tout".into(), 600, 1000)]);
    }

    /// An inserted clip keeps its voice while text is typed in it, whoever says it.
    #[test]
    fn typing_in_a_voiced_clip_keeps_its_words_with_their_voice() {
        for voice in [crate::audio_live::NARRATION, crate::audio_live::GENERATED_NARRATION] {
            type_in_a_voiced_clip(voice);
        }
    }

    fn type_in_a_voiced_clip(voice: &str) {
        let heard = |text: &str, start: f64, end: f64| Heard { text: text.into(), start, end };
        let mut doc = make_narrated_doc(&[("one", 1., &[("un", 0., 1.)]), ("two", 1., &[("fin", 0., 1.)])]);
        let mut editor = Editor::<Option<()>>::default();
        editor.place(&Sheet::new(&doc), 3, false);
        editor.switch(Mode::Insert);
        let t = crate::narration::recording::target(&doc, &editor, 1.).unwrap();
        let take = [heard("alors", 0.1, 0.7), heard("voila.", 0.7, 1.5)];
        Session::new(&mut doc, &mut editor, "fr").record_voice(&t, 1.6, &take, Path::new("v.wav")).unwrap();
        doc.audio_tracks[0].track_id = Some(voice.into());
        assert_eq!(said(&doc)[1..3], [(1, "alors".into(), 1100, 1700), (1, "voila.".into(), 1700, 2500)]);
        let voices = |doc: &AxcutDocument| {
            let mut v: Vec<_> = doc.audio_tracks.iter().map(|t| (t.start_ms.round(), t.end_ms.round(), t.offset_ms)).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v
        };
        let run = |after: &str, input: &str| {
            let (mut doc, mut editor) = (doc.clone(), Editor::<Option<()>>::default());
            let s = Sheet::new(&doc);
            let at = s.writing_text().find(after).unwrap() + after.chars().count();
            let mut sec = editor.place(&s, at, false);
            keys(&mut doc, &mut editor, &mut sec, input);
            (doc, editor.caret)
        };
        // At the end, only the new words have no voice. The next clip moves.
        let (end, _) = run("voila.", " oui mais");
        let words = said(&end);
        assert_eq!(end.timeline.clips.len(), 3);
        assert_eq!(words[1..3], said(&doc)[1..3]);
        assert_eq!(words[3..5].iter().map(|w| (w.0, w.1.as_str())).collect::<Vec<_>>(), [(1, "oui"), (1, "mais")]);
        assert!(words[5].0 == 2 && words[5].2 >= words[4].3, "{words:?}");
        assert_eq!(voices(&end), [(1000., 2600., 0)]);
        let voiced: Vec<_> = Sheet::new(&end).pieces.iter().filter(|p| p.clip == 1 && !p.gap()).map(|p| p.has_voice).collect();
        assert_eq!(voiced, [true, true, false, false]);
        let asked: Vec<_> = requests(&end).into_iter().filter(|r| r.missing_voice).map(|r| r.text).collect();
        assert_eq!(asked, ["oui mais"]);
        // In the middle, the voice opens after its word and goes on after the new one.
        let (middle, caret) = run("alors", " bon");
        let words = said(&middle);
        assert_eq!(words.iter().map(|w| w.1.as_str()).collect::<Vec<_>>(), ["un", "alors", "bon", "voila.", "fin"]);
        let moved = (words[3].2 - 1700) as f64;
        assert!(moved > 0. && words[3].3 - words[3].2 == 800, "{words:?}");
        assert_eq!(voices(&middle), [(1000., 1700., 0), (1700. + moved, 2600. + moved, 700)]);
        assert_eq!(Sheet::new(&middle).writing_text().chars().take(caret).collect::<String>().split_whitespace().last(), Some("bon"));
        // Backspace after a space goes back to the word and removes nothing.
        let (back, _) = run("voila.", " <");
        assert_eq!(said(&back), said(&doc));
        // An erased word leaves its time, and its voice until the next generation.
        let (gone, _) = run("alors", "<<<<<");
        assert_eq!(said(&gone)[1], (1, "voila.".into(), 1700, 2500));
        assert_eq!(voices(&gone), voices(&doc));
        let (again, _) = run("alors", "<<<<<alors");
        assert_eq!(said(&again), said(&doc));
        // Without any text left, the clip goes away.
        let (none, _) = run("voila.", "<<<<<<<<<<<<<<<<<<<<");
        assert!(!Sheet::new(&none).writing_text().contains("alors") && none.timeline.clips.len() == 2, "{:?}", said(&none));
    }

    #[test]
    fn a_space_overwrites_silence_and_makes_a_pause_in_front_of_text() {
        let words: &[WordSpec<'_>] = &[("un", 0., 0.4), ("tout", 1.4, 1.8)];
        // Four letters of silence, then the word starts there. Backspace walks back.
        let (doc, _) = typed(words, 1.8, "un", "    mot");
        assert_eq!(said(&doc)[1], (0, "mot".into(), 640, 880));
        assert_eq!(said(&doc)[2], (0, "tout".into(), 1400, 1800));
        let (doc, _) = typed(words, 1.8, "un", "    <<mot");
        assert_eq!(said(&doc)[1].2, 480);
        // The first space only leaves the word, each other one lengthens the pause.
        let touching: &[WordSpec<'_>] = &[("un", 0., 0.4), ("tout", 0.4, 0.8)];
        let (doc, _) = typed(touching, 0.8, "un", " ");
        assert_eq!(doc.timeline.clips.len(), 1);
        for (words, length) in [(touching, 0.8), (words, 1.8)] {
            let (doc, caret) = typed(words, length, "un", " <");
            assert_eq!((said(&doc)[0].1.as_str(), caret), ("un", 2), "Backspace takes the space back");
            let (doc, _) = typed(words, length, "un", " <e");
            assert_eq!(said(&doc)[0].1, "une");
            assert_eq!(said(&doc)[1].1, "tout");
        }
        let pause = |n: usize| {
            let (doc, _) = typed(touching, 0.8, "un", &" ".repeat(n));
            assert_eq!(said(&doc).last().unwrap().1, "tout");
            said(&doc).last().unwrap().2
        };
        assert!(pause(2) > 400);
        assert!(pause(9) > pause(7), "{} {}", pause(9), pause(7));
        // Inside a word it makes two words that share its time.
        let (doc, _) = typed(&[("alors", 0., 0.5)], 0.5, "a", " ");
        assert_eq!(said(&doc), [(0, "a".into(), 0, 100), (0, "lors".into(), 100, 500)]);
    }

    #[test]
    fn typing_stays_in_its_clip_and_word_deletion_never_cuts() {
        let mut doc = make_narrated_doc(&[("one",1., &[("hello",0.,1.)]), ("two",2., &[("world",0.,1.),("end",1.,2.)])]);
        let mut editor = Editor::<Option<()>>::default();
        let mut sec = editor.place(&Sheet::new(&doc), 5, false);
        keys(&mut doc, &mut editor, &mut sec, "<<<<<Voilà bonjour");
        assert_eq!(said(&doc)[0].1, "Voilà");
        assert_eq!(said(&doc)[2].1, "world");
        let s = Sheet::new(&doc);
        let word = s.word_deletion(s.text.len(), true);
        editor.anchor=word.start;
        editor.caret=word.end;
        Session::new(&mut doc,&mut editor,"fr").erase_script(true).unwrap();
        assert!(doc.timeline.trim_ranges.is_empty());
        assert!(doc.timeline.mute_ranges.is_empty());
        assert!(!Sheet::new(&doc).writing_text().contains("end"));
    }

    #[test]
    fn erasing_a_space_joins_two_words_but_never_a_real_silence() {
        // Backspace at "B |onjour" and Delete at "B| onjour" join the split word
        //    without deleting 'B' or 'o', and selecting the space + Backspace does too.
        let split_doc = make_narrated_doc(&[(
            "host",
            1.4,
            &[("B", 0.0, 0.1), ("onjour", 0.1, 0.7), ("tout", 0.7, 1.4)],
        )]);
        let mut doc = split_doc.clone();
        let mut editor = Editor::<Option<()>>::default();
        let s = Sheet::new(&doc);
        assert_eq!(s.writing_text(), "B onjour tout");
        editor.place(&s, 2, false); // right before 'o'
        Session::new(&mut doc, &mut editor, "fr").erase_script(true).unwrap();
        assert_eq!(Sheet::new(&doc).writing_text(), "Bonjour tout");
        assert_eq!(editor.caret, 1);

        let mut doc = split_doc.clone();
        let s = Sheet::new(&doc);
        editor.place(&s, 1, false); // right after 'B'
        Session::new(&mut doc, &mut editor, "fr").erase_script(false).unwrap();
        assert_eq!(Sheet::new(&doc).writing_text(), "Bonjour tout");
        assert_eq!(editor.caret, 1);

        let mut doc = split_doc;
        let s = Sheet::new(&doc);
        editor.place(&s, 1, false);
        editor.caret = 2; // select the space itself
        Session::new(&mut doc, &mut editor, "fr").erase_script(true).unwrap();
        assert_eq!(Sheet::new(&doc).writing_text(), "Bonjour tout");
        assert_eq!(editor.caret, 1);

        // 6. Real silence (>= 0.30s) between two words is NOT merged by Backspace.
        let mut doc = make_narrated_doc(&[(
            "host",
            3.0,
            &[("hello", 0.0, 1.0), ("world", 2.0, 3.0)],
        )]);
        let s = Sheet::new(&doc);
        let world_start = s.pieces.iter().find(|p| !p.gap() && p.time.start >= 1.9).unwrap().range.start;
        editor.place(&s, world_start, false);
        Session::new(&mut doc, &mut editor, "fr").erase_script(true).unwrap();
        let words: Vec<_> = Sheet::new(&doc)
            .pieces
            .iter()
            .filter(|p| !p.gap())
            .map(|p| Sheet::new(&doc).slice(p.range.clone()))
            .collect();
        assert_eq!(words, ["hello", "world"]);
    }

    #[test]
    fn script_reenter_hold_grows_and_shrinks_without_touching_following_words() {
        let mut doc = make_narrated_doc(&[("host", 2., &[("alpha",0.,1.),("bravo",1.,2.)])]);
        let mut editor = Editor::<Option<()>>::default();
        let s = Sheet::new(&doc);
        editor.place(&s, s.pieces[1].range.start,false);
        editor.switch(Mode::Insert);
        Session::new(&mut doc,&mut editor,"fr").write_script("Salut").unwrap();
        let s = Sheet::new(&doc);
        let hold = s.pieces.iter().find(|p|p.clip==1).unwrap();
        editor.place(&s,0,false);
        editor.place(&s,hold.range.end,false);
        for ch in " tout va bien".chars() {
            Session::new(&mut doc,&mut editor,"fr").write_script(&ch.to_string()).unwrap();
        }
        let s = Sheet::new(&doc);
        assert_eq!(s.writing_text(),"alpha Salut tout va bien bravo");
        assert!(requests(&doc).iter().all(|r| !r.voice && !r.camera));
        let planned = Plan::with_strategy(&doc,true,true).unwrap().into_document();
        assert!(requests(&planned).iter().any(|r| r.voice && r.camera && r.text.contains("Salut")));
        assert_eq!(doc.timeline.clips.len(),3);
        assert!((doc.timeline.clips[2].timeline_start_sec - 2.6).abs()<EPS);
        let word = s.word_deletion(editor.caret,true);
        editor.anchor=word.start;
        editor.caret=word.end;
        Session::new(&mut doc,&mut editor,"fr").erase_script(true).unwrap();
        assert!((doc.timeline.clips[2].timeline_start_sec - 2.2).abs()<EPS);
        assert!(doc.timeline.trim_ranges.is_empty());
        assert!(Sheet::new(&doc).writing_text().ends_with("bravo"));
    }

    #[test]
    fn fixed_footage_continues_into_next_clip_without_creating_a_hold() {
        let mut doc = make_narrated_doc(&[
            ("first", 1., &[("alpha", 0., 1.)]),
            ("second", 1., &[("bravo", 0., 1.)]),
        ]);
        let mut editor = Editor::<Option<()>>::default();
        editor.place(&Sheet::new(&doc), 0, false);
        Session::new(&mut doc, &mut editor, "en").narration_type("1234567890extra").unwrap();
        let sheet = Sheet::new(&doc);
        assert_eq!(sheet.slice(0..sheet.text.len()), "12345\n67890");
        assert_eq!(doc.timeline.clips.len(), 2);
        assert_eq!(editor.mode, Mode::Overtype);
        assert_eq!(sheet.playhead(1.), Some((1, 0.)));
        assert_eq!(sheet.playhead(0.5), Some((0, 0.5)));
        assert_eq!(sheet.playhead(3.), Some((1, 1.)));
    }

    #[test]
    fn overtype_highlighted_selection_marks_retake_and_reports_shortage() {
        let mut doc = make_narrated_doc(&[(
            "clip_1",
            3.0,
            &[
                ("Welcome", 0.0, 1.0),
                ("to", 1.0, 1.4),
                ("OpenScreen", 1.4, 3.0),
            ],
        )]);
        let mut editor = Editor::<Option<()>>::default();
        let s0 = Sheet::new(&doc);
        let to_piece = s0
            .pieces
            .iter()
            .find(|p| s0.slice(p.range.clone()) == "to")
            .unwrap();
        editor.place(&s0, to_piece.range.start, false);
        editor.place(&s0, to_piece.range.end, true);
        assert_eq!(editor.mode, Mode::Overtype);

        // Replace the 0.4s word "to" with a 6-word phrase (~2.4s needed -> ~2.0s shortage).
        {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session
                .narration_type("a much longer narrated explanation phrase")
                .unwrap();
        }

        let clip_asset = &doc.timeline.clips[0].asset_id;
        let tr = doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == *clip_asset)
            .unwrap();
        let replaced = tr.words.iter().find(|w| w.text == "narrated").unwrap();
        assert!(matches!(
            replaced.source,
            Some(WordSource::User | WordSource::Retake | WordSource::Synth)
        ));

        let lack = shortage(&doc, &editor);
        assert!(
            lack > 1.5,
            "expected positive shortage when overflowing a 0.4s selection, got {lack}"
        );

        // Extending resolves the shortage cleanly by inserting a held-frame extension.
        let s1 = Sheet::new(&doc);
        {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session.apply(&s1, Action::Extend).unwrap();
        }
        assert!(shortage(&doc, &editor) <= EPS);
        assert!(crate::document::validate_document(&doc).is_ok());
    }

    #[test]
    fn captions_update_immediately_on_overtype_insert_and_erase_without_regenerate() {
        use crate::captions::{
            derive_caption_cues, scene_caption_cues, write_caption_settings,
            write_caption_translation, CaptionSettings,
        };
        use std::collections::BTreeMap;

        let mut doc = make_narrated_doc(&[(
            "clip_1",
            3.0,
            &[
                ("Hello", 0.0, 1.0),
                ("world", 1.0, 2.0),
                ("today", 2.0, 3.0),
            ],
        )]);
        let mut settings = CaptionSettings {
            enabled: true,
            max_words_per_line: 10,
            ..Default::default()
        };
        write_caption_settings(&mut doc, &settings);

        // Attach a translation to the first two segments to verify stale
        // translations are invalidated ONLY for edited segments.
        let mut segs = BTreeMap::new();
        segs.insert("clip_1_s0".to_owned(), "Bonjour".to_owned());
        segs.insert("clip_1_s1".to_owned(), "monde".to_owned());
        segs.insert("clip_1_s2".to_owned(), "aujourd'hui".to_owned());
        write_caption_translation(&mut doc, "fr", "Français", "asset_0", segs, None);
        settings.language = Some("fr".to_owned());
        write_caption_settings(&mut doc, &settings);

        let cues_text = |d: &AxcutDocument, s: &CaptionSettings| {
            let visible = crate::scene::resolve_visible_clips(d);
            let derived = derive_caption_cues(d, s);
            let scene = scene_caption_cues(d, s, &visible);
            assert_eq!(scene, derived);
            derived
                .into_iter()
                .map(|c| c.text)
                .collect::<Vec<_>>()
                .join(" ")
        };

        assert_eq!(cues_text(&doc, &settings), "Bonjour monde aujourd'hui");

        // 1. Overtype mode edit updates derive_caption_cues, scene_caption_cues,
        //    and doc.transcript immediately without calling Regenerate.
        let mut editor = Editor::<Option<()>>::default();
        let s0 = Sheet::new(&doc);
        let world_piece = s0
            .pieces
            .iter()
            .find(|p| s0.slice(p.range.clone()) == "world")
            .unwrap();
        editor.place(&s0, world_piece.range.start, false);
        editor.switch(Mode::Overtype);
        for ch in "EARTH".chars() {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session.narration_type(&ch.to_string()).unwrap();
        }
        assert_eq!(cues_text(&doc, &settings), "Bonjour EARTH aujourd'hui");
        assert!(doc
            .transcript
            .as_ref()
            .unwrap()
            .words
            .iter()
            .any(|w| w.text == "EARTH"));

        // Untranslated view also reflects the overtype immediately.
        settings.language = None;
        write_caption_settings(&mut doc, &settings);
        assert_eq!(cues_text(&doc, &settings), "Hello EARTH today");

        // 2. Insert mode edit (creating a WordSource::Synth hold clip) updates
        //    captions immediately without calling Regenerate.
        let s1 = Sheet::new(&doc);
        let today_piece = s1
            .pieces
            .iter()
            .find(|p| s1.slice(p.range.clone()) == "today")
            .unwrap();
        editor.place(&s1, today_piece.range.start, false);
        editor.switch(Mode::Insert);
        {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session.narration_type("fresh ").unwrap();
        }
        let after_insert = cues_text(&doc, &settings);
        assert!(
            after_insert.contains("fresh"),
            "inserted synth text missing from live captions: {after_insert}"
        );
        assert!(
            after_insert.contains("EARTH") && after_insert.contains("today"),
            "surrounding words missing from live captions: {after_insert}"
        );

        // 3. Erase/delete removes the deleted word from captions immediately.
        let s2 = Sheet::new(&doc);
        let earth_piece = s2
            .pieces
            .iter()
            .find(|p| s2.slice(p.range.clone()) == "EARTH")
            .unwrap();
        editor.place(&s2, earth_piece.range.start, false);
        editor.place(&s2, earth_piece.range.end, true);
        {
            let mut session = Session::new(&mut doc, &mut editor, "en");
            session.narration_erase(true, false).unwrap();
        }
        let after_erase = cues_text(&doc, &settings);
        assert!(
            !after_erase.contains("EARTH"),
            "erased word still present in live captions: {after_erase}"
        );
        assert!(after_erase.contains("Hello") && after_erase.contains("today"));
        // Step 2 split clip_1 across a hold, isolating the edited occurrence onto its own asset.
        let edited_asset = &doc.timeline.clips[0].asset_id;
        let edited_tr = doc
            .transcripts
            .iter()
            .find(|t| t.asset_id == *edited_asset)
            .unwrap();
        assert!(!edited_tr.words.iter().any(|w| w.text == "EARTH"));
    }
}
