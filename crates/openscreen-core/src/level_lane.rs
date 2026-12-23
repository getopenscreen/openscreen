//! Volume mode of the timeline: where each level line is on screen, and what the pointer
//! does to it. The three shells only draw a [`LevelLane`] and forward the pointer to a
//! [`LevelDrag`], so a gesture gives the same line everywhere.
use crate::{
    clip_sound::{self, ClipSound, Curve, LevelLine},
    commands::DocumentCommand,
    document::{AxcutClip, AxcutDocument},
};
use crate::take_sounds::{planned, SYSTEM, VOICE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Room kept above and below a line, so that its keyframes stay whole.
const PAD: f64 = 4.;
/// Pointer travel that turns a click into a drag.
const DRAG_PX: f64 = 3.;
const KEY_REACH_PX: f64 = 10.;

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

/// One level line on screen. Up is always louder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelLane {
    pub target: LevelTarget,
    pub rect: Rect,
    pub rtl: bool,
    /// Source seconds at the two ends of the clip.
    pub edges: [f64; 2],
    /// Source seconds at the two sides of `rect`, which only holds what is on screen.
    pub seen: [f64; 2],
    pub line: LevelLine,
}

/// The lines of a clip card: the voice on top, the other sounds under it when it has some.
pub fn clip_lanes(doc: &AxcutDocument, clip_id: &str, card: Rect, others: bool, rtl: bool) -> Vec<LevelLane> {
    let Some(clip) = doc.timeline.clips.iter().find(|c| c.id == clip_id) else { return Vec::new() };
    let sound = clip.sound.clone().unwrap_or_default();
    let split = if others { (card.height * 0.58).round() } else { card.height };
    let lane = |curve, y, height| LevelLane {
        target: LevelTarget::Clip { clip_id: clip_id.to_owned(), curve },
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

/// The line of an added sound, over its whole pill.
pub fn track_lane(doc: &AxcutDocument, track_id: &str, pill: Rect, rtl: bool) -> Option<LevelLane> {
    let track = doc.audio_tracks.iter().find(|t| t.id == track_id)?;
    let from = clip_sound::track_source_start(track);
    let edges = [from, from + (track.end_ms - track.start_ms).max(0.) / 1000.];
    Some(LevelLane {
        target: LevelTarget::Track { track_id: track_id.to_owned() },
        rect: pill,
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

    /// Centre and radius of the speaker button, or `None` on a card too narrow for it.
    pub fn speaker(&self) -> Option<(f64, f64, f64)> {
        let r = self.rect;
        let radius = (r.height / 2. - 2.).clamp(5., 9.);
        let along = 6. + radius;
        (r.width >= 48.).then(|| {
            (if self.rtl { r.x + r.width - along } else { r.x + along }, r.y + r.height / 2., radius)
        })
    }

    pub fn on_speaker(&self, x: f64, y: f64) -> bool {
        self.speaker().is_some_and(|(cx, cy, r)| (x - cx).hypot(y - cy) <= r + 2.)
    }

    fn on_key(&self, x: f64, y: f64) -> bool {
        self.keys().iter().any(|(kx, ky)| (x - kx).hypot(y - ky) <= KEY_REACH_PX)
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
    let take = take(doc, clip);
    let system = matches!(take, Some([_, Some(_)]));
    let added = doc.audio_tracks.iter().any(|t| {
        !crate::audio_live::is_narration(t)
            && t.start_ms < clip.timeline_end_sec * 1000.
            && t.end_ms > clip.timeline_start_sec * 1000.
    });
    let sound = clip.sound.clone().unwrap_or_default();
    let mut volumes = vec![Curve::Voice];
    if system || added {
        volumes.push(Curve::Others);
    }
    volumes.into_iter().map(|curve| {
        let line = sound.line(curve);
        ClipVolume {
            curve,
            apart: take.is_some() || added,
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

/// From the press to the release. `lane` always holds the line to draw meanwhile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelDrag {
    pub lane: LevelLane,
    before: LevelLine,
    from: (f64, f64),
    /// The keyframe being moved, once the pointer has travelled.
    held: Option<usize>,
    click: bool,
}

impl LevelDrag {
    /// `presses` is 2 on a double click, which removes a keyframe.
    pub fn press(mut lane: LevelLane, x: f64, y: f64, presses: u32) -> Self {
        let before = lane.line.clone();
        let mut click = true;
        if lane.on_speaker(x, y) {
            lane.line.muted = !lane.line.muted;
            click = false;
        } else if presses >= 2 && lane.on_key(x, y) {
            let reach = KEY_REACH_PX * lane.sec_per_px();
            if let Some(key) = lane.line.key_near(lane.sec_at_x(x), reach, lane.edges) {
                lane.line.remove_key(key, lane.edges);
            }
            click = false;
        }
        Self { lane, before, from: (x, y), held: None, click }
    }

    pub fn moved(&mut self, x: f64, y: f64) {
        if !self.click {
            return;
        }
        if self.held.is_none() {
            let (fx, fy) = self.from;
            if (x - fx).hypot(y - fy) < DRAG_PX {
                return;
            }
            // Away from a keyframe, however close in time, the press adds one.
            let reach = if self.lane.on_key(fx, fy) { KEY_REACH_PX * self.lane.sec_per_px() } else { 0. };
            let edges = self.lane.edges;
            let at = self.lane.sec_at_x(fx);
            self.held = Some(self.lane.line.hold(at, reach, edges));
        }
        if let Some(key) = self.held {
            let (sec, level, edges) = (self.lane.sec_at_x(x), self.lane.level_at_y(y), self.lane.edges);
            self.lane.line.move_key(key, sec, level, edges);
        }
    }

    /// The edit to apply, if the line changed.
    pub fn release(mut self, doc: &AxcutDocument) -> Option<DocumentCommand> {
        let (x, y) = self.from;
        if self.click && self.held.is_none() && !self.lane.on_key(x, y) {
            let (sec, level) = (self.lane.sec_at_x(x), self.lane.level_at_y(y));
            self.lane.line.raise_to(sec, level);
        }
        (self.lane.line != self.before).then(|| self.lane.command(doc))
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
    Point { lane: LevelLane, x: f64 },
    Press { lane: LevelLane, x: f64, y: f64, presses: u32 },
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
        "muted": lane.line.muted,
        "path": lane.path(),
        "keys": lane.keys(),
        "speaker": lane.speaker(),
        "floor": lane.y_of(0.),
        "ceiling": lane.y_of(1.),
        "edges": lane.edges,
        "seen": lane.seen,
    });
    let dragged = |drag: LevelDrag| json!({"drawn": drawn(&drag.lane), "drag": drag});
    Ok(match ask {
        LevelAsk::Lanes { id, rect, others, showing } => {
            let mut lanes = clip_lanes(doc, &id, rect, others, false);
            lanes.extend(track_lane(doc, &id, rect, false));
            lanes.into_iter().map(|lane| drawn(&lane.showing(showing))).collect()
        }
        LevelAsk::Point { lane, x } => {
            let x = x.clamp(lane.rect.x, lane.rect.x + lane.rect.width);
            let level = if lane.line.muted { 0. } else { lane.line.level_at(lane.sec_at_x(x)) };
            json!({"x": x, "y": lane.y_of(level), "label": LevelLane::label(level)})
        }
        LevelAsk::Press { lane, x, y, presses } => dragged(LevelDrag::press(lane, x, y, presses)),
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
            .filter(|c| c.sound.as_ref().is_some_and(|s| s.apart))
            .flat_map(|c| [VOICE, SYSTEM].map(|source| format!("{}{source}", c.asset_id)))
            .filter_map(|id| planned(doc, &id).map(|(path, _)| (id, Value::from(path))))
            .collect::<serde_json::Map<_, _>>().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandHistory;

    const CARD: Rect = Rect { x: 100., y: 200., width: 1000., height: 100. };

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

    fn play(doc: &mut AxcutDocument, lane: impl Fn(&AxcutDocument) -> LevelLane, presses: u32, path: &[(f64, f64)]) {
        let mut drag = LevelDrag::press(lane(doc), path[0].0, path[0].1, presses);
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
        assert_eq!(ask(&doc, json!({"ask": "point", "lane": lane, "x": 300.}))["label"], "0 dB");

        let mut held = ask(&doc, json!({"ask": "press", "lane": lane, "x": 600., "y": 229., "presses": 1}));
        for x in [610., 700.] {
            held = ask(&doc, json!({"ask": "move", "drag": held["drag"], "x": x, "y": 254.}));
        }
        assert_eq!(held["drawn"]["keys"].as_array().unwrap().len(), 3);
        let edit = ask(&doc, json!({"ask": "release", "drag": held["drag"]}));
        CommandHistory::default().apply(&mut doc, serde_json::from_value(edit).unwrap()).unwrap();
        assert_eq!(clip_lanes(&doc, "c", CARD, true, false)[0].line.level_at(11.), 0.);

        let edit = ask(&doc, json!({"ask": "setVolume", "clipId": "c", "curve": "others", "gainDb": -6.}));
        assert_eq!((&edit["type"], edit["sound"].is_object()), (&json!("setClipSound"), true));
        CommandHistory::default().apply(&mut doc, serde_json::from_value(edit).unwrap()).unwrap();
        assert!((ask(&doc, json!({"ask": "volumes", "clipId": "c"}))[1]["gainDb"].as_f64().unwrap() + 6.).abs() < 1e-6);
        assert_eq!(ask(&doc, json!({"ask": "files"})), json!({}));
    }

    /// The same gestures on a clip and on an added sound.
    #[test]
    fn a_click_sets_the_level_a_drag_bends_it_and_a_double_click_removes_the_keyframe() {
        for on_track in [false, true] {
            let mut doc = doc();
            let lane = |doc: &AxcutDocument| if on_track {
                track_lane(doc, "m", CARD, false).unwrap()
            } else {
                clip_lanes(doc, "c", CARD, false, false).remove(0)
            };
            let at = |doc: &AxcutDocument, x: f64| lane(doc).line.level_at(lane(doc).sec_at_x(x));
            let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b} track={on_track}");

            play(&mut doc, lane, 1, &[(600., 273.)]);
            near(at(&doc, 150.), 0.25);
            assert!(lane(&doc).line.keys.is_empty());

            play(&mut doc, lane, 1, &[(600., 273.), (650., 290.), (700., 296.)]);
            assert_eq!(lane(&doc).keys().len(), 3);
            near(at(&doc, 700.), 0.);
            near(at(&doc, 400.), 0.125);
            near(at(&doc, 1100.), 0.25);

            // A click on a keyframe does nothing, so a double click only removes it.
            let before = doc.clone();
            play(&mut doc, lane, 1, &[(701., 295.)]);
            assert_eq!(lane(&doc).line, lane(&before).line);
            play(&mut doc, lane, 2, &[(701., 295.)]);
            assert!(lane(&doc).line.keys.is_empty());
            near(at(&doc, 700.), 0.25);

            let (x, y, _) = lane(&doc).speaker().unwrap();
            play(&mut doc, lane, 1, &[(x, y)]);
            assert!(lane(&doc).line.muted && lane(&doc).path().iter().all(|p| p.1 == 296.));
            play(&mut doc, lane, 1, &[(x, y)]);
            near(at(&doc, 700.), 0.25);
        }
    }

    #[test]
    fn a_card_with_other_sounds_has_two_lines_and_each_keeps_its_own_level() {
        let mut doc = doc();
        let lanes = clip_lanes(&doc, "c", CARD, true, true);
        assert_eq!(lanes[0].rect.height + lanes[1].rect.height, CARD.height);
        // Right to left, the clip starts on the right.
        assert_eq!((lanes[1].x_of(5.), lanes[1].sec_at_x(100.)), (1100., 15.));
        // Zoomed in on its second half, only the last keyframe is on screen.
        let half = lanes[0].clone().showing([0.5, 1.]);
        assert_eq!((half.sec_at_x(1100.), half.keys().len(), half.path().len()), (10., 1, 2));
        play(&mut doc, |_| lanes[1].clone(), 1, &[(600., 299.)]);
        let sound = doc.timeline.clips[0].sound.clone().unwrap();
        assert!(sound.voice.is_neutral() && sound.others.level == 0.);
        // The panel shows the same two volumes, and its slider keeps the shape of a line.
        let shown: Vec<_> = clip_volumes(&doc, "c").iter().map(|v| (v.curve, v.gain_db)).collect();
        assert_eq!(shown, [(Curve::Voice, 0.), (Curve::Others, MIN_DB)]);
        play(&mut doc, |_| lanes[0].clone(), 1, &[(600., 220.), (600., 243.)]);
        let command = set_clip_volume(&doc, "c", Curve::Voice, Some(-12.), None);
        CommandHistory::default().apply(&mut doc, command).unwrap();
        assert!((clip_volumes(&doc, "c")[0].gain_db + 12.).abs() < 1e-4);
        assert_eq!(doc.timeline.clips[0].sound.as_ref().unwrap().voice.keys.len(), 3);
        assert_eq!(LevelLane::label(0.), "\u{2212}\u{221e} dB");
        assert_eq!((LevelLane::label(0.5).as_str(), LevelLane::label(1.).as_str()), ("0 dB", "+12.0 dB"));
    }
}
