//! Shared cost planning, cache lookup and atomic application for the native editor and MCP.
use crate::{avatar_store::AvatarProfile, settings_store as settings};
use anyhow::{ensure, Context, Result};
use openscreen_core::{
    audio_live::{audible_narration, GENERATED_NARRATION, NARRATION as LANE},
    document::{
        AxcutAsset, AxcutAudioTrack, AxcutCameraTrack, AxcutClip, AxcutDocument, AxcutWord,
        InsertedSpeechMode, InsertedWebcamMode, WordSource,
    },
    narration::{attach, hide_long_pauses, on_clip, raw_span, resting_pauses, recording::{follow_generated_voice, Spoken}, requests, Request},
    timeline::trim_applies_to_clip,
};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

pub(crate) mod reference;

const EPS: f64 = 0.000_001;

pub struct Inputs<'a> {
    pub doc: &'a AxcutDocument,
    pub settings_dir: &'a Path,
    pub avatar_profile: &'a AvatarProfile,
    pub audio: settings::NativeTtsAudioConfig,
}

impl Inputs<'_> {
    fn cached_voice(&self, field: &str) -> Option<String> {
        self.doc
            .legacy_editor
            .as_ref()?
            .get(field)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
}

// Only opaque local cache names are persisted in the media graph. A voice render
// is reusable at a new clip position, even when it needs a different local fit.
fn key(value: impl Hash) -> String {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn file_key(path: &Path) -> String {
    let file = std::fs::metadata(path).ok();
    key((
        path,
        file.as_ref().map(|m| m.len()),
        file.and_then(|m| m.modified().ok()),
    ))
}

pub(crate) fn ready(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 44)
}

fn ms(t: f64) -> i64 {
    (t * 1000.).round() as i64
}

pub struct Speaker {
    pub id: String,
    pub key: String,
    pub sample: Option<PathBuf>,
    pub sample_text: String,
    pub from_profile: bool,
}

impl Speaker {
    fn resolve(state: &Inputs<'_>, first: Option<&AxcutAsset>) -> Self {
        let model = &state.audio.fal_voice_model;
        let preset = |id: String| Self {
            key: key(&id),
            id,
            sample: None,
            sample_text: String::new(),
            from_profile: false,
        };
        if !settings::fal_voice_model_uses_cloning(model) {
            return preset(String::new());
        }
        let selected = state.audio.tts_voice.trim();
        if !selected.is_empty() && selected != settings::AUTO_CLONE_VOICE_ID {
            return preset(selected.to_owned());
        }
        let profile = state.avatar_profile;
        let guided = profile.has_voice_sample();
        let project_id = match model.as_str() {
            "minimax-2.8-hd" => state.audio.fal_minimax_voice_id.clone(),
            "qwen3-tts-1.7b" => state.cached_voice("falQwenSpeakerEmbeddingUrl"),
            "chatterbox-multilingual" => state.cached_voice("falChatterboxRefAudioUrl"),
            _ => None,
        };
        if !guided {
            if let Some(id) = project_id.filter(|s| !s.trim().is_empty()) {
                return preset(id);
            }
        }
        let sample = if guided {
            profile.voice_sample_path.as_ref().map(PathBuf::from)
        } else {
            first.map(|a| PathBuf::from(a.effective_audio_source_path()))
        };
        let signature = key((model, sample.as_deref().map(file_key)));
        let id = if guided {
            profile.cached_voice_clone_for(model)
        } else {
            state
                .doc
                .legacy_editor
                .as_ref()
                .and_then(|v| v.get("narrationSpeaker"))
                .filter(|v| v["key"].as_str() == Some(signature.as_str()))
                .and_then(|v| v["id"].as_str())
        };
        Self {
            key: signature,
            id: id.unwrap_or_default().to_owned(),
            sample: sample.filter(|_| id.is_none()),
            sample_text: if guided {
                profile.voice_transcript.clone()
            } else {
                String::new()
            },
            from_profile: guided,
        }
    }
}

pub struct Voice {
    pub request: Request,
    pub raw: PathBuf,
    pub fitted: PathBuf,
    /// Where `fitted` says its words, known once it exists.
    pub spoken: Option<Spoken>,
}

#[derive(Clone)]
pub struct Sound {
    pub path: PathBuf,
    pub offset: f64,
}

/// One voice of a lip-sync, in camera time.
pub struct Part {
    pub at: f64,
    pub duration: f64,
    pub sound: Sound,
}

/// One lip-sync request. Its voices, and the short pauses around them, are a single picture.
pub struct Shot {
    pub at: f64,
    pub duration: f64,
    pub reference_sec: f64,
    pub parts: Vec<Part>,
    pub file: PathBuf,
}

impl Shot {
    /// One voice from start to end, without a pause.
    pub fn lone(&self) -> bool {
        self.parts.len() == 1 && self.duration - self.parts[0].duration < EPS
    }
}

