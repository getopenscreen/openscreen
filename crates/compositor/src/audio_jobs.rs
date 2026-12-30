//! Décodage et étirement de l'audio d'un clip, en parallèle du parcours vidéo.
//!
//! Les trois pipelines faisaient ce travail **dans** le callback `on_clip_end` de
//! `walk_composited_timeline`, donc sur le thread de rendu et entre deux clips. Rien
//! n'appelle `progress()` pendant ce temps : la barre d'export s'arrêtait sur le
//! pourcentage de la dernière frame du clip et y restait pour toute la durée du décodage
//! et de l'étirement. C'est la moitié « reporting » du « figé à ~80 % » — la moitié
//! « coût » a été traitée par le passage à atempo, mais un clip long, un repli WSOLA ou
//! n'importe quelle étape audio future reproduisent le symptôme à l'identique.
//!
//! Y répondre en publiant une progression pendant cette phase aurait demandé de changer le
//! protocole natif → JS (il ne transporte qu'un compteur de frames absolu) et de répartir
//! un total que les deux côtés calculent séparément. Déplacer le travail est plus simple et
//! strictement meilleur : l'audio d'un clip ne dépend que de ce clip, il n'y a donc aucune
//! raison qu'il occupe le thread qui compose les frames du clip suivant. Le parcours vidéo
//! continue de rapporter sa progression sans interruption, et le temps audio disparaît du
//! mur d'export au lieu d'y être seulement mieux affiché — ce que
//! `export-pipeline.md` prétendait déjà.
//!
//! Chaque job ouvre son propre `AVFormatContext` sur le fichier du clip : libavformat
//! n'a pas d'état partagé entre contextes, et le décodeur vidéo du parcours en a un autre
//! sur le même chemin, en lecture seule lui aussi.

use crate::audio::{
    apply_gain_db, apply_line, apply_mix_to_mono_planar, apply_voice_enhance_planar,
    conform_owned_clip_pcm, decode_clip_audio_cancellable,
    loudness_gain_db_for_target_with_mono_cancellable,
    PlanarPcm, AUDIO_OUTPUT_CHANNELS, AUDIO_OUTPUT_SAMPLE_RATE,
};
use crate::export_control::{ExportCancelled, ExportControl};
use crate::regions::SpeedSegment;
use crate::scene::{SceneAudioNormalization, SceneAudioTrackKind, SceneClipSound};
use std::collections::VecDeque;
use std::thread::JoinHandle;

/// Nombre de jobs audio en vol.
///
/// Un thread par clip serait sans plafond : une timeline de deux cents clips décoderait
/// deux cents pistes à la fois, chacune avec son contexte ffmpeg et son PCM complet en
/// mémoire. Quatre suffisent à couvrir le décodage d'un clip par le rendu du suivant, qui
/// est tout ce qu'on cherche ici.
const MAX_INFLIGHT_AUDIO_JOBS: usize = 4;

/// Le corps d'un job : décode la fenêtre gardée du clip, l'étire sur ses spans de vitesse et
/// l'amène au niveau de loudness cible avec le gain mesuré sur le fichier entier
/// (`loudness_gain_db`, celui que la preview applique aussi).
///
/// Rend `None` quand le clip se déclare audio mais n'a pas de flux décodable, ou quand le
/// décodage échoue — dans les deux cas l'export continue et le clip sort muet, comme avant
/// que ce travail passe sur un thread. Les deux messages sont les mêmes qu'alors ; ils
/// sortent seulement d'un autre thread.
#[allow(clippy::too_many_arguments)]
pub fn decode_and_stretch_clip_audio(
    clip_index: usize,
    screen_path: &str,
    sounds: &[SceneClipSound],
    source_start_sec: f64,
    source_end_sec: f64,
    speed_segments: &[SpeedSegment],
    out_fps: f64,
    voice_enhance_per_clip: bool,
    mix_to_mono: bool,
    normalization: SceneAudioNormalization,
    control: &ExportControl,
) -> Option<PlanarPcm> {
    if control.check().is_err() {
        return None;
    }
    match decode_clip_sounds(
        screen_path,
        sounds,
        source_start_sec,
        source_end_sec,
        voice_enhance_per_clip,
        mix_to_mono,
        control,
    ) {
        Ok(Some(pcm)) => {
            if control.check().is_err() {
                return None;
            }
            let mut pcm = conform_owned_clip_pcm(pcm, speed_segments, out_fps);
            if control.check().is_err() {
                return None;
            }
            let Some(target) = normalization.target(SceneAudioTrackKind::Voiceover) else {
                return Some(pcm);
            };
            match loudness_gain_db_for_target_with_mono_cancellable(
                screen_path,
                target,
                mix_to_mono,
                control,
            ) {
                Ok(gain_db) => {
                    apply_gain_db(&mut pcm, gain_db);
                    Some(pcm)
                }
                Err(_) => None,
            }
        }
        Ok(None) => {
            eprintln!(
                "[pipeline] warning: clip #{clip_index} declared audio but has no decodable stream; keeping silence"
            );
            None
        }
        Err(error) if error.downcast_ref::<ExportCancelled>().is_some() => None,
        Err(error) => {
            eprintln!(
                "[pipeline] warning: audio decode of clip #{clip_index} failed ({error:#}); keeping silence"
            );
            None
        }
    }
}

