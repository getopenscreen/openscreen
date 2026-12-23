//! The sounds a recorder keeps apart, next to the take that mixes them.
//!
//! `recording-1.mp4` comes with `recording-1-voice.wav` (the microphone) and
//! `recording-1-system.wav`. Both are always there, empty when that source was
//! off. Older takes and imported videos have neither: their own mixed track is
//! all there is.
use anyhow::{ensure, Result};
use std::path::{Path, PathBuf};

const EMPTY_WAV_BYTES: u64 = 44;

fn beside(media: &Path, source: &str) -> Option<PathBuf> {
    let stem = media.file_stem()?.to_str()?;
    Some(media.with_file_name(format!("{stem}-{source}.wav")))
}

/// Every file a recorder may have left next to `media`.
pub fn files(media: &Path) -> Vec<PathBuf> {
    ["voice", "system"].iter().filter_map(|s| beside(media, s)).collect()
}

/// The microphone and the system sound of a take, or `None` when it only has its mix.
/// Inside, `None` is a source that recorded nothing.
pub fn apart(media: &Path) -> Option<[Option<PathBuf>; 2]> {
    let voice = beside(media, "voice").filter(|p| p.is_file())?;
    let heard = |p: PathBuf| {
        std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() > EMPTY_WAV_BYTES).then_some(p)
    };
    Some([heard(voice), beside(media, "system").and_then(heard)])
}

/// What to transcribe for `media`: only the user's voice, never the system sound.
pub fn speech_source(media: &Path) -> Result<PathBuf> {
    match apart(media) {
        None => Ok(media.to_path_buf()),
        Some([voice, _]) => {
            ensure!(voice.is_some(), "No microphone in this recording");
            Ok(voice.unwrap_or_default())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_voice_of_a_take_is_transcribed() {
        let dir = std::env::temp_dir().join(format!("openscreen-take-sounds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("recording-1.mp4");
        // An older take or an imported video only has its own track.
        assert_eq!(speech_source(&take).unwrap(), take);
        // The microphone was off, the system sound was not.
        std::fs::write(dir.join("recording-1-voice.wav"), [0; 44]).unwrap();
        std::fs::write(dir.join("recording-1-system.wav"), [0; 100]).unwrap();
        assert!(speech_source(&take).is_err());
        assert!(matches!(apart(&take), Some([None, Some(_)])));
        std::fs::write(dir.join("recording-1-voice.wav"), [0; 100]).unwrap();
        assert_eq!(speech_source(&take).unwrap(), dir.join("recording-1-voice.wav"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
