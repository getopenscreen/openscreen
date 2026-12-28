//! The level lines of the timeline: where each one is on screen, and what the pointer
//! does to it. The three shells only draw a [`LevelLane`] and forward the pointer to a
//! [`LevelDrag`], so a gesture gives the same line everywhere.
use crate::{
    clip_sound::{self, ClipSound, Curve, LevelLine},
    commands::DocumentCommand,
    document::{AxcutClip, AxcutDocument},
};
use crate::take_sounds::{planned, played_beside};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Room kept above and below a line, so that its keyframes stay whole.
const PAD: f64 = 4.;
/// Pointer travel that turns a click into a drag.
const DRAG_PX: f64 = 3.;
const KEY_REACH_PX: f64 = 8.;
/// The point at the end of an added sound leaves room around it to pull that edge.
const END_REACH_PX: f64 = 4.;
const LINE_REACH_PX: f64 = 5.;
const SIDE_REACH_PX: f64 = 6.;
/// Height of the loudest sound when its line is in the middle.
const WAVE_AS_RECORDED: f64 = 0.62;
/// Sides of an added sound, which trim it.
const TRIM_PX: f64 = 8.;
/// The shortest stretch worth selecting.
const MIN_STRETCH_SEC: f64 = 0.12;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LevelTarget {
    Clip { clip_id: String, curve: Curve },
    Track { track_id: String },
}

/// What the pointer is on, which decides its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LevelSpot {
    /// Mutes the curve.
    Speaker,
    /// A keyframe, which goes anywhere between its neighbours.
    Key,
    /// A keyframe at an end of the clip, which only goes up and down.
    End,
    /// The line itself: the whole level goes up and down.
    Line,
    /// Off the line: a click adds a keyframe, a drag selects a stretch.
    Add,
    /// A side of the selected stretch.
    Side,
}

/// What to show next to the pointer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelHint {
    pub spot: LevelSpot,
    pub x: f64,
    pub y: f64,
    pub label: String,
}

/// A part of a curve, to change it alone. In source seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelStretch {
    pub target: LevelTarget,
    pub secs: [f64; 2],
}

/// What a curve plays, which gives its name and its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LevelSound {
    /// The microphone, or the voice that replaced it.
    Voice,
    /// The system sound of the same take.
    System,
    /// All the sound of a clip that only has one.
    Clip,
    /// Music or an effect, on its own pill.
    Added,
}

/// The sentence that says what the pointer can do. Each is a key of the translations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LevelHelp {
    Line,
    /// With a stretch selected.
    Stretch,
    Point,
    Add,
    /// While a stretch is being selected.
    Release,
    Side,
    Mute,
    Unmute,
    /// On a muted curve, which only its icon wakes up.
    Muted,
    /// During any other drag.
    Cancel,
    /// On the strip, which moves the clip.
    Move,
}

impl LevelHelp {
    pub fn key(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Stretch => "stretch",
            Self::Point => "point",
            Self::Add => "add",
            Self::Release => "release",
            Self::Side => "side",
            Self::Mute => "mute",
            Self::Unmute => "unmute",
            Self::Muted => "muted",
            Self::Cancel => "cancel",
            Self::Move => "move",
        }
    }
}

/// An entry of the menu of a curve, which is never the menu of its clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LevelEdit {
    AddPoint { sec: f64, level: f64 },
    RemovePoint { sec: f64 },
    RemoveAllPoints,
    /// Leaves the line as it is: the shell shows this stretch as selected.
    SelectStretch { secs: [f64; 2] },
    MuteStretch { secs: [f64; 2] },
    LowerStretch { secs: [f64; 2] },
    RestoreStretch { secs: [f64; 2] },
}

/// The strip above the curves of a clip card, which moves the clip and holds its name and
/// its buttons.
pub fn clip_grip(card_height: f64) -> f64 {
    (card_height * 0.22).clamp(14., 18.).round()
}

/// The one of an added sound, whose name is on its curve.
const TRACK_GRIP: f64 = 7.;

fn under(grip: f64, card: Rect) -> Rect {
    Rect { y: card.y + grip, height: (card.height - grip).max(1.), ..card }
}

/// One level line on screen. Up is always louder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelLane {
    pub target: LevelTarget,
    pub sound: LevelSound,
    pub rect: Rect,
    pub rtl: bool,
    /// Source seconds at the two ends of the clip.
    pub edges: [f64; 2],
    /// Source seconds at the two sides of `rect`, which only holds what is on screen.
    pub seen: [f64; 2],
    pub line: LevelLine,
}

/// The lines of a clip card: the voice on top, the system sound under it when it has some.
pub fn clip_lanes(doc: &AxcutDocument, clip_id: &str, card: Rect, others: bool, rtl: bool) -> Vec<LevelLane> {
    let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == clip_id) else { return Vec::new() };
    let sound = clip.sound.clone().unwrap_or_default();
    let card = under(clip_grip(card.height), card);
    let split = if others { (card.height / 2.).round() } else { card.height };
    let lane = |curve, y, height| LevelLane {
        target: LevelTarget::Clip { clip_id: clip_id.to_owned(), curve },
        sound: match (curve, others) {
            (Curve::Others, _) => LevelSound::System,
            (Curve::Voice, true) => LevelSound::Voice,
            (Curve::Voice, false) => LevelSound::Clip,
        },
        rect: Rect { y: card.y + y, height, ..card },
        rtl,
        edges: clip_sound::edges(clip),
        seen: clip_sound::edges(clip),
        line: sound.line(curve).clone(),
    };
    let mut lanes = vec![lane(Curve::Voice, 0., split)];
    if others {
        lanes.push(lane(Curve::Others, split, card.height - split));
    }
    lanes
}

