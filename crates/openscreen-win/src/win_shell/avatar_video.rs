//! Encode the same camera frames as the guided preview. A slow encoder must
//! never block the window thread or accumulate ten seconds of BGRA in memory.
use crate::{
    avatar_store::AVATAR_CAPTURE_TARGET_SEC, camera_preview::LiveCameraFrame, settings_store,
};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
};

const FPS: u32 = 25;

pub(super) struct Sample(pub PathBuf);
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct Capture {
    frames: SyncSender<(u32, LiveCameraFrame)>,
    worker: JoinHandle<Result<Sample>>,
    next: u32,
}

impl Capture {
    pub fn start(config: &Path) -> Result<Self> {
        let exe = settings_store::find_ffmpeg_binary()
            .context("FFmpeg introuvable / FFmpeg not found")?;
        let dir = crate::avatar_store::avatar_dir(config);
        fs::create_dir_all(&dir)?;
        let sample = Sample(
            dir.join(super::next_unique_id("reference"))
                .with_extension("mp4"),
        );
        let (frames, rx) = mpsc::sync_channel(3);
        let worker = thread::Builder::new()
            .name("avatar-video".into())
            .spawn(move || encode(&exe, sample, rx))?;
        Ok(Self {
            frames,
            worker,
            next: 0,
        })
    }

    pub fn push(&mut self, elapsed: f32, frame: &LiveCameraFrame) {
        let index = (elapsed.min(AVATAR_CAPTURE_TARGET_SEC) * FPS as f32) as u32;
        if index >= self.next && self.frames.try_send((index, frame.clone())).is_ok() {
            self.next = index + 1;
        }
    }

    pub fn finish(self) -> Result<Sample> {
        drop(self.frames);
        self.worker
            .join()
            .map_err(|_| anyhow::anyhow!("Video encoder interrupted"))?
    }
}

fn encode(exe: &Path, sample: Sample, frames: Receiver<(u32, LiveCameraFrame)>) -> Result<Sample> {
    let (first, mut prev) = frames.recv().context("No camera frames")?;
    let size = (prev.width, prev.height);
    ensure!(
        size.0 > 0 && size.1 > 0 && prev.bgra.len() == size.0 as usize * size.1 as usize * 4,
        "Invalid camera frame"
    );
    let mut child = Command::new(exe)
        .creation_flags(0x0800_0000)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            &format!("{}x{}", size.0, size.1),
            "-r",
            &FPS.to_string(),
            "-i",
            "pipe:0",
            "-an",
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "12",
        ])
        .arg(&sample.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Use real frame timestamps, not the editor's refresh rate. Omit camera startup
    // latency since this silent video is used independently of the voice sample.
    let mut at = first;
    let result = (|| -> Result<()> {
        let mut input = child.stdin.take().context("FFmpeg input unavailable")?;
        for (index, frame) in frames {
            ensure!(
                (frame.width, frame.height) == size && frame.bgra.len() == prev.bgra.len(),
                "Camera format changed"
            );
            for _ in at..index {
                input.write_all(&prev.bgra)?;
            }
            at = index;
            prev = frame;
        }
        input.write_all(&prev.bgra)?;
        ensure!(at - first >= FPS / 2, "Camera stopped delivering frames");
        Ok(())
    })();
    let status = child.wait()?;
    result?;
    ensure!(
        status.success() && fs::metadata(&sample.0)?.len() > 0,
        "FFmpeg failed"
    );
    Ok(sample)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar_store;

    #[test]
    fn voice_lipsync_records_a_real_silent_reference_and_cancel_keeps_it() -> Result<()> {
        let Some(exe) = settings_store::find_ffmpeg_binary() else {
            eprintln!("FFmpeg unavailable");
            return Ok(());
        };
        let dir = std::env::temp_dir().join(super::super::next_unique_id("voice-reference-test"));
        let mut capture = Capture::start(&dir)?;
        let frame = |value| LiveCameraFrame {
            width: 64,
            height: 48,
            bgra: vec![value; 64 * 48 * 4],
            ..Default::default()
        };
        capture.push(0., &frame(40));
        capture.push(5., &frame(130));
        capture.push(9.98, &frame(210));
        let sample = capture.finish()?;
        let wav = dir.join("sample.wav");
        let output = Command::new(&exe)
            .creation_flags(0x0800_0000)
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=10",
            ])
            .arg(&wav)
            .output()?;
        assert!(output.status.success());
        let png = avatar_store::encode_bgra_to_png(64, 48, &frame(40).bgra)?;
        let script = avatar_store::avatar_capture_script_for_locale("fr");
        avatar_store::save_avatar_capture_bundle(&dir, Some(&png), &wav, script, Some(&sample.0))?;
        drop(sample);
        let profile = avatar_store::load_avatar_profile(&dir);
        assert!(profile.has_video_sample() && profile.has_voice_sample() && profile.has_portrait());
        assert_eq!(profile.voice_duration_sec, Some(10.));
        let movie = profile.video_sample_path.as_ref().unwrap();
        let pixels = Command::new(&exe)
            .creation_flags(0x0800_0000)
            .args(["-loglevel", "error", "-i"])
            .arg(movie)
            .args(["-s", "2x2", "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"])
            .output()?;
        assert!(pixels.status.success());
        assert_eq!(pixels.stdout.len(), 10 * FPS as usize * 4);
        assert!(pixels.stdout[0] < pixels.stdout[200 * 4]);
        let before = fs::read(movie)?;
        let mut cancelled = Capture::start(&dir)?;
        cancelled.push(0., &frame(175));
        // Closing the window drops the sender and lets the worker dispose of its scratch file.
        drop(cancelled.frames);
        assert!(cancelled.worker.join().unwrap().is_err());
        assert_eq!(profile, avatar_store::load_avatar_profile(&dir));
        assert_eq!(before, fs::read(movie)?);
        assert!(!fs::read_dir(avatar_store::avatar_dir(&dir))?
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("reference_")));
        avatar_store::clear_avatar_profile(&dir)?;
        assert!(!Path::new(movie).exists());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
