//! Native writing surface. Cells own text and time, never generation choices.
//! The edit reducer is independent of the project format and of the host UI.
use super::{edits, source, Edge, Mode, Session, Sheet, EPS, LETTER_SEC};
use crate::commands::DocumentCommand;
use crate::document::{AxcutDocument, InsertedSpeechMode, WordSource};
use crate::narration_clips::{resize_hold, stretch_hold, PROVIDER};
use anyhow::{ensure, Result};
use std::ops::Range;

/// Gaps shorter than `Sheet`'s pause threshold (0.30 s) are tiny word splits
/// (a letter or two removed), not full pauses.
const SMALL_GAP_SEC: f64 = 0.30;
/// How much faster than that a word may be said, give or take one letter. A word
/// that was recorded faster keeps its own pace.
// ponytail: an average for every language and speaker. Measure the pace of the
// recording if generated voices sound rushed.
const TIGHT: f64 = 1.25;

struct Cell {
    range: Range<usize>,
    time: Range<f64>,
    clip: usize,
    /// A whole inserted clip without a voice: its length follows its text.
    elastic: bool,
    text: Vec<char>,
    before: String,
    /// The time this cell covered before the edit. Its old words are removed from it.
    was: Range<f64>,
    /// Typed or corrected, so its length is ours to choose.
    edited: bool,
    dirty: bool,
}

/// An inserted clip that can grow in the middle.
fn is_hold(sheet: &Sheet, doc: &AxcutDocument, clip: usize) -> bool {
    let clip = &doc.timeline.clips[clip];
    clip.inserted_speech
        .as_ref()
        .is_some_and(|m| m.provider == PROVIDER && m.mode == InsertedSpeechMode::SubtitleOnly)
        && sheet.cut_between(clip.timeline_start_sec, clip.timeline_end_sec).is_none()
}

/// Its words are said at a given time, so text opens the clip where it is typed, as a take does.
fn voiced_hold(sheet: &Sheet, doc: &AxcutDocument, clip: usize) -> bool {
    is_hold(sheet, doc, clip) && doc.audio_tracks.iter().any(|t| super::on_clip(t, &doc.timeline.clips[clip].id))
}

fn cells(sheet: &Sheet, doc: &AxcutDocument) -> Vec<Cell> {
    let voiced: Vec<_> = (0..doc.timeline.clips.len()).map(|i| voiced_hold(sheet, doc, i)).collect();
    let mut result = Vec::new();
    let mut pieces = sheet.pieces.iter().peekable();
    while let Some(p) = pieces.next() {
        let elastic = !voiced[p.clip] && is_hold(sheet, doc, p.clip);
        let mut range = p.range.clone();
        let mut time = p.time.clone();
        if elastic {
            while let Some(next) = pieces.next_if(|next| next.clip == p.clip) {
                range.end = next.range.end;
                time.end = next.time.end;
            }
        }
        let before = sheet.slice(range.clone());
        let text = if p.gap() && time == p.time {
            Vec::new()
        } else {
            sheet.text[range.clone()].to_vec()
        };
        result.push(Cell {
            range,
            was: time.clone(),
            time,
            clip: p.clip,
            elastic,
            text,
            before,
            edited: p.edited || (voiced[p.clip] && !p.has_voice),
            dirty: false,
        });
    }
    result
}

enum Input<'a> {
    Type(&'a str),
    Erase { back: bool },
}

fn can_join(sheet: &Sheet, left: &Cell, right: &Cell) -> bool {
    !left.elastic
        && !right.elastic
        && left.clip == right.clip
        && !left.text.is_empty()
        && !right.text.is_empty()
        && sheet.cut_between(left.time.end, right.time.start).is_none()
}

fn is_small_gap(cell: &Cell) -> bool {
    !cell.elastic && cell.text.is_empty() && (cell.time.end - cell.time.start) < SMALL_GAP_SEC - EPS
}

