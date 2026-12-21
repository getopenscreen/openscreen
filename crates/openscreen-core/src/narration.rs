//! Projection éditable de la timeline native. Les indices du curseur sont en
//! caractères Unicode. Le document est le seul propriétaire du texte, des
//! durées, des prises et des coupes. La feuille est reconstruite à la demande.
use crate::transcript_ops::build_transcript_words;
use crate::{document::*, timeline::trim_applies_to_clip};
use std::ops::Range;

mod edits;

mod dispatch;
mod media;
pub use dispatch::{edit, inspect};
pub(crate) use edits::rejoin_word_fragments;
pub use edits::{requests, requests_for_sheet, shortage, Session};
pub use media::*;
pub const EPS: f64 = 1e-6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Insert,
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
    RestoreCamera { clip_id: String, span: Range<f64> },
    Place(usize),
    Mode(Mode),
    Mic,
    Stop,
    Listen,
    Cancel,
    Keep(bool),
    Generate,
    Configure,
    Confirm,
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
    pub recording: bool,
    pub elapsed: f64,
    pub take_has_text: bool,
    pub transcribing: bool,
    pub listen_until: Option<std::time::Instant>,
    pub mic_status: String,
    pub generation: G,
    pub generation_open: bool,
    pub media_status: String,
    pub notice: String,
    pub follow: bool,
    typing: Option<edits::Run>,
}

impl<G> Editor<Option<G>> {
    pub fn generating(&self) -> bool {
        self.generation.is_some()
    }

    pub const MIC_KEY: u16 = b'M' as u16;
    pub const MIC_SHORTCUT: &'static str = "Ctrl + M";

