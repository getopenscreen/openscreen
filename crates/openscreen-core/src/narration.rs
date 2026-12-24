//! Projection éditable de la timeline native. Les indices du curseur sont en
//! caractères Unicode. Le document est le seul propriétaire du texte, des
//! durées, des prises et des coupes. La feuille est reconstruite à la demande.
use crate::transcript_ops::build_transcript_words;
use crate::{document::*, timeline::trim_applies_to_clip};
use std::ops::Range;

mod edits;
mod script;
mod preview;
pub use preview::{speech_preview, SpeechSpan};
pub mod review;

mod dispatch;
mod media;
mod pauses;
pub mod recording;
pub use dispatch::{edit, inspect};
pub(crate) use edits::rejoin_word_fragments;
pub use edits::{requests, requests_for_sheet, shortage, Session};
pub use media::*;
pub use pauses::{hide_long_pauses, resting_pauses};
pub const EPS: f64 = 1e-6;
/// A letter typed over a silence takes this long, about two and a half words per second.
const LETTER_SEC: f64 = 0.08;
/// A shorter time without voice is the end of a word, not a pause.
pub const PAUSE_SEC: f64 = 0.30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Insert,
    #[default]
    Overtype,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreKind {
    Narration(VoiceRestore),
    Camera,
    Cuts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceRestore {
    Original,
    RemoveGenerated,
}

impl VoiceRestore {
    /// The gutter and the command use the same current, visible words.
    pub fn for_words<'a>(pieces: impl Iterator<Item = &'a Piece>) -> Option<Self> {
        let mut action = None;
        for piece in pieces {
            if piece.erased.is_some() || piece.edited {
                return Some(Self::Original);
            }
            if piece.generated {
                action = Some(Self::RemoveGenerated);
            }
        }
        action
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    RestoreRow { clip_id: String, span: Range<f64> },
    RestoreCut { start: f64 },
    /// Drop a voice-over added before Transcript handled every voice.
    RemoveVoice(String),
    RestoreCamera { clip_id: String, span: Range<f64> },
    Place(usize),
    Mode(Mode),
    Cancel,
    Record,
    StopRecording,
    Generate,
    CompleteVoice,
    CompleteCamera,
    ReincludeVoice,
    ReincludeCamera,
    RetakeCamera,
    Retake,
    Erase,
    Cut,
    Extend,
}

#[derive(Default)]
pub struct Editor<G = Option<()>> {
    pub focused: bool,
    pub dragging: bool,
    pub menu_dismissed: bool,
    pub caret: usize,
    pub anchor: usize,
    pub mode: Mode,
    /// Seconds captured so far while the microphone is open.
    pub recording: Option<f64>,
    pub transcribing: bool,
    pub generation: G,
    pub media_status: String,
    pub notice: String,
    pub follow: bool,
    typing: Option<edits::Run>,
    edge: Edge,
}

/// How the caret came to stand right before a word.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Edge {
    /// Placed there. Typing starts another word.
    #[default]
    None,
    /// Letters were just removed from the head of the word. Typing completes it.
    Head,
    /// A space just left the previous word. Backspace goes back to it.
    Space,
}

impl<G> Editor<Option<G>> {
    pub fn generating(&self) -> bool {
        self.generation.is_some()
    }