/// Merge `cells[left..=right]` into one word cell (joining `left` and `right`,
/// with any cells strictly between them empty). Returns `(left, join_offset)`.
fn merge_cells(cells: &mut Vec<Cell>, left: usize, right: usize) -> (usize, usize) {
    let join = cells[left].text.len();
    let mut before_parts = Vec::new();
    for cell in &cells[left..=right] {
        let trimmed = cell.before.trim();
        if !trimmed.is_empty() {
            before_parts.push(trimmed.to_owned());
        }
    }
    let tail = cells.remove(right);
    for idx in (left + 1..right).rev() {
        cells.remove(idx);
    }
    cells[left].text.extend(tail.text);
    cells[left].time.end = tail.time.end;
    cells[left].was.end = tail.was.end;
    cells[left].before = before_parts.join(" ");
    cells[left].dirty = true;
    (left, join)
}

/// Where the caret ends up: inside a word, or on its own in free time.
enum At {
    Word(usize, usize),
    Free(f64),
}

/// Text that found no free time. It goes to a clip of its own, or opens the inserted clip it is in.
struct Overflow {
    clip: usize,
    /// The place it already has.
    room: Range<f64>,
    text: String,
    caret: usize,
}

fn letters(text: &[char]) -> usize {
    text.iter().filter(|c| c.is_alphanumeric()).count().max(1)
}

/// A word is as long as its letters. Punctuation takes no time. What a deleted
/// letter leaves stays free right after the word, so nothing behind it moves.
fn resize(cell: &mut Cell, before: usize, end: f64) {
    let pace = (cell.time.end - cell.time.start) / before as f64;
    cell.time.end = (cell.time.start + pace * letters(&cell.text) as f64).min(end);
    cell.dirty = true;
}

/// The recorded word that was removed from this time.
fn recorded<'a>(doc: &'a AxcutDocument, clip: &str, t: f64) -> Option<&'a crate::document::AxcutWord> {
    let mut erased = doc.timeline.erased_narration.iter().filter(|e| e.clip_id == clip).map(|e| &e.word);
    erased.find(|w| w.start_sec <= t + EPS && t < w.end_sec - EPS)
}

/// What removed text left gives the same text its exact time back.
fn pace(cells: &[Cell], doc: &AxcutDocument, clip: usize, at: f64) -> f64 {
    let host = &doc.timeline.clips[clip];
    let of = |text: &str, time: f64| time / letters(&text.chars().collect::<Vec<_>>()) as f64;
    // The recorded word first, then what was typed over it.
    recorded(doc, &host.id, source(host, at))
        .map(|w| of(&w.text, w.end_sec - w.start_sec))
        .or_else(|| {
            let gone = |c: &&Cell| c.dirty && c.text.is_empty() && !c.before.trim().is_empty();
            let c = cells.iter().filter(gone).find(|c| c.was.start <= at + EPS && at < c.was.end - EPS)?;
            Some(of(&c.before, c.was.end - c.was.start))
        })
        .unwrap_or(LETTER_SEC)
}

/// Free time ends at the next text, the next cut, or the end of the clip.
fn free_end(cells: &[Cell], sheet: &Sheet, doc: &AxcutDocument, clip: usize, at: f64) -> f64 {
    let mut end = doc.timeline.clips[clip].timeline_end_sec;
    if let Some(next) = cells
        .iter()
        .find(|c| c.clip == clip && !c.text.is_empty() && c.time.start >= at - EPS)
    {
        end = end.min(next.time.start);
    }
    if let Some(cut) = sheet.cut_between(at, end) {
        end = end.min(cut.start);
    }
    end.max(at)
}