/// Le mixage du clip, ou la somme de ses sons quand leur volume a été réglé : chacun suit sa
/// ligne de niveau en temps source, donc avant l'étirement. Quand `voice_enhance_per_clip` est
/// actif sur un clip à pistes séparées (`is_voice == true`), DeepFilterNet3 s'applique uniquement
/// à la piste voix sans altérer le son système stéréo.
fn decode_clip_sounds(
    screen_path: &str,
    sounds: &[SceneClipSound],
    source_start_sec: f64,
    source_end_sec: f64,
    voice_enhance_per_clip: bool,
    mix_to_mono: bool,
    control: &ExportControl,
) -> anyhow::Result<Option<PlanarPcm>> {
    if sounds.is_empty() {
        let mut decoded =
            decode_clip_audio_cancellable(screen_path, source_start_sec, source_end_sec, control)?;
        if voice_enhance_per_clip {
            if let Some(ref mut pcm) = decoded {
                if mix_to_mono {
                    apply_mix_to_mono_planar(pcm);
                }
                apply_voice_enhance_planar(pcm);
            }
        }
        return Ok(decoded);
    }
    let has_separated_voice = sounds.iter().any(|s| s.is_voice);
    let mut mixed: Option<PlanarPcm> = None;
    // Un chemin vide est une source qui n'a rien enregistré.
    for sound in sounds
        .iter()
        .filter(|s| !s.path.is_empty() && s.line.iter().any(|p| p[1] > 0.0))
    {
        let Some(mut pcm) =
            decode_clip_audio_cancellable(&sound.path, source_start_sec, source_end_sec, control)?
        else {
            continue;
        };
        if voice_enhance_per_clip && (!has_separated_voice || sound.is_voice) {
            if mix_to_mono {
                apply_mix_to_mono_planar(&mut pcm);
            }
            apply_voice_enhance_planar(&mut pcm);
        }
        apply_line(&mut pcm, &sound.line, source_start_sec);
        let Some(sum) = &mut mixed else {
            mixed = Some(pcm);
            continue;
        };
        for (into, from) in sum.iter_mut().zip(pcm) {
            if into.len() < from.len() {
                into.resize(from.len(), 0.0);
            }
            into.iter_mut().zip(from).for_each(|(a, b)| *a += b);
        }
    }
    // Tout est coupé : du silence voulu, pas un flux manquant.
    Ok(Some(mixed.unwrap_or_else(|| {
        let len = (source_end_sec - source_start_sec).max(0.0) * AUDIO_OUTPUT_SAMPLE_RATE as f64;
        vec![vec![0.0; len.round() as usize]; AUDIO_OUTPUT_CHANNELS]
    })))
}

/// Collecte les résultats de jobs indexés lancés au fil du parcours, en bornant le nombre
/// de threads simultanés.
///
/// L'ordre de restitution est celui des index, pas celui d'achèvement : `into_results` rend
/// un `Vec` de la taille annoncée où chaque case porte le résultat de son clip.
pub struct ClipAudioJobs<T> {
    inflight: VecDeque<(usize, JoinHandle<T>)>,
    results: Vec<Option<T>>,
    control: Option<ExportControl>,
}