/// The line of an added sound, over its pill.
pub fn track_lane(doc: &AxcutDocument, track_id: &str, pill: Rect, rtl: bool) -> Option<LevelLane> {
    let track = doc.audio_tracks.iter().find(|t| t.id == track_id)?;
    let from = clip_sound::track_source_start(track);
    let edges = [from, from + (track.end_ms - track.start_ms).max(0.) / 1000.];
    Some(LevelLane {
        target: LevelTarget::Track { track_id: track_id.to_owned() },
        sound: LevelSound::Added,
        rect: under(TRACK_GRIP, pill),
        rtl,
        edges,
        seen: edges,
        line: clip_sound::track_line(track),
    })
}

impl LevelLane {
    /// For a timeline that scrolls: `rect` only shows this part of the card, from 0 to 1.
    pub fn showing(mut self, [from, to]: [f64; 2]) -> Self {
        let at = |part: f64| self.edges[0] + part.clamp(0., 1.) * (self.edges[1] - self.edges[0]);
        self.seen = [at(from), at(to)];
        self
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        let r = self.rect;
        (r.x..=r.x + r.width).contains(&x) && (r.y..=r.y + r.height).contains(&y)
    }

    pub fn y_of(&self, level: f64) -> f64 {
        let r = self.rect;
        r.y + r.height - PAD - level * (r.height - 2. * PAD).max(1.)
    }

    /// The middle, where the sound is as recorded, holds the pointer a little.
    pub fn level_at_y(&self, y: f64) -> f64 {
        let r = self.rect;
        let level = ((r.y + r.height - PAD - y) / (r.height - 2. * PAD).max(1.)).clamp(0., 1.);
        if (self.y_of(clip_sound::UNITY) - y).abs() <= 1.5 { clip_sound::UNITY } else { level }
    }

    pub fn x_of(&self, sec: f64) -> f64 {
        let along = (sec - self.seen[0]) / (self.seen[1] - self.seen[0]).max(1e-9);
        self.rect.x + self.rect.width * if self.rtl { 1. - along } else { along }
    }

    pub fn sec_at_x(&self, x: f64) -> f64 {
        let along = ((x - self.rect.x) / self.rect.width.max(1.)).clamp(0., 1.);
        let along = if self.rtl { 1. - along } else { along };
        self.seen[0] + along * (self.seen[1] - self.seen[0])
    }

    /// The line to draw, in pixels. A muted curve lies at the bottom.
    pub fn path(&self) -> Vec<(f64, f64)> {
        clip_sound::points(&self.line, self.seen).into_iter()
            .map(|(sec, level)| (self.x_of(sec), self.y_of(level)))
            .collect()
    }

    /// The part of a curve that is on screen, as tall as it plays: it grows and shrinks with
    /// the line, and lies flat where the line is at the bottom. `peaks` cover the whole clip.
    pub fn wave(&self, peaks: &[f32]) -> Vec<f32> {
        self.wave_span(peaks, 0.0, 1.0)
    }

    /// Zoom-aware variant of [`Self::wave`] (`#1715`): `peaks` cover `[start_frac, end_frac]`
    /// of the clip's source span (`[0.0, 1.0]` for overview waves).
    pub fn wave_span(&self, peaks: &[f32], start_frac: f32, end_frac: f32) -> Vec<f32> {
        if peaks.is_empty() {
            return Vec::new();
        }
        let count = peaks.len() as f64;
        let [edge_from, edge_to] = self.edges;
        let edge_span = (edge_to - edge_from).max(1e-9);
        let sf = (start_frac as f64).clamp(0.0, 1.0);
        let ef = (end_frac as f64).clamp(sf, 1.0);
        let from = edge_from + sf * edge_span;
        let to = (edge_from + ef * edge_span).max(from + 1e-9);
        let at = |sec: f64| ((sec - from) / (to - from) * count).clamp(0., count);
        let (first, last) = (at(self.seen[0]).floor() as usize, at(self.seen[1]).ceil() as usize);
        let mut wave: Vec<f32> = (first..last)
            .map(|i| {
                let sec = from + (i as f64 + 0.5) / count * (to - from);
                self.wave_height(peaks[i], sec)
            })
            .collect();
        if self.rtl {
            wave.reverse();
        }
        wave
    }

    /// Part of the lane that a peak fills. As recorded, the loudest one leaves some room.
    fn wave_height(&self, peak: f32, sec: f64) -> f32 {
        if self.line.muted {
            return 0.;
        }
        (peak * (WAVE_AS_RECORDED * self.line.level_at(sec) / clip_sound::UNITY) as f32).min(1.)
    }

    /// The keyframes to draw. A flat line has one at each end.
    pub fn keys(&self) -> Vec<(f64, f64)> {
        if self.line.muted {
            return Vec::new();
        }
        let ends = self.edges.map(|sec| (sec, self.line.level_at(sec)));
        let inside = self.line.keys.iter().map(|k| (k.source_sec, k.level));
        let shown = |sec: f64| sec >= self.seen[0] - 1e-6 && sec <= self.seen[1] + 1e-6;
        inside.chain(ends.into_iter().filter(|_| self.line.keys.is_empty()))
            .filter(|(sec, _)| shown(*sec))
            .map(|(sec, level)| (self.x_of(sec), self.y_of(level)))
            .collect()
    }

    /// The keyframes to draw as rings, which the line leaves open. Those at the ends of the
    /// clip only show under the pointer: they would overlap between two clips.
    pub fn rings(&self, hovered: bool) -> Vec<(f64, f64)> {
        let ends = self.edges.map(|sec| self.x_of(sec));
        self.keys().into_iter()
            .filter(|(x, _)| hovered || ends.iter().all(|end| (end - x).abs() > 0.5))
            .collect()
    }