fn change(
    cells: &mut Vec<Cell>,
    sheet: &Sheet,
    doc: &AxcutDocument,
    selection: Range<usize>,
    sec: f64,
    edge: Edge,
    input: Input<'_>,
) -> (At, Option<Overflow>) {
    let mut i = cells
        .partition_point(|c| c.range.start <= selection.start)
        .saturating_sub(1);
    let mut k = selection
        .start
        .saturating_sub(cells[i].range.start)
        .min(cells[i].text.len());
    // Typing right before a word starts another one, unless its head was just removed.
    let mut joined = edge == Edge::Head;
    if !selection.is_empty() {
        let mut last_touched = i;
        for (idx, cell) in cells.iter_mut().enumerate().skip(i) {
            if cell.range.start >= selection.end {
                break;
            }
            last_touched = idx;
            let a = selection
                .start
                .saturating_sub(cell.range.start)
                .min(cell.text.len());
            let b = selection
                .end
                .saturating_sub(cell.range.start)
                .min(cell.text.len());
            if a < b {
                let (before, end) = (letters(&cell.text), cell.time.end);
                cell.text.drain(a..b);
                resize(cell, before, end);
                if idx > i && !cell.text.is_empty() {
                    // The end of a later word stays where it was said.
                    let moved = end - cell.time.end;
                    cell.time = cell.time.start + moved..end;
                }
                joined |= idx == i && a == 0 && !cell.text.is_empty();
            }
        }
        // Selecting the separator (or letters across it) between two surviving
        // words in the same clip closes the space cleanly into one word.
        let right_edge = cells
            .get(last_touched + 1)
            .filter(|next| next.range.start == selection.end)
            .map_or(last_touched, |_| last_touched + 1);
        if right_edge > i
            && can_join(sheet, &cells[i], &cells[right_edge])
            && cells[i + 1..right_edge].iter().all(is_small_gap)
            && (cells[right_edge].time.start - cells[i].time.end) < SMALL_GAP_SEC - EPS
        {
            (i, k) = merge_cells(cells, i, right_edge);
        }
    }
    // A space typed at the end of an inserted clip leaves the caret in it, after its last word.
    let tail = (edge == Edge::Space && selection.is_empty())
        .then(|| {
            (0..doc.timeline.clips.len()).find(|c| {
                voiced_hold(sheet, doc, *c) && sheet.at_time(doc.timeline.clips[*c].timeline_end_sec) == selection.start
            })
        })
        .flatten();
    if let (Some(clip), Input::Erase { back: true }) = (tail, &input) {
        let last = cells.iter().rposition(|c| c.clip == clip && !c.text.is_empty());
        if let Some(j) = last.filter(|j| sec <= cells[*j].time.end + EPS) {
            return (At::Word(j, cells[j].text.len()), None);
        }
    }
    // A caret offset covers one letter of a silence. The timeline has the exact time.
    let gap = sheet.piece(selection.start).is_some_and(|p| p.gap()) && !cells[i].elastic;
    let written = if gap { sheet.at(selection.start) } else { cells[i].time.start };
    let exact = selection.is_empty()
        && sheet.at_time(sec) == selection.start
        && (if cells[i].text.is_empty() { sec >= written } else { sec < written });
    let start = if exact { sec } else { written };
    let data = match input {
        Input::Erase { back } => {
            if !selection.is_empty() {
                return (place(cells, i, k, start), None);
            }
            if cells[i].elastic && ((back && k == 0) || (!back && k == cells[i].text.len())) {
                return (At::Word(i, k), None);
            }
            // The word before the caret, which one Backspace only comes back to.
            let previous = cells[..i].iter().rposition(|c| !c.text.is_empty());
            if back && k == 0 && edge == Edge::Space && !cells[i].text.is_empty() {
                if let Some(j) = previous.filter(|j| start <= cells[*j].time.end + EPS) {
                    return (At::Word(j, cells[j].text.len()), None);
                }
            }
            if cells[i].text.is_empty() && !cells[i].elastic {
                // Over a silence the caret walks letter by letter and removes nothing.
                let clip = cells[i].clip;
                let from = cells
                    .iter()
                    .filter(|c| c.clip == clip && !c.text.is_empty())
                    .map(|c| c.time.end)
                    .chain(sheet.cuts.iter().map(|c| c.end))
                    .filter(|end| *end <= start + EPS)
                    .fold(doc.timeline.clips[clip].timeline_start_sec, f64::max);
                if back && start > from + EPS {
                    return (At::Free((start - LETTER_SEC).max(from)), None);
                }
                if let Some(j) = previous.filter(|_| back) {
                    return (At::Word(j, cells[j].text.len()), None);
                }
                let end = free_end(cells, sheet, doc, clip, start);
                if !back && end > start + EPS {
                    return (At::Free((start + LETTER_SEC).min(end)), None);
                }
            }
            if back && k == 0 && i > 0 {
                // Directly adjacent words ("B |onjour"): remove the space, never 'B'.
                if can_join(sheet, &cells[i - 1], &cells[i]) {
                    let (i, k) = merge_cells(cells, i - 1, i);
                    return (At::Word(i, k), None);
                }
                // Tiny split gap before this word ("B  |njour"): close the gap, never 'B'.
                if i >= 2 && is_small_gap(&cells[i - 1]) && can_join(sheet, &cells[i - 2], &cells[i]) {
                    let (i, k) = merge_cells(cells, i - 2, i);
                    return (At::Word(i, k), None);
                }
                i -= 1;
                k = cells[i].text.len();
            } else if !back && k == cells[i].text.len() && i + 1 < cells.len() {
                // Directly adjacent words ("B| onjour"): Delete removes the space, never 'o'.
                if can_join(sheet, &cells[i], &cells[i + 1]) {
                    let (i, k) = merge_cells(cells, i, i + 1);
                    return (At::Word(i, k), None);
                }
                // Tiny split gap after this word ("B|  njour"): Delete closes the gap, never 'n'.
                if i + 2 < cells.len()
                    && is_small_gap(&cells[i + 1])
                    && can_join(sheet, &cells[i], &cells[i + 2])
                {
                    let (i, k) = merge_cells(cells, i, i + 2);
                    return (At::Word(i, k), None);
                }
                i += 1;
                k = 0;
            }
            let at = if back { k.checked_sub(1) } else { (k < cells[i].text.len()).then_some(k) };
            if let Some(at) = at {
                let (before, end) = (letters(&cells[i].text), cells[i].time.end);
                cells[i].text.remove(at);
                resize(&mut cells[i], before, end);
                k = at;
            }
            let start = cells[i].time.start;
            return (place(cells, i, k, start), None);
        }
        Input::Type(data) => data,
    };
    // In front of the punctuation that closes a sentence, a word starts with it: it takes no
    // time, so the word may use the silence behind it.
    joined |= !exact && !cells[i].text.is_empty() && !cells[i].text.iter().any(|c| c.is_alphanumeric());
    // `free` is set while the caret stands in free time instead of in a word.
    let mut free = (!cells[i].elastic && (cells[i].text.is_empty() || (k == 0 && !joined)))
        .then_some(start);
    // Free time too short to show belongs to the clip it is in, not to the next word's.
    let clip = free
        .filter(|at| *at < cells[i].time.start - EPS)
        .and_then(|at| doc.timeline.clips.iter().position(|c| at < c.timeline_end_sec - EPS))
        .unwrap_or(cells[i].clip);
    let clip = tail.unwrap_or(clip);
    if tail.is_some() {
        let end = doc.timeline.clips[clip].timeline_end_sec;
        let said = cells.iter().filter(|c| c.clip == clip && !c.text.is_empty()).map(|c| c.time.end).fold(0., f64::max);
        free = Some(sec.clamp(said.min(end), end));
    }
    let mut rest = data.chars();
    while let Some(ch) = rest.next() {
        if cells[i].elastic {
            cells[i].text.insert(k, ch);
            k += 1;
            cells[i].dirty = true;
            continue;
        }
        let overflow = |room: Range<f64>, head: &[char], tail: &[char]| {
            let mut text: String = head.iter().collect();
            text.push(ch);
            text.push_str(rest.as_str());
            let caret = text.chars().count();
            text.extend(tail);
            (At::Free(room.end), Some(Overflow { clip, room, text, caret }))
        };
        if let Some(at) = free {
            let end = free_end(cells, sheet, doc, clip, at);
            if end <= at + EPS {
                return overflow(at..at, &[], &[]);
            }
            let next = (at + pace(cells, doc, clip, at)).min(end);
            if ch.is_whitespace() {
                free = Some(next);
                continue;
            }
            i = cells.partition_point(|c| {
                c.clip < clip || (c.clip == clip && c.time.start < at - EPS)
            });
            k = 1;
            cells.insert(
                i,
                Cell {
                    range: 0..0,
                    time: at..next,
                    clip,
                    elastic: false,
                    text: vec![ch],
                    before: String::new(),
                    was: at..next,
                    edited: true,
                    dirty: true,
                },
            );
            free = None;
            continue;
        }
        if ch.is_whitespace() {
            // One space separates two words and takes no time. The next ones are silence.
            if k < cells[i].text.len() {
                let word = &mut cells[i];
                let tail = word.text.split_off(k);
                let (left, right) = (letters(&word.text) as f64, letters(&tail) as f64);
                let end = word.time.end;
                let middle = word.time.start + (end - word.time.start) * left / (left + right);
                word.time.end = middle;
                word.dirty = true;
                let before = word.before.clone();
                cells.insert(
                    i + 1,
                    Cell {
                        range: 0..0,
                        time: middle..end,
                        clip,
                        elastic: false,
                        text: tail,
                        before,
                        was: middle..end,
                        edited: true,
                        dirty: true,
                    },
                );
                free = Some(middle);
                continue;
            }
            let end = free_end(cells, sheet, doc, clip, cells[i].time.end);
            if i + 1 == cells.len() && !voiced_hold(sheet, doc, clip) {
                return overflow(end..end, &[], &[]);
            }
            let word = &mut cells[i];
            let natural = word.time.start + letters(&word.text) as f64 * LETTER_SEC;
            if word.edited && word.time.end >= end - EPS && natural < end - EPS {
                // Another word is coming. A typed one gives up the time it does not need.
                word.time.end = natural;
                word.dirty = true;
            }
            free = Some(word.time.end);
            continue;
        }
        let end = free_end(cells, sheet, doc, clip, cells[i].time.end);
        let word = &cells[i];
        let letter = if word.edited {
            pace(cells, doc, clip, word.time.start)
        } else {
            (word.was.end - word.was.start) / letters(&word.before.chars().collect::<Vec<_>>()) as f64
        }
        .min(LETTER_SEC);
        let word = &mut cells[i];
        let before = letters(&word.text);
        word.text.insert(k, ch);
        resize(word, before, end);
        let needed = letters(&word.text) as f64 * letter;
        if needed > (word.time.end - word.time.start) * TIGHT + letter + EPS {
            // Too long for its place, even with all the free time. The whole word goes on.
            word.text.remove(k);
            let room = word.time.start..end;
            let word = std::mem::take(&mut word.text);
            return overflow(room, &word[..k], &word[k..]);
        }
        k += 1;
    }
    (free.map_or(At::Word(i, k), At::Free), None)
}