    /// A voice is being recorded or recognized. Nothing else may edit then.
    pub fn taking(&self) -> bool {
        self.recording.is_some() || self.transcribing
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// The text has no position of its own: the timeline says when, and the caret
    /// only says on which side of that instant to write, after one word or before
    /// the next. A caret that no longer matches the time gives way to it.
    fn caret_holds(&self, sheet: &Sheet, sec: f64) -> bool {
        (sheet.at(self.caret) - sec).abs() < 1e-3
    }

    /// Call after the time moved. A selection is a range, not a position, and stays.
    pub fn follow_time(&mut self, sheet: &Sheet, sec: f64) {
        if self.focused && self.selection().is_empty() && !self.caret_holds(sheet, sec) {
            let at = sheet.at_time(sec);
            if at != self.caret {
                self.typing = None;
                self.edge = Edge::None;
            }
            self.caret = at;
            self.anchor = at;
        }
    }

    /// Where to draw the one line that is both the text cursor and the playhead:
    /// a piece, and how far through it. The time stays exact, even inside a letter.
    pub fn spot(&self, sheet: &Sheet, sec: f64) -> Option<(usize, f64)> {
        if self.focused && self.selection().is_empty() && self.caret_holds(sheet, sec) {
            let i = sheet.index(self.caret);
            let p = sheet.pieces.get(i)?;
            let length = (p.time.end - p.time.start).max(EPS);
            return Some((i, (p.time_at(self.caret) - p.time.start) / length));
        }
        sheet.playhead(sec)
    }

    pub fn after_history(&mut self) {
        self.typing = None;
        self.notice.clear();
        self.media_status.clear();
        self.anchor = self.caret;
        self.follow = true;
    }
    pub fn blur(&mut self) {
        self.focused = false;
        self.dragging = false;
        self.menu_dismissed = false;
        self.mode = Mode::Overtype;
        self.typing = None;
        self.anchor = self.caret;
    }
    pub fn switch(&mut self, mode: Mode) {
        self.menu_dismissed = false;
        self.typing = None;
        self.mode = mode;
        self.focused = true;
    }
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub clip: usize,
    pub range: Range<usize>,
    /// Caret positions its time is shared between. A silence has one per letter that fits in it.
    pub letters: usize,
    pub time: Range<f64>,
    pub word: Option<String>,
    /// Whitespace-only drafts remain editable and timed, but have nothing to pronounce.
    pub has_text: bool,
    /// Index in the current document only. Never put archived words in the editable text.
    pub erased: Option<usize>,
    /// The part of an erased silence this gap answers for, without the camera. Such a silence is
    /// one passage from a word to the next, whatever part of it was erased. One too short for a
    /// pause has none: the camera goes on through it.
    pub emptied: Option<Range<f64>>,
    pub edited: bool,
    /// Only pending words need synthesis. A completed take remains switchable.
    pub synth: bool,
    pub take: Option<usize>,
    pub generated: bool,
    /// The playing take says these words.
    pub has_voice: bool,
    /// Some speech plays here, even if the text no longer matches it.
    pub audible: bool,
    pub keep_voice: bool,
    pub has_camera: bool,
    /// The visible face was filmed or synced with the playing take.
    pub camera_follows: bool,
    pub camera: bool,
    pub camera_opt_out: bool,
}

impl Piece {
    // "Keep" can mean keeping silence. A second, explicit action can include
    // those words again, but neither bulk action replaces an existing take.
    fn lacks_voice(&self) -> bool {
        self.has_text && !self.synth && !self.has_voice
    }

    fn lacks_camera(&self) -> bool {
        self.has_text && (!self.has_camera || self.synth) && !self.camera
    }

    pub fn needs_voice(&self) -> bool {
        self.lacks_voice() && !self.keep_voice
    }

    pub fn needs_camera(&self) -> bool {
        self.lacks_camera() && !self.camera_opt_out
    }

    pub fn skipped_voice(&self) -> bool {
        self.lacks_voice() && self.keep_voice
    }

    pub fn skipped_camera(&self) -> bool {
        self.lacks_camera() && self.camera_opt_out
    }