    /// Centre and radius of the speaker button, or `None` on a card too narrow for it.
    pub fn speaker(&self) -> Option<(f64, f64, f64)> {
        let r = self.rect;
        let radius = (r.height / 2. - 2.).clamp(5., 9.);
        let along = 6. + radius;
        let x = if self.rtl { r.x + r.width - along } else { r.x + along };
        (r.width >= 48.).then_some((x, r.y + r.height / 2., radius))
    }

    pub fn on_speaker(&self, x: f64, y: f64) -> bool {
        self.speaker().is_some_and(|(cx, cy, r)| (x - cx).hypot(y - cy) <= r + 2.)
    }

    fn key_at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let away = |k: &(f64, f64)| (x - k.0).hypot(y - k.1);
        let ends = self.edges.map(|sec| self.x_of(sec));
        let reach = |k: &(f64, f64)| {
            let end = ends.iter().any(|x| (x - k.0).abs() < 0.5);
            if end && self.sound == LevelSound::Added { END_REACH_PX } else { KEY_REACH_PX }
        };
        self.keys().into_iter().filter(|k| away(k) <= reach(k)).min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    fn on_line(&self, x: f64, y: f64) -> bool {
        let reach = LINE_REACH_PX.min(self.rect.height / 5.);
        self.path().windows(2).any(|ends| {
            let ((ax, ay), (bx, by)) = (ends[0], ends[1]);
            let (dx, dy) = (bx - ax, by - ay);
            let along = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0., 1.);
            (x - ax - along * dx).hypot(y - ay - along * dy) <= reach
        })
    }

    fn on_trim(&self, x: f64) -> bool {
        let r = self.rect;
        r.width > 4. * TRIM_PX && (x - r.x < TRIM_PX || r.x + r.width - x < TRIM_PX)
    }

    /// `None` where the pointer still works on the clip: off the curve, or on a muted one.
    pub fn spot(&self, x: f64, y: f64) -> Option<LevelSpot> {
        if self.on_speaker(x, y) {
            Some(LevelSpot::Speaker)
        } else if self.line.muted || !self.contains(x, y) {
            None
        } else if let Some((kx, _)) = self.key_at(x, y) {
            let sec = self.sec_at_x(kx);
            let end = self.edges.iter().any(|e| (e - sec).abs() < self.sec_per_px() / 2.);
            Some(if end { LevelSpot::End } else { LevelSpot::Key })
        } else if self.sound == LevelSound::Added && self.on_trim(x) {
            None
        } else if self.on_line(x, y) {
            Some(LevelSpot::Line)
        } else {
            Some(LevelSpot::Add)
        }
    }

    /// What to draw where the pointer aims. Beside the line, the cross of the pointer is enough.
    pub fn hint(&self, x: f64, y: f64) -> Option<LevelHint> {
        self.aim(x, y).filter(|hint| hint.spot != LevelSpot::Add)
    }

    /// The sentence to show for the pointer, if it is on this lane.
    pub fn help(&self, stretch: Option<&LevelStretch>, x: f64, y: f64) -> Option<LevelHelp> {
        Some(match self.spot_with(stretch, x, y) {
            Some(LevelSpot::Speaker) if self.line.muted => LevelHelp::Unmute,
            Some(LevelSpot::Speaker) => LevelHelp::Mute,
            Some(LevelSpot::Side) => LevelHelp::Side,
            Some(_) if stretch.is_some() => LevelHelp::Stretch,
            Some(LevelSpot::Line) => LevelHelp::Line,
            Some(LevelSpot::Key | LevelSpot::End) => LevelHelp::Point,
            Some(LevelSpot::Add) => LevelHelp::Add,
            None if self.line.muted && self.contains(x, y) => LevelHelp::Muted,
            None => return None,
        })
    }

    fn aim(&self, x: f64, y: f64) -> Option<LevelHint> {
        let spot = self.spot(x, y).filter(|s| *s != LevelSpot::Speaker)?;
        let (x, level) = match spot {
            LevelSpot::Add => (x, self.level_at_y(y)),
            _ => {
                let x = self.key_at(x, y).map_or(x, |k| k.0);
                (x, self.line.level_at(self.sec_at_x(x)))
            }
        };
        Some(LevelHint { spot, x, y: self.y_of(level), label: Self::label(level) })
    }

    /// The part of a stretch on this lane, if it is on it.
    pub fn stretch_rect(&self, stretch: &LevelStretch) -> Option<Rect> {
        let [a, b] = stretch.secs.map(|sec| self.x_of(sec.clamp(self.seen[0], self.seen[1])));
        let x = a.min(b);
        let width = (a - b).abs();
        (stretch.target == self.target && !self.line.muted && width > 0.).then_some(Rect { x, width, ..self.rect })
    }

    /// Whether the pointer is on a side of the selected stretch, and which one.
    fn side_at(&self, stretch: Option<&LevelStretch>, x: f64, y: f64) -> Option<usize> {
        let stretch = stretch.filter(|s| self.contains(x, y) && self.stretch_rect(s).is_some())?;
        let away = stretch.secs.map(|sec| (self.x_of(sec) - x).abs());
        let side = usize::from(away[1] < away[0]);
        (away[side] <= SIDE_REACH_PX).then_some(side)
    }

    /// [`Self::spot`], with a stretch selected.
    pub fn spot_with(&self, stretch: Option<&LevelStretch>, x: f64, y: f64) -> Option<LevelSpot> {
        self.side_at(stretch, x, y).map(|_| LevelSpot::Side).or_else(|| self.spot(x, y))
    }

    /// The moment under the pointer. Near an end of the clip, it is the end.
    fn stretch_sec(&self, x: f64) -> f64 {
        let sec = self.sec_at_x(x);
        let reach = KEY_REACH_PX * self.sec_per_px();
        self.edges.into_iter().find(|e| (e - sec).abs() < reach).unwrap_or(sec)
    }

    /// Whether the line has something to restore there.
    pub fn stretch_changed(&self, stretch: &LevelStretch) -> bool {
        let [from, to] = stretch.secs;
        self.line.keys.iter().any(|k| {
            k.source_sec >= from - 1e-6 && k.source_sec <= to + 1e-6
                && self.edges.iter().all(|e| (e - k.source_sec).abs() > 1e-6)
        })
    }

    /// The entries of the right-click menu, or none where the menu of the clip opens.
    pub fn menu(&self, x: f64, y: f64) -> Vec<LevelEdit> {
        let Some(hint) = self.aim(x, y) else { return Vec::new() };
        let sec = self.sec_at_x(hint.x);
        let mut menu = match hint.spot {
            LevelSpot::Key => vec![LevelEdit::RemovePoint { sec }],
            LevelSpot::Line | LevelSpot::Add => {
                let [from, to] = self.edges;
                let half = ((to - from) / 4.).min(1.);
                let middle = sec.clamp(from + half, to - half);
                vec![
                    LevelEdit::SelectStretch { secs: [middle - half, middle + half] },
                    LevelEdit::AddPoint { sec, level: self.level_at_y(hint.y) },
                ]
            }
            LevelSpot::End | LevelSpot::Speaker | LevelSpot::Side => Vec::new(),
        };
        if !self.line.keys.is_empty() {
            menu.push(LevelEdit::RemoveAllPoints);
        }
        menu
    }

    pub fn edited(mut self, edit: LevelEdit) -> Self {
        match edit {
            LevelEdit::AddPoint { sec, level } => {
                let key = self.line.hold(sec, 0., self.edges);
                self.line.move_key(key, sec, level, self.edges);
            }
            LevelEdit::RemovePoint { sec } => {
                if let Some(key) = self.line.key_near(sec, self.sec_per_px(), self.edges) {
                    self.line.remove_key(key, self.edges);
                }
            }
            LevelEdit::RemoveAllPoints => {
                self.line.level = self.line.top();
                self.line.keys.clear();
            }
            LevelEdit::SelectStretch { .. } => {}
            LevelEdit::MuteStretch { secs } => self.line.change_stretch(secs, self.edges, |_| 0.),
            // Half the height is 12 dB less.
            LevelEdit::LowerStretch { secs } => self.line.change_stretch(secs, self.edges, |level| level / 2.),
            LevelEdit::RestoreStretch { secs } => self.line.restore_stretch(secs, self.edges),
        }
        self
    }

    /// What to write next to the pointer: `-6.0 dB`, or `-∞ dB` at the bottom.
    pub fn label(level: f64) -> String {
        match clip_sound::decibels(level) {
            Some(db) if db.abs() < 0.05 => "0 dB".to_owned(),
            Some(db) => format!("{db:+.1} dB").replace('-', "\u{2212}"),
            None => "\u{2212}\u{221e} dB".to_owned(),
        }
    }

    /// The one edit that stores this line in the document.
    pub fn command(&self, doc: &AxcutDocument) -> DocumentCommand {
        match &self.target {
            LevelTarget::Track { track_id } => DocumentCommand::SetTrackLine {
                track_id: track_id.clone(),
                line: self.line.clone(),
            },
            LevelTarget::Clip { clip_id, curve } => {
                set_clip_line(doc, clip_id, *curve, self.line.clone())
            }
        }
    }
}

