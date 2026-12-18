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

fn estimate(text: &str) -> f64 {
    let count = text.split_whitespace().count().max(1);
    0.4 * count as f64 + text.matches(['.', ',', '?', '!', '…']).count() as f64 * 0.2
}

fn transcript<'a>(doc: &'a mut AxcutDocument, id: &str) -> Result<&'a mut AxcutTranscript> {
    let aid = isolate_clip(doc, id)?;
    if !doc.transcripts.iter().any(|t| t.asset_id == aid) {
        doc.transcripts.push(AxcutTranscript {
            asset_id: aid.clone(),
            language: "auto".into(),
            source_dsl_path: None,
            source_json_path: None,
            segments: vec![],
            words: vec![],
        });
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

fn clip(doc: &AxcutDocument, id: &str) -> Result<AxcutClip> {
    doc.timeline
        .clips
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Clip introuvable"))
}

fn sync(doc: &mut AxcutDocument, id: &str) -> Result<()> {
    let c = clip(doc, id)?;
    let tr = doc
        .transcripts
        .iter_mut()
        .find(|t| t.asset_id == c.asset_id)
        .unwrap();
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
    tr.segments = segments;
    let target = doc.timeline.clips.iter_mut().find(|v| v.id == id).unwrap();
    crate::timeline::sync_clip_words(target, tr);
    if doc
        .transcript
        .as_ref()
        .is_some_and(|t| t.asset_id == c.asset_id)
    {
        doc.transcript = Some(tr.clone());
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
fn remember_span(doc: &mut AxcutDocument, host: &AxcutClip, span: Range<f64>) -> Result<()> {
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
fn write(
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

fn insert(doc: &mut AxcutDocument, host: &AxcutClip, at: f64, seconds: f64) -> Result<String> {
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
fn set_caret<G>(state: &mut Session<'_, G>, at: usize) {
    let s = Sheet::new(state.doc);
    let n = &mut state.narration;
    n.anchor = at.min(s.text.len());
    n.caret = n.anchor;
    n.follow = true;
    n.focused = true;
    state.timeline_sec = s.at(n.caret);
}

// Each occurrence has already been isolated by write(). The recorded interval
// now lies on the final timeline, even if inserting the take split its host.
fn attach_recorded_voice(doc: &mut AxcutDocument, at: f64, dt: f64, path: &Path) -> Result<()> {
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
                ((a - at) * 1000.).round() as u64,
            )
        })
        .collect();
    ensure!(!parts.is_empty(), "Plage de narration introuvable");
    for (id, asset, start, end, offset) in parts {
        if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == asset) {
            for word in &mut tr.words {
                if word.start_sec >= start - EPS
                    && word.end_sec <= end + EPS
                    && word.source == Some(WordSource::Synth)
                {
                    word.source = Some(WordSource::User);
                }
            }
        }
        bind_take(doc, &id, start, end, path, offset)?;
    }
    Ok(())
}

impl<G> Session<'_, G> {
    fn commit_narration(&mut self, doc: AxcutDocument, label: &str, group: bool) {
        let prev = std::mem::replace(self.doc, doc);
        if !group {
            if let Some(history) = &mut self.history {
                history.push_snapshot(label, prev);
            }
        }
        self.changed = true;
        self.narration.notice.clear();
        self.narration.mic_status.clear();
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
                let i = (((b - at) / dt * words.len() as f64).round() as usize).min(words.len());
                let (x, y) = (source(c, a), source(c, b));
                remember_span(&mut doc, c, x..y)?;
                write(&mut doc, &c.id, x..y, &words[last..i].join(" "), kind, None)?;
                last = i;
            }
        }
        if let Some(wav) = path {
            attach_recorded_voice(&mut doc, at, dt, wav)?;
        }
        self.commit_narration(doc, "Narration", false);
        let sheet = Sheet::new(self.doc);
        self.narration_place(&sheet, sheet.at_time(at), false);
        Ok(())
    }

    /// The transcript and any hold are already one undo step. Only attach the audio.
    pub fn keep_recorded_voice(&mut self, at: f64, dt: f64, wav: &Path) -> Result<()> {
        let mut doc = self.doc.clone();
        attach_recorded_voice(&mut doc, at, dt, wav)?;
        self.commit_narration(doc, "Narration", true);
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
                word.source.unwrap_or(WordSource::Asr),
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
                    if q.clip == p.clip && !q.gap() && q.range.start < r.end && q.range.contains(&r.end) {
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
            let kind = if !p.has_text || p.synth {
                WordSource::Synth
            } else {
                WordSource::User
            };
            let seg = write(
                &mut doc,
                &c.id,
                start..end,
                &text,
                kind,
                original,
            )?;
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
        } else {
            let tr = transcript(&mut doc, &c.id)?;
            let word = tr
                .words
                .iter()
                .find(|w| Some(&w.id) == p.word.as_ref())
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Mot introuvable"))?;
            // Overtype can cross a space, but never silently overwrite another
            // occurrence, a cut, an unselected pause, or a different take.
            let step = value.chars().count();
            let mut last = p;
            for next in &s.pieces[s.index(r.start) + 1..] {
                if r.start + step <= last.range.end
                    || next.clip != p.clip
                    || next.gap()
                    || next.synth != p.synth
                    || s.cut_between(last.time.end, next.time.start).is_some()
                {
                    break;
                }
                if !tr
                    .words
                    .iter()
                    .any(|w| Some(&w.id) == next.word.as_ref() && w.segment_id == word.segment_id)
                {
                    break;
                }
                last = next;
            }
            let span = p.range.start..last.range.end;
            let mut text = s.text[span.clone()].to_vec();
            let lo = r.start.saturating_sub(span.start).min(text.len());
            let hi = (lo + step).min(text.len());
            text.splice(lo..hi, value.chars());
            let start = source(c, p.time.start);
            let stop = source(c, last.time.end);
            remember_span(&mut doc, c, start..stop)?;
            let seg = write(
                &mut doc,
                &c.id,
                start..stop,
                &text.iter().collect::<String>(),
                word.source.unwrap_or(WordSource::Asr),
                word.original_text.or_else(|| Some(s.slice(span))),
            )?;
            if hi == last.range.end - p.range.start && r.start + step > last.range.end {
                run = Some(Run {
                    clip: c.id.clone(),
                    segment: seg,
                    hold: false,
                    multi: None,
                    room: stop - start,
                    touched: Instant::now(),
                });
            }
            caret = r.start + step;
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
        let cut = cut || (back && s.backspace_on_silence(r.clone()));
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
        let mut ranges: Vec<(usize, Range<f64>)> = Vec::new();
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
                if let Some((_, span)) = ranges.last_mut().filter(|(ci, _)| *ci == p.clip) {
                    span.end = b;
                } else {
                    ranges.push((p.clip, a..b));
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
                    let a = before.start_sec.max(c.source_start_sec);
                    // Erasing adjacent whole words must also silence the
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
                    // Snapshot every original word before splitting its take.
                    // A long erasure must not round the WAV offset at every word.
                    if let Some((_, span)) = ranges.last_mut().filter(|(ci, span)| {
                        *ci == p.clip && (span.end - a).abs() <= EPS
                    }) {
                        span.end = b;
                    } else {
                        ranges.push((p.clip, a..b));
                    }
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
        for (i, span) in ranges {
            let c = &self.doc.timeline.clips[i];
            if !cut {
                silence(&mut doc, &c.id, span.start, span.end);
                continue;
            }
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
            if enabled && !p.synth && !p.generated {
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
                && take == last_take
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
            && matches!(w.source, Some(WordSource::Synth | WordSource::Retake))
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

    #[test]
    fn repeat_fill_names_the_exclusions_without_editing_them() {
        let sheet = Sheet {
            text: vec!['a'],
            pieces: vec![Piece {
                clip: 0,
                range: 0..1,
                time: 0.0..1.0,
                word: Some("word".into()),
                has_text: true,
                erased: None,
                edited: false,
                synth: false,
                take: None,
                generated: false,
                has_voice: false,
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
}