    pub fn gap(&self) -> bool {
        self.word.is_none()
    }
    pub fn time_at(&self, ch: usize) -> f64 {
        let n = ch.saturating_sub(self.range.start).min(self.range.len());
        self.time.start + (self.time.end - self.time.start) * n as f64 / self.letters.max(1) as f64
    }
}

#[derive(Default)]
pub struct Sheet {
    pub pieces: Vec<Piece>,
    inserted: std::collections::BTreeSet<usize>,
    held: std::collections::BTreeSet<usize>,
    pub text: Vec<char>,
    // Raw intervals, grouped with the same rule as the horizontal timeline.
    // They never own a character offset or a navigable row.
    pub cuts: Vec<Range<f64>>,
    cut_labels: Vec<String>,
}

pub fn raw(clip: &AxcutClip, t: f64) -> f64 {
    clip.timeline_start_sec + t - clip.source_start_sec
}

pub fn source(clip: &AxcutClip, t: f64) -> f64 {
    (clip.source_start_sec + t - clip.timeline_start_sec).clamp(
        clip.source_start_sec,
        clip.resolved_source_end_sec().max(clip.source_start_sec),
    )
}

fn fill_gap(
    sheet: &mut Sheet,
    clip: usize,
    from: f64,
    end: f64,
    cuts: &[Range<f64>],
    erasures: &[(Range<f64>, usize)],
    empty: bool,
) {
    if end <= from + EPS {
        return;
    }
    let erasures = &erasures[erasures.partition_point(|(span, _)| span.end <= from + EPS)..];
    if !empty
        && end - from < PAUSE_SEC - EPS
        && erasures
            .first()
            .is_none_or(|(span, _)| span.start >= end - EPS)
    {
        return;
    }
    let mut at = from;
    // The end of a long silence belongs to it, however short.
    let mut silent = false;
    while end - at > EPS {
        if let Some(cut) = cuts
            .iter()
            .find(|r| r.start <= at + EPS && at < r.end - EPS)
        {
            at = end.min(cut.end);
            silent = false;
            continue;
        }
        let mut to = (at + 1.).min(end);
        for c in cuts {
            for edge in [c.start, c.end] {
                if edge > at + EPS && edge < to - EPS {
                    to = edge;
                }
            }
        }
        let mut erased = None;
        if let Some((span, index)) =
            erasures.get(erasures.partition_point(|(span, _)| span.end <= at + EPS))
        {
            if span.start <= at + EPS {
                erased = Some(*index);
                to = to.min(span.end);
            } else {
                to = to.min(span.start);
            }
        }
        if !empty && !silent && erased.is_none() && !erasures.is_empty() && to - at < PAUSE_SEC - EPS {
            at = to;
            continue;
        }
        silent = erased.is_none();
        // The separator after a silence is its last position. The text of a held picture has
        // no silence, its picture lasts as long as the text.
        let letters = if sheet.held.contains(&clip) { 1 } else { ((to - at) / LETTER_SEC).round().max(1.) as usize };
        sheet.push(
            Piece {
                clip,
                range: 0..0,
                letters,
                time: at..to,
                word: None,
                has_text: false,
                erased,
                emptied: None,
                edited: false,
                synth: false,
                take: None,
                generated: false,
                has_voice: false,
                audible: false,
                keep_voice: false,
                has_camera: false,
                camera_follows: true,
                camera: false,
                camera_opt_out: false,
            },
            &" ".repeat(letters - 1),
        );
        at = to;
    }
}

impl Sheet {
    fn push(&mut self, mut p: Piece, s: &str) {
        if let Some(prev) = self.pieces.last() {
            self.text
                .push(if prev.clip != p.clip || prev.gap() || p.gap() {
                    '\n'
                } else {
                    ' '
                });
        }
        let start = self.text.len();
        self.text.extend(s.chars());
        p.range = start..self.text.len();
        self.pieces.push(p);
    }