/// The microphone and the system sound of the take under a clip, when it keeps them apart.
fn take(doc: &AxcutDocument, clip: &AxcutClip) -> Option<[Option<std::path::PathBuf>; 2]> {
    let asset = doc.assets.iter().find(|a| a.id == clip.asset_id)?;
    crate::take_sounds::apart(asset.effective_audio_source_path().as_ref())
}

fn set_clip_line(doc: &AxcutDocument, clip_id: &str, curve: Curve, line: LevelLine) -> DocumentCommand {
    let clip = doc.timeline.clips.iter().find(|c| c.id == clip_id);
    let mut sound: ClipSound = clip.and_then(|c| c.sound.clone()).unwrap_or_default();
    *sound.line_mut(curve) = line;
    sound.apart = clip.is_some_and(|c| take(doc, c).is_some());
    DocumentCommand::SetClipSound { clip_id: clip_id.to_owned(), sound: Some(sound) }
}

/// One volume of the selected clip, as the Audio panel shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipVolume {
    pub curve: Curve,
    /// False when this clip only has one sound, voice and all.
    pub apart: bool,
    pub gain_db: f64,
    pub muted: bool,
}

/// The lowest volume of a slider. Below, there is mute.
pub const MIN_DB: f64 = -24.;
pub const MAX_DB: f64 = 12.;

pub fn clip_volumes(doc: &AxcutDocument, clip_id: &str) -> Vec<ClipVolume> {
    let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == clip_id) else { return Vec::new() };
    let system = matches!(take(doc, clip), Some([_, Some(_)]));
    let sound = clip.sound.clone().unwrap_or_default();
    let system = system || !sound.others.is_neutral();
    let mut volumes = vec![Curve::Voice];
    if system {
        volumes.push(Curve::Others);
    }
    volumes.into_iter().map(|curve| {
        let line = sound.line(curve);
        ClipVolume {
            curve,
            apart: system,
            gain_db: clip_sound::decibels(line.top()).map_or(MIN_DB, f64::from).clamp(MIN_DB, MAX_DB),
            muted: line.muted,
        }
    }).collect()
}

