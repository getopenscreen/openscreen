//! Native writing surface. Cells own text and time, never generation choices.
//! The edit reducer is independent of the project format and of the host UI.
use super::{edits, source, Mode, Session, Sheet, EPS};
use crate::document::{AxcutDocument, InsertedSpeechMode, WordSource};
use crate::narration_clips::{resize_hold, PROVIDER};
use anyhow::{ensure, Result};
use std::ops::Range;

struct Cell {
    range: Range<usize>,
    time: Range<f64>,
    clip: usize,
    elastic: bool,
    text: Vec<char>,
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
        });
    }
    result
}

enum Input<'a> {
    Type(&'a str),
    Erase { back: bool },
}

fn change(
    cells: &mut [Cell],
    selection: Range<usize>,
    input: Input<'_>,
    continuing: bool,
) -> (usize, usize) {
    let mut i = cells
        .partition_point(|c| c.range.start <= selection.start)
        .saturating_sub(1);
    let mut k = selection
        .start
        .saturating_sub(cells[i].range.start)
        .min(cells[i].text.len());
    if !selection.is_empty() {
        for cell in &mut cells[i..] {
            if cell.range.start >= selection.end {
                break;
            }
            let a = selection
                .start
                .saturating_sub(cell.range.start)
                .min(cell.text.len());
            let b = selection
                .end
                .saturating_sub(cell.range.start)
                .min(cell.text.len());
            cell.text.drain(a..b);
        }
    }
    let data = match input {
        Input::Erase { back } => {
            if selection.is_empty() {
                if cells[i].elastic && ((back && k == 0) || (!back && k == cells[i].text.len())) {
                    return (i, k);
                }
                if back && k == 0 && i > 0 {
                    i -= 1;
                    k = cells[i].text.len();
                } else if !back && k == cells[i].text.len() && i + 1 < cells.len() {
                    i += 1;
                    k = 0;
                }
                if back && k > 0 {
                    k -= 1;
                    cells[i].text.remove(k);
                } else if !back && k < cells[i].text.len() {
                    cells[i].text.remove(k);
                }
            }
            return (i, k);
        }
        Input::Type(data) => data,
    };
    if !cells[i].elastic
        && !continuing
        && selection.is_empty()
        && k > 0
        && k == cells[i].text.len()
        && !data.starts_with(char::is_whitespace)
        && i + 1 < cells.len()
    {
        i += 1;
        k = 0;
    }
    let mut replace = cells[i].text.is_empty() || (k == 0 && selection.is_empty());
    for ch in data.chars() {
        if !cells[i].elastic {
            if ch.is_whitespace() {
                if i + 1 == cells.len() {
                    break;
                }
                i += 1;
                k = 0;
                replace = true;
                continue;
            }
            if replace {
                cells[i].text.clear();
                k = 0;
                replace = false;
            }
        }
        cells[i].text.insert(k, ch);
        k += 1;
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
            self.narration.script_caret = Some(self.narration.caret);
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
                        self.narration.script_caret = None;
                        return Ok(());
                    }
                }
            }
        }
        let typing = matches!(input, Input::Type(_));
        let continuing = self.narration.script_caret == Some(selection.start);
        let (index, offset) = change(&mut rows, selection, input, continuing);
        let mut next = self.doc.clone();
        let mut target = rows[index].time.start;
        for (i, cell) in rows.iter().enumerate() {
            let before = sheet.slice(cell.range.clone());
            let after: String = cell.text.iter().collect();
            if before == after || (before.trim().is_empty() && after.is_empty()) {
                continue;
            }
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
            } else {
                edits::remember_span(&mut next, host, start..end)?;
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
                .unwrap_or(before);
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
        self.narration.script_caret = typing.then_some(self.narration.caret);
        Ok(())
    }
}