    pub fn new(doc: &AxcutDocument) -> Self {
        use crate::timeline::{coalesce_by_identity, IdentifiedSpan, DEFAULT_COALESCE_EPSILON_SEC};
        let mut out = Self::default();
        let mut cut_spans = Vec::new();
        let takes: Vec<_> = crate::audio_live::audible_narration(doc, None).collect();
        let words = build_transcript_words(doc, "recording");
        let mut by_clip = std::collections::HashMap::<&str, Vec<_>>::new();
        for word in &words {
            if let Some(id) = &word.clip_id {
                by_clip.entry(id).or_default().push(word);
            }
        }
        for (i, c) in doc.timeline.clips.iter().enumerate() {
            if c.is_synth_speech() { out.inserted.insert(i); }
            if c.inserted_speech.as_ref().is_some_and(|m| m.mode == crate::document::InsertedSpeechMode::SubtitleOnly) {
                out.held.insert(i);
            }
            let mut cuts = Vec::new();
            for t in doc
                .timeline
                .trim_ranges
                .iter()
                .filter(|t| trim_applies_to_clip(t, c))
            {
                let start = raw(c, t.start_sec).max(c.timeline_start_sec);
                let end = raw(c, t.end_sec).min(c.timeline_end_sec);
                if end > start + EPS {
                    cuts.push(start..end);
                    cut_spans.push(IdentifiedSpan {
                        id: t.id.clone(),
                        start,
                        end,
                        identity: String::new(),
                    });
                }
            }
            let mut erased = Vec::<(Range<f64>, usize)>::new();
            for (index, item) in doc
                .timeline
                .erased_narration
                .iter()
                .enumerate()
                .filter(|(_, e)| is_original(c, e))
            {
                // The original word bounds remain exact for restore. The planned
                // audio interval also includes the gap before the next erased word.
                let end = item.audio_end_sec.unwrap_or(item.word.end_sec);
                let span = raw(c, item.word.start_sec)..raw(c, end);
                if let Some((prior, _)) = erased.last_mut().filter(|(prior, j)| {
                    doc.timeline.erased_narration[*j].group_id == item.group_id
                        && (prior.end - span.start).abs() < EPS
                }) {
                    prior.end = span.end;
                } else {
                    erased.push((span, index));
                }
            }
            erased.sort_by(|a, b| a.0.start.total_cmp(&b.0.start));
            let media = doc.assets.iter().find(|a| a.id == c.asset_id);
            let host_camera = c.inserted_speech.as_ref().and_then(|m| {
                let t = doc
                    .assets
                    .iter()
                    .find(|a| a.id == m.parent_source_asset_id)?
                    .camera_track
                    .as_ref()?;
                t.camera_at(m.split_source_sec)
            });
            let first = out.pieces.len();
            let mut last = c.timeline_start_sec;
            for w in by_clip.get(c.id.as_str()).into_iter().flatten() {
                if w.trimmed {
                    continue;
                }
                let mut a = raw(c, w.start_sec.max(c.source_start_sec)).max(last);
                let mut b =
                    raw(c, w.end_sec.min(c.resolved_source_end_sec())).min(c.timeline_end_sec);
                // A trim resized on the timeline can cut into either edge of a
                // retained word. Anchor its caret on the playable side.
                let middle = raw(c, (w.start_sec + w.end_sec) * 0.5);
                for cut in &cuts {
                    if cut.end <= middle {
                        a = a.max(cut.end);
                    } else if cut.start > middle {
                        b = b.min(cut.start);
                    }
                }
                if b - a <= EPS {
                    continue;
                }
                fill_gap(&mut out, i, last, a, &cuts, &erased, false);
                let take = takes.iter().position(|(t, span)| {
                    t.clip_id.as_deref() == Some(&c.id)
                        && span.raw.start_sec <= a + EPS
                        && span.raw.end_sec >= b - EPS
                });
                let generated =
                    take.is_some_and(|j| crate::audio_live::is_generated_narration(takes[j].0));
                let has_text = !w.text.trim().is_empty();
                let synth = w.retake_requested
                    || (w.is_synth
                        && c.inserted_speech
                            .as_ref()
                            .is_none_or(|m| m.mode == InsertedSpeechMode::SubtitleOnly));
                let at = (w.start_sec + w.end_sec) * 0.5;
                let visible_camera = media
                    .and_then(|m| m.camera_track.as_ref())
                    .and_then(|t| t.camera_at(at));
                let has_camera =
                    visible_camera.is_some_and(|cam| cam.offset_ms as f64 / 1000. <= at);
                let camera = w
                    .camera_requested
                    .unwrap_or(synth && (has_camera || host_camera.is_some()));
                let muted = doc
                    .timeline
                    .mute_ranges
                    .iter()
                    .any(|m| m.start_sec < b - EPS && m.end_sec > a + EPS);
                let has_clip_audio = media.is_some_and(|m| {
                    m.audio.is_some()
                        || m.camera_track
                            .as_ref()
                            .is_some_and(|t| t.active_override_audio_path().is_some())
                });
                let has_voice = (take.is_some() && !w.script)
                    || (take.is_none()
                        && !muted
                        && c.inserted_speech
                            .as_ref()
                            .is_none_or(|m| m.mode != InsertedSpeechMode::SubtitleOnly)
                        && ((w.from_recording && !w.edited)
                            || (c.is_synth_speech() && has_clip_audio && !w.script)));
                // A replacement may cover an old silence. Keep its
                // recovery target visible even if no gap remains.
                let archived = erased
                    .get(erased.partition_point(|(span, _)| span.end <= a + EPS))
                    .filter(|(span, _)| span.start < b - EPS)
                    .map(|(_, index)| *index);
                let audible = has_voice
                    || take.is_some()
                    || (!muted && !c.is_synth_speech() && (w.from_recording || archived.is_some()));
                out.push(
                    Piece {
                        clip: i,
                        range: 0..0,
                        letters: w.text.chars().count(),
                        time: a..b,
                        word: Some(w.word_id.clone()),
                        has_text,
                        erased: archived,
                        emptied: None,
                        // Old holds can have a whole draft in each word's
                        // original_text. A mic snapshot above is authoritative.
                        edited: w.edited && !c.is_synth_speech(),
                        synth: has_text && synth,
                        has_voice,
                        audible,
                        keep_voice: w.keep_voice,
                        has_camera,
                        camera_follows: media
                            .and_then(|m| m.camera_track.as_ref())
                            .is_none_or(|t| {
                                t.follows(at, take.map(|j| takes[j].0.asset_id.as_str()))
                            }),
                        camera: has_text && camera,
                        camera_opt_out: w.camera_requested == Some(false),
                        take,
                        generated,
                    },
                    &w.text,
                );
                last = b;
            }
            fill_gap(
                &mut out,
                i,
                last,
                c.timeline_end_sec,
                &cuts,
                &erased,
                (last - c.timeline_start_sec).abs() < EPS,
            );
            let end = c.timeline_end_sec;
            let mut busy: Vec<_> = out.pieces[first..].iter().filter(|p| !p.gap()).map(|p| p.time.clone()).collect();
            busy.extend(cuts.iter().cloned().chain([end..end]));
            busy.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut from = c.timeline_start_sec;
            for taken in busy {
                let silence = from..taken.start;
                from = from.max(taken.end);
                let pieces = &mut out.pieces[first..];
                let a = pieces.partition_point(|p| p.time.end <= silence.start + EPS);
                let b = pieces.partition_point(|p| p.time.start < silence.end - EPS);
                if silence.end - silence.start < PAUSE_SEC - EPS || !pieces[a..b].iter().any(|p| p.erased.is_some()) {
                    continue;
                }
                let mut start = silence.start;
                for i in a..b {
                    let until = if i + 1 < b { pieces[i + 1].time.start } else { silence.end };
                    pieces[i].emptied = Some(start..until);
                    start = until;
                }
            }
            // Erasing words never touches the media, which may still be talking.
            let wordless = out.pieces[first..].iter().all(Piece::gap);
            for p in out.pieces[first..].iter_mut().filter(|p| p.gap()) {
                let at = (p.time.start + p.time.end) * 0.5;
                let take = takes.iter().any(|(t, span)| {
                    t.clip_id.as_deref() == Some(&c.id)
                        && span.raw.start_sec <= at
                        && span.raw.end_sec > at
                });
                let muted = doc
                    .timeline
                    .mute_ranges
                    .iter()
                    .any(|m| m.start_sec <= at && m.end_sec > at);
                p.audible = (p.erased.is_some() && (take || !muted)) || (wordless && take);
                p.has_camera = media
                    .and_then(|m| m.camera_track.as_ref())
                    .is_some_and(|t| t.camera_at(source(c, at)).is_some());
            }
        }
        // Interior gap rows have a separator after them. Give the last gap
        // a single blank so its start and the end-of-project caret have
        // distinct offsets, without adding a row or changing earlier offsets.
        if let Some(last) = out.pieces.last_mut().filter(|p| p.gap()) {
            out.text.push(' ');
            last.range.end = out.text.len();
        }
        out.cuts = coalesce_by_identity(&cut_spans, DEFAULT_COALESCE_EPSILON_SEC)
            .into_iter()
            .map(|g| g.start..g.end)
            .collect();
        // A cut remains visible, but never owns editable offsets. Use the same
        // coalesced ranges as the timeline, including cuts across occurrences.
        out.cut_labels.resize(out.cuts.len(), String::new());
        for word in words.iter().filter(|w| w.trimmed) {
            let at = (word.timeline_start_sec + word.timeline_end_sec) * 0.5;
            let index = out.cuts.partition_point(|cut| cut.end <= at);
            if out.cuts.get(index).is_some_and(|cut| cut.contains(&at)) {
                let label = &mut out.cut_labels[index];
                if !label.is_empty() { label.push(' '); }
                label.push_str(&word.text);
            }
        }
        out
    }