/// The edit behind the slider and the mute switch of the Audio panel.
pub fn set_clip_volume(doc: &AxcutDocument, clip_id: &str, curve: Curve, gain_db: Option<f64>, muted: Option<bool>) -> DocumentCommand {
    let clip = doc.timeline.clips.iter().find(|c| c.id == clip_id);
    let mut line = clip.and_then(|c| c.sound.as_ref()).map(|s| s.line(curve).clone()).unwrap_or_default();
    if let Some(db) = gain_db {
        line.scale_to(clip_sound::level_of(db.clamp(MIN_DB, MAX_DB)));
    }
    line.muted = muted.unwrap_or(line.muted);
    set_clip_line(doc, clip_id, curve, line)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Held {
    Nothing,
    Line,
    /// The line inside a stretch, which moves alone.
    Within([f64; 2]),
    /// Its index, and where the pointer took it from its centre.
    Key(usize, (f64, f64)),
    /// Beside the line: a keyframe on a click, a stretch on a drag.
    Empty,
    /// The side of the stretch that stays.
    Side(f64),
}

/// From the press to the release. `lane` always holds the line to draw meanwhile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelDrag {
    pub lane: LevelLane,
    pub spot: LevelSpot,
    /// The stretch to show as selected, during the drag and after it.
    pub stretch: Option<LevelStretch>,
    before: LevelLine,
    from: (f64, f64),
    held: Held,
    /// Whether the pointer has travelled, so that a click moves nothing.
    moving: bool,
}

impl LevelDrag {
    /// `None` when the press is for the clip. `stretch` is the one selected so far: it stays
    /// when the press works on it.
    pub fn press(mut lane: LevelLane, stretch: Option<&LevelStretch>, x: f64, y: f64) -> Option<Self> {
        let spot = lane.spot_with(stretch, x, y)?;
        let side = lane.side_at(stretch, x, y);
        let sec = lane.sec_at_x(x);
        let mut stretch = stretch.cloned().filter(|s| {
            let within = s.target == lane.target && (s.secs[0]..=s.secs[1]).contains(&sec);
            side.is_some() || (spot == LevelSpot::Line && within)
        });
        let before = lane.line.clone();
        let mut held = Held::Nothing;
        match spot {
            LevelSpot::Speaker => lane.line.muted = !lane.line.muted,
            LevelSpot::Line => held = stretch.as_ref().map_or(Held::Line, |s| Held::Within(s.secs)),
            LevelSpot::Side => held = Held::Side(stretch.as_ref()?.secs[1 - side?]),
            LevelSpot::Key | LevelSpot::End => {
                let (kx, ky) = lane.key_at(x, y)?;
                let key = lane.line.hold(lane.sec_at_x(kx), lane.sec_per_px(), lane.edges);
                held = Held::Key(key, (kx - x, ky - y));
            }
            LevelSpot::Add => {
                held = Held::Empty;
                stretch = None;
            }
        }
        Some(Self { lane, spot, stretch, before, from: (x, y), held, moving: false })
    }

    pub fn moved(&mut self, x: f64, y: f64) {
        let (fx, fy) = self.from;
        self.moving |= (x - fx).hypot(y - fy) >= DRAG_PX;
        if !self.moving {
            return;
        }
        match self.held {
            Held::Nothing => {}
            Held::Line | Held::Within(_) => {
                let sec = self.lane.sec_at_x(fx);
                let from = self.before.level_at(sec);
                let level = self.lane.level_at_y(self.lane.y_of(from) + y - fy);
                self.lane.line = self.before.clone();
                if let Held::Within(secs) = self.held {
                    self.lane.line.change_stretch(secs, self.lane.edges, |old| old + level - from);
                } else {
                    self.lane.line.raise_to(sec, level);
                }
            }
            Held::Empty | Held::Side(_) => {
                let fixed = if let Held::Side(sec) = self.held { sec } else { self.lane.stretch_sec(fx) };
                let sec = self.lane.stretch_sec(x);
                self.stretch = Some(LevelStretch {
                    target: self.lane.target.clone(),
                    secs: [fixed.min(sec), fixed.max(sec)],
                }).filter(|s| s.secs[1] - s.secs[0] >= MIN_STRETCH_SEC);
            }
            Held::Key(key, (dx, dy)) => {
                let (sec, level) = (self.lane.sec_at_x(x + dx), self.lane.level_at_y(y + dy));
                self.lane.line.move_key(key, sec, level, self.lane.edges);
            }
        }
    }

    pub fn hint(&self) -> Option<LevelHint> {
        let lane = &self.lane;
        let (x, level) = match self.held {
            Held::Nothing | Held::Empty | Held::Side(_) => return None,
            Held::Line | Held::Within(_) => (self.from.0, lane.line.level_at(lane.sec_at_x(self.from.0))),
            Held::Key(key, _) => {
                let key = lane.line.keys.get(key)?;
                (lane.x_of(key.source_sec), key.level)
            }
        };
        Some(LevelHint { spot: self.spot, x, y: lane.y_of(level), label: LevelLane::label(level) })
    }

    /// The sentence to show meanwhile.
    pub fn help(&self) -> LevelHelp {
        if self.held == Held::Empty && self.moving { LevelHelp::Release } else { LevelHelp::Cancel }
    }

    /// The edit to apply, if the line changed.
    pub fn release(mut self, doc: &AxcutDocument) -> Option<DocumentCommand> {
        if self.held == Held::Empty && !self.moving {
            let (sec, level) = (self.lane.sec_at_x(self.from.0), self.lane.level_at_y(self.from.1));
            self.lane = self.lane.edited(LevelEdit::AddPoint { sec, level });
            return Some(self.lane.command(doc));
        }
        let touched = self.moving || self.spot == LevelSpot::Speaker;
        (touched && self.lane.line != self.before).then(|| self.lane.command(doc))
    }
}

impl LevelLane {
    fn sec_per_px(&self) -> f64 {
        (self.seen[1] - self.seen[0]) / self.rect.width.max(1.)
    }
}

