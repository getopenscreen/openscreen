//! Microphone takes of the Transcript tab. The shells own the device, this
//! module owns where a take goes and how its words land in the text.
use super::{edits, media, Editor, Session, Sheet, EPS};
use crate::audio_live::is_legacy_voiceover;
use crate::document::{AxcutAudioTrack, AxcutDocument, AxcutWord, InsertedSpeechMode, WordSource};
use crate::narration_clips::{stretch_hold, PROVIDER};
use crate::stt::{normalize_whisper_inference, plan_audio_chunks, SttBackend, SttTiming, SttTransport};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_HOLD: f64 = 300.0;
const SHORTEST: f64 = 0.06;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    /// Like typing: over the running video while there is free time, then on a
    /// still frame in a clip inserted there.
    Over,
    /// On a still frame, in a new inserted clip (explicit Insert clip mode only).
    Insert,
    /// In an inserted clip. The clip makes room for the voice at the caret, as it does for
    /// typed text, and takes its length when it holds nothing else.
    Hold(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub at: f64,
    /// Longest take in seconds. The capture stops there by itself.
    pub limit: f64,
    pub place: Place,
    /// Seconds of running video the voice can use before the next text.
    #[serde(default)]
    pub room: f64,
    /// Seconds of selected text it replaces.
    #[serde(default)]
    pub replaces: f64,
}

impl Target {
    /// The picture follows the voice only when it is recorded over the video.
    pub fn playhead(&self, elapsed: f64) -> f64 {
        if self.place == Place::Over {
            self.at + elapsed.min(self.room)
        } else {
            self.at
        }
    }
}

/// Keep the exact edit clock in the document. Round once before splitting time
/// components so 59.96 seconds is displayed as 1:00.0, never 0:60.0.
pub fn clock(t: f64, fr: bool) -> String {
    let ticks = (t.max(0.) * 10.).round() as u64;
    let (minutes, sec, tenths) = (ticks / 600, ticks / 10 % 60, ticks % 10);
    let dot = if fr { ',' } else { '.' };
    if minutes >= 60 {
        format!("{}:{:02}:{sec:02}{dot}{tenths}", minutes / 60, minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}:{sec:02}{dot}{tenths}")
    } else {
        format!("{sec}{dot}{tenths} s")
    }
}

/// Whether a take holds a voice, and not a muted or broken microphone.
pub fn audible(samples: &[f32], rate: u32, channels: u16) -> bool {
    // Require 60 ms above -60 dBFS RMS. Ignore isolated clicks and DC offset
    // without rejecting a quiet recording or a mic connected to just one channel.
    let channels = channels as usize;
    let window = (rate / 50) as usize * channels;
    let mut active = 0;
    for block in samples.chunks_exact(window) {
        let audible = (0..channels).any(|ch| {
            let values = block[ch..].iter().step_by(channels).copied();
            let n = (window / channels) as f32;
            let mean = values.clone().sum::<f32>() / n;
            values.map(|v| (v - mean).powi(2)).sum::<f32>() > n * 1e-6
        });
        if audible {
            active += 1;
            if active >= 3 {
                return true;
            }
        }
    }
    false
}