    /// The first recording to offer a transcription for, on a blank sheet. Erasing every
    /// word does not make a recording one that was never transcribed.
    pub fn untranscribed<'a>(&self, doc: &'a AxcutDocument) -> Option<&'a AxcutClip> {
        if !self.cuts.is_empty() || self.pieces.iter().any(|p| !p.gap()) {
            return None;
        }
        // Typing alone leaves an "auto" transcript behind. Older transcriptions can say so too.
        let known = |c: &AxcutClip| doc.transcripts.iter().any(|t| t.asset_id == c.asset_id && t.language != "auto")
            || doc.timeline.erased_narration.iter().any(|e| e.clip_id == c.id && e.word.source == Some(WordSource::Asr));
        doc.timeline.clips.iter().find(|c| c.inserted_speech.is_none() && !known(c))
    }

    pub fn cut_text(&self, index: usize) -> &str {
        self.cut_labels.get(index).map_or("", String::as_str)
    }

    pub fn cut_between(&self, start: f64, end: f64) -> Option<&Range<f64>> {
        self.cuts
            .get(self.cuts.partition_point(|c| c.end <= start + EPS))
            .filter(|c| c.start < end - EPS)
    }

    // Match the word's source-time midpoint, including trims resized on
    // the timeline. A voice reset must leave the archive under a cut intact.
    pub fn word_visible(&self, clip: &AxcutClip, word: &AxcutWord) -> bool {
        let mid = raw(clip, (word.start_sec + word.end_sec) * 0.5);
        let i = self.cuts.partition_point(|c| c.end <= mid);
        !self.cuts.get(i).is_some_and(|c| c.contains(&mid))
    }

    pub fn index(&self, at: usize) -> usize {
        self.pieces
            .partition_point(|p| p.range.start <= at)
            .saturating_sub(1)
    }
    pub fn piece(&self, at: usize) -> Option<&Piece> {
        self.pieces.get(self.index(at))
    }
    pub fn at_time(&self, t: f64) -> usize {
        let i = self
            .pieces
            .partition_point(|p| p.time.end <= t + EPS)
            .min(self.pieces.len().saturating_sub(1));
        let Some(p) = self.pieces.get(i) else {
            return 0;
        };
        let n = ((t - p.time.start) / (p.time.end - p.time.start).max(EPS)).clamp(0., 1.) * p.letters as f64;
        if p.gap() && t < p.time.end - EPS {
            return p.range.start + ((n + 1e-4) as usize).min(p.letters - 1);
        }
        p.range.start + n.round() as usize
    }
    pub fn at(&self, index: usize) -> f64 {
        self.piece(index).map_or(0., |p| p.time_at(index))
    }
    pub fn slice(&self, span: Range<usize>) -> String {
        self.text.get(span).unwrap_or_default().iter().collect()
    }
    /// What a double click selects: the word there, or the whole silence.
    pub fn unit(&self, at: usize) -> Range<usize> {
        let i = self.index(at);
        if self.pieces.is_empty() { return 0..0 }
        let joined = |a: &Piece, b: &Piece| a.gap() && b.gap() && a.clip == b.clip && b.time.start - a.time.end < EPS;
        let first = (1..=i).rev().find(|j| !joined(&self.pieces[j - 1], &self.pieces[*j])).unwrap_or(0);
        let last = (i..self.pieces.len() - 1).find(|j| !joined(&self.pieces[*j], &self.pieces[j + 1])).unwrap_or(self.pieces.len() - 1);
        self.pieces[first].range.start..self.pieces[last].range.start + self.pieces[last].letters
    }
    /// The word before or after a position, a silence counts as one.
    pub fn jump(&self, at: usize, back: bool) -> usize {
        if back {
            return self.unit(at.saturating_sub(1)).start;
        }
        let end = self.unit(at).end.max(at + 1);
        self.pieces.get(self.pieces.partition_point(|p| p.range.start < end)).map_or(self.text.len(), |p| p.range.start)
    }
    /// The blanks of a silence are positions, not text.
    pub fn copied(&self, span: Range<usize>) -> String {
        let text = self.slice(span);
        text.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
    }
    /// The checkbox and the edit command target the same complete words.
    pub fn selected_words(&self, r: Range<usize>) -> impl Iterator<Item = &Piece> {
        self.pieces.iter().filter(move |p| {
            p.has_text
                && if r.is_empty() {
                    p.range.contains(&r.start) || p.range.end == r.start
                } else {
                    p.range.end > r.start && p.range.start < r.end
                }
        })
    }

    /// The writing view uses the same Unicode offsets as the temporal sheet.
    /// Empty intervals use the separator itself as a selectable blank. A line
    /// only wraps at a separator, never inside the blanks of a silence.
    pub fn writing_text(&self) -> String {
        let mut text = self.text.clone();
        for p in self.pieces.iter().filter(|p| p.gap()) {
            text[p.range.start..p.range.start + p.letters - 1].fill('\u{a0}');
        }
        for pair in self.pieces.windows(2) {
            let (left, right) = (&pair[0], &pair[1]);
            if left.clip == right.clip || self.inserted.contains(&right.clip) || self.inserted.contains(&left.clip) {
                text[left.range.end] = ' ';
            }
        }
        text.into_iter().collect()
    }

    /// Keyboard word deletion is a script edit. It never authorizes a video cut.
    pub fn word_deletion(&self, caret: usize, back: bool) -> Range<usize> {
        let at = caret.min(self.text.len());
        if back {
            self.pieces.iter().rev()
                .find(|p| p.has_text && p.range.start < at)
                .map_or(at..at, |p| p.range.start..at.min(p.range.end))
        } else {
            self.pieces.iter()
                .find(|p| p.has_text && p.range.end > at)
                .map_or(at..at, |p| at.max(p.range.start)..p.range.end)
        }
    }

    /// A read-only position within the visible transcript, including empty spans.
    /// At a shared edge the next piece owns the playhead.
    pub fn playhead(&self, seconds: f64) -> Option<(usize, f64)> {
        if !seconds.is_finite() {
            return None;
        }
        let last = self.pieces.len().checked_sub(1)?;
        let index = self.pieces.partition_point(|p| p.time.end <= seconds).min(last);
        let span = &self.pieces[index].time;
        let fraction = (seconds - span.start) / (span.end - span.start).max(EPS);
        Some((index, fraction.clamp(0., 1.)))
    }

    /// Camera generation needs context. At a caret take the audible phrase
    /// containing that word. An explicit selection always wins.
    pub fn camera_target(&self, selection: Range<usize>) -> Range<usize> {
        if !selection.is_empty() || self.pieces.is_empty() {
            return selection;
        }
        let mut start = self.index(selection.start);
        if !self.pieces[start].has_text {
            return selection;
        }
        let mut end = start;
        let follows = |i: usize| {
            let (a, b) = (&self.pieces[i - 1], &self.pieces[i]);
            a.has_text
                && b.has_text
                && a.clip == b.clip
                && a.take == b.take
                && a.synth == b.synth
                && a.camera == b.camera
                && b.time.start - a.time.end < 0.30
                && self.cut_between(a.time.end, b.time.start).is_none()
        };
        while start > 0 && follows(start) {
            start -= 1;
        }
        while end + 1 < self.pieces.len() && follows(end + 1) {
            end += 1;
        }
        self.pieces[start].range.start..self.pieces[end].range.end
    }

    pub fn voice_choice(&self, r: Range<usize>) -> Option<bool> {
        let mut words = self.selected_words(r).peekable();
        words.peek()?;
        Some(words.all(|p| p.synth || p.generated))
    }

    pub fn selection_time(&self, r: Range<usize>) -> Range<f64> {
        let start = self.at(r.start);
        start..self.at(r.end).max(start)
    }
}