/// Voices with a resting pause in between are said in one go. A pause at either end of the clip
/// goes with the voice next to it.
fn group(parts: Vec<Part>, pauses: &[(f64, f64)]) -> Vec<Shot> {
    let near = |a: f64, b: f64| (a - b).abs() < openscreen_core::narration::PAUSE_SEC;
    let mut shots: Vec<Shot> = Vec::new();
    for part in parts {
        let (at, end) = (part.at, part.at + part.duration);
        let joined = shots.last_mut().filter(|s| {
            let from = s.at + s.duration;
            pauses.iter().any(|p| from <= p.1 + EPS && near(p.1, at) && p.0 <= from + EPS)
        });
        if let Some(shot) = joined {
            shot.duration = end - shot.at;
            shot.parts.push(part);
        } else {
            let lead = pauses.iter().find(|p| p.0 < at - EPS && near(p.1, at));
            let at = lead.map_or(at, |p| p.0);
            shots.push(Shot { at, duration: end - at, reference_sec: 0., parts: vec![part], file: PathBuf::new() });
        }
        let shot = shots.last_mut().unwrap();
        if let Some(rest) = pauses.iter().find(|p| p.1 > end + EPS && near(p.0, end)) {
            shot.duration = rest.1 - shot.at;
        }
    }
    shots
}

pub struct Camera {
    pub clip_id: String,
    pub reference: PathBuf,
    pub recorded: bool,
    pub full_presenter: bool,
    pub timeline_reference: Option<(usize, f64)>,
    pub idle: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub offset_ms: i64,
    pub duration: f64,
    pub frames: Vec<Shot>,
    pub output: PathBuf,
}

#[derive(Default)]
struct Counts {
    unpaid_voice: HashSet<PathBuf>,
    unpaid_camera: HashSet<PathBuf>,
    cached: usize,
    camera_seconds: f64,
    kept_voice: usize,
    missing_voice: usize,
}

pub struct Plan {
    pub dir: PathBuf,
    pub speaker: Speaker,
    pub voice_model: String,
    pub video_model: &'static str,
    pub resolution: &'static str,
    pub sync_mode: String,
    pub language: String,
    pub voices: Vec<Voice>,
    pub cameras: Vec<Camera>,
    counts: Counts,
    pub(crate) reference: Option<reference::Reference>,
}

pub fn asset<'a>(doc: &'a AxcutDocument, id: &str) -> Option<&'a AxcutAsset> {
    doc.assets.iter().find(|a| a.id == id)
}

pub fn host<'a>(doc: &'a AxcutDocument, clip: &AxcutClip) -> Option<&'a AxcutAsset> {
    let id = clip
        .inserted_speech
        .as_ref()
        .map_or(&clip.asset_id, |meta| &meta.parent_source_asset_id);
    asset(doc, id)
}

pub fn active_take(doc: &AxcutDocument, r: &Request) -> Option<Sound> {
    let (start, end) = raw_span(doc, &r.clip_id, r.start, r.end)?;
    let (t, window) = audible_narration(doc, Some((start + end) / 2.)).find(|(t, window)| {
        on_clip(t, &r.clip_id)
            && window.raw.start_sec <= start + EPS
            && window.raw.end_sec >= end - EPS
    })?;
    Some(Sound {
        path: PathBuf::from(&asset(doc, &t.asset_id)?.original_path),
        offset: window.wav_offset_sec + (start - window.raw.start_sec).max(0.),
    })
}

fn voice_for(r: &Request, plan: &Plan) -> Voice {
    let raw = key((
        &plan.voice_model,
        &plan.speaker.key,
        &plan.language,
        r.text.trim(),
    ));
    // "speech" separates these from older fits, which also timed the silence
    // around the voice. The paid raw take stays reusable.
    let fitted = key((&raw, ms(r.end - r.start), "speech"));
    Voice {
        request: r.clone(),
        raw: plan.dir.join(format!("tts-{raw}.wav")),
        fitted: plan.dir.join(format!("voice-{fitted}.wav")),
        spoken: None,
    }
}

// Only borrow a contiguous filmed section that survived all timeline cuts.
// The confirmation names its clip; synthetic footage and orphaned assets are excluded.
fn other_reference(doc: &AxcutDocument, length: f64) -> Option<(usize, PathBuf, f64)> {
    for (i, clip) in doc.timeline.clips.iter().enumerate() {
        if clip.is_synth_speech() {
            continue;
        }
        let Some(camera) = recorded_camera(doc, clip) else {
            continue;
        };
        let offset = camera.offset_ms as f64 / 1000.;
        let spans = openscreen_core::timeline::resolve_playback_segments(
            std::slice::from_ref(clip),
            &doc.timeline.trim_ranges,
        );
        for span in spans {
            let start = span.source_start_sec.max(offset);
            if span.resolved_source_end_sec() - start + EPS >= length {
                return Some((
                    i + 1,
                    PathBuf::from(camera.recorded_path()?),
                    start - offset,
                ));
            }
        }
    }
    None
}

fn recorded_camera<'a>(doc: &'a AxcutDocument, clip: &AxcutClip) -> Option<&'a AxcutCameraTrack> {
    host(doc, clip)?
        .camera_track
        .as_ref()
        .filter(|c| c.recorded_path().is_some_and(|p| ready(Path::new(p))))
}

