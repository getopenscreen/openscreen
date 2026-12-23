//! Native writing surface. Cells own text and time, never generation choices.
//! The edit reducer is independent of the project format and of the host UI.
use super::{edits, source, Mode, Session, Sheet, EPS};
use crate::document::{AxcutDocument, InsertedSpeechMode, WordSource};
use crate::narration_clips::{resize_hold, PROVIDER};
use anyhow::{ensure, Result};
use std::ops::Range;

/// Gaps shorter than `Sheet`'s pause threshold (0.30 s) are tiny word splits
/// (e.g. from overtyping a single character with space), not full pauses.
const SMALL_GAP_SEC: f64 = 0.30;

struct Cell {
    range: Range<usize>,
    time: Range<f64>,
    clip: usize,
    elastic: bool,
    text: Vec<char>,
    before: String,
    dirty: bool,
}

fn cells(sheet: &Sheet, doc: &AxcutDocument) -> Vec<Cell> {
    let mut result = Vec::new();
    let mut pieces = sheet.pieces.iter().peekable();
    while let Some(p) = pieces.next() {
        let clip = &doc.timeline.clips[p.clip];
        let elastic =
            clip.inserted_speech.as_ref().is_some_and(|m| {
                m.provider == PROVIDER && m.mode == InsertedSpeechMode::SubtitleOnly
            }) && sheet
                .cut_between(clip.timeline_start_sec, clip.timeline_end_sec)
                .is_none();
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
            time,
            clip: p.clip,
            elastic,
            text,
            before,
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
    cells[left].before = before_parts.join(" ");
    cells[left].dirty = true;
    (left, join)
}

fn change(
    cells: &mut Vec<Cell>,
    sheet: &Sheet,
    selection: Range<usize>,
    input: Input<'_>,
) -> (usize, usize) {
    let mut i = cells
        .partition_point(|c| c.range.start <= selection.start)
        .saturating_sub(1);
    let mut k = selection
        .start
        .saturating_sub(cells[i].range.start)
        .min(cells[i].text.len());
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
                cell.text.drain(a..b);
                cell.dirty = true;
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
    let data = match input {
        Input::Erase { back } => {
            if selection.is_empty() {
                if cells[i].elastic && ((back && k == 0) || (!back && k == cells[i].text.len())) {
                    return (i, k);
                }
                // Standing inside a tiny split gap between two words: Backspace/Delete closes it.
                if is_small_gap(&cells[i])
                    && i > 0
                    && i + 1 < cells.len()
                    && can_join(sheet, &cells[i - 1], &cells[i + 1])
                {
                    return merge_cells(cells, i - 1, i + 1);
                }
                if back && k == 0 && i > 0 {
                    // Directly adjacent words ("B |onjour"): remove the space, never 'B'.
                    if can_join(sheet, &cells[i - 1], &cells[i]) {
                        return merge_cells(cells, i - 1, i);
                    }
                    // Tiny split gap before this word ("B  |njour"): close the gap, never 'B'.
                    if i >= 2
                        && is_small_gap(&cells[i - 1])
                        && can_join(sheet, &cells[i - 2], &cells[i])
                    {
                        return merge_cells(cells, i - 2, i);
                    }
                    i -= 1;
                    k = cells[i].text.len();
                } else if !back && k == cells[i].text.len() && i + 1 < cells.len() {
                    // Directly adjacent words ("B| onjour"): Delete removes the space, never 'o'.
                    if can_join(sheet, &cells[i], &cells[i + 1]) {
                        return merge_cells(cells, i, i + 1);
                    }
                    // Tiny split gap after this word ("B|  njour"): Delete closes the gap, never 'n'.
                    if i + 2 < cells.len()
                        && is_small_gap(&cells[i + 1])
                        && can_join(sheet, &cells[i], &cells[i + 2])
                    {
                        return merge_cells(cells, i, i + 2);
                    }
                    i += 1;
                    k = 0;
                }
                if back && k > 0 {
                    k -= 1;
                    cells[i].text.remove(k);
                    cells[i].dirty = true;
                } else if !back && k < cells[i].text.len() {
                    cells[i].text.remove(k);
                    cells[i].dirty = true;
                }
            }
            return (i, k);
        }
        Input::Type(data) => data,
    };
    let overtype = selection.is_empty();
    for ch in data.chars() {
        if cells[i].elastic {
            cells[i].text.insert(k, ch);
            k += 1;
            cells[i].dirty = true;
            continue;
        }
        if ch.is_whitespace() {
            if !overtype {
                if !cells[i].text.is_empty() {
                    cells[i].text.insert(k, ch);
                    k += 1;
                    cells[i].dirty = true;
                }
                continue;
            }
            if k < cells[i].text.len() {
                // Overtype one character with silence, preserving the rest of the word's timing.
                let n = cells[i].text.len();
                let t0 = cells[i].time.start;
                let t1 = cells[i].time.end;
                let dt = t1 - t0;
                let char_start = t0 + dt * (k as f64 / n as f64);
                let char_end = t0 + dt * ((k + 1) as f64 / n as f64);
                let clip = cells[i].clip;
                let before = cells[i].before.clone();
                if n == 1 {
                    cells[i].text.clear();
                    cells[i].dirty = true;
                    if i + 1 < cells.len() {
                        i += 1;
                        k = 0;
                    } else {
                        k = 0;
                    }
                } else {
                    let left_text = cells[i].text[..k].to_vec();
                    let right_text = cells[i].text[k + 1..].to_vec();
                    let mut parts = Vec::with_capacity(3);
                    if !left_text.is_empty() && char_start > t0 + EPS {
                        parts.push(Cell {
                            range: 0..0,
                            time: t0..char_start,
                            clip,
                            elastic: false,
                            text: left_text,
                            before: before.clone(),
                            dirty: true,
                        });
                    }
                    let gap_idx = parts.len();
                    parts.push(Cell {
                        range: 0..0,
                        time: char_start..char_end,
                        clip,
                        elastic: false,
                        text: Vec::new(),
                        before: before.clone(),
                        dirty: true,
                    });
                    let has_right = !right_text.is_empty() && t1 > char_end + EPS;
                    if has_right {
                        parts.push(Cell {
                            range: 0..0,
                            time: char_end..t1,
                            clip,
                            elastic: false,
                            text: right_text,
                            before,
                            dirty: true,
                        });
                    }
                    let added = parts.len();
                    cells.splice(i..=i, parts);
                    if has_right {
                        i += added - 1;
                        k = 0;
                    } else if i + added < cells.len() {
                        i += added;
                        k = 0;
                    } else {
                        i += gap_idx;
                        k = 0;
                    }
                }
            } else if i + 1 < cells.len() {
                // At the end of a word or inside a silence: advance across the separator.
                i += 1;
                k = 0;
            }
            continue;
        }
        if overtype && k < cells[i].text.len() {
            cells[i].text[k] = ch;
        } else {
            cells[i].text.insert(k, ch);
        }
        k += 1;
        cells[i].dirty = true;
    }
    (i, k)
}

impl<G> Session<'_, G> {
    pub fn write_script(&mut self, data: &str) -> Result<()> {
        if data.is_empty() || self.narration.generating() {
            return Ok(());
        }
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
        let (index, offset) = change(&mut rows, &sheet, selection, input);
        let mut next = self.doc.clone();
        // Snapshot untouched original words before any split/merge write mutates them.
        for cell in rows.iter().filter(|c| c.dirty && !c.elastic) {
            let host = &self.doc.timeline.clips[cell.clip];
            let start = source(host, cell.time.start);
            let end = source(host, cell.time.end);
            if end > start + EPS {
                edits::remember_span(&mut next, host, start..end)?;
            }
        }
        let mut target = rows[index].time.start;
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
                let duration = edits::estimate(&after);
                if i < index {
                    target += duration - (cell.time.end - cell.time.start);
                }
                resize_hold(&mut next, &host.id, duration)?;
                // Remove the previous tail as well when the hold shrinks.
                edits::transcript(&mut next, &host.id)?.words.clear();
                end = start + duration;
            }
            if end <= start + EPS {
                continue;
            }
            // Script changes do not queue synthesis, including in a new hold.
            let original = self
                .doc
                .transcripts
                .iter()
                .find(|t| t.asset_id == host.asset_id)
                .and_then(|t| t.words.iter().find(|w| (w.start_sec - start).abs() <= EPS))
                .and_then(|w| w.original_text.clone())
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
        if next != *self.doc {
            self.commit_narration(next, "Edit script", false);
        }
        let at = Sheet::new(self.doc).at_time(target) + offset;
        edits::set_caret(self, at);
        Ok(())
    }
}
