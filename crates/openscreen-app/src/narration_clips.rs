//! Native narration edits act on clip occurrences. A hold is an ordinary timeline
//! clip from the first keystroke, even while its local still video is being built.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::settings_store::{
    build_freeze_frame_from_window, configure_hidden_command, find_ffmpeg_binary,
};
use anyhow::{ensure, Context, Result};
use openscreen_core::document::{AxcutAsset, AxcutDocument, InsertedSpeechMode};
pub use openscreen_core::narration_clips::*;
use openscreen_core::store::next_unique_id;

fn asset<'a>(doc: &'a AxcutDocument, id: &str) -> Option<&'a AxcutAsset> {
    doc.assets.iter().find(|a| a.id == id)
}

/// The immutable job carries exactly the destination of this revision. A stale
/// render may finish after undo, a duplicate or further typing without changing
/// the source used by a newer revision.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldRender {
    pub output: PathBuf,
    source: PathBuf,
    at: f64,
    duration: f64,
    width: u32,
    height: u32,
    fps: f64,
}

pub fn pending_hold(doc: &AxcutDocument, clip_id: &str) -> Option<HoldRender> {
    let clip = doc.timeline.clips.iter().find(|c| c.id == clip_id)?;
    let meta = clip.inserted_speech.as_ref()?;
    if meta.provider != PROVIDER || meta.mode != InsertedSpeechMode::SubtitleOnly {
        return None;
    }
    let dest = asset(doc, &clip.asset_id)?;
    let output = PathBuf::from(&dest.original_path);
    if output.is_file() {
        return None;
    }
    let parent = asset(doc, &meta.parent_source_asset_id)?;
    let video = parent.video.as_ref();
    let width = video.map_or(0, |v| v.width);
    let height = video.map_or(0, |v| v.height);
    let fps = video.map_or(0., |v| v.fps);
    let fps = if fps.is_finite() && fps > 0. {
        fps
    } else {
        30.
    };
    // Keep the true source timestamp. The renderer handles EOF using actual
    // decoded frames rather than subtracting a frame at an estimated rate.
    let at = meta.split_source_sec;
    Some(HoldRender {
        output,
        source: PathBuf::from(&parent.original_path),
        at,
        // A split clip can reference only a slice of this file.
        duration: dest
            .duration_sec
            .unwrap_or_else(|| clip.resolved_source_end_sec()),
        width: if width == 0 { 1920 } else { width },
        height: if height == 0 { 1080 } else { height },
        fps,
    })
}

/// Inspect the directory itself before creating or resolving it. In particular,
/// Windows can refuse to traverse a junction even to check whether it exists.
fn prepare_cache(root: &Path) -> Result<()> {
    let parent = root.parent().context("missing configuration directory")?;
    let metadata = match fs::symlink_metadata(root) {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(parent)?;
            if let Err(err) = fs::create_dir(root) {
                // A concurrent render may have created it. Check its type below.
                if err.kind() != ErrorKind::AlreadyExists {
                    return Err(err.into());
                }
            }
            fs::symlink_metadata(root)?
        }
        result => result?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        ensure!(
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "cache is a reparse point"
        );
    }
    ensure!(metadata.is_dir(), "cache is not a directory");
    ensure!(
        root.canonicalize()? == parent.canonicalize()?.join("narration-holds"),
        "cache resolves outside the active profile"
    );
    Ok(())
}

