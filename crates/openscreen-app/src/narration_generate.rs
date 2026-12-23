//! Execute a reviewed narration plan without a GUI. Access to a provider is explicit.
//! The plan bounds all chargeable calls even if a cached file disappears during execution.
use crate::{
    avatar_store,
    narration_media::{self as media, Camera, Plan, Shot, Voice},
    settings_store::{self as settings, FalProgress},
};
use anyhow::{bail, ensure, Context, Result};
use openscreen_core::{secrets::SecretString, store::next_unique_id};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Prepare,
    Voice,
    Sync,
    Assemble,
}

impl Stage {
    pub fn label(self, fr: bool) -> &'static str {
        match (self, fr) {
            (Self::Prepare, true) => "Préparation",
            (Self::Prepare, false) => "Prepare",
            (Self::Voice, true) => "Voix",
            (Self::Voice, false) => "Voice",
            (Self::Sync, _) => "Lip-sync",
            (Self::Assemble, true) => "Montage",
            (Self::Assemble, false) => "Assemble",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Task {
    Check,
    Clone,
    Speech,
    CachedVoice,
    Sync,
    Compose,
    Apply,
}

impl Task {
    pub fn stage(self) -> Stage {
        match self {
            Self::Check => Stage::Prepare,
            Self::Clone | Self::Speech | Self::CachedVoice => Stage::Voice,
            Self::Sync => Stage::Sync,
            Self::Compose | Self::Apply => Stage::Assemble,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Update {
    Task(Task, usize, usize),
    Remote(FalProgress),
    Cancel,
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "Génération annulée.");
    Ok(())
}

fn temporary(dir: &Path, extension: &str) -> PathBuf {
    dir.join(next_unique_id("partial"))
        .with_extension(extension)
}

// Publish only complete media. A second window can legitimately finish the
// same job first, so an existing immutable file can just be reused.
fn publish(source: &Path, target: &Path) -> Result<()> {
    ensure!(media::ready(source), "Le média obtenu est vide.");
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(_) if media::ready(target) => {
            let _ = fs::remove_file(source);
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        // All scratch files were created under this one unique job directory.
        // Never follow any nested directories or remove arbitrary paths.
        if let Ok(files) = fs::read_dir(&self.0) {
            for entry in files.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn ffmpeg(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd.args(["-nostdin", "-y", "-hide_banner", "-loglevel", "error"]);
    cmd
}

fn render(cmd: &mut Command, out: &Path) -> Result<()> {
    let result = cmd
        .arg(out)
        .output()
        .context("Impossible de lancer FFmpeg.")?;
    ensure!(
        result.status.success() && media::ready(out),
        "Conversion locale impossible. {}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(())
}

fn fit_voice(exe: &Path, dir: &Path, voice: &Voice) -> Result<()> {
    let mut source = voice.raw.clone();
    let mut bytes = fs::read(&source)?;
    // The provider's MP3 is kept when its first conversion failed.
    if settings::measure_wav_duration_sec(&bytes).is_none() {
        source = temporary(dir, "wav");
        render(
            ffmpeg(exe).arg("-i").arg(&voice.raw).args([
                "-vn",
                "-ac",
                "1",
                "-ar",
                "48000",
                "-c:a",
                "pcm_s16le",
            ]),
            &source,
        )?;
        bytes = fs::read(&source)?;
    }
    let total = settings::measure_wav_duration_sec(&bytes).context("WAV de synthèse invalide.")?;
    let (from, until) = speech_bounds(&bytes, total);
    let natural = until - from;
    let duration = voice.request.end - voice.request.start;
    ensure!(
        natural.is_finite() && natural > 0. && duration.is_finite() && duration > 0.,
        "Durée de narration invalide."
    );
    // Only the spoken part has to fit. The voice model starts with about 0.4 s
    // of silence, which made a single replaced word play twice too fast.
    // Keep pitch stable. A short take gets a little silence, a longer one is
    // accelerated locally. atempo above 2 drops samples, so use several passes.
    let mut speed = natural / duration;
    let mut filter = format!("atrim={from:.6}:{until:.6},asetpts=PTS-STARTPTS,");
    while speed > 2. {
        filter.push_str("atempo=2,");
        speed /= 2.;
    }
    if speed > 1. {
        filter.push_str(&format!("atempo={speed:.8},"));
    }
    filter.push_str(&format!("apad,atrim=duration={duration:.6}"));
    let out = temporary(dir, "wav");
    render(
        ffmpeg(exe).arg("-i").arg(&source).args([
            "-vn",
            "-af",
            &filter,
            "-ac",
            "1",
            "-ar",
            "48000",
            "-c:a",
            "pcm_s16le",
        ]),
        &out,
    )?;
    ensure!(
        audible_pcm(&fs::read(&out)?),
        "La voix générée est silencieuse."
    );
    publish(&out, &voice.fitted)
}

/// Start and end of the voice in a PCM16 WAV. The threshold follows the
/// loudest moment of the take, and a small margin keeps soft consonants.
fn speech_bounds(wav: &[u8], total: f64) -> (f64, f64) {
    const WINDOW: f64 = 0.01;
    let samples = pcm(wav).as_chunks::<2>().0;
    let size = (samples.len() as f64 * WINDOW / total).round().max(1.) as usize;
    let levels: Vec<f64> = samples
        .chunks(size)
        .map(|w| {
            let sum: f64 = w
                .iter()
                .map(|s| f64::from(i16::from_le_bytes(*s)).powi(2))
                .sum();
            (sum / w.len() as f64).sqrt()
        })
        .collect();
    // 28 dB below the peak sits between the quiet end of a word and the
    // background of the silences measured in real takes.
    let threshold = levels.iter().copied().fold(0., f64::max) * 0.04;
    let voiced = |level: &f64| *level > threshold;
    let (Some(first), Some(last)) = (
        levels.iter().position(voiced),
        levels.iter().rposition(voiced),
    ) else {
        return (0., total);
    };
    (
        (first as f64 * WINDOW - 0.04).max(0.),
        ((last + 1) as f64 * WINDOW + 0.08).min(total),
    )
}

fn pcm(wav: &[u8]) -> &[u8] {
    let start = wav
        .windows(4)
        .position(|v| v == b"data")
        .map_or(wav.len(), |i| i + 8);
    wav.get(start..).unwrap_or_default()
}

// All upstream calls use FFmpeg PCM16 mono. Check the actual samples too:
// a microphone may have produced a structurally valid but silent file.
fn audible_pcm(bytes: &[u8]) -> bool {
    pcm(bytes)
        .as_chunks::<2>()
        .0
        .iter()
        .any(|sample| i16::from_le_bytes(*sample).unsigned_abs() > 32)
}

fn prepare_sound(exe: &Path, dir: &Path, shot: &Shot) -> Result<PathBuf> {
    let out = temporary(dir, "wav");
    render(
        ffmpeg(exe)
            .args(["-ss", &format!("{:.6}", shot.sound.offset), "-i"])
            .arg(&shot.sound.path)
            .args([
                "-t",
                &format!("{:.6}", shot.duration),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "48000",
                "-c:a",
                "pcm_s16le",
            ]),
        &out,
    )
    .context("Aucune voix disponible pour la caméra.")?;
    let bytes = fs::read(&out)?;
    let duration = settings::measure_wav_duration_sec(&bytes).unwrap_or_default();
    ensure!(
        audible_pcm(&bytes) && duration + 0.02 >= shot.duration,
        "Le passage est silencieux ou incomplet. Sélectionne une voix avant de générer la caméra."
    );
    Ok(out)
}

fn prepare_speaker(
    config: &Path,
    dir: &Path,
    plan: &mut Plan,
    api_key: &str,
    cancel: &AtomicBool,
    remote: &mut dyn FnMut(settings::FalProgress),
) -> Result<()> {
    if !plan.needs_clone() {
        return Ok(());
    }
    let speaker = &mut plan.speaker;
    let source = speaker
        .sample
        .as_deref()
        .context("Échantillon de voix manquant.")?;
    let wav = temporary(dir, "wav");
    settings::extract_voice_clone_sample_wav(source, &wav, 0., 35.).context(media::Setup::Voice)?;
    ensure!(audible_pcm(&fs::read(&wav)?), media::Setup::Voice);
    check(cancel)?;
    speaker.id = settings::fal_clone_voice_with_progress(
        api_key,
        &plan.voice_model,
        &wav,
        (!speaker.sample_text.trim().is_empty()).then_some(&speaker.sample_text),
        cancel,
        remote,
    )?;
    if speaker.from_profile && plan.reference.is_none() {
        let mut profile = avatar_store::load_avatar_profile(config);
        let path = profile.voice_sample_path.as_deref().map(Path::new);
        ensure!(path == Some(source), "Le profil Avatar a changé.");
        profile.set_cached_voice_clone(&plan.voice_model, speaker.id.clone());
        avatar_store::save_avatar_profile(config, &profile)?;
    }
    Ok(())
}

struct WorkDirs<'a> {
    config: &'a Path,
    exe: &'a Path,
    dir: &'a Path,
}

fn voice_job(
    paths: &WorkDirs<'_>,
    plan: &Plan,
    voice: &Voice,
    approved_api_key: Option<&str>,
    cancel: &AtomicBool,
    remote: &mut dyn FnMut(settings::FalProgress),
) -> Result<()> {
    if media::ready(&voice.fitted) {
        return Ok(());
    }
    if !media::ready(&voice.raw) {
        let api_key = approved_api_key.context("Le cache voix a changé. Vérifie le bilan.")?;
        check(cancel)?;
        let speech = settings::synthesize_tts_take_with_progress(
            paths.config,
            "fal",
            &plan.speaker.id,
            voice.request.text.trim(),
            api_key,
            Some(&plan.voice_model),
            Some(&plan.language),
            cancel,
            remote,
        )?;
        // The provider adapter can fall back to the original MP3 when
        // transcoding fails. Always keep that paid response for a local retry.
        publish(&speech.file_path, &voice.raw)?;
    }
    fit_voice(paths.exe, paths.dir, voice)
}

// Outside a retake the original webcam continues playing. In an inserted
// clip or without a webcam the existing idle loop fills the pauses for free.
fn compose_camera(exe: &Path, dir: &Path, cam: &Camera) -> Result<()> {
    let mut cues = Vec::new();
    let original = |at: f64, end: f64| -> Result<Option<(f64, f64, PathBuf)>> {
        if !cam.recorded || end - at < 0.02 {
            return Ok(None);
        }
        let out = temporary(dir, "mp4");
        let len = end - at;
        render(
            ffmpeg(exe)
                .args(["-ss", &format!("{at:.6}"), "-i"])
                .arg(&cam.reference)
                .args([
                    "-t",
                    &format!("{len:.6}"),
                    "-an",
                    "-c:v",
                    "mpeg4",
                    "-q:v",
                    "2",
                    "-pix_fmt",
                    "yuv420p",
                    "-g",
                    "12",
                ]),
            &out,
        )?;
        Ok(Some((at, len, out)))
    };
    let mut cursor = 0.;
    for frame in &cam.frames {
        cues.extend(original(cursor, frame.at)?);
        cues.push((frame.at, frame.duration, frame.file.clone()));
        cursor = frame.at + frame.duration;
    }
    cues.extend(original(cursor, cam.duration)?);
    let out = temporary(dir, "mp4");
    avatar_store::compose_multi_cue_avatar_video(&cues, cam.idle.as_deref(), cam.duration, &out)?;
    publish(&out, &cam.output)
}

pub fn run(
    config: &Path,
    mut plan: Plan,
    cancel: &AtomicBool,
    report: impl Fn(Update),
    approved_key: Option<&SecretString>,
) -> Result<Plan> {
    check(cancel)?;
    let progress = |task, done, total| report(Update::Task(task, done, total));
    let mut remote = |msg| report(Update::Remote(msg));
    let api_key = if plan.needs_key() {
        approved_key
            .filter(|s| !s.is_empty())
            .context(media::Setup::Key)?
            .expose()
    } else {
        ""
    };
    let exe = settings::find_ffmpeg_binary().context("FFmpeg est introuvable.")?;
    fs::create_dir_all(&plan.dir)?;
    let working = plan.dir.join(next_unique_id("job"));
    fs::create_dir(&working)?;
    let scratch = Scratch(working);
    let dir = &scratch.0;
    // Preflight every input before spending anything. Camera-only jobs
    // extract the exact source interval, including microphone offsets.
    let mut sounds = HashMap::new();
    for cam in &plan.cameras {
        if media::ready(&cam.output) {
            continue;
        }
        ensure!(cam.reference.is_file(), media::Setup::Video);
        for shot in &cam.frames {
            check(cancel)?;
            if media::ready(&shot.file) {
                continue;
            }
            ensure!(
                plan.allows_camera(&shot.file),
                "Le cache caméra a changé. Vérifie le bilan."
            );
            let probe = ffmpeg(&exe)
                .args([
                    "-ss",
                    &format!("{:.6}", (shot.reference_sec - 0.04).max(0.)),
                    "-i",
                ])
                .arg(&cam.reference)
                .args([
                    "-frames:v",
                    "1",
                    "-s",
                    "2x2",
                    "-pix_fmt",
                    "gray",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()?;
            ensure!(
                probe.status.success() && !probe.stdout.is_empty(),
                media::Setup::Video
            );
            if !plan.voices.iter().any(|v| v.fitted == shot.sound.path) {
                sounds.insert(shot.file.clone(), prepare_sound(&exe, dir, shot)?);
            }
        }
    }
    if plan.needs_clone() {
        progress(Task::Clone, 0, 1);
        prepare_speaker(config, dir, &mut plan, api_key, cancel, &mut remote)?;
    }
    // Spend each confirmed request at most once, even if a duplicate's cache
    // entry is removed by another process in the middle of this batch.
    let mut charged = HashSet::new();
    for (i, voice) in plan.voices.iter().enumerate() {
        check(cancel)?;
        let cached = media::ready(&voice.fitted) || media::ready(&voice.raw);
        progress(
            if cached {
                Task::CachedVoice
            } else {
                Task::Speech
            },
            i,
            plan.voices.len(),
        );
        let approved = !media::ready(&voice.fitted)
            && plan.allows_voice(&voice.raw)
            && charged.insert(&voice.raw);
        voice_job(
            &WorkDirs {
                config,
                exe: &exe,
                dir,
            },
            &plan,
            voice,
            approved.then_some(api_key),
            cancel,
            &mut remote,
        )?;
    }
    let mut synced = 0;
    for cam in &plan.cameras {
        if media::ready(&cam.output) {
            continue;
        }
        for shot in &cam.frames {
            check(cancel)?;
            if media::ready(&shot.file) {
                continue;
            }
            ensure!(
                plan.allows_camera(&shot.file) && charged.insert(&shot.file),
                "Le cache caméra a changé. Vérifie le bilan."
            );
            progress(Task::Sync, synced, plan.pending_camera_count());
            let wav = match sounds.get(&shot.file) {
                Some(audio) => audio,
                None => {
                    ensure!(
                        audible_pcm(&fs::read(&shot.sound.path)?),
                        "Aucune voix audible pour la synchronisation labiale."
                    );
                    &shot.sound.path
                }
            };
            ensure!(media::ready(wav), "Fichier de voix introuvable.");
            // Only the video-to-video lip-sync route is selectable here.
            let out = settings::generate_webcam_continuity_clip_with_progress(
                config,
                "fal",
                api_key,
                "",
                &cam.reference,
                shot.reference_sec,
                Some(wav),
                shot.duration,
                cam.width,
                cam.height,
                25.,
                Some(plan.video_model),
                Some(plan.resolution),
                Some(&plan.sync_mode),
                cancel,
                if cam.recorded {
                    settings::WebcamReference::FilmedPassage
                } else {
                    settings::WebcamReference::Presenter
                },
                &mut remote,
            )?;
            match out {
                settings::ContinuityVideoOutcome::Ready {
                    webcam_mp4_path, ..
                } => {
                    publish(&webcam_mp4_path, &shot.file)?;
                    synced += 1;
                }
                settings::ContinuityVideoOutcome::FallbackToHideWebcam { reason } => {
                    bail!("Synchronisation labiale interrompue. {reason}");
                }
            }
        }
    }
    let pending: Vec<_> = plan
        .cameras
        .iter()
        .filter(|cam| !media::ready(&cam.output))
        .collect();
    for (i, cam) in pending.iter().enumerate() {
        check(cancel)?;
        if media::ready(&cam.output) {
            continue;
        }
        progress(Task::Compose, i, pending.len());
        compose_camera(&exe, dir, cam)?;
    }
    check(cancel)?;
    progress(Task::Apply, 0, 1);
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use media::{Inputs, Sound};
    use openscreen_core::{
        document::{migrate_v2_project_to_axcut_document, AxcutDocument},
        narration::Request,
    };

    fn scratch() -> Scratch {
        let dir = std::env::temp_dir().join(next_unique_id("test-narration-worker"));
        fs::create_dir(&dir).unwrap();
        Scratch(dir)
    }

    #[test]
    fn narration_media_cancel_and_retry_stay_within_the_confirmed_cache() -> Result<()> {
        let Some(exe) = settings::find_ffmpeg_binary() else {
            eprintln!("FFmpeg is unavailable, skipping cached worker integration");
            return Ok(());
        };
        let dir = scratch();
        let mut doc = migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"screen.mp4"}"#,
            "test",
            "Narration",
            "2026-01-01T00:00:00Z",
        )?;
        doc.timeline.clips[0].timeline_end_sec = 2.;
        doc.timeline.clips[0].source_end_sec = Some(2.);
        doc.assets[0].duration_sec = Some(2.);
        let profile = avatar_store::AvatarProfile::default();
        let state = Inputs {
            doc: &doc,
            settings_dir: &dir.0,
            avatar_profile: &profile,
            audio: settings::NativeTtsAudioConfig {
                fal_voice_model: "elevenlabs-v4-turbo".into(),
                ..Default::default()
            },
        };
        let build = || {
            media::make_plan(
                &state,
                vec![Request {
                    clip_id: "clip_1".into(),
                    start: 0.,
                    end: 1.5,
                    text: "Bonjour".into(),
                    voice: true,
                    camera: false,
                    has_voice: false,
                    missing_camera: false,
                    missing_voice: false,
                }],
            )
        };
        let initial = build()?;
        let raw = &initial.voices[0].raw;
        let fitted = &initial.voices[0].fitted;
        fs::create_dir_all(&initial.dir)?;
        let cache = Scratch(initial.dir.clone());
        let tone = dir.0.join("sample.wav");
        render(
            ffmpeg(&exe).args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"]),
            &tone,
        )?;
        let updates = std::cell::RefCell::new(Vec::new());
        let attempt = |cancelled: bool, remove_before_render: bool| -> Result<AxcutDocument> {
            fs::copy(&tone, raw)?;
            let plan = build()?;
            assert!(
                !plan.needs_key(),
                "The worker must never contact a service here"
            );
            if remove_before_render {
                fs::remove_file(raw)?;
            }
            let ready = run(
                &dir.0,
                plan,
                &AtomicBool::new(cancelled),
                |u| updates.borrow_mut().push(u),
                None,
            )?;
            media::apply(doc.clone(), &ready)
        };
        assert!(attempt(true, false).is_err());
        assert!(!fitted.exists());
        let error = attempt(false, true).unwrap_err();
        assert!(error.to_string().contains("cache voix"));
        assert!(!fitted.exists());
        let result = attempt(false, false)?;
        let updates = updates.into_inner();
        assert!(updates.contains(&Update::Task(Task::CachedVoice, 0, 1)));
        assert_eq!(updates.last(), Some(&Update::Task(Task::Apply, 0, 1)));
        assert!(!updates.iter().any(|u| matches!(u, Update::Remote(_))));
        assert!(fitted.is_file());
        assert_eq!(doc.audio_tracks.len() + 1, result.audio_tracks.len());
        assert_eq!(doc.timeline.clips, result.timeline.clips);
        drop(cache);
        fs::remove_dir(dir.0.join("tts_cache"))?;
        Ok(())
    }

    #[test]
    fn narration_media_fits_wav_to_footage_and_rejects_silent_camera_audio() -> Result<()> {
        let Some(exe) = settings::find_ffmpeg_binary() else {
            eprintln!("FFmpeg is unavailable, skipping local audio integration");
            return Ok(());
        };
        let dir = scratch();
        let raw = dir.0.join("tone.wav");
        render(
            ffmpeg(&exe).args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"]),
            &raw,
        )?;
        for duration in [0.4, 1.5] {
            let voice = Voice {
                raw: raw.clone(),
                fitted: dir.0.join(format!("voice-{duration}.wav")),
                request: Request {
                    clip_id: "clip".into(),
                    start: 0.,
                    end: duration,
                    text: "Bonjour".into(),
                    voice: true,
                    camera: false,
                    has_voice: false,
                    missing_camera: false,
                    missing_voice: false,
                },
            };
            fit_voice(&exe, &dir.0, &voice)?;
            let actual = settings::measure_wav_duration_sec(&fs::read(&voice.fitted)?).unwrap();
            assert!((actual - duration).abs() < 0.001);
            let mut shot = Shot {
                at: 0.,
                duration: 0.2,
                reference_sec: 0.,
                sound: Sound {
                    path: voice.fitted,
                    offset: 0.05,
                },
                file: dir.0.join("unused.mp4"),
            };
            assert!(prepare_sound(&exe, &dir.0, &shot).is_ok());
            shot.sound.offset = 1.2;
            assert!(prepare_sound(&exe, &dir.0, &shot).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_replaced_word_is_not_accelerated_by_the_silence_around_it() -> Result<()> {
        let Some(exe) = settings::find_ffmpeg_binary() else {
            eprintln!("FFmpeg is unavailable, skipping local audio integration");
            return Ok(());
        };
        let dir = scratch();
        let raw = dir.0.join("word.wav");
        // One second of near silence, a 0.4 s word, then half a second of silence.
        render(
            ffmpeg(&exe).args([
                "-f",
                "lavfi",
                "-i",
                "aevalsrc='if(between(t,1,1.4),0.3*sin(2*PI*440*t),0.0005*sin(2*PI*90*t))':d=1.9:s=48000",
                "-ac",
                "1",
                "-c:a",
                "pcm_s16le",
            ]),
            &raw,
        )?;
        let (from, until) = speech_bounds(&fs::read(&raw)?, 1.9);
        assert!((from - 0.96).abs() < 0.02 && (until - 1.48).abs() < 0.02);
        let voice = Voice {
            raw,
            fitted: dir.0.join("fitted.wav"),
            request: Request {
                clip_id: "clip".into(),
                start: 0.,
                end: 0.6,
                text: "Bonjour".into(),
                voice: true,
                camera: false,
                has_voice: false,
                missing_camera: false,
                missing_voice: false,
            },
        };
        fit_voice(&exe, &dir.0, &voice)?;
        let fitted = fs::read(&voice.fitted)?;
        let loud = |range: std::ops::Range<usize>| {
            pcm(&fitted).as_chunks::<2>().0[range]
                .iter()
                .any(|s| i16::from_le_bytes(*s).unsigned_abs() > 1000)
        };
        // It keeps its natural 0.4 s from the start of the passage. The whole
        // take used to be squeezed into it, leaving 0.13 s for the word.
        assert_eq!(pcm(&fitted).len() / 2, 28_800);
        assert!(loud(2_400..4_800) && loud(18_000..20_000) && !loud(24_000..28_800));
        Ok(())
    }

    #[test]
    fn narration_media_local_camera_replacement_keeps_unedited_footage() -> Result<()> {
        let Some(exe) = settings::find_ffmpeg_binary() else {
            eprintln!("FFmpeg is unavailable, skipping local camera integration");
            return Ok(());
        };
        let dir = scratch();
        let solid = |color: &str| -> Result<PathBuf> {
            let out = dir.0.join(format!("{color}.mp4"));
            render(
                ffmpeg(&exe).args([
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=128x72:duration=2:rate=25"),
                    "-c:v",
                    "mpeg4",
                ]),
                &out,
            )?;
            Ok(out)
        };
        let camera = Camera {
            clip_id: "copy".into(),
            reference: solid("red")?,
            timeline_reference: None,
            recorded: true,
            full_presenter: false,
            idle: None,
            width: 128,
            height: 72,
            offset_ms: 0,
            duration: 2.,
            frames: vec![Shot {
                at: 0.6,
                duration: 0.8,
                reference_sec: 0.,
                sound: Sound {
                    path: dir.0.join("unused.wav"),
                    offset: 0.,
                },
                file: solid("blue")?,
            }],
            output: dir.0.join("out.mp4"),
        };
        compose_camera(&exe, &dir.0, &camera)?;
        let result = ffmpeg(&exe)
            .arg("-i")
            .arg(&camera.output)
            .args(["-s", "2x2", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
            .output()?;
        assert!(result.status.success());
        let frames = result.stdout.as_chunks::<12>().0;
        assert_eq!(frames.len(), 50);
        assert!(frames[5][0] > 200 && frames[25][2] > 200 && frames[45][0] > 200);
        Ok(())
    }
}
