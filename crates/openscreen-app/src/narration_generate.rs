//! Execute a reviewed narration plan without a GUI. Access to a provider is explicit.
//! The plan bounds all chargeable calls even if a cached file disappears during execution.
use crate::{
    avatar_store,
    narration_media::{self as media, Camera, Part, Plan, Shot, Voice},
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
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Mutex,
    },
    time::Duration,
};

/// Passages sent to the provider at the same time. fal.ai queues whatever
/// exceeds the account's own limit. The bound keeps the last request well
/// inside the queue deadline and limits simultaneous local conversions.
const PARALLEL_PASSAGES: usize = 6;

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

fn prepare_sound(exe: &Path, dir: &Path, part: &Part) -> Result<PathBuf> {
    let out = temporary(dir, "wav");
    render(
        ffmpeg(exe)
            .args(["-ss", &format!("{:.6}", part.sound.offset), "-i"])
            .arg(&part.sound.path)
            .args([
                "-t",
                &format!("{:.6}", part.duration),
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
        audible_pcm(&bytes) && duration + 0.02 >= part.duration,
        "Le passage est silencieux ou incomplet. Sélectionne une voix avant de générer la caméra."
    );
    Ok(out)
}

/// The voices of a passage at their own time, with silence in between.
fn join_sounds(exe: &Path, dir: &Path, shot: &Shot, sounds: &[&Path]) -> Result<PathBuf> {
    let out = temporary(dir, "wav");
    let mut cmd = ffmpeg(exe);
    // The silence lasts the whole passage, and the voices are laid over it.
    cmd.args(["-f", "lavfi", "-t", &format!("{:.6}", shot.duration), "-i", "anullsrc=r=48000:cl=mono"]);
    let mut filter = String::new();
    for (i, (part, path)) in (1..).zip(shot.parts.iter().zip(sounds)) {
        cmd.arg("-i").arg(path);
        filter.push_str(&format!(
            "[{i}:a]aformat=sample_rates=48000:channel_layouts=mono,atrim=0:{:.6},adelay={}[a{i}];",
            part.duration,
            ((part.at - shot.at) * 1000.).round().max(0.)
        ));
    }
    let inputs: String = (1..=sounds.len()).map(|i| format!("[a{i}]")).collect();
    filter.push_str(&format!(
        "[0:a]{inputs}amix=inputs={}:duration=first:normalize=0[out]",
        sounds.len() + 1
    ));
    render(cmd.args(["-filter_complex", &filter, "-map", "[out]", "-c:a", "pcm_s16le"]), &out)?;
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

/// Recorded footage between the replaced passages of a camera.
fn original_spans(cam: &Camera) -> Vec<(f64, f64)> {
    if !cam.recorded {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut cursor = 0.;
    for frame in &cam.frames {
        spans.push((cursor, frame.at));
        cursor = frame.at + frame.duration;
    }
    spans.push((cursor, cam.duration));
    spans.retain(|(at, end)| end - at >= 0.02);
    spans
}

fn original_command(exe: &Path, cam: &Camera, at: f64, end: f64) -> Command {
    let mut cmd = ffmpeg(exe);
    cmd.args(["-ss", &format!("{at:.6}"), "-i"])
        .arg(&cam.reference)
        .args([
            "-t",
            &format!("{:.6}", end - at),
            "-an",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "12",
        ]);
    cmd
}

/// Extract the untouched footage while fal.ai works. Best effort: assembly
/// extracts whatever is missing and reports the actual error. The process is
/// stopped on request so cancelling never waits for a long conversion.
fn prefetch_originals(
    exe: &Path,
    dir: &Path,
    cameras: &[&Camera],
    stop: &dyn Fn() -> bool,
) -> HashMap<(usize, usize), PathBuf> {
    let mut found = HashMap::new();
    for (c, cam) in cameras.iter().enumerate() {
        for (i, (at, end)) in original_spans(cam).into_iter().enumerate() {
            if stop() {
                return found;
            }
            let out = temporary(dir, "mp4");
            let Ok(mut child) = original_command(exe, cam, at, end)
                .arg(&out)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return found;
            };
            let status = loop {
                match child.try_wait() {
                    Ok(None) if !stop() => std::thread::sleep(Duration::from_millis(50)),
                    Ok(Some(status)) => break Some(status),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                }
            };
            if status.is_some_and(|s| s.success()) && media::ready(&out) {
                found.insert((c, i), out);
            }
        }
    }
    found
}

// Outside a retake the original webcam continues playing. In an inserted
// clip or without a webcam the existing idle loop fills the pauses for free.
fn compose_camera(
    exe: &Path,
    dir: &Path,
    cam: &Camera,
    mut prefetched: impl FnMut(usize) -> Option<PathBuf>,
) -> Result<()> {
    let mut cues = Vec::new();
    for (i, (at, end)) in original_spans(cam).into_iter().enumerate() {
        let out = match prefetched(i) {
            Some(ready) => ready,
            None => {
                let out = temporary(dir, "mp4");
                render(&mut original_command(exe, cam, at, end), &out)?;
                out
            }
        };
        cues.push((at, end - at, out));
    }
    cues.extend(
        cam.frames
            .iter()
            .map(|f| (f.at, f.duration, f.file.clone())),
    );
    cues.sort_by(|a, b| a.0.total_cmp(&b.0));
    let out = temporary(dir, "mp4");
    avatar_store::compose_multi_cue_avatar_video(&cues, cam.idle.as_deref(), cam.duration, &out)?;
    publish(&out, &cam.output)
}

/// One chain of dependent requests. Everything that could reuse the same
/// paid file stays in a single unit, so it is never requested twice.
#[derive(Default)]
struct Passage<'a> {
    voices: Vec<&'a Voice>,
    shots: Vec<(&'a Camera, &'a Shot)>,
}

fn passages(plan: &Plan) -> Vec<Passage<'_>> {
    let mut all: Vec<Passage<'_>> = Vec::new();
    for voice in &plan.voices {
        let same = |p: &&mut Passage<'_>| p.voices.iter().any(|v| v.raw == voice.raw);
        match all.iter_mut().find(same) {
            Some(p) => p.voices.push(voice),
            None => all.push(Passage {
                voices: vec![voice],
                shots: Vec::new(),
            }),
        }
    }
    for cam in plan.cameras.iter().filter(|c| !media::ready(&c.output)) {
        for shot in &cam.frames {
            let same = |p: &mut Passage<'_>| {
                p.voices.iter().any(|v| shot.parts.iter().any(|part| v.fitted == part.sound.path))
                    || p.shots.iter().any(|(_, s)| s.file == shot.file)
            };
            // A passage waits for every voice it says, so their chains become one.
            let mut chain = Passage::default();
            let place = all.iter_mut().position(same).unwrap_or(all.len());
            for p in all.extract_if(.., same) {
                chain.voices.extend(p.voices);
                chain.shots.extend(p.shots);
            }
            chain.shots.push((cam, shot));
            all.insert(place, chain);
        }
    }
    all
}