impl<T: Send + 'static> ClipAudioJobs<T> {
    pub fn new(clip_count: usize) -> Self {
        Self {
            inflight: VecDeque::new(),
            results: (0..clip_count).map(|_| None).collect(),
            control: None,
        }
    }

    /// Comme [`Self::new`], mais associe un [`ExportControl`] annulé automatiquement si la
    /// collection est détruite avant [`Self::into_results`] (par ex. sur erreur de rendu).
    pub fn with_control(clip_count: usize, control: ExportControl) -> Self {
        Self {
            inflight: VecDeque::new(),
            results: (0..clip_count).map(|_| None).collect(),
            control: Some(control),
        }
    }

    /// Lance `job` pour `clip_index`. Si le plafond est atteint, attend d'abord le plus
    /// ancien job en vol — celui qui a eu le plus de temps pour finir.
    pub fn spawn(&mut self, clip_index: usize, job: impl FnOnce() -> T + Send + 'static) {
        while self.inflight.len() >= MAX_INFLIGHT_AUDIO_JOBS {
            self.collect_oldest();
        }
        self.inflight
            .push_back((clip_index, std::thread::spawn(job)));
    }

    /// Attend tous les jobs restants et rend les résultats rangés par index de clip.
    pub fn into_results(mut self) -> Vec<Option<T>> {
        while !self.inflight.is_empty() {
            self.collect_oldest();
        }
        // `mem::take` et pas un move : le `Drop` ci-dessous interdit de sortir un champ de
        // `self`. Il ne trouvera plus rien à joindre, la file étant vide.
        std::mem::take(&mut self.results)
    }

    fn collect_oldest(&mut self) {
        let Some((clip_index, handle)) = self.inflight.pop_front() else {
            return;
        };
        match handle.join() {
            Ok(value) => {
                if let Some(slot) = self.results.get_mut(clip_index) {
                    *slot = Some(value);
                }
            }
            // Un panic dans un job audio ne doit pas emporter l'export : le clip sort
            // muet, comme il le faisait déjà quand `decode_clip_audio` échouait.
            Err(_) => eprintln!(
                "[pipeline] warning: the audio job of clip #{clip_index} panicked; keeping silence"
            ),
        }
    }
}