/// One recognized word, timed from the start of the take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heard {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// Where a take starts now. Recording follows typing: it fills the free time at
/// the caret, or at the playhead when nobody is writing, then goes on in an
/// inserted clip, and never writes over the next text. A selection is replaced.
/// Inside an inserted clip, that clip grows instead.
pub fn target<G>(
    doc: &AxcutDocument,
    editor: &Editor<Option<G>>,
    timeline_sec: f64,
) -> Option<Target> {
    let sheet = Sheet::new(doc);
    let picked = editor.selection();
    let index = if editor.focused {
        picked.start
    } else {
        sheet.at_time(timeline_sec)
    };
    let piece = sheet.piece(index)?;
    let end = doc.timeline.clips.last()?.timeline_end_sec;
    if editor.focused && editor.mode == super::Mode::Insert {
        let at = sheet.at(index).clamp(0.0, end);
        return Some(Target {
            at,
            limit: MAX_HOLD,
            place: Place::Insert,
            room: 0.,
            replaces: 0.,
        });
    }
    let clip = &doc.timeline.clips[piece.clip];
    let hold = clip
        .inserted_speech
        .as_ref()
        .is_some_and(|m| m.provider == PROVIDER && m.mode == InsertedSpeechMode::SubtitleOnly)
        && sheet
            .cut_between(clip.timeline_start_sec, clip.timeline_end_sec)
            .is_none();
    let (at, from) = if editor.focused && !picked.is_empty() {
        let span = sheet.selection_time(picked);
        (span.start, span.end)
    } else {
        // A voice never starts inside a word. It goes before it, or after it.
        let at = timeline_sec.clamp(0.0, end);
        let at = if sheet.at_time(at) == index { at } else { sheet.at(index) };
        let at = if piece.gap() || at <= piece.time.start + EPS {
            at
        } else if !editor.focused || index > piece.range.start {
            piece.time.end
        } else {
            piece.time.start
        };
        (at, at)
    };
    let next = sheet
        .pieces
        .iter()
        .filter(|p| !p.gap() && p.time.end > from + EPS)
        .map(|p| p.time.start.max(from))
        .fold(clip.timeline_end_sec.max(from), f64::min);
    // Never record over a removed part of the video.
    let stop = sheet.cut_between(at, next).map_or(next, |cut| cut.start.max(at));
    let room = if stop - at < SHORTEST { 0. } else { stop - at };
    Some(Target {
        at,
        limit: MAX_HOLD,
        place: if hold {
            Place::Hold(clip.id.clone())
        } else if room > 0. {
            Place::Over
        } else {
            Place::Insert
        },
        room,
        replaces: from - at,
    })
}

/// A cut or a split leaves one voice in several pieces that share a lane.
fn voice_key(track: &AxcutAudioTrack) -> &str {
    track.track_id.as_deref().unwrap_or(&track.id)
}

/// Voice-overs added in earlier versions, with the entry that removes each one.
/// They are heard over the film but have no words and no clip of their own.
pub fn added_voices(doc: &AxcutDocument, fr: bool) -> Vec<(String, String)> {
    let mut tracks: Vec<_> = doc.audio_tracks.iter().filter(|t| is_legacy_voiceover(t)).collect();
    tracks.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let mut voices: Vec<(String, String)> = Vec::new();
    for track in tracks {
        if voices.iter().any(|(key, _)| key == voice_key(track)) {
            continue;
        }
        let at = (track.start_ms / 1000.0) as u64;
        let title = if fr { "Supprimer la voix ajoutée à" } else { "Delete the voice added at" };
        voices.push((voice_key(track).into(), format!("{title} {}:{:02}", at / 60, at % 60)));
    }
    voices
}

pub(super) fn remove_voice(doc: &mut AxcutDocument, key: &str) {
    doc.audio_tracks.retain(|t| !is_legacy_voiceover(t) || voice_key(t) != key);
}