/// What the macOS shell asks for, one JSON value at a time. It keeps the lanes and the
/// drags it receives as they are, and hands them back.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "ask", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LevelAsk {
    /// The lines of a clip or of an added sound. `showing` is the part on screen.
    Lanes { id: String, rect: Rect, others: bool, showing: [f64; 2] },
    /// What to show under the pointer.
    Hint { lane: LevelLane, x: f64, y: f64 },
    /// The sentence for the pointer, or null.
    Help { lane: LevelLane, stretch: Option<LevelStretch>, x: f64, y: f64 },
    /// The entries of the menu of a curve, or none for the menu of the clip.
    Menu { lane: LevelLane, x: f64, y: f64 },
    /// What the pointer is on, or null, and where the selected stretch is.
    Spot { lane: LevelLane, stretch: Option<LevelStretch>, x: f64, y: f64 },
    Stretch { lane: LevelLane, stretch: LevelStretch },
    /// Answers with the edit to apply.
    Edit { lane: LevelLane, edit: LevelEdit },
    /// Answers with null when the press is for the clip.
    Press { lane: LevelLane, stretch: Option<LevelStretch>, x: f64, y: f64 },
    Move { drag: LevelDrag, x: f64, y: f64 },
    /// Answers with the edit to apply, or null.
    Release { drag: LevelDrag },
    Volumes { clip_id: String },
    SetVolume { clip_id: String, curve: Curve, gain_db: Option<f64>, muted: Option<bool> },
    /// The files behind the sounds that the mix plan names apart.
    Files,
}

