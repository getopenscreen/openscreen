//! The volume drawn on the two curves of a timeline card: the voice, and the other
//! sounds. Each curve has one level line. Without a keyframe it is flat; with some, it
//! runs straight from one to the next. Times are source seconds of the clip, so moving,
//! splitting or shortening a card never bends its line.
use crate::document::{AxcutAudioTrack, AxcutClip, AxcutDocument};
use serde::{Deserialize, Serialize};

/// How long the sound takes to go down and up again around a stretch.
const RAMP_SEC: f64 = 0.08;
/// The middle of the curve: the sound as recorded.
pub const UNITY: f64 = 0.5;
/// Two keyframes closer than this are the same moment.
const SAME_SEC: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Curve {
    Voice,
    Others,
}

/// A point of the line. `level` is its height: 0 is silence, 0.5 the original
/// volume and 1 is +12 dB.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelKey {
    pub source_sec: f64,
    pub level: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LevelLine {
    pub muted: bool,
    /// Height of the whole line while it has no keyframe.
    pub level: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<LevelKey>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipSound {
    pub voice: LevelLine,
    pub others: LevelLine,
    /// The take keeps its microphone and its system sound in two files (`take_sounds`).
    /// Otherwise its only sound follows the voice line.
    pub apart: bool,
}

impl Default for LevelLine {
    fn default() -> Self {
        Self { muted: false, level: UNITY, keys: Vec::new() }
    }
}

/// Amplitude at a height of the line.
pub fn gain(level: f64) -> f32 {
    let level = if level.is_finite() { level.clamp(0., 1.) } else { UNITY };
    (level / UNITY).powi(2) as f32
}

/// `-6.0 dB`, or `None` at the bottom, where nothing is heard.
pub fn decibels(level: f64) -> Option<f32> {
    let gain = gain(level);
    (gain > 1e-3).then(|| 20. * gain.log10())
}

/// Height of the line for a gain in dB, the inverse of [`decibels`].
pub fn level_of(db: f64) -> f64 {
    (UNITY * 10_f64.powf(db / 40.)).clamp(0., 1.)
}

impl LevelLine {
    pub fn is_neutral(&self) -> bool {
        // A keyframe counts even at the recorded level: it is there to be moved.
        !self.muted && self.keys.is_empty() && (self.level - UNITY).abs() < 1e-6
    }

    /// Height of the line, whether or not the curve is muted.
    pub fn level_at(&self, source_sec: f64) -> f64 {
        let after = self.keys.partition_point(|k| k.source_sec <= source_sec);
        match (after.checked_sub(1).and_then(|i| self.keys.get(i)), self.keys.get(after)) {
            (Some(a), Some(b)) => {
                let t = (source_sec - a.source_sec) / (b.source_sec - a.source_sec).max(1e-9);
                a.level + (b.level - a.level) * t
            }
            (Some(k), None) | (None, Some(k)) => k.level,
            (None, None) => self.level,
        }
    }

    pub fn gain_at(&self, source_sec: f64) -> f32 {
        if self.muted { 0. } else { gain(self.level_at(source_sec)) }
    }

    /// A click: the whole line goes up or down until it passes through this point.
    pub fn raise_to(&mut self, source_sec: f64, level: f64) {
        let by = level.clamp(0., 1.) - self.level_at(source_sec);
        self.level = (self.level + by).clamp(0., 1.);
        for key in &mut self.keys {
            key.level = (key.level + by).clamp(0., 1.);
        }
        self.muted = false;
    }

    /// The loudest point of the line, which is what a volume slider shows.
    pub fn top(&self) -> f64 {
        self.keys.iter().map(|k| k.level).reduce(f64::max).unwrap_or(self.level)
    }

    /// A volume slider: the loudest point goes to `top` and the rest keeps its shape.
    pub fn scale_to(&mut self, top: f64) {
        let (from, top) = (self.top(), top.clamp(0., 1.));
        self.level = top;
        for key in &mut self.keys {
            key.level = if from > 0. { key.level * top / from } else { top };
        }
    }

    /// Press and drag: takes hold of the keyframe near `source_sec`, or adds one. `edges`
    /// are the ends of the clip, which hold the line there from the first keyframe on.
    /// Returns the index to pass to [`Self::move_key`].
    pub fn hold(&mut self, source_sec: f64, reach_sec: f64, edges: [f64; 2]) -> usize {
        for edge in edges {
            let level = self.level_at(edge);
            self.put(LevelKey { source_sec: edge, level });
        }
        self.muted = false;
        if let Some(found) = self.key_near(source_sec, reach_sec, edges) {
            return found;
        }
        let source_sec = source_sec.clamp(edges[0], edges[1]);
        let level = self.level_at(source_sec);
        self.put(LevelKey { source_sec, level })
    }

    /// The visible keyframe within `reach_sec`, the nearest one if there are several.
    pub fn key_near(&self, source_sec: f64, reach_sec: f64, edges: [f64; 2]) -> Option<usize> {
        let away = |k: &LevelKey| (k.source_sec - source_sec).abs();
        self.keys.iter().enumerate()
            .filter(|(_, k)| away(k) <= reach_sec && k.source_sec >= edges[0] - 1e-6 && k.source_sec <= edges[1] + 1e-6)
            .min_by(|a, b| away(a.1).total_cmp(&away(b.1)))
            .map(|(i, _)| i)
    }

    /// Moves a keyframe between its neighbours. The ends of the clip only go up and down.
    pub fn move_key(&mut self, index: usize, source_sec: f64, level: f64, edges: [f64; 2]) {
        let Some(key) = self.keys.get(index).copied() else { return };
        let at_edge = edges.iter().any(|e| (key.source_sec - e).abs() < 1e-6);
        let from = index.checked_sub(1).map_or(edges[0], |i| self.keys[i].source_sec + SAME_SEC);
        let to = self.keys.get(index + 1).map_or(edges[1], |k| k.source_sec - SAME_SEC);
        let source_sec = if at_edge || from > to { key.source_sec } else { source_sec.clamp(from, to) };
        self.keys[index] = LevelKey { source_sec, level: level.clamp(0., 1.) };
    }

    /// Removes a keyframe. The ends of the clip stay, unless they are all that is left
    /// and the line is flat again.
    pub fn remove_key(&mut self, index: usize, edges: [f64; 2]) {
        let Some(key) = self.keys.get(index) else { return };
        if edges.iter().any(|e| (key.source_sec - e).abs() < 1e-6) {
            return;
        }
        self.keys.remove(index);
        self.flatten();
    }

    /// Changes the level between two moments only. Around them, a very short ramp avoids a
    /// click in the sound. `edges` are the ends of the clip, which need no ramp.
    pub fn change_stretch(&mut self, [from, to]: [f64; 2], edges: [f64; 2], level: impl Fn(f64) -> f64) {
        let ramp = RAMP_SEC.min((to - from) / 4.);
        let start = if from <= edges[0] + 1e-6 { from } else { from + ramp };
        let end = if to >= edges[1] - 1e-6 { to } else { to - ramp };
        let changed = |sec: f64, old: f64| LevelKey { source_sec: sec, level: level(old).clamp(0., 1.) };
        let key = |sec: f64| LevelKey { source_sec: sec, level: self.level_at(sec) };
        let mut keys = vec![key(edges[0]), key(from), key(to), key(edges[1])];
        keys.retain(|k| k.source_sec < start - 1e-6 || k.source_sec > end + 1e-6);
        keys.extend(self.keys.iter().filter(|k| k.source_sec < from - 1e-6 || k.source_sec > to + 1e-6));
        keys.extend(self.keys.iter()
            .filter(|k| k.source_sec > start + 1e-6 && k.source_sec < end - 1e-6)
            .map(|k| changed(k.source_sec, k.level)));
        keys.extend([start, end].map(|sec| changed(sec, self.level_at(sec))));
        self.keys = keys;
        self.sane();
    }

    /// Removes the keyframes of a stretch, which goes back to the level around it.
    pub fn restore_stretch(&mut self, [from, to]: [f64; 2], edges: [f64; 2]) {
        self.keys.retain(|k| k.source_sec < from - 1e-6 || k.source_sec > to + 1e-6);
        let Some((first, last)) = self.keys.first().copied().zip(self.keys.last().copied()) else {
            self.level = UNITY;
            return;
        };
        if from <= edges[0] + 1e-6 {
            self.put(LevelKey { source_sec: edges[0], level: first.level });
        }
        if to >= edges[1] - 1e-6 {
            self.put(LevelKey { source_sec: edges[1], level: last.level });
        }
        self.flatten();
    }

    /// With nothing but two ends at the same level, there are no keyframes left.
    fn flatten(&mut self) {
        if let [first, rest @ ..] = &self.keys[..] {
            if rest.len() < 2 && rest.iter().all(|k| (k.level - first.level).abs() < 1e-6) {
                self.level = first.level;
                self.keys.clear();
            }
        }
    }

    fn put(&mut self, key: LevelKey) -> usize {
        let at = self.keys.partition_point(|k| k.source_sec < key.source_sec - 1e-6);
        if self.keys.get(at).is_none_or(|k| (k.source_sec - key.source_sec).abs() > 1e-6) {
            self.keys.insert(at, key);
        }
        at
    }

    fn sane(&mut self) {
        let fix = |l: f64| if l.is_finite() { l.clamp(0., 1.) } else { UNITY };
        self.level = fix(self.level);
        self.keys.retain(|k| k.source_sec.is_finite());
        self.keys.iter_mut().for_each(|k| k.level = fix(k.level));
        self.keys.sort_by(|a, b| a.source_sec.total_cmp(&b.source_sec));
        self.keys.dedup_by(|b, a| b.source_sec - a.source_sec < 1e-6);
    }
}

impl ClipSound {
    pub fn is_neutral(&self) -> bool {
        self.voice.is_neutral() && self.others.is_neutral()
    }

    pub fn line(&self, curve: Curve) -> &LevelLine {
        match curve {
            Curve::Voice => &self.voice,
            Curve::Others => &self.others,
        }
    }

    pub fn line_mut(&mut self, curve: Curve) -> &mut LevelLine {
        match curve {
            Curve::Voice => &mut self.voice,
            Curve::Others => &mut self.others,
        }
    }

    /// What to store on a clip: nothing when the user came back to the recorded volume.
    pub fn stored(mut self) -> Option<Self> {
        self.voice.sane();
        self.others.sane();
        (!self.is_neutral()).then_some(self)
    }
}

/// The ends of a clip in its source.
pub fn edges(clip: &AxcutClip) -> [f64; 2] {
    [clip.source_start_sec, clip.source_start_sec + clip.timeline_end_sec - clip.timeline_start_sec]
}

/// The clip under a moment of the ruler, and that moment in its source.
fn under(doc: &AxcutDocument, raw_sec: f64) -> Option<(&AxcutClip, f64)> {
    let clip = doc.timeline.clips.iter()
        .find(|c| c.timeline_start_sec <= raw_sec && raw_sec < c.timeline_end_sec)?;
    Some((clip, clip.source_start_sec + raw_sec - clip.timeline_start_sec))
}

/// How loud a sound of this curve plays at a moment of the ruler.
pub fn gain_at(doc: &AxcutDocument, raw_sec: f64, curve: Curve) -> f32 {
    under(doc, raw_sec)
        .and_then(|(clip, at)| Some(clip.sound.as_ref()?.line(curve).gain_at(at)))
        .unwrap_or(1.)
}

/// Where a track starts reading its file.
pub fn track_source_start(track: &AxcutAudioTrack) -> f64 {
    track.source_start_sec.unwrap_or(track.offset_ms as f64 / 1000.).max(0.)
}

/// The part of its file that a track loops over, or plays once. A loop goes back to where the
/// sound began, which is before the start of its second half once it is cut in two.
pub fn track_window(track: &AxcutAudioTrack, span_sec: f64) -> (f64, f64) {
    let start = track_source_start(track);
    let from = track.loop_start_sec.filter(|_| track.loop_enabled).unwrap_or(start);
    let end = track.source_end_sec.filter(|e| e.is_finite() && *e > from)
        .or((track.duration_sec > 0.).then_some(track.duration_sec))
        .unwrap_or(start + span_sec);
    (from, end)
}

/// The moment of the file heard `local_sec` after a track starts, or nothing past its end.
pub fn track_source_at(track: &AxcutAudioTrack, span_sec: f64, local_sec: f64) -> Option<f64> {
    let start = track_source_start(track);
    let (from, end) = track_window(track, span_sec);
    let window = (end - from).max(0.);
    if track.loop_enabled && window > 1e-6 {
        return Some(from + (start - from + local_sec) % window);
    }
    let bounded = track.source_end_sec.is_some() || track.duration_sec > 0.;
    (!bounded || local_sec < window).then(|| (start + local_sec).clamp(start, end.max(start)))
}

/// The line of an added track, as drawn on its pill. `gain_db` is its volume in the
/// inspector: the whole line when it is flat, its loudest point when it has keyframes.
pub fn track_line(track: &AxcutAudioTrack) -> LevelLine {
    let scale = 10_f64.powf(track.gain_db / 40.);
    LevelLine {
        muted: track.muted,
        level: (UNITY * scale).min(1.),
        keys: track.level_keys.iter().map(|k| LevelKey { level: (k.level * scale).min(1.), ..*k }).collect(),
    }
}

pub fn set_track_line(track: &mut AxcutAudioTrack, mut line: LevelLine) {
    line.sane();
    track.muted = line.muted;
    let top = line.top();
    track.gain_db = (40. * (top / UNITY).log10()).clamp(-60., 12.);
    if track.gain_db.abs() < 1e-9 {
        track.gain_db = 0.;
    }
    if top <= 0. {
        line.keys.clear();
    }
    line.keys.iter_mut().for_each(|k| k.level *= UNITY / top);
    track.level_keys = line.keys;
}

/// What the keyframes of a track do to it at a moment of its file.
pub fn track_keys_gain(track: &AxcutAudioTrack, file_sec: f64) -> f32 {
    if track.level_keys.is_empty() {
        return 1.;
    }
    LevelLine { keys: track.level_keys.clone(), ..Default::default() }.gain_at(file_sec)
}

/// The line of a curve between two source moments, as `(source_sec, level)`, ends included.
pub fn points(line: &LevelLine, [from, to]: [f64; 2]) -> Vec<(f64, f64)> {
    if line.muted {
        return vec![(from, 0.), (to, 0.)];
    }
    let inside = line.keys.iter().filter(|k| from < k.source_sec && k.source_sec < to);
    std::iter::once((from, line.level_at(from)))
        .chain(inside.map(|k| (k.source_sec, k.level)))
        .chain(std::iter::once((to, line.level_at(to))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const ENDS: [f64; 2] = [10., 20.];

    #[test]
    fn a_click_moves_the_whole_line_and_a_keyframe_bends_it() {
        let mut line = LevelLine::default();
        assert!(line.is_neutral() && line.gain_at(12.) == 1.);
        line.raise_to(15., 0.25);
        assert_eq!((line.gain_at(10.), line.gain_at(19.)), (0.25, 0.25));

        // The ends hold the line, the new keyframe goes to silence.
        let held = line.hold(15., 0.2, ENDS);
        assert_eq!((held, line.keys.len()), (1, 3));
        line.move_key(held, 14., 0., ENDS);
        assert_eq!(line.gain_at(14.), 0.);
        assert!((line.level_at(12.) - 0.125).abs() < 1e-9);
        assert_eq!((line.level_at(10.), line.level_at(20.)), (0.25, 0.25));
        // Taking it again does not add another one.
        assert_eq!((line.hold(14.1, 0.2, ENDS), line.keys.len()), (1, 3));

        // A click keeps the shape.
        line.raise_to(10., 0.5);
        assert_eq!((line.level_at(14.), line.level_at(20.)), (0.25, 0.5));

        line.remove_key(0, ENDS);
        assert_eq!(line.keys.len(), 3);
        line.remove_key(1, ENDS);
        assert!(line.is_neutral() && line.keys.is_empty());
    }

    #[test]
    fn a_keyframe_stays_between_its_neighbours_and_an_end_stays_at_its_end() {
        let mut line = LevelLine::default();
        let a = line.hold(13., 0.1, ENDS);
        let b = line.hold(16., 0.1, ENDS);
        assert_eq!((a, b), (1, 2));
        line.move_key(b, 11., 0.9, ENDS);
        assert_eq!(line.keys[2], LevelKey { source_sec: 13. + SAME_SEC, level: 0.9 });
        line.move_key(0, 12., 0.1, ENDS);
        assert_eq!(line.keys[0], LevelKey { source_sec: 10., level: 0.1 });
    }

    #[test]
    fn a_track_has_one_volume_wherever_it_is_set_from() {
        let mut track: AxcutAudioTrack = serde_json::from_value(serde_json::json!({
            "id": "m", "assetId": "a", "startMs": 0., "endMs": 9000., "gainDb": -12.
        })).unwrap();
        let before = track.clone();
        let line = track_line(&track);
        assert!((decibels(line.level).unwrap() + 12.).abs() < 1e-4);
        set_track_line(&mut track, line.clone());
        assert!((track.gain_db + 12.).abs() < 1e-9 && track.level_keys == before.level_keys);

        let mut line = line;
        let held = line.hold(4., 0.1, [0., 9.]);
        line.move_key(held, 4., 0.5, [0., 9.]);
        set_track_line(&mut track, line.clone());
        assert_eq!((track.gain_db, track_keys_gain(&track, 4.)), (0., 1.));
        let back = track_line(&track);
        assert!(back.keys.iter().zip(&line.keys).all(|(a, b)| (a.level - b.level).abs() < 1e-9));
        // The inspector lowers the whole line and keeps its shape.
        track.gain_db = -6.;
        let lower = track_line(&track);
        assert!((lower.keys[0].level / lower.keys[1].level - line.keys[0].level / 0.5).abs() < 1e-9);
    }

    #[test]
    fn silence_original_volume_and_the_top_of_the_curve() {
        assert_eq!((decibels(0.), decibels(UNITY)), (None, Some(0.)));
        assert!((decibels(1.).unwrap() - 12.04).abs() < 0.01);
        assert_eq!(ClipSound::default().stored(), None);
    }
}