impl<G> Editor<Option<G>> {
    pub fn place(&mut self, sheet: &Sheet, index: usize, extend: bool) -> f64 {
        let n = self;
        n.focused = !n.generating();
        n.menu_dismissed = false;
        if n.caret != index || extend {
            n.edge = Edge::None;
        }
        n.caret = index.min(sheet.text.len());
        if !extend {
            n.anchor = n.caret;
        }
        n.mode = Mode::Overtype;
        n.typing = None;
        n.notice.clear();
        // A completed operation must never hide the voice control for the next word.
        if !n.generating() {
            n.media_status.clear();
        }
        n.follow = true;

        sheet.at(n.caret)
    }
}
impl<G> Editor<Option<G>> {
    pub fn target(&self, s: &Sheet, timeline_sec: f64) -> (f64, f64, bool) {
        let n = self;
        let r = n.selection();
        let i = if n.focused {
            r.start
        } else {
            s.at_time(timeline_sec)
        };
        let Some(p) = s.piece(i) else {
            return (0., 0., false);
        };
        let at = if n.focused { s.at(i) } else { timeline_sec };
        let chosen = if n.focused {
            n.mode == Mode::Insert
        } else {
            !p.gap() || i == s.text.len()
        };
        let end = if n.focused && !r.is_empty() {
            s.selection_time(r).end
        } else {
            s.pieces[s.index(i)..]
                .iter()
                .take_while(|q| q.clip == p.clip && q.gap() == p.gap())
                .last()
                .map_or(at, |q| q.time.end)
        };
        let end = s.cut_between(at, end).map_or(end, |cut| cut.start);
        (at, (end - at).max(0.), chosen)
    }
}