pub fn answer(doc: &AxcutDocument, ask: LevelAsk) -> serde_json::Result<Value> {
    let drawn = |lane: &LevelLane| json!({
        "lane": lane,
        "rect": lane.rect,
        "curve": match lane.target { LevelTarget::Clip { curve, .. } => Some(curve), _ => None },
        "sound": lane.sound,
        "muted": lane.line.muted,
        "path": lane.path(),
        "rings": [lane.rings(false), lane.rings(true)],
        "speaker": lane.speaker(),
        "floor": lane.y_of(0.),
        "ceiling": lane.y_of(1.),
        "edges": lane.edges,
        "seen": lane.seen,
    });
    let dragged = |drag: LevelDrag| json!({"drawn": drawn(&drag.lane), "hint": drag.hint(), "help": drag.help(), "stretch": drag.stretch, "drag": drag});
    Ok(match ask {
        LevelAsk::Lanes { id, rect, others, showing } => {
            let mut lanes = clip_lanes(doc, &id, rect, others, false);
            lanes.extend(track_lane(doc, &id, rect, false));
            lanes.into_iter().map(|lane| drawn(&lane.showing(showing))).collect()
        }
        LevelAsk::Hint { lane, x, y } => serde_json::to_value(lane.hint(x, y))?,
        LevelAsk::Help { lane, stretch, x, y } => serde_json::to_value(lane.help(stretch.as_ref(), x, y))?,
        LevelAsk::Menu { lane, x, y } => serde_json::to_value(lane.menu(x, y))?,
        LevelAsk::Spot { lane, stretch, x, y } => serde_json::to_value(lane.spot_with(stretch.as_ref(), x, y))?,
        LevelAsk::Stretch { lane, stretch } => json!({
            "rect": lane.stretch_rect(&stretch),
            "changed": lane.stretch_changed(&stretch),
        }),
        LevelAsk::Edit { lane, edit } => serde_json::to_value(lane.edited(edit).command(doc))?,
        LevelAsk::Press { lane, stretch, x, y } => LevelDrag::press(lane, stretch.as_ref(), x, y).map_or(Value::Null, dragged),
        LevelAsk::Move { mut drag, x, y } => {
            drag.moved(x, y);
            dragged(drag)
        }
        LevelAsk::Release { drag } => serde_json::to_value(drag.release(doc))?,
        LevelAsk::Volumes { clip_id } => serde_json::to_value(clip_volumes(doc, &clip_id))?,
        LevelAsk::SetVolume { clip_id, curve, gain_db, muted } => {
            serde_json::to_value(set_clip_volume(doc, &clip_id, curve, gain_db, muted))?
        }
        LevelAsk::Files => doc.timeline.clips.iter()
            .flat_map(|c| played_beside(doc, c).iter().map(|source| format!("{}{source}", c.asset_id)))
            .filter_map(|id| planned(doc, &id).map(|(path, _)| (id, Value::from(path))))
            .collect::<serde_json::Map<_, _>>().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandHistory;

    /// Both leave a curve from y 214 to 300 under their strip.
    const CARD: Rect = Rect { x: 100., y: 196., width: 1000., height: 104. };
    const PILL: Rect = Rect { x: 100., y: 207., width: 1000., height: 93. };

    fn doc() -> AxcutDocument {
        let mut doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {"id": "p", "title": "t", "createdAt": "", "updatedAt": ""}
        })).unwrap();
        doc.timeline.clips.push(serde_json::from_value(serde_json::json!({
            "id": "c", "assetId": "a", "origin": "user", "sourceStartSec": 5.0, "sourceEndSec": 15.0,
            "timelineStartSec": 0.0, "timelineEndSec": 10.0
        })).unwrap());
        doc.audio_tracks.push(serde_json::from_value(serde_json::json!({
            "id": "m", "assetId": "a", "startMs": 0., "endMs": 10000.
        })).unwrap());
        doc
    }

    fn play(doc: &mut AxcutDocument, lane: impl Fn(&AxcutDocument) -> LevelLane, path: &[(f64, f64)]) {
        let mut drag = LevelDrag::press(lane(doc), None, path[0].0, path[0].1).unwrap();
        path[1..].iter().for_each(|(x, y)| drag.moved(*x, *y));
        if let Some(command) = drag.release(doc) {
            CommandHistory::default().apply(doc, command).unwrap();
        }
    }

    /// The gestures of the macOS shell, which only holds JSON, give the same line.
    #[test]
    fn a_shell_that_only_holds_json_makes_the_same_edits() {
        let mut doc = doc();
        let ask = |doc: &AxcutDocument, v: Value| answer(doc, serde_json::from_value(v).unwrap()).unwrap();
        let lanes = ask(&doc, json!({"ask": "lanes", "id": "c", "rect": CARD, "others": true, "showing": [0., 1.]}));
        assert_eq!((lanes.as_array().unwrap().len(), &lanes[1]["curve"]), (2, &json!("others")));
        let lane = &lanes[0]["lane"];
        // The voice goes from y 218 at the top to 253 at the bottom, under the grip.
        assert_eq!(ask(&doc, json!({"ask": "press", "lane": lane, "x": 600., "y": 205.})), Value::Null);
        let hint = ask(&doc, json!({"ask": "hint", "lane": lane, "x": 300., "y": 237.}));
        assert_eq!((&hint["label"], &hint["spot"]), (&json!("0 dB"), &json!("line")));
        assert_eq!(ask(&doc, json!({"ask": "menu", "lane": lane, "x": 300., "y": 237.}))[1]["edit"], "addPoint");

        // Beside the line, a drag selects a stretch, which can be muted alone.
        let mut held = ask(&doc, json!({"ask": "press", "lane": lane, "stretch": null, "x": 600., "y": 246.}));
        for x in [610., 800.] {
            held = ask(&doc, json!({"ask": "move", "drag": held["drag"], "x": x, "y": 255.}));
        }
        assert_eq!(ask(&doc, json!({"ask": "release", "drag": held["drag"]})), Value::Null);
        assert_eq!(held["stretch"]["secs"], json!([10., 12.]));
        let shown = ask(&doc, json!({"ask": "stretch", "lane": lane, "stretch": held["stretch"]}));
        assert_eq!((&shown["rect"]["width"], &shown["changed"]), (&json!(200.), &json!(false)));
        let mute = json!({"edit": "muteStretch", "secs": held["stretch"]["secs"]});
        let edit = ask(&doc, json!({"ask": "edit", "lane": lane, "edit": mute}));
        CommandHistory::default().apply(&mut doc, serde_json::from_value(edit).unwrap()).unwrap();
        assert_eq!(clip_lanes(&doc, "c", CARD, true, false)[0].line.level_at(11.), 0.);

        let edit = ask(&doc, json!({"ask": "setVolume", "clipId": "c", "curve": "others", "gainDb": -6.}));
        assert_eq!((&edit["type"], edit["sound"].is_object()), (&json!("setClipSound"), true));
        CommandHistory::default().apply(&mut doc, serde_json::from_value(edit).unwrap()).unwrap();
        assert!((ask(&doc, json!({"ask": "volumes", "clipId": "c"}))[1]["gainDb"].as_f64().unwrap() + 6.).abs() < 1e-6);
        assert_eq!(ask(&doc, json!({"ask": "files"})), json!({}));
    }

    /// The same gestures on a clip and on an added sound. Under a grip of 14 px, the line
    /// goes from y 218 at the top to 296 at the bottom.
    #[test]
    fn the_line_raises_everything_a_click_beside_it_adds_a_keyframe_and_the_menu_removes_it() {
        for on_track in [false, true] {
            let mut doc = doc();
            let lane = |doc: &AxcutDocument| if on_track {
                track_lane(doc, "m", PILL, false).unwrap()
            } else {
                clip_lanes(doc, "c", CARD, false, false).remove(0)
            };
            let at = |doc: &AxcutDocument, x: f64| lane(doc).line.level_at(lane(doc).sec_at_x(x));
            let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b} track={on_track}");
            let edit = |doc: &mut AxcutDocument, x: f64, y: f64, entry: usize| {
                let lane = lane(doc);
                let edit = lane.menu(x, y)[entry];
                let command = lane.edited(edit).command(doc);
                CommandHistory::default().apply(doc, command).unwrap();
            };

            // The strip above the curve is for the clip. A click on the line does nothing.
            assert!(LevelDrag::press(lane(&doc), None, 600., 210.).is_none());
            assert_eq!(lane(&doc).spot(600., 259.), Some(LevelSpot::Line));
            play(&mut doc, lane, &[(600., 259.)]);
            assert!(lane(&doc).line.is_neutral());
            play(&mut doc, lane, &[(600., 259.), (610., 270.), (640., 278.5)]);
            near(at(&doc, 150.), 0.25);
            assert!(lane(&doc).line.keys.is_empty());

            // Beside the line, a click adds a keyframe where it is, and a drag places it.
            assert_eq!(lane(&doc).spot(600., 240.), Some(LevelSpot::Add));
            play(&mut doc, lane, &[(600., 257.)]);
            near(at(&doc, 600.), 0.5);
            assert_eq!(lane(&doc).keys().len(), 3);
            assert_eq!(lane(&doc).spot(603., 255.), Some(LevelSpot::Key));
            assert_eq!(lane(&doc).spot(1098., 275.), Some(LevelSpot::End));
            play(&mut doc, lane, &[(603., 255.)]);
            near(at(&doc, 600.), 0.5);
            play(&mut doc, lane, &[(603., 255.), (650., 290.), (703., 294.)]);
            near(at(&doc, 700.), 0.);
            near(at(&doc, 400.), 0.125);

            // The line takes its keyframes along.
            let path = [0.125, 0.375].map(|level| (400., lane(&doc).y_of(level)));
            play(&mut doc, lane, &path);
            near(at(&doc, 700.), 0.25);
            near(at(&doc, 1100.), 0.5);

            let (_, y) = lane(&doc).keys()[1];
            assert_eq!(lane(&doc).menu(700., y).len(), 2);
            edit(&mut doc, 700., y, 0);
            assert!(lane(&doc).line.keys.is_empty());
            near(at(&doc, 700.), 0.5);
            edit(&mut doc, 500., 257., 1);
            assert_eq!(lane(&doc).keys().len(), 3);
            edit(&mut doc, 300., 240., 2);
            assert!(lane(&doc).line.keys.is_empty());

            // Muted, only the speaker answers and the rest moves the clip.
            let (x, y, _) = lane(&doc).speaker().unwrap();
            play(&mut doc, lane, &[(x, y)]);
            assert!(lane(&doc).line.muted && lane(&doc).path().iter().all(|p| p.1 == 296.));
            assert!(lane(&doc).spot(600., 296.).is_none() && lane(&doc).menu(600., 296.).is_empty());
            play(&mut doc, lane, &[(x, y)]);
            near(at(&doc, 700.), 0.5);
        }
    }

    /// A line at 0 dB over ten seconds of source, from 5 to 15, 100 px each.
    #[test]
    fn a_stretch_is_muted_moved_and_restored_without_touching_the_rest() {
        let doc = doc();
        let mut lane = clip_lanes(&doc, "c", CARD, false, false).remove(0);
        let drag = |lane: &LevelLane, stretch: Option<&LevelStretch>, from: (f64, f64), to: (f64, f64)| {
            let mut drag = LevelDrag::press(lane.clone(), stretch, from.0, from.1).unwrap();
            drag.moved(to.0, to.1);
            drag
        };
        let keys = |lane: &LevelLane| lane.line.keys.iter()
            .map(|k| ((k.source_sec * 100.).round() / 100., (k.level * 100.).round() / 100.)).collect::<Vec<_>>();

        let picked = drag(&lane, None, (700., 230.), (500., 290.));
        let stretch = picked.stretch.clone().unwrap();
        assert_eq!(stretch.secs, [9., 11.]);
        assert!(picked.release(&doc).is_none() && !lane.stretch_changed(&stretch));
        lane = lane.edited(LevelEdit::MuteStretch { secs: stretch.secs });
        assert_eq!(keys(&lane), [(5., 0.5), (9., 0.5), (9.08, 0.), (10.92, 0.), (11., 0.5), (15., 0.5)]);

        // Its line moves alone, its sides move, and a press elsewhere lets it go.
        let on_line = lane.y_of(0.);
        assert_eq!(lane.spot_with(Some(&stretch), 600., on_line), Some(LevelSpot::Line));
        let raised = drag(&lane, Some(&stretch), (600., on_line), (600., lane.y_of(0.25)));
        assert_eq!(keys(&raised.lane), [(5., 0.5), (9., 0.5), (9.08, 0.25), (10.92, 0.25), (11., 0.5), (15., 0.5)]);
        assert_eq!(raised.stretch.as_ref(), Some(&stretch));
        assert_eq!(lane.spot_with(Some(&stretch), 703., 230.), Some(LevelSpot::Side));
        let wider = drag(&lane, Some(&stretch), (703., 230.), (1097., 230.));
        assert_eq!(wider.stretch.unwrap().secs, [9., 15.]);
        assert!(drag(&lane, Some(&stretch), (200., lane.y_of(0.5)), (200., 290.)).stretch.is_none());

        assert!(lane.stretch_changed(&stretch));
        lane = lane.edited(LevelEdit::RestoreStretch { secs: stretch.secs });
        assert!(lane.line.is_neutral());

        // At an end of the clip there is no ramp, and restoring takes the level that follows.
        lane = lane.edited(LevelEdit::MuteStretch { secs: [5., 8.] });
        assert_eq!(keys(&lane), [(5., 0.), (7.92, 0.), (8., 0.5), (15., 0.5)]);
        lane = lane.edited(LevelEdit::RestoreStretch { secs: [5., 8.] });
        assert!(lane.line.is_neutral());
    }

    #[test]
    fn a_card_with_other_sounds_has_two_lines_and_each_keeps_its_own_level() {
        let mut doc = doc();
        let lanes = clip_lanes(&doc, "c", CARD, true, true);
        assert_eq!(lanes[0].rect.height + lanes[1].rect.height, 86.);
        // Right to left, the clip starts on the right.
        assert_eq!((lanes[1].x_of(5.), lanes[1].sec_at_x(100.)), (1100., 15.));
        // Zoomed in on its second half, only the last keyframe is on screen.
        let half = lanes[0].clone().showing([0.5, 1.]);
        assert_eq!((half.sec_at_x(1100.), half.keys().len(), half.path().len()), (10., 1, 2));
        play(&mut doc, |_| lanes[1].clone(), &[(600., lanes[1].y_of(0.5)), (600., 299.)]);
        let sound = doc.timeline.clips[0].sound.clone().unwrap();
        assert!(sound.voice.is_neutral() && sound.others.level == 0.);
        // The panel shows the same two volumes, and its slider keeps the shape of a line.
        let shown: Vec<_> = clip_volumes(&doc, "c").iter().map(|v| (v.curve, v.gain_db)).collect();
        assert_eq!(shown, [(Curve::Voice, 0.), (Curve::Others, MIN_DB)]);
        play(&mut doc, |_| lanes[0].clone(), &[(600., 250.)]);
        let command = set_clip_volume(&doc, "c", Curve::Voice, Some(-12.), None);
        CommandHistory::default().apply(&mut doc, command).unwrap();
        assert!((clip_volumes(&doc, "c")[0].gain_db + 12.).abs() < 1e-4);
        assert_eq!(doc.timeline.clips[0].sound.as_ref().unwrap().voice.keys.len(), 3);
        assert_eq!(LevelLane::label(0.), "\u{2212}\u{221e} dB");
        assert_eq!((LevelLane::label(0.5).as_str(), LevelLane::label(1.).as_str()), ("0 dB", "+12.0 dB"));
    }
}