/// Recognize a 16 kHz mono take with the local engine, 90 seconds at a time.
pub fn recognize(
    transport: &impl SttTransport,
    pcm: &[f32],
    language: &str,
    vocabulary: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Heard>> {
    let mut heard = Vec::new();
    // The engine drops a quiet microphone as silence. Only this copy is louder.
    let peak = pcm.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let gain = (0.9 / peak.max(0.001)).clamp(1.0, 10.0);
    let language = Some(language.trim()).filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"));
    let vocabulary = Some(vocabulary.trim()).filter(|v| !v.is_empty());
    for chunk in plan_audio_chunks(pcm.len() as f64 / 16_000.0, 90.0) {
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        let a = ((chunk.start_sec * 16_000.0) as usize).min(pcm.len());
        let b = ((chunk.end_sec * 16_000.0).ceil() as usize).clamp(a, pcm.len());
        let raw = transport.infer(&wav16(&pcm[a..b], gain), "take.wav", language, vocabulary)?;
        let result = normalize_whisper_inference(
            PathBuf::new(),
            SttBackend::WhispercppCpu,
            raw,
            None,
            Some(chunk.end_sec - chunk.start_sec),
            SttTiming::default(),
        );
        heard.extend(result.segments.into_iter().flat_map(|s| s.words).map(|w| Heard {
            text: w.text,
            start: w.start_sec + chunk.start_sec,
            end: w.end_sec + chunk.start_sec,
        }));
    }
    Ok(heard)
}

fn wav16(pcm: &[f32], gain: f32) -> Vec<u8> {
    let size = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]); // PCM, one channel
    out.extend(16_000u32.to_le_bytes());
    out.extend(32_000u32.to_le_bytes());
    out.extend([2, 0, 16, 0]); // two bytes per sample, sixteen bits
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for s in pcm {
        out.extend((((s * gain).clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

impl<G> Session<'_, G> {
    fn clear_text(&mut self, span: Range<f64>) -> Result<()> {
        for c in self.doc.timeline.clips.clone() {
            let (a, b) = (span.start.max(c.timeline_start_sec), span.end.min(c.timeline_end_sec));
            if b > a + EPS {
                let part = super::source(&c, a)..super::source(&c, b);
                edits::remember_span(self.doc, &c, part.clone())?;
                edits::write(self.doc, &c.id, part, "", crate::document::WordSource::Script, None)?;
            }
        }
        Ok(())
    }

    /// Put a take in the text, as one step to undo. Without any recognized
    /// word the voice is still kept.
    pub fn record_voice(
        &mut self,
        target: &Target,
        seconds: f64,
        heard: &[Heard],
        wav: &Path,
    ) -> Result<()> {
        let before = self.doc.clone();
        let history = self.history.take();
        let result = self.place_voice(target, seconds, heard, wav);
        self.history = history;
        if result.is_err() {
            *self.doc = before;
        } else if let Some(history) = &mut self.history {
            history.push_snapshot("Record voice", before);
        }
        result
    }

    fn place_voice(&mut self, target: &Target, seconds: f64, heard: &[Heard], wav: &Path) -> Result<()> {
        ensure!(seconds.is_finite() && seconds >= 0.06, "Recording is too short");
        let words: Vec<_> = heard
            .iter()
            .map(|w| Heard { text: w.text.split_whitespace().collect(), ..w.clone() })
            .filter(|w| !w.text.is_empty())
            .collect();
        let text = |words: &[Heard]| words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        if target.place == Place::Insert {
            return self.accept_take(target.at, true, seconds, &text(&words), Some(wav), &words, 0.);
        }
        if target.replaces > EPS {
            self.clear_text(target.at..target.at + target.replaces)?;
        }
        if let Place::Hold(id) = &target.place {
            let at = self.make_room(id, target, seconds)?;
            return self.accept_take(at, false, seconds, &text(&words), Some(wav), &words, 0.);
        }
        // Rounding may leave the last sample just past the free time.
        let over = seconds - target.room;
        let first = if over < SHORTEST { seconds.min(target.room) } else { target.room };
        let split = if over < SHORTEST {
            words.len()
        } else {
            words.partition_point(|w| (w.start + w.end) / 2. < first)
        };
        if over >= SHORTEST {
            let later: Vec<_> = words[split..]
                .iter()
                .map(|w| Heard { start: (w.start - first).max(0.), end: w.end - first, ..w.clone() })
                .collect();
            self.accept_take(target.at + first, true, over, &text(&later), Some(wav), &later, first)?;
        }
        if first > EPS {
            self.accept_take(target.at, false, first, &text(&words[..split]), Some(wav), &words[..split], 0.)?;
        }
        Ok(())
    }
}

/// A generated voice as it sounds, timed from the start of its file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spoken {
    /// Where the voice is, never empty. The rest of the file is silence.
    pub voice: Vec<(f64, f64)>,
    /// What the local engine recognized. Empty when it is not installed.
    pub heard: Vec<Heard>,
}

/// Take the pauses of a voice out of the words recognized in it.
pub fn follow_sound(words: &mut [Heard], voice: &[(f64, f64)]) {
    let mut times: Vec<_> = words.iter().map(|w| (w.start, w.end)).collect();
    crate::stt::follow_sound(&mut times, voice);
    for (word, time) in words.iter_mut().zip(times) {
        (word.start, word.end) = time;
    }
}

/// Time each word of a known text. A recognized word gives its time, the ones between
/// two of them share what is left. The recognition never changes the text.
fn time_words(text: &[String], spoken: &Spoken) -> Vec<Heard> {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let known: Vec<_> = text.iter().map(|w| key(w)).collect();
    let heard: Vec<_> = spoken.heard.iter().map(|h| (key(&h.text), h)).filter(|h| !h.0.is_empty()).collect();
    // Longest common sequence of words. `best[i][j]` is its length from there on.
    let mut best = vec![vec![0_u32; heard.len() + 1]; known.len() + 1];
    for i in (0..known.len()).rev() {
        for j in (0..heard.len()).rev() {
            best[i][j] = if known[i] == heard[j].0 {
                best[i + 1][j + 1] + 1
            } else {
                best[i + 1][j].max(best[i][j + 1])
            };
        }
    }
    let mut out: Vec<Heard> = Vec::with_capacity(text.len());
    let (starts, ends) = (spoken.voice.first().map_or(0., |v| v.0), spoken.voice.last().map_or(0., |v| v.1));
    let spread = |out: &mut Vec<Heard>, until: usize, end: f64| {
        let first = out.len();
        let mut at = out.last().map_or(starts, |w| w.end);
        let size = |i: usize| known[i].chars().count().max(1) as f64;
        let step = (end - at).max(0.) / (first..until).map(size).sum::<f64>().max(1.);
        for (i, word) in text.iter().enumerate().take(until).skip(first) {
            out.push(Heard { text: word.clone(), start: at, end: at + step * size(i) });
            at += step * size(i);
        }
    };
    let (mut i, mut j) = (0, 0);
    while i < known.len() && j < heard.len() {
        if known[i] == heard[j].0 {
            spread(&mut out, i, heard[j].1.start);
            out.push(Heard { text: text[i].clone(), ..heard[j].1.clone() });
            (i, j) = (i + 1, j + 1);
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    spread(&mut out, known.len(), ends);
    follow_sound(&mut out, &spoken.voice);
    out
}

/// Put the words of `span` where its generated voice says them, as for a microphone take.
pub fn follow_generated_voice(doc: &mut AxcutDocument, clip: &str, span: Range<f64>, spoken: &Spoken) -> Result<()> {
    let mut words: Vec<_> = edits::transcript(doc, clip)?
        .words
        .iter()
        .filter(|w| w.start_sec >= span.start - EPS && w.end_sec <= span.end + EPS)
        .collect();
    words.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let text: Vec<_> = words.iter().map(|w| w.text.clone()).collect();
    retime(doc, clip, span, 0., &time_words(&text, spoken))
}

/// The same for a voice already on the timeline, whole or in pieces: a cut or an insertion
/// shares its sound between several places, and each word goes where its sound is.
pub(crate) fn follow_known_voice(doc: &mut AxcutDocument, path: &str, spoken: &Spoken) -> bool {
    let sounds: Vec<_> = doc.assets.iter().filter(|a| a.original_path == path).map(|a| a.id.clone()).collect();
    let mut any = false;
    for tr in &mut doc.transcripts {
        let clips: Vec<_> = doc.timeline.clips.iter().filter(|c| c.asset_id == tr.asset_id).map(|c| c.id.clone()).collect();
        let on_clips = |id: Option<&String>| id.is_some_and(|id| clips.contains(id));
        // Each piece: its place in the clip, and how far the sound file is from it.
        let mut pieces: Vec<(Range<f64>, f64)> = doc.audio_tracks.iter()
            .filter(|t| sounds.contains(&t.asset_id) && on_clips(t.clip_id.as_ref()))
            .filter_map(|t| Some((t.source_start_sec?..t.source_end_sec?, t.offset_ms as f64 / 1000. - t.source_start_sec?)))
            .collect();
        pieces.sort_by(|a, b| (a.0.start + a.1).total_cmp(&(b.0.start + b.1)));
        pieces.dedup_by(|a, b| (a.0.start - b.0.start).abs() < EPS);
        let gone = doc.timeline.erased_narration.iter_mut().filter(|e| on_clips(Some(&e.clip_id)));
        // A word with the voice of the recording says nothing about this one.
        let mut words: Vec<_> = tr.words.iter_mut().chain(gone.map(|e| &mut e.word))
            .filter(|w| w.source != Some(WordSource::Asr))
            .filter_map(|w| {
                let middle = (w.start_sec + w.end_sec) / 2.;
                let piece = pieces.iter().position(|p| p.0.contains(&middle))?;
                Some((middle + pieces[piece].1, piece, w))
            })
            .collect();
        if words.is_empty() {
            continue;
        }
        words.sort_by(|a, b| a.0.total_cmp(&b.0));
        let text: Vec<_> = words.iter().map(|w| w.2.text.clone()).collect();
        let mut places: Vec<Vec<_>> = pieces.iter().map(|_| Vec::new()).collect();
        for ((_, piece, word), h) in words.into_iter().zip(time_words(&text, spoken)) {
            // A word whose sound is gone stays in the piece where it is written.
            let middle = (h.start + h.end) / 2.;
            let piece = pieces.iter().position(|p| p.0.contains(&(middle - p.1))).unwrap_or(piece);
            places[piece].push((word, h));
        }
        for (words, (span, shift)) in places.into_iter().zip(&pieces) {
            pack(words, span, *shift);
        }
        any = true;
    }
    for id in doc.timeline.clips.iter().map(|c| c.id.clone()).collect::<Vec<_>>() {
        if any && doc.audio_tracks.iter().any(|t| sounds.contains(&t.asset_id) && t.clip_id.as_ref() == Some(&id)) {
            let _ = edits::sync(doc, &id);
        }
    }
    any
}

impl<G> Session<'_, G> {
    /// Fit an inserted clip to a take. It uses the text it replaces, then the free time after it,
    /// then the clip grows. Return where the take starts.
    fn make_room(&mut self, id: &str, target: &Target, seconds: f64) -> Result<f64> {
        let hold = edits::clip(self.doc, id)?;
        let (mut at, mut replaced) = (target.at, target.replaces.min(hold.timeline_end_sec - target.at));
        let mut free = target.room - replaced;
        if edits::transcript(self.doc, id)?.words.is_empty() {
            (at, replaced, free) = (hold.timeline_start_sec, hold.timeline_end_sec - hold.timeline_start_sec, 0.);
        }
        let start = super::source(&hold, at);
        if replaced + free > EPS {
            media::clear_takes(self.doc, id, start, start + (replaced + free).min(seconds.max(replaced)), false);
        }
        if seconds > replaced + free {
            stretch_hold(self.doc, id, start + replaced + free, seconds - replaced - free)?;
        } else if seconds < replaced {
            stretch_hold(self.doc, id, start + replaced, seconds - replaced)?;
        }
        Ok(at)
    }
}

/// Give the words just written over `span` the times they were spoken at.
/// `skip` is how much of the take came before this clip.
pub(super) fn retime(
    doc: &mut AxcutDocument,
    clip: &str,
    span: Range<f64>,
    skip: f64,
    heard: &[Heard],
) -> Result<()> {
    if heard.is_empty() {
        return Ok(());
    }
    let mut words: Vec<_> = edits::transcript(doc, clip)?
        .words
        .iter_mut()
        .filter(|w| w.start_sec >= span.start - EPS && w.end_sec <= span.end + EPS)
        .collect();
    words.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    ensure!(words.len() == heard.len(), "Recognized words do not match the text");
    pack(words.into_iter().zip(heard.iter().cloned()).collect(), &span, skip - span.start);
    edits::sync(doc, clip)
}

/// Write the times of words inside `span`, in order. `shift` is what the sound has more than it.
fn pack(words: Vec<(&mut AxcutWord, Heard)>, span: &Range<f64>, shift: f64) {
    let count = words.len();
    let shortest = 0.001_f64.min((span.end - span.start) / count as f64);
    let mut at = span.start;
    for (i, (word, h)) in words.into_iter().enumerate() {
        // Keep room for the words still to come, whatever the engine answered.
        let last = span.end - shortest * (count - i) as f64;
        word.start_sec = (h.start - shift).min(last).max(at);
        word.end_sec = (h.end - shift).min(last + shortest).max(word.start_sec + shortest);
        at = word.end_sec;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::{EmissionsJson, WhisperInferenceJson};

    struct Local;
    impl SttTransport for Local {
        fn infer(&self, wav: &[u8], _: &str, language: Option<&str>, prompt: Option<&str>) -> Result<WhisperInferenceJson> {
            assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
            assert_eq!(wav.len() - 44, u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize);
            assert!(i16::from_le_bytes([wav[44], wav[45]]) > 29_000, "a quiet voice must be raised");
            assert_eq!((language, prompt), (Some("fr"), None));
            Ok(serde_json::from_str(
                r#"{"segments":[{"text":" ma voix","start":1.0,"end":2.0,"words":[
                    {"word":" ma","start":1.0,"end":1.4},{"word":" voix","start":1.5,"end":2.0}]}]}"#,
            )?)
        }
        fn emissions(&self, _: &[u8], _: &str, _: &Path, _: &[(f64, f64)]) -> Result<EmissionsJson> {
            unreachable!("no remote alignment")
        }
    }

    #[test]
    fn an_old_voice_is_listed_once_and_removed_whole() {
        let track = |id: &str, lane: Option<&str>, kind: &str, start: f64| {
            serde_json::json!({"id":id,"trackId":lane,"assetId":"a","kind":kind,"startMs":start,"endMs":start + 500.0})
        };
        let mut doc = crate::document::migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"a.mp4"}"#, "p", "P", "2026-01-01T00:00:00Z",
        )
        .unwrap();
        doc.audio_tracks = serde_json::from_value(serde_json::json!([
            track("late", Some("take"), "voiceover", 65_500.0),
            track("early", Some("take"), "voiceover", 65_000.0),
            track("alone", None, "voiceover", 9_000.0),
            track("clip", Some(crate::audio_live::NARRATION), "voiceover", 0.0),
            track("song", None, "music", 0.0),
        ]))
        .unwrap();
        let voices = added_voices(&doc, false);
        assert_eq!(voices[0], ("alone".into(), "Delete the voice added at 0:09".into()));
        assert_eq!(voices[1], ("take".into(), "Delete the voice added at 1:05".into()));
        assert_eq!(voices.len(), 2);
        remove_voice(&mut doc, "take");
        let left: Vec<_> = doc.audio_tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(left, ["alone", "clip", "song"]);
    }

    #[test]
    fn a_voice_generated_before_puts_its_words_where_it_says_them() {
        // Estimated times put "chaque" after 4 s, so a take inserted there cut the voice too late.
        let mut doc = crate::document::migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"a.mp4","duration":10}"#, "p", "P", "2026-01-01T00:00:00Z",
        )
        .unwrap();
        let (clip, host) = (doc.timeline.clips[0].id.clone(), doc.timeline.clips[0].asset_id.clone());
        let word = |text: &str, a: f64, b: f64, source: &str| {
            serde_json::json!({"id":text,"segmentId":text,"text":text,"startSec":a,"endSec":b,"source":source})
        };
        doc.transcripts = serde_json::from_value(serde_json::json!([{"assetId":host,"language":"fr","segments":[],"words":[
            word("vérifier", 0., 4., "user"), word("ben", 4., 6., "user"),
            word("chaque", 6., 7., "user"), word("perdu", 7., 8., "user"), word("montant.", 8., 9., "user"),
            word("asr", 9.5, 10., "asr"),
        ]}])).unwrap();
        let mut sound = doc.assets[0].clone();
        (sound.id, sound.original_path) = ("v".into(), "voice.wav".into());
        doc.assets.push(sound);
        let track = |id: &str, a: f64, b: f64, offset: u64| {
            serde_json::json!({"id":id,"trackId":crate::audio_live::GENERATED_NARRATION,"assetId":"v","kind":"voiceover",
                "clipId":clip,"startMs":a * 1000.,"endMs":b * 1000.,"sourceStartSec":a,"sourceEndSec":b,"offsetMs":offset})
        };
        // One more second of the voice, from 4 to 5, was cut out.
        doc.audio_tracks = serde_json::from_value(serde_json::json!([track("1", 0., 4., 0), track("2", 6., 9., 5000)])).unwrap();
        let heard = |text: &str, start: f64, end: f64| Heard { text: text.into(), start, end };
        let spoken = Spoken { voice: vec![(0.2, 7.5)], heard: vec![
            heard("vérifier", 0.2, 1.5), heard("chaque", 1.5, 2.5), heard("perdu", 4.2, 4.8), heard("montant", 6., 7.5),
        ] };
        let mut history = crate::commands::CommandHistory::new(10);
        history.push_snapshot("edit", doc.clone());
        let known = crate::stt::Voices { words: [("voice.wav".to_owned(), spoken)].into(), ..Default::default() };
        assert!(crate::stt::learn(&mut doc, known.clone()));
        let times = |doc: &AxcutDocument| -> Vec<_> {
            doc.transcripts[0].words.iter()
                .map(|w| (w.text.clone(), (w.start_sec * 1000.).round(), (w.end_sec * 1000.).round())).collect()
        };
        let want = [
            ("vérifier", 200., 1500.), ("chaque", 1500., 2500.), ("ben", 4000., 6000.),
            ("perdu", 6000., 6001.), ("montant.", 7000., 8500.), ("asr", 9500., 10_000.),
        ];
        assert_eq!(times(&doc), want.map(|(t, a, b)| (t.to_owned(), a, b)));
        // Heard once. Later edits keep their place, and an undo does not bring the old times back.
        let kept = doc.clone();
        crate::stt::learn(&mut doc, known);
        assert_eq!(doc, kept);
        history.undo(&mut doc).unwrap();
        assert_eq!(times(&doc), times(&kept));
        let reopened: AxcutDocument = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!(reopened, kept);
    }

    #[test]
    fn a_known_text_takes_the_times_of_its_voice() {
        let text: Vec<_> = "Le lien est là, pour tester !".split_whitespace().map(str::to_owned).collect();
        let heard = |text: &str, start: f64, end: f64| Heard { text: text.into(), start, end };
        let times = |heard: Vec<Heard>| -> Vec<_> {
            let words = time_words(&text, &Spoken { voice: vec![(0.5, 4.)], heard });
            assert_eq!(words.iter().map(|w| &w.text).collect::<Vec<_>>(), text.iter().collect::<Vec<_>>());
            assert!(words.windows(2).all(|w| w[0].end <= w[1].start + 1e-9));
            words.iter().map(|w| (w.start, w.end)).collect()
        };
        // A misheard word stays between its neighbours, an extra one is ignored.
        let said = times(vec![
            heard("le", 0.5, 0.7), heard("lien", 0.7, 1.), heard("euh", 1., 1.2), heard("haie", 1.2, 1.4),
            heard("là", 1.4, 1.6), heard("pour", 3., 3.2), heard("tester", 3.2, 3.9),
        ]);
        assert_eq!(said, [(0.5, 0.7), (0.7, 1.), (1., 1.4), (1.4, 1.6), (3., 3.2), (3.2, 3.9), (3.9, 4.)]);
        // Without the engine, the words still stay on the voice and off the silence.
        let spread = times(vec![]);
        assert_eq!(spread[0].0, 0.5);
        assert!((spread[6].1 - 4.).abs() < 1e-9);
    }

    #[test]
    fn a_pause_belongs_to_no_word_in_a_take_or_a_generated_voice() {
        // The engine stretches a word over the pause before it, or after it.
        let voice = [(0.2, 1.), (3., 4.)];
        let heard = |text: &str, start: f64, end: f64| Heard { text: text.into(), start, end };
        let mut take = vec![heard("Bonjour,", 0.3, 1.4), heard("merci", 1.4, 3.6), heard("bien", 3.6, 3.9)];
        let words = ["Bonjour,", "merci", "bien"].map(str::to_owned);
        let generated = time_words(&words, &Spoken { voice: voice.to_vec(), heard: take.clone() });
        follow_sound(&mut take, &voice);
        assert_eq!(take, [heard("Bonjour,", 0.2, 1.), heard("merci", 3., 3.6), heard("bien", 3.6, 4.)]);
        assert_eq!(generated, take);
    }

    #[test]
    fn long_takes_keep_the_time_of_every_word_and_can_be_cancelled() {
        let stop = AtomicBool::new(false);
        let pcm = vec![0.1; 16_000 * 200];
        let heard = recognize(&Local, &pcm, "fr", " ", &stop).unwrap();
        let starts: Vec<_> = heard.iter().map(|h| h.start).collect();
        assert_eq!(starts, [1.0, 1.5, 91.0, 91.5, 181.0, 181.5]);
        stop.store(true, Ordering::Release);
        assert!(recognize(&Local, &pcm, "fr", "", &stop).is_err());
    }
}