pub fn saved_video(p: &AvatarProfile) -> Option<&str> {
    [p.video_sample_path.as_deref(), p.idle_loop_path.as_deref()]
        .into_iter()
        .flatten()
        .find(|p| ready(Path::new(p)))
}

impl Camera {
    fn new(state: &Inputs<'_>, clip: &AxcutClip, start: f64, length: f64) -> Result<Self> {
        let profile = state.avatar_profile;
        let camera = recorded_camera(state.doc, clip).filter(|c| {
            let t = clip
                .inserted_speech
                .as_ref()
                .map_or(start, |m| m.split_source_sec);
            c.offset_ms as f64 / 1000. <= t + EPS
        });
        let recorded = camera.is_some() && !clip.is_synth_speech();
        let idle = profile
            .idle_loop_path
            .as_deref()
            .filter(|s| ready(Path::new(s)));
        let direct = camera
            .and_then(AxcutCameraTrack::recorded_path)
            .or_else(|| saved_video(state.avatar_profile));
        let (reference, timeline_reference) = if let Some(path) = direct {
            (PathBuf::from(path), None)
        } else if let Some((number, path, from)) = other_reference(state.doc, length) {
            (path, Some((number, from)))
        } else {
            return Err(Setup::Video.into());
        };
        let offset_ms = if recorded {
            camera.map_or(0, |c| c.offset_ms)
        } else {
            0
        };
        let duration = clip.resolved_source_end_sec() - offset_ms as f64 / 1000.;
        ensure!(duration > EPS, "Caméra hors du clip.");
        Ok(Self {
            clip_id: clip.id.clone(),
            reference,
            timeline_reference,
            recorded,
            full_presenter: false,
            idle: if recorded {
                None
            } else {
                idle.map(PathBuf::from)
            },
            width: camera.and_then(|t| t.width).unwrap_or(1280),
            height: camera.and_then(|t| t.height).unwrap_or(720),
            duration,
            offset_ms,
            frames: Vec::new(),
            output: PathBuf::new(),
        })
    }
}

/// Compare the occurrence and its narration inputs, never its position in
/// the edit. Moving a clip changes the timeline clock of its audio tracks,
/// but not the source clock the worker used.
pub fn same_target(before: &AxcutDocument, current: &AxcutDocument, id: &str) -> bool {
    let find = |doc: &AxcutDocument| doc.timeline.clips.iter().position(|c| c.id == id);
    let (Some(a), Some(b)) = (find(before), find(current)) else {
        return false;
    };
    let (old, new) = (&before.timeline.clips[a], &current.timeline.clips[b]);
    if before.project.id != current.project.id
        || old.asset_id != new.asset_id
        || old.source_start_sec != new.source_start_sec
        || old.resolved_source_end_sec() != new.resolved_source_end_sec()
        || old.inserted_speech != new.inserted_speech
    {
        return false;
    }
    let (Some(src), Some(dst)) = (asset(before, &old.asset_id), asset(current, &new.asset_id))
    else {
        return false;
    };
    fn words<'a>(doc: &'a AxcutDocument, asset_id: &str) -> Option<&'a [AxcutWord]> {
        doc.transcripts
            .iter()
            .chain(&doc.transcript)
            .find(|t| t.asset_id == asset_id)
            .map(|t| t.words.as_slice())
    }
    let takes = |t: &AxcutAudioTrack| on_clip(t, id);
    fn local_take(
        t: &AxcutAudioTrack,
    ) -> (&str, Option<&str>, Option<i64>, Option<i64>, u64, bool) {
        // Reanchoring derives seconds from programme milliseconds. Use
        // the same precision as the render cache to ignore round-off.
        (
            &t.asset_id,
            t.track_id.as_deref(),
            t.source_start_sec.map(ms),
            t.source_end_sec.map(ms),
            t.offset_ms,
            t.muted,
        )
    }
    src.original_path == dst.original_path
        && src.camera_track == dst.camera_track
        && words(before, &old.asset_id) == words(current, &new.asset_id)
        && before
            .audio_tracks
            .iter()
            .filter(|t| takes(t))
            .map(local_take)
            .eq(current
                .audio_tracks
                .iter()
                .filter(|t| takes(t))
                .map(local_take))
}

impl Plan {
    /// Discard stale targets after a background render. Return whether any
    /// media was skipped. The files remain reusable by future reviews.
    pub fn retain_current(&mut self, before: &AxcutDocument, current: &AxcutDocument) -> bool {
        let targets: HashSet<_> = self
            .voices
            .iter()
            .map(|v| v.request.clip_id.as_str())
            .chain(self.cameras.iter().map(|c| c.clip_id.as_str()))
            .collect();
        let stale: HashSet<_> = targets
            .into_iter()
            .filter(|id| !same_target(before, current, id))
            .map(str::to_owned)
            .collect();
        self.voices.retain(|v| !stale.contains(&v.request.clip_id));
        self.cameras.retain(|c| !stale.contains(&c.clip_id));
        !stale.is_empty()
    }