/// Run every job on a few threads. The first failure prevents further jobs
/// from starting. Those already sent finish, because their paid result stays
/// useful in the cache.
fn run_parallel<T: Sync>(
    jobs: &[T],
    workers: usize,
    work: impl Fn(&T) -> Result<()> + Sync,
) -> Result<()> {
    let next = AtomicUsize::new(0);
    let failure = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(jobs.len()) {
            scope.spawn(|| {
                while failure.lock().unwrap().is_none() {
                    let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    if let Err(e) = work(job) {
                        failure.lock().unwrap().get_or_insert(e);
                    }
                }
            });
        }
    });
    failure.into_inner().unwrap().map_or(Ok(()), Err)
}

enum Signal {
    Remote(Stage, usize, FalProgress),
    Voice(usize),
    Sync(usize),
}

/// Merge the events of simultaneous requests into the single line of progress
/// the panels show: speech until it is complete, then lip-sync.
struct Merged {
    voice_task: Task,
    voices: (usize, usize),
    syncs: (usize, usize),
    active: HashMap<(usize, bool), FalProgress>,
}

impl Merged {
    fn stage(&self) -> Option<Stage> {
        if self.voices.0 < self.voices.1 {
            Some(Stage::Voice)
        } else {
            (self.syncs.0 < self.syncs.1).then_some(Stage::Sync)
        }
    }

    fn task(&self) -> Option<Update> {
        Some(match self.stage()? {
            Stage::Voice => Update::Task(self.voice_task, self.voices.0, self.voices.1),
            _ => Update::Task(Task::Sync, self.syncs.0, self.syncs.1),
        })
    }

