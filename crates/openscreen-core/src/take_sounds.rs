//! The sounds a recorder keeps apart, next to the take that mixes them.
//!
//! `recording-1.mp4` comes with `recording-1-voice.wav` (the microphone) and
//! `recording-1-system.wav`. Both are always there, empty when that source was
//! off. When Speaker Echo Cancellation is active, pure-Rust AEC3 writes
//! `recording-1-voice-aec.wav` beside them so Preview, Export, and Whisper STT
//! share the exact same echo-free voice stem non-destructively.
//! Older takes and imported videos have neither: their own mixed track is all
//! there is.
use anyhow::{ensure, Result};
use std::path::{Path, PathBuf};

const EMPTY_WAV_BYTES: u64 = 44;

fn beside(media: &Path, source: &str) -> Option<PathBuf> {
    let stem = media.file_stem()?.to_str()?;
    Some(media.with_file_name(format!("{stem}-{source}.wav")))
}

/// Returns whether Speaker Echo Cancellation is enabled on `doc` (`legacyEditor.echoCancellation`).
pub fn echo_cancellation_enabled(doc: &crate::document::AxcutDocument) -> bool {
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.get("echoCancellation"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Path where pure-Rust AEC3 stores the echo-cancelled 48 kHz mono voice stem for `media`.
pub fn aec_voice_path(media: &Path) -> Option<PathBuf> {
    beside(media, "voice-aec")
}

/// Every file a recorder or AEC cache may have left next to `media`.
pub fn files(media: &Path) -> Vec<PathBuf> {
    ["voice", "system", "voice-aec"]
        .iter()
        .filter_map(|s| beside(media, s))
        .collect()
}

/// The microphone and the system sound of a take, or `None` when it only has its mix.
/// Inside, `None` is a source that recorded nothing.
pub fn apart(media: &Path) -> Option<[Option<PathBuf>; 2]> {
    let voice = beside(media, "voice").filter(|p| p.is_file())?;
    let heard = |p: PathBuf| {
        std::fs::metadata(&p)
            .is_ok_and(|m| m.is_file() && m.len() > EMPTY_WAV_BYTES)
            .then_some(p)
    };
    Some([heard(voice), beside(media, "system").and_then(heard)])
}

/// True when `media` has BOTH a non-empty microphone stem (`-voice.wav`) and a non-empty
/// system-audio reference stem (`-system.wav`), which AEC3 requires.
pub fn has_aec_reference(media: &Path) -> bool {
    matches!(apart(media), Some([Some(_), Some(_)]))
}

/// True when `media` has an AEC reference AND a non-empty cached `-voice-aec.wav` on disk.
pub fn aec_voice_ready(media: &Path) -> bool {
    has_aec_reference(media)
        && aec_voice_path(media)
            .is_some_and(|p| std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() > EMPTY_WAV_BYTES))
}

/// True when at least one clip in `doc` has a separated `-voice.wav` + `-system.wav` pair.
pub fn doc_has_aec_reference(doc: &crate::document::AxcutDocument) -> bool {
    doc.timeline.clips.iter().any(|clip| {
        doc.assets
            .iter()
            .find(|a| a.id == clip.asset_id)
            .is_some_and(|a| has_aec_reference(Path::new(a.effective_audio_source_path())))
    })
}

/// How the mix plan names the two files of a take that has its own volume for each.
pub const VOICE: &str = "#voice";
pub const SYSTEM: &str = "#system";

/// True when `clip` should play its separated `#voice` and `#system` stems instead of the
/// baked MP4 mix: either its clip sound is already marked `apart`, OR Speaker Echo Cancellation
/// is enabled on `doc` and `<stem>-voice-aec.wav` is ready on disk.
pub fn use_apart_for_clip(
    doc: &crate::document::AxcutDocument,
    clip: &crate::document::AxcutClip,
) -> bool {
    if clip.sound.as_ref().is_some_and(|s| s.apart) {
        return true;
    }
    let aec = echo_cancellation_enabled(doc);
    let voice_enhance = doc
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("voiceEnhance"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if aec || voice_enhance {
        if let Some(asset) = doc.assets.iter().find(|a| a.id == clip.asset_id) {
            let p = Path::new(asset.effective_audio_source_path());
            if aec && aec_voice_ready(p) {
                return true;
            }
            if voice_enhance && has_aec_reference(p) {
                return true;
            }
        }
    }
    false
}

/// Which files of its take a clip may play besides the mix: both once they have their own
/// volume or active AEC, only the system sound where a voice was erased or replaced.
pub fn played_beside(
    doc: &crate::document::AxcutDocument,
    clip: &crate::document::AxcutClip,
) -> &'static [&'static str] {
    if use_apart_for_clip(doc, clip) {
        &[VOICE, SYSTEM]
    } else if !doc.timeline.mute_ranges.is_empty()
        || doc.audio_tracks.iter().any(crate::audio_live::is_narration)
    {
        &[SYSTEM]
    } else {
        &[]
    }
}

/// The file behind an asset of the mix plan, and the file whose loudness it follows.
/// A take that lost its two files plays its mix as the voice.
pub fn planned(doc: &crate::document::AxcutDocument, id: &str) -> Option<(String, String)> {
    let (asset_id, source) = match (id.strip_suffix(VOICE), id.strip_suffix(SYSTEM)) {
        (Some(asset), _) => (asset, Some(0)),
        (_, Some(asset)) => (asset, Some(1)),
        _ => (id, None),
    };
    let mix = doc
        .assets
        .iter()
        .find(|a| a.id == asset_id)?
        .effective_audio_source_path()
        .to_owned();
    let use_aec = echo_cancellation_enabled(doc);
    Some((sound_with_aec(&mix, source, use_aec)?, mix))
}

fn sound_with_aec(mix: &str, source: Option<usize>, use_aec: bool) -> Option<String> {
    let Some(source) = source else {
        return Some(mix.to_owned());
    };
    let media = Path::new(mix);
    if source == 0 && use_aec && aec_voice_ready(media) {
        if let Some(aec) = aec_voice_path(media).and_then(|p| p.to_str().map(str::to_owned)) {
            return Some(aec);
        }
    }
    match apart(media) {
        Some(files) => files.into_iter().nth(source)??.to_str().map(str::to_owned),
        None => (source == 0).then(|| mix.to_owned()),
    }
}

/// The voice and the system sound of a take, as they are played when each has its volume.
pub fn played_apart(mix: &str) -> [Option<String>; 2] {
    played_apart_with_aec(mix, false)
}

/// The voice (optionally AEC-processed `<stem>-voice-aec.wav` when ready) and system sound.
pub fn played_apart_with_aec(mix: &str, echo_cancellation: bool) -> [Option<String>; 2] {
    [
        sound_with_aec(mix, Some(0), echo_cancellation),
        sound_with_aec(mix, Some(1), echo_cancellation),
    ]
}

/// What to transcribe for `media`: only the user's voice (preferring `<stem>-voice-aec.wav`
/// when present so Whisper transcribes clean echo-free speech), never the system sound.
pub fn speech_source(media: &Path) -> Result<PathBuf> {
    speech_source_with_aec(media, true)
}

/// Like [`speech_source`], allowing callers with a document to control whether `-voice-aec.wav`
/// is preferred.
pub fn speech_source_with_aec(media: &Path, prefer_aec: bool) -> Result<PathBuf> {
    match apart(media) {
        None => Ok(media.to_path_buf()),
        Some([voice, _]) => {
            ensure!(voice.is_some(), "No microphone in this recording");
            if prefer_aec && aec_voice_ready(media) {
                if let Some(aec) = aec_voice_path(media) {
                    return Ok(aec);
                }
            }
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
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("recording-1.mp4");
        // An older take or an imported video only has its own track.
        assert_eq!(speech_source(&take).unwrap(), take);
        assert!(!has_aec_reference(&take));
        // The microphone was off, the system sound was not.
        std::fs::write(dir.join("recording-1-voice.wav"), [0; 44]).unwrap();
        std::fs::write(dir.join("recording-1-system.wav"), [0; 100]).unwrap();
        assert!(speech_source(&take).is_err());
        assert!(!has_aec_reference(&take));
        assert!(matches!(apart(&take), Some([None, Some(_)])));
        std::fs::write(dir.join("recording-1-voice.wav"), [0; 100]).unwrap();
        assert!(has_aec_reference(&take));
        assert_eq!(speech_source(&take).unwrap(), dir.join("recording-1-voice.wav"));

        // Once -voice-aec.wav exists, speech_source & played_apart_with_aec prefer it,
        // and files() includes it for cleanup.
        let aec_path = dir.join("recording-1-voice-aec.wav");
        std::fs::write(&aec_path, [0; 100]).unwrap();
        assert!(aec_voice_ready(&take));
        assert_eq!(speech_source(&take).unwrap(), aec_path);
        assert_eq!(
            speech_source_with_aec(&take, false).unwrap(),
            dir.join("recording-1-voice.wav")
        );
        assert_eq!(
            played_apart_with_aec(&take.to_string_lossy(), true)[0].as_deref(),
            Some(aec_path.to_string_lossy().as_ref())
        );
        assert_eq!(
            played_apart_with_aec(&take.to_string_lossy(), false)[0].as_deref(),
            Some(dir.join("recording-1-voice.wav").to_string_lossy().as_ref())
        );
        assert!(files(&take).contains(&aec_path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