    pub fn pending_voice_count(&self) -> usize {
        self.counts.unpaid_voice.len()
    }

    pub fn missing_voice_count(&self) -> usize {
        self.counts.missing_voice
    }

    /// The public review contains no provider credentials, local file paths or clone identifiers.
    pub fn review_json(&self) -> serde_json::Value {
        serde_json::json!({
            "summary": summary(false, self),
            "empty": self.empty(),
            "paid": self.needs_key(),
            "cloneRequired": self.needs_clone(),
            "voiceRequests": self.pending_voice_count(),
            "cameraRequests": self.pending_camera_count(),
            "cameraSeconds": self.counts.camera_seconds,
            "cached": self.counts.cached,
            "skippedWithoutAudio": self.missing_voice_count(),
            "voice": self.voices.iter().map(|v| serde_json::json!({
                "clipId": v.request.clip_id, "sourceStartSec": v.request.start, "sourceEndSec": v.request.end,
                "cached": !self.allows_voice(&v.raw)
            })).collect::<Vec<_>>(),
            "camera": self.cameras.iter().map(|c| serde_json::json!({
                "clipId": c.clip_id, "referenceClipNumber": c.timeline_reference.map(|v| v.0),
                "passages": c.frames.iter().map(|s| serde_json::json!({
                    "sourceStartSec": c.offset_ms as f64 / 1000. + s.at, "durationSec": s.duration,
                    "cached": !self.allows_camera(&s.file)
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        })
    }

    /// Bind consent to both the reviewed billable work and the underlying
    /// immutable cache keys. A text, source, settings or cache change requires
    /// a fresh review even if the request counts happen to stay the same.
    pub fn review_id(&self) -> String {
        let voices = self
            .voices
            .iter()
            .map(|v| (&v.fitted, self.allows_voice(&v.raw)))
            .collect::<Vec<_>>();
        let videos = self
            .cameras
            .iter()
            .flat_map(|c| {
                c.frames
                    .iter()
                    .map(|s| (&s.file, self.allows_camera(&s.file)))
            })
            .collect::<Vec<_>>();
        let plan_id = key((voices, videos, self.review_json().to_string()));
        match &self.reference {
            Some(reference) => openscreen_core::stt::sha256_hex(
                format!("{plan_id}:{}",reference.approval_key).as_bytes(),
            ),
            None => plan_id,
        }
    }

    pub fn pending_camera_count(&self) -> usize {
        self.counts.unpaid_camera.len()
    }

    // A missing file after confirmation must never turn a free cache hit into
    // an unannounced API call.
    pub fn allows_voice(&self, path: &Path) -> bool {
        self.counts.unpaid_voice.contains(path)
    }

    pub fn allows_camera(&self, path: &Path) -> bool {
        self.counts.unpaid_camera.contains(path)
    }

    pub fn needs_key(&self) -> bool {
        !self.counts.unpaid_voice.is_empty() || !self.counts.unpaid_camera.is_empty()
    }

    pub fn needs_clone(&self) -> bool {
        !self.counts.unpaid_voice.is_empty() && self.speaker.sample.is_some()
    }

    pub fn empty(&self) -> bool {
        self.voices.is_empty() && self.cameras.is_empty()
    }

    fn schedule_clip(
        &mut self,
        state: &Inputs<'_>,
        clip: &AxcutClip,
        spans: &mut [Request],
    ) -> Result<()> {
        let doc = state.doc;
        let media = asset(doc, &clip.asset_id).context("Source du clip manquante.")?;
        let mut parts = Vec::new();
        let mut prev = clip.source_start_sec;
        spans.sort_by(|a, b| a.start.total_cmp(&b.start));
        let full_presenter = spans.iter().all(|r| r.camera && (r.has_voice || r.voice));
        for r in spans {
            if !r.voice && !r.camera {
                continue;
            }
            let (a, b) = raw_span(doc, &clip.id, r.start, r.end)
                .context("Plage de génération hors du clip.")?;
            ensure!(
                r.start >= prev - EPS,
                "Deux passages de narration se chevauchent."
            );
            prev = r.end;
            let mut hidden = false;
            for cut in doc
                .timeline
                .trim_ranges
                .iter()
                .filter(|t| trim_applies_to_clip(t, clip))
            {
                if cut.start_sec <= r.start + EPS && cut.end_sec >= r.end - EPS {
                    hidden = true;
                    break;
                }
                ensure!(
                    cut.end_sec <= r.start + EPS || cut.start_sec >= r.end - EPS,
                    "Une coupe traverse la phrase à générer."
                );
            }
            if hidden || r.text.trim().is_empty() {
                continue;
            }
            let mut take = active_take(doc, r);
            if !r.voice {
                self.counts.kept_voice += 1;
            }
            if r.voice {
                let part = voice_for(r, self);
                let fitted = ready(&part.fitted);
                if fitted || ready(&part.raw) || !self.counts.unpaid_voice.insert(part.raw.clone())
                {
                    self.counts.cached += 1;
                }
                take = Some(Sound {
                    path: part.fitted.clone(),
                    offset: 0.,
                });
                self.voices.push(part);
            }
            if !r.camera {
                continue;
            }
            let duration = r.end - r.start;
            let sound = if let Some(take) = take {
                take
            } else {
                let muted = doc
                    .timeline
                    .mute_ranges
                    .iter()
                    .any(|m| m.start_sec < b - EPS && m.end_sec > a + EPS);
                let blank = clip
                    .inserted_speech
                    .as_ref()
                    .is_some_and(|m| m.mode == InsertedSpeechMode::SubtitleOnly);
                if !r.has_voice || muted || blank {
                    self.counts.missing_voice += 1;
                    continue;
                }
                Sound {
                    path: media.effective_audio_source_path().into(),
                    offset: r.start,
                }
            };
            parts.push(Part { at: r.start, duration, sound });
        }
        if parts.is_empty() {
            return Ok(());
        }
        let first = parts[0].at;
        let pauses: Vec<_> = resting_pauses(doc)
            .into_iter()
            .filter(|(id, _)| *id == clip.id)
            .map(|(_, r)| (r.start, r.end))
            .collect();
        let shots = group(parts, &pauses);
        let longest = shots.iter().map(|s| settings::lipsync_segment_duration(s.duration)).fold(0., f64::max);
        let mut cam = Camera::new(state, clip, first, longest)?;
        for mut shot in shots {
            let offset = cam.offset_ms as f64 / 1000.;
            ensure!(shot.parts[0].at - offset >= -EPS, "Le passage commence avant la caméra.");
            let end = shot.at + shot.duration - offset;
            shot.at = (shot.at - offset).max(0.);
            shot.duration = end - shot.at;
            for part in &mut shot.parts {
                part.at -= offset;
            }
            let (at, duration) = (shot.at, shot.duration);
            let reference_sec = if cam.recorded {
                at
            } else if let Some((_, start)) = cam.timeline_reference {
                start + settings::lipsync_segment_duration(duration)
            } else if let Some(meta) = &clip.inserted_speech {
                let parent = recorded_camera(doc, clip)
                    .filter(|c| c.offset_ms as f64 / 1000. <= meta.split_source_sec + EPS);
                parent
                    .filter(|c| c.recorded_path().is_some())
                    .map_or(0., |c| {
                        (meta.split_source_sec - c.offset_ms as f64 / 1000. - 0.1).max(0.)
                    })
            } else {
                0.
            };
            // Synthesised WAVs use immutable, dependency-derived names. Imported
            // sources additionally include their revision so a replaced file is new.
            let audio_key = |sound: &Sound| if sound.path.starts_with(&self.dir) {
                key(&sound.path)
            } else {
                file_key(&sound.path)
            };
            let reference_key = self.reference.as_ref()
                .filter(|reference| reference.supplies_video(&cam.reference))
                .map_or_else(|| file_key(&cam.reference), |reference| reference.video_key.clone());
            let sound = &shot.parts[0].sound;
            let mut id = key((
                reference_key,
                ms(reference_sec),
                cam.width,
                cam.height,
                audio_key(sound),
                ms(sound.offset),
                ms(duration),
                self.video_model,
                self.resolution,
                &self.sync_mode,
            ));
            // A lone voice keeps the name it always had: what is already paid stays free.
            if !shot.lone() {
                let layout: Vec<_> = shot.parts.iter()
                    .map(|p| (ms(p.at - at), ms(p.duration), audio_key(&p.sound), ms(p.sound.offset)))
                    .collect();
                id = key((id, layout));
            }
            shot.file = self.dir.join(format!("sync-{id}.mp4"));
            shot.reference_sec = reference_sec;
            cam.frames.push(shot);
        }
        {
            cam.full_presenter = full_presenter && !cam.recorded;
            let frames = cam
                .frames
                .iter()
                .map(|s| (ms(s.at), &s.file))
                .collect::<Vec<_>>();
            let assembly = key((
                frames,
                ms(cam.duration),
                cam.idle.as_deref().map(file_key),
                cam.recorded,
            ));
            cam.output = self.dir.join(format!("camera-{assembly}.mp4"));
            let assembled = ready(&cam.output);
            for shot in &cam.frames {
                if assembled
                    || ready(&shot.file)
                    || !self.counts.unpaid_camera.insert(shot.file.clone())
                {
                    self.counts.cached += 1;
                } else {
                    self.counts.camera_seconds += shot.duration;
                }
            }
            // A cached result can also be explicitly requested on a restored
            // passage. Applying it settles the intent without a new API call.
            self.cameras.push(cam);
        }
        Ok(())
    }
}

pub fn make_plan(state: &Inputs<'_>, requests: Vec<Request>) -> Result<Plan> {
    build_plan(state, requests, None)
}

/// Scoped references never inherit the user's saved avatar, loop or clone IDs.
pub fn plan_with_reference(
    doc: &AxcutDocument, settings_dir: &Path, audio: settings::NativeTtsAudioConfig,
    input: &openscreen_mcp::tools::McpAvatarReference,
) -> Result<Plan> {
    let reference = reference::Reference::read(input)?;
    let profile = reference.profile.clone();
    let state = Inputs { doc, settings_dir, avatar_profile: &profile, audio };
    build_plan(&state, requests(doc), Some(reference))
}

fn build_plan(
    state: &Inputs<'_>, requests: Vec<Request>, reference: Option<reference::Reference>
) -> Result<Plan> {
    let doc = state.doc;
    let mut by_clip = BTreeMap::<String, Vec<Request>>::new();
    for r in requests {
        by_clip.entry(r.clip_id.clone()).or_default().push(r);
    }
    let first = doc
        .timeline
        .clips
        .iter()
        .find(|c| {
            by_clip
                .get(&c.id)
                .is_some_and(|rs| rs.iter().any(|r| r.voice))
        })
        .and_then(|c| host(doc, c));
    let mut speaker = Speaker::resolve(state, first);
    if speaker.from_profile {
        if let Some(voice_key) = reference.as_ref().and_then(|r| r.voice_key.as_deref()) {
            speaker.key = key((&state.audio.fal_voice_model, voice_key));
        }
    }
    let mut result = Plan {
        dir: state.settings_dir.join("tts_cache").join(LANE),
        reference,
        speaker,
        voice_model: state.audio.fal_voice_model.clone(),
        video_model: settings::fal_normalize_lipsync_video_model(&state.audio.fal_video_model),
        resolution: settings::fal_normalize_video_resolution(&state.audio.fal_video_resolution),
        sync_mode: state.audio.fal_lipsync_mode.clone(),
        language: state.audio.stt_language.clone(),
        counts: Counts::default(),
        voices: Vec::new(),
        cameras: Vec::new(),
    };
    for clip in &doc.timeline.clips {
        if let Some(mut spans) = by_clip.remove(&clip.id) {
            result.schedule_clip(state, clip, &mut spans)?;
        }
    }
    ensure!(
        by_clip.is_empty(),
        "La timeline a changé. Vérifie la sélection."
    );
    // A nonempty MP4 is not evidence of speech. Once the source has been
    // probed, rule out a video-only clip before showing a paid clone. An old
    // project without stream metadata still goes through the WAV check in
    // prepare_speaker. Cached renders and explicit voices need no clip audio.
    if result.needs_clone() && !result.speaker.from_profile {
        let source = first.context(Setup::Voice)?;
        ensure!(
            source.video.is_none()
                || source.audio.is_some()
                || source.effective_audio_source_path() != source.original_path,
            Setup::Voice
        );
    }
    if result.needs_key() {
        let provider = &state.audio.tts_provider;
        ensure!(
            settings::is_tts_provider_enabled("fal") && provider == "fal",
            "Choisis fal.ai dans les réglages de voix."
        );
    }
    Ok(result)
}

/// Configuration issues open the relevant controls. Editing errors (for example
/// missing speech on a muted range) remain in the transcript.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setup {
    Key,
    Video,
    Voice,
}

impl Setup {
    pub fn hint(self, fr: bool, missing_key: bool) -> &'static str {
        match (self, fr, missing_key) {
            (Self::Video, true, true) => {
                "Ajoutez une clé fal.ai et enregistrez 10 s de vidéo pour le lip-sync."
            }
            (Self::Video, false, true) => {
                "Add your fal.ai key and record a 10s reference for lip-sync."
            }
            (Self::Video, true, false) => {
                "Caméra insuffisante dans le montage. Enregistrez 10 s de vidéo pour le lip-sync."
            }
            (Self::Video, false, false) => {
                "Not enough camera footage. Record a 10s reference for lip-sync."
            }
            (Self::Voice, true, true) => {
                "Ajoutez une clé fal.ai et enregistrez une voix ou choisissez une voix prédéfinie."
            }
            (Self::Voice, false, true) => {
                "Add a fal.ai key and record a voice sample or select a preset voice."
            }
            (Self::Voice, true, false) => {
                "Ajoutez une voix ou choisissez un modèle avec voix prédéfinie."
            }
            (Self::Voice, false, false) => "Add a voice sample or select a model with a preset voice.",
            (Self::Key, true, _) => {
                "Ajoutez votre clé API fal.ai pour générer les médias manquants."
            }
            (Self::Key, false, _) => "Add your fal.ai API key to generate the missing media.",
        }
    }
}

impl std::fmt::Display for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Key => "Clé fal.ai requise dans Voix et lip-sync.",
            Self::Video => "Vidéo de référence requise dans Voix et lip-sync.",
            Self::Voice => "Échantillon vocal requis dans Voix et lip-sync.",
        })
    }
}
impl std::error::Error for Setup {}