    /// The most advanced request of the visible stage.
    fn remote(&self) -> Option<Update> {
        let sync = self.stage()? == Stage::Sync;
        let rank = |p: &FalProgress| match p {
            FalProgress::Processing => (4, 0),
            FalProgress::Queued(n) => (3, u64::MAX - n.unwrap_or(u64::MAX)),
            FalProgress::Waiting => (2, 0),
            FalProgress::Submitting => (1, 0),
            _ => (0, 0),
        };
        self.active
            .iter()
            .filter(|((_, s), _)| *s == sync)
            .map(|(_, p)| *p)
            .max_by_key(rank)
            .map(Update::Remote)
    }

    fn receive(&mut self, signal: Signal) -> Vec<Update> {
        match signal {
            Signal::Remote(stage, job, event) => {
                self.active.insert((job, stage == Stage::Sync), event);
                self.remote().into_iter().collect()
            }
            Signal::Voice(job) => {
                self.voices.0 += 1;
                self.active.remove(&(job, false));
                self.task().into_iter().chain(self.remote()).collect()
            }
            Signal::Sync(job) => {
                self.syncs.0 += 1;
                self.active.remove(&(job, true));
                // Speech is still on screen. Its own count did not change.
                if self.stage() == Some(Stage::Voice) {
                    return Vec::new();
                }
                self.task().into_iter().chain(self.remote()).collect()
            }
        }
    }
}

struct Worker<'a> {
    paths: WorkDirs<'a>,
    plan: &'a Plan,
    api_key: &'a str,
    sounds: &'a HashMap<(PathBuf, usize), PathBuf>,
    cancel: &'a AtomicBool,
}