impl HoldRender {
    // FFmpeg can return success with a valid MP4 container but no streams if
    // there was no frame to clone. Check one decoded frame before publishing.
    fn check_frame(path: &std::path::Path) -> Result<()> {
        let ffmpeg = find_ffmpeg_binary().context("missing FFmpeg")?;
        let mut cmd = std::process::Command::new(ffmpeg);
        configure_hidden_command(&mut cmd);
        let out = cmd
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-vf",
                "scale=1:1,format=gray",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()?;
        ensure!(
            out.status.success() && !out.stdout.is_empty(),
            "frame unavailable at the narration cursor: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }

    /// Run off the UI thread. Only publish the final filename once FFmpeg exits.
    pub fn render(&self) -> Result<()> {
        let root = holds_dir();
        ensure!(
            self.output.parent() == Some(root.as_path())
                && self
                    .output
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(is_hold_filename),
            "invalid narration output"
        );
        prepare_cache(&root).context("invalid narration cache directory")?;
        if self.output.is_file() {
            return Ok(());
        }
        ensure!(
            self.source.is_file(),
            "missing source video {}",
            self.source.display()
        );
        let stage = self
            .output
            .with_file_name(next_unique_id("render"))
            .with_extension("mp4");
        let result = (|| {
            // A VFR pause or a longer audio stream may leave the entire
            // initial seek window without video. Widen it only after FFmpeg
            // returns an empty container. Keep strict frame verification.
            let mut lookback = 0.25;
            loop {
                let from = (self.at - lookback).max(0.);
                build_freeze_frame_from_window(
                    Some(&self.source),
                    from..=self.at,
                    None,
                    self.duration,
                    self.width,
                    self.height,
                    self.fps,
                    &stage,
                )?;
                match Self::check_frame(&stage) {
                    Ok(()) => break,
                    Err(error) if from == 0. => return Err(error),
                    Err(_) => lookback *= 8.,
                }
            }
            if !self.output.is_file() {
                std::fs::rename(&stage, &self.output)?;
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(stage);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_setup_preserves_a_blocking_file_and_reuses_a_real_directory() -> Result<()> {
        let config = std::env::temp_dir().join(next_unique_id("hold-cache"));
        let cache = config.join("narration-holds");
        fs::create_dir(&config)?;
        fs::write(&cache, b"preserve")?;
        assert!(prepare_cache(&cache).is_err());
        assert_eq!(fs::read(&cache)?, b"preserve");
        fs::remove_file(&cache)?;
        prepare_cache(&cache)?;
        prepare_cache(&cache)?;
        fs::remove_dir(&cache)?;
        fs::remove_dir(&config)?;
        Ok(())
    }

    #[test]
    #[ignore = "requires FFmpeg with a local H.264 encoder"]
    fn silent_hold_is_a_decodable_still_for_the_requested_duration() {
        let ffmpeg = find_ffmpeg_binary().expect("local FFmpeg");
        let command = || {
            let mut cmd = std::process::Command::new(&ffmpeg);
            configure_hidden_command(&mut cmd);
            cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
            cmd
        };
        let source = std::env::temp_dir()
            .join(next_unique_id("source"))
            .with_extension("mp4");
        let create = command()
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30:duration=1",
                "-c:v",
                "mpeg4",
            ])
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            create.status.success(),
            "{}",
            String::from_utf8_lossy(&create.stderr)
        );
        let job = HoldRender {
            output: holds_dir()
                .join(next_unique_id("freeze"))
                .with_extension("mp4"),
            source,
            at: 1. - 1. / 30.,
            duration: 1.,
            width: 320,
            height: 180,
            fps: 30.,
        };
        let rendered = job.render();
        let _ = std::fs::remove_file(&job.source);
        rendered.unwrap();
        let read = command()
            .arg("-i")
            .arg(&job.output)
            .args([
                "-map",
                "0:v",
                "-vf",
                "scale=8:8,format=gray",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&job.output);
        assert!(
            read.status.success(),
            "{}",
            String::from_utf8_lossy(&read.stderr)
        );
        assert_eq!(read.stdout.len(), 30 * 64);
        let reference = &read.stdout[..64];
        for frame in read.stdout.as_chunks::<64>().0 {
            assert!(reference
                .iter()
                .zip(frame)
                .all(|(a, b)| a.abs_diff(*b) <= 5));
        }
    }
}