/// Un `JoinHandle` droppé **détache** son thread. Entre le premier `spawn` et
/// `into_results` il y a des `?` — le parcours lui-même, le flush de l'encodeur — et sur
/// l'un d'eux la collection partait en fumée en laissant jusqu'à quatre décodages en vol
/// dans un addon natif que l'hôte peut décharger. On joint donc à la destruction : rien ne
/// survit à la portée, chemin d'erreur compris.
///
/// Les jobs audio interrogent `ExportControl` de manière coopérative pendant le démux et la
/// mesure de loudness, ce qui leur permet de s'arrêter rapidement en cas d'annulation avant la
/// jonction ci-dessous.
impl<T> Drop for ClipAudioJobs<T> {
    fn drop(&mut self) {
        if !self.inflight.is_empty() {
            if let Some(ctrl) = &self.control {
                ctrl.cancel();
            }
        }
        for (clip_index, handle) in std::mem::take(&mut self.inflight) {
            if handle.join().is_err() {
                eprintln!(
                    "[pipeline] warning: the audio job of clip #{clip_index} panicked while the export was aborted"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn results_are_indexed_by_clip_not_by_completion_order() {
        // Le premier job est le plus lent : si on rangeait par ordre d'achèvement, le PCM
        // du clip 0 atterrirait sur le clip 2 et l'export monterait l'audio dans le
        // désordre sans rien signaler.
        let mut jobs = ClipAudioJobs::new(3);
        jobs.spawn(0, || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            "zero"
        });
        jobs.spawn(1, || "one");
        jobs.spawn(2, || "two");
        assert_eq!(
            jobs.into_results(),
            vec![Some("zero"), Some("one"), Some("two")]
        );
    }

    #[test]
    fn a_clip_without_a_job_keeps_its_empty_slot() {
        // Les clips sans audio ne lancent rien ; leur case doit rester `None` pour que
        // `assemble_concatenated_pcm` y mette du silence.
        let mut jobs = ClipAudioJobs::new(3);
        jobs.spawn(1, || 7u32);
        assert_eq!(jobs.into_results(), vec![None, Some(7), None]);
    }

    #[test]
    fn never_more_than_the_cap_run_at_once() {
        // Sans plafond, une timeline longue ouvrirait un contexte ffmpeg et un PCM complet
        // par clip, tous en même temps.
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut jobs = ClipAudioJobs::new(32);
        for index in 0..32 {
            let live = Arc::clone(&live);
            let peak = Arc::clone(&peak);
            jobs.spawn(index, move || {
                let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(5));
                live.fetch_sub(1, Ordering::SeqCst);
                index
            });
        }
        let results = jobs.into_results();
        assert_eq!(results.len(), 32);
        assert!(results.iter().enumerate().all(|(i, r)| *r == Some(i)));
        assert!(
            peak.load(Ordering::SeqCst) <= MAX_INFLIGHT_AUDIO_JOBS,
            "jusqu'à {} jobs simultanés pour un plafond de {MAX_INFLIGHT_AUDIO_JOBS}",
            peak.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn dropping_the_collection_joins_its_jobs_instead_of_detaching_them() {
        // Le chemin d'erreur : entre le premier `spawn` et `into_results` il y a des `?`.
        // Sans le `Drop`, jusqu'à quatre décodages continuaient dans le vide après l'abandon
        // de l'export, dans un addon que l'hôte peut décharger.
        let finished = Arc::new(AtomicUsize::new(0));
        {
            let mut jobs = ClipAudioJobs::new(4);
            for index in 0..4 {
                let finished = Arc::clone(&finished);
                jobs.spawn(index, move || {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    finished.fetch_add(1, Ordering::SeqCst);
                });
            }
            // Pas d'`into_results` : on abandonne, comme le ferait un `?`.
        }
        assert_eq!(
            finished.load(Ordering::SeqCst),
            4,
            "des jobs tournaient encore après la destruction de la collection"
        );
    }

    #[test]
    fn a_panicking_job_leaves_its_clip_silent_without_taking_the_export_down() {
        let mut jobs = ClipAudioJobs::new(2);
        jobs.spawn(0, || panic!("décodage impossible"));
        jobs.spawn(1, || 42u32);
        assert_eq!(jobs.into_results(), vec![None, Some(42)]);
    }

    #[test]
    fn cancelled_control_skips_audio_decode_immediately() {
        let control = ExportControl::default();
        control.cancel();
        let pcm = decode_and_stretch_clip_audio(
            0,
            "/nonexistent/cancelled-clip.mp4",
            &[],
            0.0,
            60.0,
            &[],
            60.0,
            false,
            false,
            SceneAudioNormalization::Default,
            &control,
        );
        assert!(pcm.is_none());
    }

    /// Une seconde à niveau constant, en stéréo 16 bits.
    fn wav(name: &str, level: f32) -> String {
        let path = std::env::temp_dir().join(format!("openscreen-clip-sounds-{}-{name}.wav", std::process::id()));
        let data = (0..AUDIO_OUTPUT_SAMPLE_RATE * 2)
            .flat_map(|_| ((level * 32768.0) as i16).to_le_bytes())
            .collect::<Vec<u8>>();
        let mut out = Vec::from(*b"RIFF");
        out.extend((36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend((AUDIO_OUTPUT_SAMPLE_RATE as u32).to_le_bytes());
        out.extend((AUDIO_OUTPUT_SAMPLE_RATE as u32 * 4).to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        std::fs::write(&path, out).unwrap();
        path.to_str().unwrap().to_owned()
    }

    #[test]
    fn each_sound_of_a_clip_follows_its_own_line() {
        let (voice, system) = (wav("voice", 0.1), wav("system", 0.2));
        let sound = |path: &str, line: Vec<[f64; 2]>, is_voice: bool| SceneClipSound {
            path: path.to_owned(),
            line,
            is_voice,
        };
        let decode = |sounds: &[SceneClipSound]| {
            decode_clip_sounds(&voice, sounds, 0.0, 1.0, false, false, &ExportControl::default())
                .unwrap()
                .unwrap()
        };
        // La voix descend jusqu'au silence au milieu, le son système reste tel quel.
        let mixed = decode(&[
            sound(&voice, vec![[0.0, 0.5], [0.5, 0.0], [1.0, 0.5]], true),
            sound(&system, vec![[0.0, 0.5], [1.0, 0.5]], false),
        ]);
        let at = |sec: f64| mixed[1][(sec * AUDIO_OUTPUT_SAMPLE_RATE as f64) as usize];
        assert!((at(0.02) - 0.292).abs() < 0.003, "{}", at(0.02));
        assert!((at(0.25) - 0.225).abs() < 0.003, "{}", at(0.25));
        assert!((at(0.5) - 0.2).abs() < 0.003, "{}", at(0.5));

        let silent = decode(&[
            sound(&voice, vec![[0.0, 0.0], [1.0, 0.0]], true),
            sound("", vec![[0.0, 0.5]], false),
        ]);
        assert_eq!(silent[0].len(), AUDIO_OUTPUT_SAMPLE_RATE as usize);
        assert!(silent[0].iter().all(|s| *s == 0.0));
        for path in [voice, system] {
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn dropping_uncollected_jobs_with_control_cancels_inflight_jobs() {
        let control = ExportControl::default();
        {
            let mut jobs = ClipAudioJobs::with_control(1, control.clone());
            let job_control = control.clone();
            jobs.spawn(0, move || {
                while job_control.check().is_ok() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            });
            // Drop avant `into_results` : simule un `?` sur erreur d'encodage/rendu.
        }
        assert!(control.check().is_err());
    }
}
