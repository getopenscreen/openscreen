//! Live playback at the levels of the exported video, for the Linux and macOS mixers.
use openscreen_core::audio_live::{duck_music, resolve_audio_mix, AudioMixerPlan, AudioSourceKind};
use openscreen_core::document::AxcutDocument;
use std::collections::HashMap;
use std::sync::Mutex;

/// The mix plan as the export levels it, and false while a voice is still being measured.
/// Never waits, so an audio thread can call it.
pub fn live_mix(doc: &AxcutDocument, at: f64, mute_recording: bool) -> (AudioMixerPlan, bool) {
    let mut plan = resolve_audio_mix(doc, at, mute_recording);
    duck_music(&mut plan);
    let mut settled = true;
    let mut level = |asset_id: &str, gain: &mut f32| {
        if *gain > 0. {
            if let Some((_, heard_as)) = crate::take_sounds::planned(doc, asset_id) {
                let voice = voice_gain(&heard_as);
                settled &= voice.is_some();
                *gain *= voice.unwrap_or(1.);
            }
        }
    };
    if let Some(id) = &plan.primary_asset_id {
        level(id, &mut plan.primary_gain);
    }
    for t in plan.tracks.iter_mut().filter(|t| t.kind == AudioSourceKind::Voiceover) {
        level(&t.asset_id, &mut t.gain);
    }
    (plan, settled)
}

/// `None` while the file is measured on its own thread.
fn voice_gain(heard_as: &str) -> Option<f32> {
    // ponytail: measured once per path, takes and generated voices never reuse a file name.
    static GAINS: Mutex<Option<HashMap<String, Option<f32>>>> = Mutex::new(None);
    let gains = || GAINS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = gains().get_or_insert_default().get(heard_as) {
        return *known;
    }
    let file = crate::settings_store::resolve_bundled_asset_path(heard_as);
    if !std::path::Path::new(&file).is_file() {
        return Some(1.);
    }
    let key = heard_as.to_owned();
    gains().get_or_insert_default().insert(key.clone(), None);
    std::thread::spawn(move || {
        let gain = crate::clip_wave::heard_gain(&file);
        gains().get_or_insert_default().insert(key, Some(gain));
    });
    None
}

#[cfg(all(test, feature = "compositor-bridge"))]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_voice_plays_at_the_level_of_the_export() {
        let wav = std::env::temp_dir().join(format!("openscreen-live-mix-{}.wav", std::process::id()));
        let data: Vec<u8> = (0..96_000)
            .flat_map(|i| (((i as f32 * 0.06).sin() * 600.) as i16).to_le_bytes())
            .collect();
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + data.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        std::fs::write(&wav, bytes).unwrap();
        let path = wav.to_string_lossy().into_owned();
        assert_eq!(voice_gain("missing.wav"), Some(1.));
        assert_eq!(voice_gain(&path), None);
        let gain = (0..500).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            voice_gain(&path)
        });
        std::fs::remove_file(&wav).unwrap();
        assert_eq!(gain, Some(10_f32.powf(12. / 20.)));
    }
}
