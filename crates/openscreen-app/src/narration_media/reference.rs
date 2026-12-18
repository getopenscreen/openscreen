//! Explicit per-call avatar samples. No reference paths, profile or cloned
//! speaker ID from this operation are saved to the project or settings.
use crate::{avatar_store::AvatarProfile, media_probe, settings_store};
use anyhow::{ensure, Context, Result};
use openscreen_core::{store::next_unique_id, stt::sha256_hex};
use openscreen_mcp::tools::McpAvatarReference;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(crate) fn check_video(source: &Path) -> Result<()> {
    ensure!(
        source.is_file()
            && source
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4")),
        "videoSamplePath must be a local MP4 recording"
    );
    let exe = settings_store::find_ffmpeg_binary()
        .context("FFmpeg is required to validate a video reference")?;
    let mut command = std::process::Command::new(exe);
    settings_store::configure_hidden_command(&mut command);
    let frame = command
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(source)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=2:2",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()?;
    ensure!(
        frame.status.success() && frame.stdout.len() == 12,
        "Invalid videoSamplePath: no decodable video frame"
    );
    Ok(())
}

fn read_local(path: &str, ext: &str, limit: u64) -> Result<Vec<u8>> {
    let source = Path::new(path);
    #[cfg(windows)]
    ensure!(
        matches!(source.components().next(),Some(std::path::Component::Prefix(p))
        if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))),
        "Use a local drive for avatar references"
    );
    ensure!(
        source.is_absolute()
            && source.is_file()
            && source
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case(ext)),
        "Use an absolute local .{ext} reference"
    );
    let file = fs::File::open(source)?;
    ensure!(
        file.metadata()?.len() <= limit,
        "Reference exceeds the .{ext} size limit"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        (bytes.len() as u64) <= limit,
        "Reference exceeds the .{ext} size limit"
    );
    Ok(bytes)
}

pub(crate) struct Reference {
    pub profile: AvatarProfile,
    pub video_key: String,
    pub voice_key: Option<String>,
    pub approval_key: String,
    video: Vec<u8>,
    voice: Option<Vec<u8>>,
}

impl Reference {
    pub fn read(input: &McpAvatarReference) -> Result<Self> {
        let prompt = input.voice_transcript.as_deref().unwrap_or("").trim();
        ensure!(
            prompt.chars().count() <= 4096
                && (input.voice_sample_path.is_some() || prompt.is_empty()),
            "Use voiceTranscript with a WAV sample, up to 4096 characters"
        );
        let video = read_local(&input.video_sample_path, "mp4", 128 * 1024 * 1024)?;
        let source = Path::new(&input.video_sample_path);
        let duration = media_probe::probe_media_metadata(source)
            .and_then(|p| p.duration_sec)
            .context("Missing or unreadable avatar video duration")?;
        ensure!(
            (1.0..=60.0).contains(&duration),
            "Use a video reference of 1–60 seconds"
        );
        check_video(source)?;
        let voice = input
            .voice_sample_path
            .as_deref()
            .map(|p| read_local(p, "wav", 16 * 1024 * 1024))
            .transpose()?;
        let voice_duration_sec = if let Some(bytes) = &voice {
            let duration = settings_store::measure_wav_duration_sec(bytes)
                .context("Invalid voiceSamplePath WAV")?;
            ensure!(
                (1.0..=60.0).contains(&duration),
                "Use a voice reference of 1–60 seconds"
            );
            Some(duration)
        } else {
            None
        };
        let profile = AvatarProfile {
            video_sample_path: Some(input.video_sample_path.clone()),
            voice_sample_path: input.voice_sample_path.clone(),
            voice_transcript: prompt.to_owned(),
            voice_duration_sec,
            ..Default::default()
        };
        let video_key = sha256_hex(&video);
        let voice_key = voice
            .as_deref()
            .map(|v| sha256_hex(format!("{}:{prompt}", sha256_hex(v)).as_bytes()));
        // A camera-only render still binds the entire reference supplied to
        // review, even if the preset voice will not consume the WAV.
        let approval_key = sha256_hex(&serde_json::to_vec(&(input, &video_key, &voice_key))?);
        Ok(Self {
            profile,
            video_key,
            voice_key,
            approval_key,
            video,
            voice,
        })
    }

    pub fn supplies_video(&self, path: &Path) -> bool {
        self.profile.video_sample_path.as_deref().map(Path::new) == Some(path)
    }

    /// The worker must decode exactly the bytes approved above, even if
    /// another process replaces the original files while generation runs.
    pub fn stage(
        &self,
        cameras: &mut [super::Camera],
        speaker: &mut super::Speaker,
    ) -> Result<Staged> {
        let root = std::env::temp_dir().join(next_unique_id("openscreen-reference"));
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&root)?;
        let staged = Staged(root);
        let video = staged.0.join("reference.mp4");
        fs::File::create_new(&video)?.write_all(&self.video)?;
        for camera in cameras
            .iter_mut()
            .filter(|cam| self.supplies_video(&cam.reference))
        {
            camera.reference = video.clone();
        }
        if speaker.from_profile {
            if let Some(bytes) = &self.voice {
                let audio = staged.0.join("reference.wav");
                fs::File::create_new(&audio)?.write_all(bytes)?;
                speaker.sample = Some(audio);
            }
        }
        Ok(staged)
    }
}

pub(crate) struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("reference.mp4"));
        let _ = fs::remove_file(self.0.join("reference.wav"));
        let _ = fs::remove_dir(&self.0);
    }
}