pub fn check_setup(p: &Plan, key_configured: bool) -> Result<()> {
    if p.needs_key() && !key_configured {
        return Err(Setup::Key.into());
    }
    if p.needs_clone() && p.speaker.sample.as_deref().is_none_or(|s| !ready(s)) {
        return Err(Setup::Voice.into());
    }
    Ok(())
}

pub fn plan(state: &Inputs<'_>) -> Result<Plan> {
    make_plan(state, requests(state.doc))
}

pub fn summary(fr: bool, plan: &Plan) -> String {
    if plan.empty() {
        if plan.counts.missing_voice > 0 {
            return if fr {
                "Aucune voix disponible. Enregistre une prise ou prépare la voix."
            } else {
                "Record a take or prepare speech before lip-sync."
            }
            .into();
        }
        return if fr {
            "Aucun média en attente. Choisis Voix ou Caméra dans le texte."
        } else {
            "No pending media. Choose Voice or Camera in the text."
        }
        .into();
    }
    let voice = plan.counts.unpaid_voice.len();
    let camera = plan.counts.unpaid_camera.len();
    let cached = plan.counts.cached;
    let duration = plan.counts.camera_seconds;
    let mut parts = Vec::new();
    if plan.needs_key() {
        parts.push(if fr { "fal.ai payant" } else { "Paid fal.ai" }.to_owned());
    }
    if voice > 0 {
        parts.push(if fr {
            format!("Voix × {voice}")
        } else {
            format!("Voice × {voice}")
        });
    }
    if camera > 0 {
        let seconds = format!("{duration:.1}");
        parts.push(if fr {
            format!("Caméra × {camera} ({} s)", seconds.replace('.', ","))
        } else {
            format!("Camera × {camera} ({seconds} s)")
        });
    }
    if cached > 0 {
        parts.push(if fr {
            format!("{cached} en cache")
        } else {
            format!("{cached} cached")
        });
    }
    let mut msg = parts.join(" · ");
    let mut borrowed = std::collections::BTreeSet::new();
    for cam in &plan.cameras {
        if let Some((n, _)) = cam.timeline_reference {
            borrowed.insert(n);
        }
    }
    for n in borrowed {
        msg.push_str(&if fr {
            format!(" · Caméra du clip {n} utilisée comme référence")
        } else {
            format!(" · Using clip {n} as the camera reference")
        });
    }
    let waiting = plan.counts.missing_voice;
    if waiting > 0 {
        msg.push_str(&if fr {
            format!(" · En attente de voix × {waiting}")
        } else {
            format!(" · Skipped without audio: {waiting}")
        });
    }
    let kept = plan.counts.kept_voice;
    if kept > 0 {
        msg.push_str(&if fr {
            " · Voix conservée".to_owned()
        } else {
            " · Original voice kept".to_owned()
        });
    }
    if plan.needs_clone() && plan.speaker.from_profile && plan.reference.is_some() {
        msg.push_str(if fr { " · 1 clonage (échantillon temporaire)" } else { " · 1 clone (temporary sample)" });
    } else if plan.needs_clone() {
        msg.push_str(match (fr, plan.speaker.from_profile) {
            (true, true) => " · 1 clonage (profil)",
            (true, false) => " · 1 clonage (clip)",
            (false, true) => " · 1 clone (profile)",
            (false, false) => " · 1 clone (clip)",
        });
    }
    msg
}