impl Worker<'_> {
    fn passage(&self, id: usize, job: &Passage<'_>, signals: &mpsc::Sender<Signal>) -> Result<()> {
        let send = |signal| {
            let _ = signals.send(signal);
        };
        // Spend each confirmed request at most once, even if a duplicate's cache
        // entry is removed by another process in the middle of this batch.
        let mut charged = HashSet::new();
        for voice in &job.voices {
            check(self.cancel)?;
            let approved = !media::ready(&voice.fitted)
                && self.plan.allows_voice(&voice.raw)
                && charged.insert(&voice.raw);
            voice_job(
                &self.paths,
                self.plan,
                voice,
                approved.then_some(self.api_key),
                self.cancel,
                &mut |event| send(Signal::Remote(Stage::Voice, id, event)),
            )?;
            send(Signal::Voice(id));
        }
        for (cam, shot) in &job.shots {
            check(self.cancel)?;
            if media::ready(&shot.file) {
                continue;
            }
            ensure!(
                self.plan.allows_camera(&shot.file) && charged.insert(&shot.file),
                "Le cache caméra a changé. Vérifie le bilan."
            );
            self.sync(cam, shot, &mut |event| {
                send(Signal::Remote(Stage::Sync, id, event))
            })?;
            send(Signal::Sync(id));
        }
        Ok(())
    }

    fn sync(&self, cam: &Camera, shot: &Shot, remote: &mut dyn FnMut(FalProgress)) -> Result<()> {
        let mut voices = Vec::new();
        for (i, part) in shot.parts.iter().enumerate() {
            voices.push(match self.sounds.get(&(shot.file.clone(), i)) {
                Some(audio) => audio.as_path(),
                None => {
                    ensure!(
                        audible_pcm(&fs::read(&part.sound.path)?),
                        "Aucune voix audible pour la synchronisation labiale."
                    );
                    &part.sound.path
                }
            });
        }
        let joined;
        let wav = if shot.lone() {
            voices[0]
        } else {
            joined = join_sounds(self.paths.exe, self.paths.dir, shot, &voices)?;
            &joined
        };
        ensure!(media::ready(wav), "Fichier de voix introuvable.");
        // Only the video-to-video lip-sync route is selectable here.
        let out = settings::generate_webcam_continuity_clip_with_progress(
            self.paths.config,
            "fal",
            self.api_key,
            "",
            &cam.reference,
            shot.reference_sec,
            Some(wav),
            shot.duration,
            cam.width,
            cam.height,
            25.,
            Some(self.plan.video_model),
            Some(self.plan.resolution),
            Some(&self.plan.sync_mode),
            self.cancel,
            if cam.recorded {
                settings::WebcamReference::FilmedPassage
            } else {
                settings::WebcamReference::Presenter
            },
            remote,
        )?;
        match out {
            settings::ContinuityVideoOutcome::Ready {
                webcam_mp4_path, ..
            } => publish(&webcam_mp4_path, &shot.file),
            settings::ContinuityVideoOutcome::FallbackToHideWebcam { reason } => {
                bail!("Synchronisation labiale interrompue. {reason}")
            }
        }
    }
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
            for (i, part) in shot.parts.iter().enumerate() {
                if !plan.voices.iter().any(|v| v.fitted == part.sound.path) {
                    sounds.insert((shot.file.clone(), i), prepare_sound(&exe, dir, part)?);
                }
            }
        }
    }
    if plan.needs_clone() {
        progress(Task::Clone, 0, 1);
        prepare_speaker(config, dir, &mut plan, api_key, cancel, &mut remote)?;
    }
    let mut plan = plan;
    let pending: Vec<_> = plan
        .cameras
        .iter()
        .filter(|cam| !media::ready(&cam.output))
        .collect();
    let jobs: Vec<_> = passages(&plan).into_iter().enumerate().collect();
    let mut merged = Merged {
        voice_task: if plan.pending_voice_count() == 0 {
            Task::CachedVoice
        } else {
            Task::Speech
        },
        voices: (0, plan.voices.len()),
        syncs: (0, plan.pending_camera_count()),
        active: HashMap::new(),
    };
    merged.task().into_iter().for_each(&report);
    let worker = Worker {
        paths: WorkDirs {
            config,
            exe: &exe,
            dir,
        },
        plan: &plan,
        api_key,
        sounds: &sounds,
        cancel,
    };
    let failed = AtomicBool::new(false);
    let stop = || cancel.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed);
    let originals = std::thread::scope(|scope| {
        let local = scope.spawn(|| prefetch_originals(&exe, dir, &pending, &stop));
        let (signals, events) = mpsc::channel();
        let (jobs, worker, failed) = (&jobs, &worker, &failed);
        let remote = scope.spawn(move || {
            // Each thread sends through this one channel. Dropping it at the
            // end closes the event loop below.
            let result = run_parallel(jobs, PARALLEL_PASSAGES, |(id, job)| {
                worker.passage(*id, job, &signals)
            });
            failed.store(result.is_err(), Ordering::Relaxed);
            result
        });
        for signal in events {
            merged.receive(signal).into_iter().for_each(&report);
        }
        let result = remote.join().expect("narration worker panicked");
        let originals = local.join().unwrap_or_default();
        result.map(|()| originals)
    })?;
    for (i, cam) in pending.iter().enumerate() {
        check(cancel)?;
        if media::ready(&cam.output) {
            continue;
        }
        progress(Task::Compose, i, pending.len());
        compose_camera(&exe, dir, cam, |span| originals.get(&(i, span)).cloned())?;
    }
    check(cancel)?;
    progress(Task::Apply, 0, 1);
    let sounds: Vec<_> = plan.voices.iter().map(|v| v.fitted.clone()).collect();
    for (voice, spoken) in plan.voices.iter_mut().zip(crate::local_stt::listen(config, &sounds, &plan.language, cancel)?) {
        voice.spoken = spoken;
    }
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
                spoken: None,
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
            let mut part = Part { at: 0., duration: 0.2, sound: Sound { path: voice.fitted, offset: 0.05 } };
            let sound = prepare_sound(&exe, &dir.0, &part)?;
            // Voice, pause and voice become one sound, each voice at its own time.
            let voice = |at| Part { at, duration: 0.2, sound: Sound { path: sound.clone(), offset: 0. } };
            let shot = Shot {
                at: 1.,
                duration: 1.5,
                reference_sec: 0.,
                parts: vec![voice(1.), voice(2.)],
                file: dir.0.join("unused.mp4"),
            };
            let joined = fs::read(join_sounds(&exe, &dir.0, &shot, &[&sound, &sound])?)?;
            let length = settings::measure_wav_duration_sec(&joined).unwrap();
            assert!((length - 1.5).abs() < 0.001, "{length}");
            let pcm = &joined[joined.len() - 1.5f64.mul_add(48_000., 0.) as usize * 2..];
            let loud = |from: f64, to: f64| {
                pcm[(from * 48_000.) as usize * 2..(to * 48_000.) as usize * 2].chunks_exact(2)
                    .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300)
            };
            assert_eq!([loud(0.02, 0.18), loud(0.25, 0.95), loud(1.02, 1.18), loud(1.25, 1.49)], [true, false, true, false]);
            part.sound.offset = 1.2;
            assert!(prepare_sound(&exe, &dir.0, &part).is_err());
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
            spoken: None,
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
                parts: Vec::new(),
                file: solid("blue")?,
            }],
            output: dir.0.join("out.mp4"),
        };
        compose_camera(&exe, &dir.0, &camera, |_| None)?;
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

    #[test]
    fn simultaneous_passages_never_share_a_paid_file_and_stop_after_a_failure() -> Result<()> {
        let dir = scratch();
        let mut doc = migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"screen.mp4"}"#,
            "test",
            "Narration",
            "2026-01-01T00:00:00Z",
        )?;
        doc.timeline.clips[0].timeline_end_sec = 10.;
        doc.timeline.clips[0].source_end_sec = Some(10.);
        doc.assets[0].duration_sec = Some(10.);
        let webcam = dir.0.join("webcam.mp4");
        fs::write(&webcam, [1; 64])?;
        let profile = avatar_store::AvatarProfile {
            video_sample_path: Some(webcam.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let state = Inputs {
            doc: &doc,
            settings_dir: &dir.0,
            avatar_profile: &profile,
            audio: settings::NativeTtsAudioConfig {
                fal_voice_model: "elevenlabs-v4-turbo".into(),
                ..Default::default()
            },
        };
        let request = |start: f64, text: &str, voice| Request {
            clip_id: "clip_1".into(),
            start,
            end: start + 1.,
            text: text.into(),
            voice,
            camera: true,
            has_voice: true,
            missing_camera: false,
            missing_voice: false,
        };
        let plan = media::make_plan(
            &state,
            vec![
                request(0., "Bonjour", true),
                request(2., "Merci", true),
                request(4., "Bonjour", true),
                request(6., "Original", false),
            ],
        )?;
        let jobs = passages(&plan);
        let sizes: Vec<_> = jobs
            .iter()
            .map(|p| (p.voices.len(), p.shots.len()))
            .collect();
        // The repeated sentence stays with its first occurrence, and every
        // lip-sync follows the voice it needs.
        assert_eq!(sizes, [(2, 2), (1, 1), (0, 1)]);

        // Both jobs must be running at once to get past the barrier.
        let barrier = std::sync::Barrier::new(2);
        let started = AtomicUsize::new(0);
        let error = run_parallel(&[0, 1, 2, 3], 2, |job| {
            started.fetch_add(1, Ordering::Relaxed);
            if *job < 2 {
                barrier.wait();
            }
            bail!("refused")
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "refused");
        assert!(started.load(Ordering::Relaxed) < 4);
        Ok(())
    }

    #[test]
    fn merged_progress_counts_finished_passages_and_shows_the_most_advanced_request() {
        let mut p = Merged {
            voice_task: Task::Speech,
            voices: (0, 2),
            syncs: (0, 2),
            active: HashMap::new(),
        };
        let queued = FalProgress::Queued(Some(4));
        assert_eq!(p.task(), Some(Update::Task(Task::Speech, 0, 2)));
        assert_eq!(
            p.receive(Signal::Voice(0)),
            [Update::Task(Task::Speech, 1, 2)]
        );
        // Lip-sync already started for the first passage. Speech stays visible.
        assert!(p
            .receive(Signal::Remote(Stage::Sync, 0, FalProgress::Processing))
            .is_empty());
        assert_eq!(
            p.receive(Signal::Remote(Stage::Voice, 1, queued)),
            [Update::Remote(queued)]
        );
        assert_eq!(
            p.receive(Signal::Voice(1)),
            [
                Update::Task(Task::Sync, 0, 2),
                Update::Remote(FalProgress::Processing)
            ]
        );
        assert_eq!(
            p.receive(Signal::Remote(Stage::Sync, 1, queued)),
            [Update::Remote(FalProgress::Processing)]
        );
        assert_eq!(
            p.receive(Signal::Sync(0)),
            [Update::Task(Task::Sync, 1, 2), Update::Remote(queued)]
        );
        assert!(p.receive(Signal::Sync(1)).is_empty());
    }
}