/// An emptied word is only the free time it left.
fn place(cells: &[Cell], i: usize, k: usize, start: f64) -> At {
    if cells[i].text.is_empty() && !cells[i].elastic {
        At::Free(start)
    } else {
        At::Word(i, k)
    }
}

impl<G> Session<'_, G> {
    pub fn write_script(&mut self, data: &str) -> Result<()> {
        if data.is_empty() || self.narration.generating() {
            return Ok(());
        }
        let data = &data.replace("\r\n", "\n").replace('\r', "\n");
        if self.narration.mode == Mode::Insert {
            let sheet = Sheet::new(self.doc);
            let at = sheet.at(self.narration.selection().start);
            let Some(piece) = sheet.piece(self.narration.selection().start) else {
                return Ok(());
            };
            let mut next = self.doc.clone();
            let duration = edits::estimate(data);
            let id = edits::insert(
                &mut next,
                &self.doc.timeline.clips[piece.clip],
                at,
                duration,
            )?;
            edits::write(&mut next, &id, 0.0..duration, data, WordSource::Script, None)?;
            let index = Sheet::new(&next)
                .pieces
                .iter()
                .find(|p| next.timeline.clips[p.clip].id == id)
                .ok_or_else(|| anyhow::anyhow!("Missing inserted clip"))?
                .range
                .start;
            self.commit_narration(next, "Insert clip", false);
            self.narration.mode = Mode::Overtype;
            edits::set_caret(self, index + data.chars().count());
            return Ok(());
        }
        self.script_input(Input::Type(data))
    }

    pub fn erase_script(&mut self, back: bool) -> Result<()> {
        self.script_input(Input::Erase { back })
    }

    fn script_input(&mut self, input: Input<'_>) -> Result<()> {
        if self.narration.generating() {
            return Ok(());
        }
        let sheet = Sheet::new(self.doc);
        let mut rows = cells(&sheet, self.doc);
        if rows.is_empty() {
            return Ok(());
        }
        let selection = self.narration.selection();
        ensure!(
            selection.end <= sheet.text.len(),
            "Invalid script selection"
        );
        if let Input::Erase { back } = input {
            if selection.is_empty() {
                let i = sheet.index(selection.start);
                let current = &sheet.pieces[i];
                let prior = if back && selection.start == current.range.start {
                    i.checked_sub(1)
                } else if !back
                    && selection.start == current.range.end
                    && i + 1 < sheet.pieces.len()
                {
                    Some(i)
                } else {
                    None
                };
                if let Some(j) = prior {
                    let left = &sheet.pieces[j];
                    let right = &sheet.pieces[j + 1];
                    if sheet.cut_between(left.time.end, right.time.start).is_some() {
                        edits::set_caret(
                            self,
                            if back {
                                left.range.end
                            } else {
                                right.range.start
                            },
                        );
                        return Ok(());
                    }
                }
            }
        }
        let spaced = matches!(input, Input::Type(data) if data.ends_with(char::is_whitespace));
        let erased = !selection.is_empty() || matches!(input, Input::Erase { .. });
        let (caret, overflow) = change(
            &mut rows,
            &sheet,
            self.doc,
            selection,
            self.timeline_sec,
            self.narration.edge,
            input,
        );
        let mut next = self.doc.clone();
        // Snapshot untouched original words before any split/merge write mutates them.
        for cell in rows.iter().filter(|c| c.dirty && !c.elastic) {
            let host = &self.doc.timeline.clips[cell.clip];
            let start = source(host, cell.was.start.min(cell.time.start));
            let end = source(host, cell.was.end.max(cell.time.end));
            if end > start + EPS {
                edits::remember_span(&mut next, host, start..end)?;
            }
        }
        // Words shrink and move inside their own free time. Clear every old place
        // first, or the end of one word would cut into the next.
        for cell in rows.iter().filter(|c| c.dirty && !c.elastic) {
            let host = &self.doc.timeline.clips[cell.clip];
            let (start, end) = (source(host, cell.was.start), source(host, cell.was.end));
            if end > start + EPS {
                edits::write(&mut next, &host.id, start..end, "", WordSource::Script, None)?;
            }
        }
        let mut target = match caret {
            At::Word(i, _) => rows[i].time.start,
            At::Free(at) => at,
        };
        let index = match caret {
            At::Word(i, _) => i,
            At::Free(at) => rows.partition_point(|c| c.time.end <= at + EPS),
        };
        let mut emptied = Vec::new();
        for (i, cell) in rows.iter().enumerate() {
            if !cell.dirty {
                continue;
            }
            let raw_after: String = cell.text.iter().collect();
            let after = if cell.elastic {
                raw_after
            } else {
                raw_after.trim().to_owned()
            };
            let host = &self.doc.timeline.clips[cell.clip];
            let start = source(host, cell.time.start);
            let mut end = source(host, cell.time.end);
            if cell.elastic {
                // A clip holds nothing but its text. Without any, it goes away.
                let empty = after.is_empty();
                if empty {
                    emptied.push(host.id.clone());
                }
                let duration = if empty { cell.time.end - cell.time.start } else { edits::estimate(&after) };
                if i < index && empty {
                    target -= duration;
                } else if i < index {
                    target += duration - (cell.time.end - cell.time.start);
                }
                resize_hold(&mut next, &host.id, duration)?;
                // Remove the previous tail as well when the hold shrinks.
                edits::transcript(&mut next, &host.id)?.words.clear();
                end = start + duration;
            }
            if end <= start + EPS || (after.is_empty() && !cell.elastic) {
                continue;
            }
            // Script changes do not queue synthesis, including in a new hold.
            let original = self
                .doc
                .transcripts
                .iter()
                .find(|t| t.asset_id == host.asset_id)
                .and_then(|t| t.words.iter().find(|w| (w.start_sec - source(host, cell.was.start)).abs() <= EPS))
                .and_then(|w| w.original_text.clone())
                .or_else(|| {
                    let word = recorded(&next, &host.id, start).filter(|_| cell.before.is_empty())?;
                    Some(word.text.clone())
                })
                .unwrap_or_else(|| cell.before.clone());
            edits::write(
                &mut next,
                &host.id,
                start..end,
                &after,
                WordSource::Script,
                Some(original),
            )?;
        }
        for id in rows.iter().filter(|c| c.dirty && !c.elastic).map(|c| &self.doc.timeline.clips[c.clip].id) {
            edits::take_back(&mut next, id)?;
        }
        // An inserted clip holds nothing but its text, with a voice or not.
        if overflow.is_none() {
            let mut touched: Vec<_> = rows.iter().filter(|c| c.dirty && voiced_hold(&sheet, self.doc, c.clip)).map(|c| c.clip).collect();
            touched.dedup();
            for clip in touched {
                let host = &self.doc.timeline.clips[clip];
                if edits::transcript(&mut next, &host.id)?.words.iter().all(|w| w.text.trim().is_empty()) {
                    target = target.min(host.timeline_start_sec);
                    emptied.push(host.id.clone());
                }
            }
        }
        for id in emptied {
            crate::commands::apply_command_raw(&mut next, DocumentCommand::DeleteClip { clip_id: id })?;
        }
        let mut inserted = None;
        let mut opened = None;
        if let Some(o) = overflow.as_ref().filter(|o| voiced_hold(&sheet, self.doc, o.clip)) {
            let host = &self.doc.timeline.clips[o.clip];
            let text = o.text.trim();
            let lead = o.text.chars().take_while(|c| c.is_whitespace()).count();
            let start = o.room.start + lead as f64 * LETTER_SEC;
            let length = if text.is_empty() {
                0.
            } else {
                edits::estimate(text).max(letters(&text.chars().collect::<Vec<_>>()) as f64 * LETTER_SEC)
            };
            let more = start + length - o.room.end;
            if more > EPS {
                stretch_hold(&mut next, &host.id, source(host, o.room.end), more)?;
            }
            if text.is_empty() {
                target = start;
            } else {
                let from = source(host, o.room.start) + (start - o.room.start);
                edits::write(&mut next, &host.id, from..from + length, text, WordSource::Script, None)?;
                opened = Some((start, o.caret.saturating_sub(lead).min(text.chars().count())));
            }
        } else if let Some(o) = overflow {
            let duration = edits::estimate(&o.text);
            let host = edits::clip(&next, &self.doc.timeline.clips[o.clip].id)?;
            let id = edits::insert(&mut next, &host, target, duration)?;
            edits::write(&mut next, &id, 0.0..duration, &o.text, WordSource::Script, None)?;
            inserted = Some((id, o.caret));
        }
        if next != *self.doc {
            self.commit_narration(next, "Edit script", false);
        }
        let sheet = Sheet::new(self.doc);
        if let Some((id, caret)) = inserted {
            let piece = sheet.pieces.iter().find(|p| self.doc.timeline.clips[p.clip].id == id);
            let start = piece.ok_or_else(|| anyhow::anyhow!("Missing inserted clip"))?.range.start;
            edits::set_caret(self, start + caret);
            return Ok(());
        }
        if let Some((start, caret)) = opened {
            edits::set_caret(self, sheet.at_time(start) + caret);
            return Ok(());
        }
        match caret {
            At::Word(_, offset) => {
                edits::set_caret(self, sheet.at_time(target) + offset);
                if erased && offset == 0 {
                    self.narration.edge = Edge::Head;
                }
            }
            At::Free(_) => {
                edits::set_caret(self, sheet.at_time(target));
                self.timeline_sec = target;
                if spaced {
                    self.narration.edge = Edge::Space;
                }
            }
        }
        Ok(())
    }
}