// Once a take exists, a later caption correction, split or trim must not
// implicitly request a new synthesis. Retaking the voice is opt-in again.
fn finish_retake(doc: &mut AxcutDocument, request: &Request) -> Result<()> {
    let id = openscreen_core::narration_clips::isolate_clip(doc, &request.clip_id)?;
    if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == id) {
        for word in &mut tr.words {
            if matches!(word.source, Some(WordSource::Synth | WordSource::Retake))
                && word.start_sec >= request.start - EPS
                && word.end_sec <= request.end + EPS
            {
                word.source = Some(WordSource::User);
            }
        }
        if doc.transcript.as_ref().is_some_and(|t| t.asset_id == id) {
            doc.transcript = Some(tr.clone());
        }
    }
    Ok(())
}

/// Build one transaction on a private copy. Nothing reaches the document if
/// the camera job fails after the voice WAV has already been cached.
pub fn apply(mut doc: AxcutDocument, plan: &Plan) -> Result<AxcutDocument> {
    for v in &plan.voices {
        let r = &v.request;
        ensure!(ready(&v.fitted), "Voix générée introuvable.");
        attach(
            &mut doc,
            &r.clip_id,
            r.start..r.end,
            &v.fitted,
            0,
            GENERATED_NARRATION,
        )?;
        finish_retake(&mut doc, r)?;
        if let Some(spoken) = &v.spoken {
            follow_generated_voice(&mut doc, &r.clip_id, r.start..r.end, spoken)?;
            doc.spoken_voices.insert(v.fitted.to_string_lossy().into_owned(), spoken.clone());
        }
    }
    for c in &plan.cameras {
        ensure!(ready(&c.output), "Caméra générée introuvable.");
        let id = openscreen_core::narration_clips::isolate_clip(&mut doc, &c.clip_id)?;
        let asset = doc
            .assets
            .iter_mut()
            .find(|a| a.id == id)
            .context("Clip absent.")?;
        let path = c.output.to_string_lossy().into_owned();
        let cam = asset
            .camera_track
            .get_or_insert_with(AxcutCameraTrack::default);
        let clip = doc
            .timeline
            .clips
            .iter()
            .find(|v| v.id == c.clip_id)
            .context("Clip absent.")?;
        let bounds = clip.source_start_sec..clip.resolved_source_end_sec();
        // Insertions reference a parent camera for animation only. Before
        // animation the hold itself had no webcam to restore.
        if clip.is_synth_speech() && cam.active_source.is_recorded() {
            *cam = AxcutCameraTrack::default();
        }
        let offset = c.offset_ms as f64 / 1000.;
        let voice_at = |at: f64| {
            let take = doc.audio_tracks.iter().find(|t| {
                openscreen_core::audio_live::is_narration(t)
                    && !t.muted
                    && t.clip_id.as_deref() == Some(&c.clip_id)
                    && t.source_start_sec.is_some_and(|a| a <= at)
                    && t.source_end_sec.is_some_and(|b| b > at)
            });
            Some(take.map_or(String::new(), |t| t.asset_id.clone()))
        };
        // Each voice answers for its own words, and for the pause that follows them.
        let mut frames = Vec::new();
        for shot in &c.frames {
            for (i, part) in shot.parts.iter().enumerate() {
                let start = if i == 0 { shot.at } else { part.at };
                let end = shot.parts.get(i + 1).map_or(shot.at + shot.duration, |next| next.at);
                frames.push((start, end, voice_at(offset + part.at + part.duration * 0.5)));
            }
        }
        let replacements = frames
            .iter()
            .enumerate()
            .map(|(i, (start, end, voice))| {
                let mut span = offset + start..offset + end;
                // Where a presenter supplies the full clip, restore its adjacent
                // idle footage with the corresponding speech, never as an orphan.
                if c.full_presenter {
                    span.start = if i == 0 {
                        bounds.start
                    } else {
                        offset + (frames[i - 1].1 + start) * 0.5
                    };
                    span.end = frames.get(i + 1).map_or(bounds.end, |next| offset + (end + next.0) * 0.5);
                }
                openscreen_core::camera::CameraPassage {
                    span,
                    path: path.clone(),
                    offset_ms: c.offset_ms,
                    voice: voice.clone(),
                }
            })
            .collect();
        cam.apply_camera_passages(bounds, replacements, c.width, c.height);
        if let Some(tr) = doc.transcripts.iter_mut().find(|t| t.asset_id == id) {
            for w in &mut tr.words {
                let t = (w.start_sec + w.end_sec) * 0.5 - offset;
                if w.camera_requested == Some(true)
                    && c.frames
                        .iter()
                        .any(|f| t >= f.at - EPS && t < f.at + f.duration)
                {
                    w.camera_requested = None;
                }
            }
            if doc.transcript.as_ref().is_some_and(|t| t.asset_id == id) {
                doc.transcript = Some(tr.clone());
            }
        }
        if let Some(meta) = doc
            .timeline
            .clips
            .iter_mut()
            .find(|v| v.id == c.clip_id)
            .and_then(|v| v.inserted_speech.as_mut())
        {
            meta.webcam_mode = InsertedWebcamMode::AnimatePip;
            meta.animated_webcam_path = Some(path);
        }
    }
    for c in &plan.cameras {
        hide_long_pauses(&mut doc, &c.clip_id)?;
    }
    if plan.needs_clone() && plan.reference.is_none() && !plan.speaker.from_profile && !plan.speaker.id.is_empty() {
        let editor = doc
            .legacy_editor
            .get_or_insert_with(|| serde_json::json!({}));
        if let Some(editor) = editor.as_object_mut() {
            editor.insert(
                "narrationSpeaker".into(),
                serde_json::json!({
                    "key": plan.speaker.key, "id": plan.speaker.id,
                }),
            );
        }
    }
    openscreen_core::document::validate_document(&doc)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_around_a_short_pause_are_one_lip_sync() {
        let voice = |at: f64, duration: f64| Part { at, duration, sound: Sound { path: "v.wav".into(), offset: 0. } };
        let shots = |parts, pauses: &[(f64, f64)]| -> Vec<(f64, f64, usize)> {
            group(parts, pauses).iter().map(|s| (s.at, s.at + s.duration, s.parts.len())).collect()
        };
        let three = || vec![voice(1., 2.), voice(5., 1.), voice(12., 1.)];
        // Without a pause to keep, each voice stays on its own.
        assert_eq!(shots(three(), &[]), [(1., 3., 1), (5., 6., 1), (12., 13., 1)]);
        // The short one joins its neighbours. The long one, 6 to 12, is not in the list.
        assert_eq!(shots(three(), &[(3., 5.)]), [(1., 6., 2), (12., 13., 1)]);
        // The ends of the clip go with the voice next to them.
        assert_eq!(shots(three(), &[(0., 1.), (3., 5.), (13., 14.)]), [(0., 6., 2), (12., 14., 1)]);
        // A pause before footage that keeps its own camera.
        assert_eq!(shots(vec![voice(1., 2.)], &[(3., 5.)]), [(1., 5., 1)]);
        assert!(group(vec![voice(1., 2.)], &[])[0].lone());
        assert!(!group(vec![voice(1., 2.)], &[(3., 5.)])[0].lone());
    }
}