    pub fn mic_action(&self, repeat: bool) -> Option<Action> {
        if repeat || self.transcribing || self.generation_open || self.generating() {
            None
        } else if self.recording {
            Some(Action::Stop)
        } else {
            Some(Action::Mic)
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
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
    pub time: Range<f64>,
    pub word: Option<String>,
    /// Whitespace-only drafts remain editable and timed, but have nothing to pronounce.
    pub has_text: bool,
    /// Index in the current document only. Never put archived words in the editable text.
    pub erased: Option<usize>,
    pub edited: bool,
    /// Only pending words need synthesis. A completed take remains switchable.
    pub synth: bool,
    pub take: Option<usize>,
    pub generated: bool,
    pub has_voice: bool,
    pub keep_voice: bool,
    pub has_camera: bool,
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
        self.has_text && !self.has_camera && !self.camera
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
        self.time.start
            + (self.time.end - self.time.start) * n as f64 / self.range.len().max(1) as f64
    }
}

#[derive(Default)]
pub struct Sheet {
    pub pieces: Vec<Piece>,
    pub text: Vec<char>,
    // Raw intervals, grouped with the same rule as the horizontal timeline.
    // They never own a character offset or a navigable row.
    pub cuts: Vec<Range<f64>>,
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
        && end - from < 0.30 - EPS
        && erasures
            .first()
            .is_none_or(|(span, _)| span.start >= end - EPS)
    {
        return;
    }
    let mut at = from;
    while end - at > EPS {
        if let Some(cut) = cuts
            .iter()
            .find(|r| r.start <= at + EPS && at < r.end - EPS)
        {
            at = end.min(cut.end);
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
        if !empty && erased.is_none() && !erasures.is_empty() && to - at < 0.30 - EPS {
            at = to;
            continue;
        }
        sheet.push(
            Piece {
                clip,
                range: 0..0,
                time: at..to,
                word: None,
                has_text: false,
                erased,
                edited: false,
                synth: false,
                take: None,
                generated: false,
                has_voice: false,
                keep_voice: false,
                has_camera: false,
                camera: false,
                camera_opt_out: false,
            },
            "",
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
                let span = raw(c, item.word.start_sec)..raw(c, item.word.end_sec);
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
                let has_voice = take.is_some()
                    || (!muted
                        && c.inserted_speech
                            .as_ref()
                            .is_none_or(|m| m.mode != InsertedSpeechMode::SubtitleOnly)
                        && ((w.from_recording && !w.edited)
                            || (c.is_synth_speech() && has_clip_audio)));
                out.push(
                    Piece {
                        clip: i,
                        range: 0..0,
                        time: a..b,
                        word: Some(w.word_id.clone()),
                        has_text,
                        // A replacement may cover an old silence. Keep its
                        // recovery target visible even if no gap remains.
                        erased: erased
                            .get(erased.partition_point(|(span, _)| span.end <= a + EPS))
                            .filter(|(span, _)| span.start < b - EPS)
                            .map(|(_, index)| *index),
                        // Old holds can have a whole draft in each word's
                        // original_text. A mic snapshot above is authoritative.
                        edited: w.edited && !c.is_synth_speech(),
                        synth: has_text && synth,
                        has_voice,
                        keep_voice: w.keep_voice,
                        has_camera,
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
        out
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
        if p.gap() && t < p.time.end - EPS {
            return p.range.start;
        }
        let f = ((t - p.time.start) / (p.time.end - p.time.start).max(EPS)).clamp(0., 1.);
        p.range.start + (f * p.range.len() as f64).round() as usize
    }
    pub fn at(&self, index: usize) -> f64 {
        self.piece(index).map_or(0., |p| p.time_at(index))
    }
    pub fn slice(&self, span: Range<usize>) -> String {
        self.text.get(span).unwrap_or_default().iter().collect()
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

    /// A dotted interval has no words. Backspace on that interval
    /// (or at the start of the first word after it) removes only that gap.
    /// A mixed selection is still an ordinary, duration-preserving text edit.
    pub fn backspace_on_silence(&self, r: Range<usize>) -> bool {
        if r.is_empty() {
            let at = self.index(r.start);
            return self.pieces.get(at).is_some_and(|p| {
                p.gap() || (p.range.start == r.start && at > 0 && self.pieces[at - 1].gap())
            });
        }
        let mut silence = false;
        for piece in &self.pieces[self.index(r.start)..] {
            if piece.range.start >= r.end {
                break;
            }
            if piece.gap() {
                silence = true;
            } else if piece.range.end > r.start {
                return false;
            }
        }
        silence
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
        n.caret = index.min(sheet.text.len());
        if !extend {
            n.anchor = n.caret;
        }
        n.mode = if n.anchor != n.caret
            || (n.caret < sheet.text.len() && sheet.piece(n.caret).is_some_and(Piece::gap))
        {
            Mode::Overtype
        } else {
            Mode::Insert
        };
        n.typing = None;
        n.notice.clear();
        // A completed operation must never hide the voice control for the next word.
        if !n.generating() {
            n.media_status.clear();
        }
        if !n.recording && !n.transcribing {
            n.mic_status.clear();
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

/// Maximum microphone duration in seconds for the target from [Editor::target].
/// Insert holds the picture for at most five minutes. Overtype can cross
/// contiguous clips in a selection, stopping at the first trim. Times refer
/// to the editor's raw clock.
pub fn recording_limit(timeline: &AxcutTimeline, at: f64, room: f64, insert: bool) -> f64 {
    if !at.is_finite() || at < 0.0 || timeline.clips.is_empty() {
        return 0.0;
    }
    if insert {
        return 300.0;
    }
    if !room.is_finite() || room <= 0.0 {
        return 0.0;
    }
    let mut end = at;
    for span in crate::timeline::kept_raw_spans(&timeline.clips, &timeline.trim_ranges) {
        if span.start_sec > end + EPS {
            break;
        }
        end = end.max(span.end_sec);
    }
    (end - at).min(room)
}

#[cfg(test)]
mod recording_tests {
    use super::*;

    #[test]
    fn overtype_stops_at_selection_or_clip_local_trim() {
        let first = AxcutClip {
            id: "original".into(),
            asset_id: "same".into(),
            source_start_sec: 1.0,
            source_end_sec: Some(5.0),
            timeline_start_sec: 0.0,
            timeline_end_sec: 4.0,
            word_refs: vec![],
            origin: RegionOrigin::User,
            reason: String::new(),
            crop_region: None,
            rotation: None,
            inserted_speech: None,
        };
        let copy = AxcutClip {
            id: "copy".into(),
            timeline_start_sec: 4.,
            timeline_end_sec: 8.,
            ..first.clone()
        };
        let timeline = AxcutTimeline {
            clips: vec![first, copy],
            trim_ranges: vec![AxcutTrimRange {
                id: "trim".into(),
                asset_id: "same".into(),
                clip_id: Some("copy".into()),
                start_sec: 2.,
                end_sec: 3.,
                reason: String::new(),
                origin: RegionOrigin::User,
            }],
            ..Default::default()
        };
        assert_eq!(recording_limit(&timeline, 0., 8., false), 5.);
        assert_eq!(recording_limit(&timeline, 4., 0.75, false), 0.75);
        assert_eq!(recording_limit(&timeline, 5., 1., false), 0.);
        assert_eq!(recording_limit(&timeline, 8., 0., false), 0.);
        assert_eq!(recording_limit(&timeline, 8., 0., true), 300.);
        assert_eq!(recording_limit(&timeline, 5.5, 2., false), 0.);
        assert_eq!(recording_limit(&timeline, 6., 10., false), 2.);
        assert_eq!(recording_limit(&timeline, f64::NAN, 1., true), 0.);
        assert_eq!(recording_limit(&timeline, 1., f64::INFINITY, false), 0.);
        assert_eq!(recording_limit(&AxcutTimeline::default(), 0., 1., true), 0.);
    }
}
