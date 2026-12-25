//! Zoom regions + camera-fullscreen regions — port des enveloppes ease-in/hold/ease-out du
//! web (`zoomRegionUtils.ts` / `cameraFullscreenUtils.ts`) vers le natif, pour que le timing
//! des transitions soit identique en preview ET en export. Inclut le "connected zoom pan"
//! (chaînage lissé entre deux régions rapprochées), le focus "auto" (suivi de la télémétrie
//! curseur) et la 3D (angles fixes iso/left/right, et la caméra `orbit`, dont le modèle
//! vit dans `camera.rs` ; le rendu est dans les backends — ce module ne fait que le calcul
//! temporel et la géométrie, pas le rendu GPU).

use crate::camera::Follow;
use crate::cursor::{CursorTrack, WHOLE_FRAME};
use crate::scene::{SceneCameraFullscreenRegion, SceneSpeedRegion, SceneZoomRegion};

/// Quantification commune vidéo/audio, sur UNE grille pour toute la timeline : la frame de sortie
/// `k` tombe au temps programme `k / fps`, et appartient au span dont l'intervalle programme
/// `[début, fin)`, décalé de cette marge, la contient. Une frame n'est donc due que s'il reste plus
/// d'1 ms de programme ; c'est ce qui absorbe l'erreur flottante d'une frontière de span.
pub const SPEED_FRAME_EPSILON_SEC: f64 = 0.001;
const MIN_SPEED_SEGMENT_SEC: f64 = 0.0001;

#[derive(Debug, Clone, Copy)]
pub struct SpeedSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub speed: f64,
    /// Temps programme continu (secondes de sortie) au début du span.
    pub output_start_sec: f64,
    /// Index programme de sa première frame.
    pub first_frame: u64,
    pub frame_count: u64,
    /// An inserted hold occupies output time without consuming source time.
    hold_duration_sec: f64,
}

impl SpeedSegment {
    /// Temps programme continu à la fin du span : le début du suivant, clip suivant compris.
    pub fn output_end_sec(&self) -> f64 {
        self.output_start_sec
            + (self.end_sec - self.start_sec) / self.speed
            + self.hold_duration_sec
    }

    /// Temps source de la `i`-ème frame du span : là où la grille programme le fait tomber, pas
    /// `début + i·vitesse/fps` — un span ne recommence pas sa cadence à zéro.
    pub fn source_time(&self, i: u64, fps: f64) -> f64 {
        if self.hold_duration_sec > 0.0 {
            return self.start_sec;
        }
        let programme_sec = (self.first_frame + i) as f64 / fps;
        (self.start_sec + (programme_sec - self.output_start_sec) * self.speed).max(self.start_sec)
    }
}

/// Frames de la grille dues avant le temps programme `t`.
fn frames_due(t: f64, fps: f64) -> u64 {
    ((t - SPEED_FRAME_EPSILON_SEC) * fps).ceil().max(0.0) as u64
}

/// Découpe toute la fenêtre gardée en spans contigus ; hors région la vitesse vaut 1×.
/// Les régions sont ordonnées par début et, si un ancien payload en superpose, la première
/// conserve la portion déjà couverte pour ne jamais émettre deux fois le même temps source.
///
/// `output_start_sec` est le temps programme continu où la fenêtre commence : la fin du clip
/// précédent (`output_end_sec` de son dernier span), 0 pour le premier. Le compte de frames de
/// chaque span vient de la grille programme, pas d'un arrondi par span : arrondir chaque span
/// vers le haut ajoutait jusqu'à une frame par span, et l'erreur grossissait avec le nombre de
/// coupes et de régions (+7 frames sur 14 spans au QA de la v2.1.0). Le total de la timeline
/// est ainsi celui de sa durée programme, à une frame près, quel que soit le nombre de spans.
pub fn speed_segments_for_window(
    regions: &[SceneSpeedRegion],
    source_start_sec: f64,
    source_end_sec: f64,
    output_start_sec: f64,
    fps: f64,
) -> Vec<SpeedSegment> {
    if source_end_sec <= source_start_sec || !fps.is_finite() || fps <= 0.0 {
        return Vec::new();
    }
    let mut overlapping: Vec<&SceneSpeedRegion> = regions
        .iter()
        .filter(|r| r.start_sec < source_end_sec && r.end_sec > source_start_sec)
        .collect();
    overlapping.sort_by(|a, b| {
        a.start_sec
            .partial_cmp(&b.start_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut spans = Vec::new();
    let mut output_sec = output_start_sec;
    let mut cursor = source_start_sec;
    for region in overlapping {
        let start = region.start_sec.max(source_start_sec).max(cursor);
        let end = region.end_sec.min(source_end_sec);
        // Projection can leave a zero-width region at a trim boundary. It may still pass
        // the overlap filter when rounding puts its start just inside the clip window. Skip
        // it before emitting the 1x gap, or the unchanged cursor makes that gap render twice.
        if end <= start {
            continue;
        }
        if start > cursor {
            push_speed_segment(&mut spans, cursor, start, 1.0, &mut output_sec, fps);
        }
        let speed = if region.speed.is_finite() && region.speed > 0.0 {
            region.speed
        } else {
            1.0
        };
        push_speed_segment(&mut spans, start, end, speed, &mut output_sec, fps);
        cursor = end;
    }
    if cursor < source_end_sec {
        push_speed_segment(&mut spans, cursor, source_end_sec, 1.0, &mut output_sec, fps);
    }
    spans
}

/// Plan a kept source window with inserted stills, using the same continuous
/// output clock and frame grid as ordinary speed spans. Anchors belong to the
/// half-open source window so adjacent windows cannot both emit the same hold.
pub fn segments_with_freeze_frames(
    regions: &[SceneSpeedRegion],
    freezes: &[crate::scene::SceneFreezeFrame],
    source_start_sec: f64,
    source_end_sec: f64,
    output_start_sec: f64,
    fps: f64,
) -> Vec<SpeedSegment> {
    if freezes.is_empty() {
        return speed_segments_for_window(
            regions, source_start_sec, source_end_sec, output_start_sec, fps,
        );
    }
    if !fps.is_finite() || fps <= 0.0 {
        return Vec::new();
    }
    let mut holds: Vec<_> = freezes
        .iter()
        .filter(|hold| {
            hold.source_sec >= source_start_sec
                && hold.source_sec < source_end_sec
                && (1.0..=5.0).contains(&hold.duration_sec)
        })
        .collect();
    holds.sort_by(|a, b| a.source_sec.total_cmp(&b.source_sec));

    let mut spans = Vec::new();
    let mut source_sec = source_start_sec;
    let mut output_sec = output_start_sec;
    for hold in holds {
        spans.extend(speed_segments_for_window(
            regions, source_sec, hold.source_sec, output_sec, fps,
        ));
        output_sec = spans.last().map_or(output_sec, SpeedSegment::output_end_sec);
        let first_frame = frames_due(output_sec, fps);
        spans.push(SpeedSegment {
            start_sec: hold.source_sec,
            end_sec: hold.source_sec,
            speed: 1.0,
            output_start_sec: output_sec,
            first_frame,
            frame_count: frames_due(output_sec + hold.duration_sec, fps).saturating_sub(first_frame),
            hold_duration_sec: hold.duration_sec,
        });
        source_sec = hold.source_sec;
        output_sec += hold.duration_sec;
    }
    spans.extend(speed_segments_for_window(
        regions, source_sec, source_end_sec, output_sec, fps,
    ));
    spans
}

#[cfg(test)]
mod freeze_frame_tests {
    use super::*;
    use crate::scene::SceneFreezeFrame;

    #[test]
    fn freeze_inserts_output_frames_inside_a_speed_span() {
        let speeds = [SceneSpeedRegion {
            clip_index: Some(0),
            start_sec: 0.0,
            end_sec: 4.0,
            speed: 2.0,
        }];
        let hold = SceneFreezeFrame { clip_index: 0, source_sec: 1.0, duration_sec: 2.0 };
        let spans = segments_with_freeze_frames(&speeds, &[hold], 0.0, 4.0, 0.0, 30.0);
        assert_eq!(spans.len(), 3);
        let still = spans[1];
        assert_eq!(still.first_frame, 15);
        assert_eq!(still.frame_count, 60);
        assert_eq!(still.start_sec, still.end_sec, "the audio mixer consumes no source samples");
        assert_eq!(still.source_time(0, 30.0), 1.0);
        assert_eq!(still.source_time(59, 30.0), 1.0);
        assert_eq!(spans[2].first_frame, 75);
        assert_eq!(spans[2].source_time(0, 30.0), 1.0);
        assert_eq!(spans[2].output_end_sec(), 4.0);
    }

    #[test]
    fn a_hold_at_a_shared_boundary_belongs_only_to_the_following_window() {
        let holds = [SceneFreezeFrame { clip_index: 0, source_sec: 1.0, duration_sec: 1.0 }];
        let before = segments_with_freeze_frames(&[], &holds, 0.0, 1.0, 0.0, 24.0);
        let after = segments_with_freeze_frames(&[], &holds, 1.0, 2.0, 1.0, 24.0);
        assert_eq!(before.len(), 1);
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].first_frame, 24);
        assert_eq!(after[1].first_frame, 48);
    }

    #[test]
    fn a_hold_inserts_silence_without_consuming_recorded_audio() {
        use crate::audio::{stretch_clip_pcm_by_speed, AUDIO_OUTPUT_SAMPLE_RATE};

        let holds = [SceneFreezeFrame { clip_index: 0, source_sec: 1.0, duration_sec: 1.0 }];
        let spans = segments_with_freeze_frames(&[], &holds, 0.0, 2.0, 0.0, 30.0);
        let second = AUDIO_OUTPUT_SAMPLE_RATE as usize;
        let input: Vec<f32> = [vec![0.25; second], vec![0.5; second]].concat();
        let mixed = stretch_clip_pcm_by_speed(&[input.clone(), input], &spans, 30.0);
        assert_eq!(mixed[0].len(), second * 3);
        assert!(mixed[0][..second].iter().all(|&sample| sample == 0.25));
        assert!(mixed[0][second..second * 2].iter().all(|&sample| sample == 0.0));
        assert!(mixed[0][second * 2..].iter().all(|&sample| sample == 0.5));
    }
}

/// Multiplicateur de vitesse actif au temps source `t` (temps ABSOLU de la source, même
/// convention que `SceneSpeedRegion.start_sec`/`end_sec` — pas de fenêtre de clip à soustraire).
/// 1.0 hors de toute région. Utilisé par la preview live (`live.rs`) pour moduler le nombre de
/// frames décodées par tick réel — contrairement à `speed_segments_for_window` (export), qui a
/// besoin de pré-découper toute la fenêtre en spans pour connaître le compte de frames total à
/// l'avance, la lecture live avance tick par tick et n'a besoin que de la vitesse "maintenant".
///
/// BUG corrigé : ignorait `region.clip_index`, filtrant seulement par recouvrement temporel sur
/// la scène BRUTE (non filtrée par clip) — dès qu'un projet a plus d'un clip, deux clips peuvent
/// tout à fait partager la même fenêtre de temps source (chacun démarrant près de t=0 de son
/// propre fichier, cas courant), et la région du MAUVAIS clip matchait alors silencieusement (ou
/// aucune ne matchait quand le clip actif est censé être couvert par une région tournée d'un
/// autre index). Même garde-fou que `Scene::for_clip_window`'s `belongs` (scene.rs) : accepte la
/// région seulement si `clip_index` est absent (vieux payload) OU vaut `active_clip_index`.
pub fn speed_at(regions: &[SceneSpeedRegion], active_clip_index: usize, t: f64) -> f64 {
    for region in regions {
        let belongs = region
            .clip_index
            .map(|i| i == active_clip_index)
            .unwrap_or(true);
        if belongs && t >= region.start_sec && t < region.end_sec {
            if region.speed.is_finite() && region.speed > 0.0 {
                return region.speed;
            }
            return 1.0;
        }
    }
    1.0
}

/// Le temps PROGRAMME (secondes de sortie) d'un clip, en fonction de son temps source.
///
/// L'export le connaît sans calcul : c'est `frames / out_fps`, le compteur de
/// `walk_composited_timeline`. La preview n'a pas ce compteur — sa lecture libre avance au pts
/// du décodeur et le renderer ne pousse un seek qu'en pause — donc elle le RECONSTRUIT depuis
/// la scène : la fin programme des clips précédents, puis les spans de vitesse du clip actif,
/// avec les mêmes `speed_segments_for_window` que l'export. Pour un temps source que l'export
/// vise (`SpeedSegment::source_time`), `at` rend exactement `k / fps`, `k` la frame programme.
///
/// Fonction pure du temps source : la même image donne le même temps programme, qu'on y
/// arrive en lecture ou par un seek. C'est tout ce que l'horloge garantit — pas un intégrateur.
///
/// ponytail: fenêtres déclarées, pas bornées à la durée réelle du fichier comme le fait
/// l'export (`available_duration_sec`) ; une source plus courte que sa fenêtre décale les
/// clips suivants d'autant. Même limite que `outputFrameCount.ts`.
#[derive(Debug, Clone)]
pub struct ProgrammeClock {
    /// Première frame programme du clip.
    frames_before: u64,
    segments: Vec<SpeedSegment>,
    fps: f64,
}

impl ProgrammeClock {
    /// `None` si l'index ne désigne aucun clip ou si `fps` n'est pas utilisable.
    pub fn for_clip(scene: &crate::scene::Scene, clip_index: usize, fps: f64) -> Option<Self> {
        if !fps.is_finite() || fps <= 0.0 || clip_index >= scene.clips.len() {
            return None;
        }
        // Même appartenance que `Scene::for_clip_window` : l'index décide quand il est là,
        // sinon le chevauchement de fenêtre (que `speed_segments_for_window` filtre déjà).
        let segments_of = |i: usize, output_start_sec: f64| {
            let clip = &scene.clips[i];
            let regions: Vec<SceneSpeedRegion> = scene
                .speed_regions
                .iter()
                .filter(|r| r.clip_index.map(|c| c == i).unwrap_or(true))
                .copied()
                .collect();
            speed_segments_for_window(
                &regions,
                clip.source_start_sec,
                clip.source_end_sec,
                output_start_sec,
                fps,
            )
        };
        // Les clips précédents, enchaînés comme dans la marche d'export.
        let mut output_sec = 0.0;
        for i in 0..clip_index {
            if let Some(last) = segments_of(i, output_sec).last() {
                output_sec = last.output_end_sec();
            }
        }
        Some(Self {
            frames_before: frames_due(output_sec, fps),
            segments: segments_of(clip_index, output_sec),
            fps,
        })
    }

    /// Temps programme au temps source `source_sec` du clip. Borné à la fenêtre du clip :
    /// avant, le premier frame ; après (ou sous une coupe en fin), le premier du clip suivant.
    pub fn at(&self, source_sec: f64) -> f64 {
        let mut frames = self.frames_before;
        for s in &self.segments {
            let next = s.first_frame + s.frame_count;
            if source_sec < s.end_sec {
                let k = (s.output_start_sec + (source_sec - s.start_sec).max(0.0) / s.speed)
                    * self.fps;
                return k.clamp(s.first_frame as f64, next as f64) / self.fps;
            }
            frames = next;
        }
        frames as f64 / self.fps
    }
}

/// Le temps que le spectateur voit passer, en fonction du temps source du clip : ∫ dt / vitesse,
/// à une constante près. Les transitions de zoom et de Full Camera se mesurent sur cette horloge :
/// une speed region accélère le contenu, pas le mouvement de caméra, donc un zoom dure autant à
/// l'écran à 1× qu'à 4× (issue #683). Le palier d'une région reste en temps source : il couvre ce
/// qu'elle montre et défile avec.
///
/// Continue, contrairement à `ProgrammeClock` qui compte des frames entières : une enveloppe ne
/// doit pas marcher d'escalier. Seules les différences servent, d'où l'origine libre. Les
/// recouvrements sont tranchés comme dans `speed_segments_for_window` : la région qui commence
/// d'abord garde la portion commune.
#[derive(Debug, Clone, Default)]
pub struct ScreenClock {
    /// `(début, fin, vitesse)` en temps source, triés et disjoints.
    spans: Vec<(f64, f64, f64)>,
}

impl ScreenClock {
    /// L'horloge du clip `clip_index`, avec la même appartenance que `speed_at`.
    pub fn new(regions: &[SceneSpeedRegion], clip_index: usize) -> Self {
        let mut spans: Vec<(f64, f64, f64)> = regions
            .iter()
            .filter(|r| r.clip_index.map(|i| i == clip_index).unwrap_or(true))
            .map(|r| {
                let speed = if r.speed.is_finite() && r.speed > 0.0 {
                    r.speed
                } else {
                    1.0
                };
                (r.start_sec, r.end_sec, speed)
            })
            .collect();
        spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut covered_to = f64::NEG_INFINITY;
        spans.retain_mut(|(start, end, _)| {
            *start = start.max(covered_to);
            let keep = *end > *start;
            if keep {
                covered_to = *end;
            }
            keep
        });
        Self { spans }
    }

    /// Temps écran au temps source `t`, en secondes.
    pub fn at(&self, t: f32) -> f32 {
        let t = t as f64;
        let mut screen = t;
        for &(start, end, speed) in &self.spans {
            if t <= start {
                break;
            }
            screen -= (t.min(end) - start) * (1.0 - 1.0 / speed);
        }
        screen as f32
    }

    /// L'inverse de `at` : le temps source affiché à l'instant écran `screen`. C'est ce qui donne
    /// la frame précédente d'une frontière de vitesse, où la vitesse courante ne dit rien du pas.
    pub fn source_at(&self, screen: f32) -> f32 {
        let screen = screen as f64;
        // Avance de la source sur l'écran, cumulée sur les spans déjà franchis.
        let mut lead = 0.0;
        for &(start, end, speed) in &self.spans {
            let screen_start = start - lead;
            if screen <= screen_start {
                break;
            }
            let screen_end = screen_start + (end - start) / speed;
            if screen < screen_end {
                return (start + (screen - screen_start) * speed) as f32;
            }
            lead += (end - start) * (1.0 - 1.0 / speed);
        }
        (screen + lead) as f32
    }
}

fn push_speed_segment(
    spans: &mut Vec<SpeedSegment>,
    start_sec: f64,
    end_sec: f64,
    speed: f64,
    output_sec: &mut f64,
    fps: f64,
) {
    let duration = end_sec - start_sec;
    if duration <= MIN_SPEED_SEGMENT_SEC {
        return;
    }
    let output_start_sec = *output_sec;
    *output_sec += duration / speed;
    let first_frame = frames_due(output_start_sec, fps);
    spans.push(SpeedSegment {
        start_sec,
        end_sec,
        speed,
        output_start_sec,
        first_frame,
        frame_count: frames_due(*output_sec, fps).saturating_sub(first_frame),
        hold_duration_sec: 0.0,
    });
}

// mêmes fenêtres de transition que le web (TRANSITION_WINDOW_MS etc., converties en secondes).
const TRANSITION_WINDOW_S: f32 = 1.01505;
const FULLSCREEN_LEAD_OUT_WINDOW_S: f32 = TRANSITION_WINDOW_S * 1.5;
// Durée d'un zoom à l'écran selon l'échelle visée, cf. `zoom_transition_s` ; miroir de
// `ZOOM_TRANSITION_BASE_MS` / `ZOOM_TRANSITION_PER_LN_MS` (TS).
const ZOOM_TRANSITION_BASE_S: f32 = 0.6;
const ZOOM_TRANSITION_PER_LN_S: f32 = 0.55;
// ω·T du ressort de `ease_spring` : assez haut pour que la fin de fenêtre soit à l'arrêt (1,5 %
// du pic), assez bas pour ne pas figer la seconde moitié.
pub(crate) const SPRING_OMEGA_T: f32 = 7.0;
// port de `CHAINED_ZOOM_PAN_GAP_MS` / `CONNECTED_ZOOM_PAN_DURATION_MS` (TS).
const CHAINED_ZOOM_PAN_GAP_S: f32 = 1.5;
const CONNECTED_ZOOM_PAN_DURATION_S: f32 = 1.0;

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn sample_cubic_bezier(a1: f32, a2: f32, t: f32) -> f32 {
    let o = 1.0 - t;
    3.0 * a1 * o * o * t + 3.0 * a2 * o * t * t + t * t * t
}

fn sample_cubic_bezier_derivative(a1: f32, a2: f32, t: f32) -> f32 {
    let o = 1.0 - t;
    3.0 * a1 * o * o + 6.0 * (a2 - a1) * o * t + 3.0 * (1.0 - a2) * t * t
}

/// Port direct de `cubicBezier` (TS) : Newton-Raphson puis bissection de repli.
pub(crate) fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let target_x = clamp01(t);
    let mut solved_t = target_x;
    for _ in 0..8 {
        let cur_x = sample_cubic_bezier(x1, x2, solved_t) - target_x;
        let cur_d = sample_cubic_bezier_derivative(x1, x2, solved_t);
        if cur_x.abs() < 1e-6 || cur_d.abs() < 1e-6 {
            break;
        }
        solved_t -= cur_x / cur_d;
    }
    let (mut lower, mut upper) = (0.0f32, 1.0f32);
    solved_t = clamp01(solved_t);
    for _ in 0..10 {
        let cur_x = sample_cubic_bezier(x1, x2, solved_t);
        if (cur_x - target_x).abs() < 1e-6 {
            break;
        }
        if cur_x < target_x {
            lower = solved_t;
        } else {
            upper = solved_t;
        }
        solved_t = (lower + upper) * 0.5;
    }
    sample_cubic_bezier(y1, y2, solved_t)
}

/// Port de `easeOutScreenStudio` (TS) : cubic-bezier(0.16, 1, 0.3, 1).
fn ease_out_screen_studio(t: f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0, t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// L'échelle entre `a` et `b`, interpolée en log : un zoom se perçoit en rapport (passer de 1× à
/// 2× se lit comme de 2× à 4×), donc le rythme d'une transition ne dépend plus du niveau visé.
/// Linéaire, 1× → 5× faisait les trois quarts du chemin perçu dans le premier quart du trajet.
fn scale_lerp(a: f32, b: f32, t: f32) -> f32 {
    let a = a.max(1e-3);
    a * (b.max(1e-3) / a).powf(t)
}

/// Montée d'un ressort critique (sans rebond), ramenée pile sur [0, 1] à la fin de la fenêtre :
/// vitesse nulle au départ, donc pas d'à-coup, et arrivée amortie. L'ancienne courbe du zoom
/// (cubic-bezier(0.16, 1, 0.3, 1)) partait à pleine vitesse dès la première frame.
pub(crate) fn ease_spring(t: f32) -> f32 {
    let x = SPRING_OMEGA_T * clamp01(t);
    let end = 1.0 - (1.0 + SPRING_OMEGA_T) * (-SPRING_OMEGA_T).exp();
    (1.0 - (1.0 + x) * (-x).exp()) / end
}

/// Durée d'une transition de zoom à l'écran vers `scale` : ~0,7 s pour 1,25×, ~0,9 s pour 1,8×
/// (le défaut), ~1,5 s pour 5×. Elle croît avec le log de l'échelle, comme la distance perçue, en
/// gardant un plancher pour qu'un petit zoom ne passe pas en coup de vent. Pic de vitesse perçue :
/// 0,8 à 2,9 e-folds/s selon le niveau, contre 1 à 16 avec l'ancienne fenêtre fixe (issue #683).
fn zoom_transition_s(scale: f32) -> f32 {
    ZOOM_TRANSITION_BASE_S + ZOOM_TRANSITION_PER_LN_S * scale.max(1.0).ln()
}

/// Port de `computeRegionStrength` (TS, `zoomRegionUtils.ts`) : 0 hors fenêtre, ease-in qui
/// arrive pile à `startSec` (le zoom est en place quand la région commence), plein régime pendant
/// la région, ease-out qui part de `endSec`. Les deux transitions durent `zoom_transition_s`.
/// `t` est le temps source échantillonné par le pipeline, donc l'enveloppe reste alignée quand
/// une speed region répète ou saute des frames ; ses fenêtres, elles, se mesurent sur l'horloge
/// écran (`ScreenClock`).
///
/// `under_trim` coupe les enveloppes : la région vit sous une coupe, donc pleine force sur son
/// span et rien en dehors. Sans ça son ease-in (jusqu'à 1,5 s AVANT `start_sec`) et son ease-out
/// déborderaient sur les frames GARDÉES de part et d'autre du trim — un zoom que l'export ne
/// rendra jamais, visible dans la preview juste à côté de la coupe. Cf. `SceneZoomRegion`.
fn zoom_region_strength(region: &SceneZoomRegion, t: f32, clock: &ScreenClock) -> f32 {
    let start = region.start_sec as f32;
    let end = region.end_sec as f32;
    if region.under_trim {
        return if t >= start && t < end { 1.0 } else { 0.0 };
    }
    let (start, end, t) = (clock.at(start), clock.at(end), clock.at(t));
    let window = zoom_transition_s(region.scale);
    if t < start - window || t > end + window {
        return 0.0;
    }
    if t < start {
        return ease_spring((t - (start - window)) / window);
    }
    if t <= end {
        return 1.0;
    }
    1.0 - ease_spring((t - end) / window)
}

/// Facteur d'opacité du curseur (0.0..1.0) induit par les régions de zoom ayant `hide_cursor = true`.
/// Si aucune région masquant le curseur n'est active, retourne 1.0.
/// S'estompe avec l'ease-in du zoom (1.0 -> 0.0) et réapparaît avec l'ease-out (0.0 -> 1.0).
/// En cas de transition chaînée (connected pan), suit le même enchaînement que `zoom_state_at`.
pub fn zoom_cursor_alpha(regions: &[SceneZoomRegion], t: f32, clock: &ScreenClock) -> f32 {
    if regions.is_empty() || !regions.iter().any(|r| r.hide_cursor) {
        return 1.0;
    }
    let pairs = connected_pairs(regions, clock);
    let screen_t = clock.at(t);

    // 1) transition chaînée : pan lissé de la région courante vers la suivante.
    for &(ci, ni, t_start, t_end) in &pairs {
        if screen_t < t_start || screen_t > t_end {
            continue;
        }
        let progress =
            ease_connected_pan(clamp01((screen_t - t_start) / (t_end - t_start).max(1e-3)));
        let cur_alpha = if regions[ci].hide_cursor { 0.0 } else { 1.0 };
        let next_alpha = if regions[ni].hide_cursor { 0.0 } else { 1.0 };
        return lerp(cur_alpha, next_alpha, progress).clamp(0.0, 1.0);
    }

    // 2) palier chaîné : entre la fin de la transition et le début officiel de la région
    // suivante, celle-ci est déjà pleinement active (anticipe son propre ease-in).
    for &(_, ni, _, t_end) in &pairs {
        let next = &regions[ni];
        if screen_t > t_end && t < next.start_sec as f32 {
            return if next.hide_cursor { 0.0 } else { 1.0 };
        }
    }

    // 3) région dominante indépendante — exclut celles déjà couvertes par une transition/palier
    // chaîné ci-dessus.
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in regions.iter().enumerate() {
        let outgoing_past_end = pairs
            .iter()
            .any(|&(ci, _, _, _)| ci == i && t > regions[i].end_sec as f32);
        let incoming_before_transition_end = pairs
            .iter()
            .any(|&(_, ni, _, t_end)| ni == i && screen_t < t_end);
        if outgoing_past_end || incoming_before_transition_end {
            continue;
        }
        let s = zoom_region_strength(r, t, clock);
        if s <= 0.0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((bi, bs)) => s > bs || (s == bs && r.start_sec > regions[bi].start_sec),
        };
        if better {
            best = Some((i, s));
        }
    }

    match best {
        Some((i, strength)) => {
            if regions[i].hide_cursor {
                (1.0 - strength).clamp(0.0, 1.0)
            } else {
                1.0
            }
        }
        None => 1.0,
    }
}

/// État de zoom complet au temps `t` : échelle, focus, ET tilt 3D (degrés X/Y/Z — rendu en
/// pixel shader par `compositor.rs`, ce module ne fait que le calcul temporel).
pub struct ZoomState {
    pub scale: f32,
    /// Force de la région (0..1) : plein régime sur son span et sur les transitions/paliers
    /// chaînés, 0 hors zoom. C'est l'enveloppe du zoom — le rétrécissement réactif de la webcam
    /// (`reactive_scale`) s'y accroche pour animer sa taille, au lieu de suivre la profondeur.
    pub strength: f32,
    pub focus: [f32; 2],
    pub rotation: [f32; 3],
    /// À quel point un préset 3D est installé (0..1) : la force de la région quand elle en porte
    /// un, 0 sinon ; interpolé entre deux régions chaînées, et refermé en milieu de course
    /// quand leurs présets diffèrent. C'est la porte de `dynamic_tilt` (`tilt_gate`).
    pub tilt: f32,
    /// Poids de la caméra réelle (`camera.rs`, 0..1) : la force de la région `orbit`, 0
    /// sinon. Jamais non nul en même temps que `rotation` (cf. la transition chaînée).
    pub camera: f32,
    /// Où la caméra vise, 0..1 dans le recadrage, déjà pondéré par `camera` (le centre à 0).
    pub aim: [f32; 2],
    /// Le pointeur lissé qui place l'œil sur son orbite, 0..1 dans le recadrage, pondéré de même.
    pub orbit: [f32; 2],
}

const IDENTITY_ZOOM: ZoomState = ZoomState {
    scale: 1.0,
    strength: 0.0,
    focus: [0.5, 0.5],
    rotation: [0.0, 0.0, 0.0],
    tilt: 0.0,
    camera: 0.0,
    aim: [0.5, 0.5],
    orbit: [0.5, 0.5],
};

/// Ce que le champ `rotation` d'une région demande.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Camera {
    /// Pas de préset (ou un préset inconnu) : écran droit.
    Flat,
    /// Un angle fixe : `iso`, `left`, `right`. L'écran est incliné devant la caméra.
    Fixed([f32; 3]),
    /// `orbit` : l'écran est immobile, une caméra réelle tourne autour de lui (`camera.rs`), avec
    /// le pointeur en focus auto, posée par le point de focus en manuel.
    Orbit,
}

fn camera_for(rotation: &Option<String>) -> Camera {
    match rotation.as_deref() {
        Some("orbit") => Camera::Orbit,
        _ => match rotation3d_for(rotation) {
            r if is_identity_rotation(r) => Camera::Flat,
            r => Camera::Fixed(r),
        },
    }
}

/// Ce que l'orbite en focus auto lit de la scène : la piste curseur (celle de la parallaxe,
/// donc `None` curseur masqué, comme à l'export), le recadrage du clip actif dans le repère
/// normalisé du curseur (`[x0, y0, x1, y1]`) et sa fenêtre source `[début, fin)`. Le zoom à plat
/// en focus auto lit le même recadrage (`resolve_focus`), avec sa propre piste.
#[derive(Clone, Copy)]
pub struct CameraFrame<'a> {
    pub track: Option<&'a CursorTrack>,
    pub crop: [f32; 4],
    pub window: [f32; 2],
}

impl CameraFrame<'static> {
    /// Sans piste : la caméra vise le centre, à sa pose de repos.
    pub const NONE: CameraFrame<'static> = CameraFrame {
        track: None,
        crop: WHOLE_FRAME,
        window: [f32::NEG_INFINITY, f32::INFINITY],
    };
}

/// L'angle fixe d'une région, nul sans préset ou sous la caméra réelle.
fn fixed_rotation(region: &SceneZoomRegion) -> [f32; 3] {
    match camera_for(&region.rotation) {
        Camera::Fixed(r) => r,
        Camera::Flat | Camera::Orbit => [0.0; 3],
    }
}

/// 1 si la région porte un angle fixe, 0 sinon : la porte de la parallaxe et de l'impact.
fn fixed_flag(region: &SceneZoomRegion) -> f32 {
    if matches!(camera_for(&region.rotation), Camera::Fixed(_)) {
        1.0
    } else {
        0.0
    }
}

/// 1 si la région porte la caméra réelle, 0 sinon.
fn orbit_flag(region: &SceneZoomRegion) -> f32 {
    if camera_for(&region.rotation) == Camera::Orbit {
        1.0
    } else {
        0.0
    }
}

/// Ce que l'orbite d'une région lit à `t`, non pondéré : le pointeur lissé en focus auto, le point
/// de focus de la région en manuel. Le centre hors orbite.
fn orbit_at(region: &SceneZoomRegion, t: f32, frame: &CameraFrame) -> Follow {
    match camera_for(&region.rotation) {
        Camera::Orbit if region.focus_mode.as_deref() == Some("auto") => {
            crate::camera::follow(frame, t, region.scale)
        }
        Camera::Orbit => crate::camera::fixed([region.focus_x, region.focus_y], region.scale),
        Camera::Flat | Camera::Fixed(_) => Follow::CENTRE,
    }
}

/// Un point 0..1 pondéré par le poids de la caméra : le centre à 0.
fn weighted(p: [f32; 2], camera: f32) -> [f32; 2] {
    p.map(|a| 0.5 + (a - 0.5) * camera)
}

/// Port de `easeConnectedPan` (TS) : cubic-bezier(0.1, 0, 0.2, 1).
fn ease_connected_pan(t: f32) -> f32 {
    cubic_bezier(0.1, 0.0, 0.2, 1.0, t)
}

/// Port de `getRotation3D`/`ROTATION_3D_PRESETS` (TS, `types.ts`) — degrés (rotationX, Y, Z).
/// Angles des présets, en degrés X/Y/Z.
///
/// Les valeurs d'origine (iso [-10,-16,0], left [0,-22,0], right [0,22,0]) produisaient un quad
/// dont AU MOINS UNE ARÊTE tombait à moins de 0.1° d'un axe de l'image : les deux bords verticaux
/// pour left/right (une rotation Y pure laisse les verticales verticales — c'est de la géométrie,
/// pas un réglage), le bord haut pour iso, dont la remontée due au rotateX était annulée par la
/// division perspective à cette distance-là.
///
/// Une arête parfaitement verticale qui traverse du texte est indiscernable d'un `overflow:
/// hidden`. C'est ce qui a été rapporté trois fois comme « une troncature de l'enregistrement »,
/// alors que le plan était rendu en entier — mesuré au pixel sur un export 1920×1080 : bord droit
/// à 1539, coin calculé à 1540, arrondis présents aux quatre coins.
///
/// Chaque préset a donc ses trois composantes, choisies pour qu'aucune arête ne s'approche d'un
/// axe à moins de 2° (cf. `no_preset_has_an_axis_aligned_edge`).
///
/// `left` EST l'`iso` de la v1.13.0, à la valeur près : tourné vers la gauche et vu d'en haut, avec
/// son léger roulis. `right` en est le miroir (lacet et roulis inversés). `iso` n'est plus proposé
/// et se lit comme `left` (côté app : `readRotation3DPreset`, et ici par sécurité), donc un projet
/// qui le porte rend exactement comme avant.
fn rotation3d_for(rotation: &Option<String>) -> [f32; 3] {
    match rotation.as_deref() {
        Some("left" | "iso") => [-12.0, -18.0, -2.0],
        Some("right") => [-12.0, 18.0, 2.0],
        _ => [0.0, 0.0, 0.0],
    }
}

fn lerp_rotation3d(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

/// Les trois segments d'une flèche d'annotation, en unités du viewBox SVG (0..100), repris
/// VERBATIM des tracés de `ArrowSvgs.tsx` : hampe puis deux barbes, toutes à bouts ronds. Garder
/// les mêmes nombres est ce qui garantit que le rendu natif et la preview dessinent la même
/// flèche — inutile de réinventer une géométrie « équivalente ».
pub fn arrow_segments_viewbox(direction: &str) -> [[f32; 4]; 3] {
    match direction {
        "up" => [
            [50.0, 20.0, 50.0, 80.0],
            [50.0, 20.0, 35.0, 35.0],
            [50.0, 20.0, 65.0, 35.0],
        ],
        "down" => [
            [50.0, 20.0, 50.0, 80.0],
            [50.0, 80.0, 35.0, 65.0],
            [50.0, 80.0, 65.0, 65.0],
        ],
        "left" => [
            [80.0, 50.0, 20.0, 50.0],
            [20.0, 50.0, 35.0, 35.0],
            [20.0, 50.0, 35.0, 65.0],
        ],
        "up-right" => [
            [25.0, 75.0, 75.0, 25.0],
            [75.0, 25.0, 53.8, 25.0],
            [75.0, 25.0, 75.0, 46.2],
        ],
        "up-left" => [
            [75.0, 75.0, 25.0, 25.0],
            [25.0, 25.0, 25.0, 46.2],
            [25.0, 25.0, 46.2, 25.0],
        ],
        "down-right" => [
            [25.0, 25.0, 75.0, 75.0],
            [75.0, 75.0, 75.0, 53.8],
            [75.0, 75.0, 53.8, 75.0],
        ],
        "down-left" => [
            [75.0, 25.0, 25.0, 75.0],
            [25.0, 75.0, 46.2, 75.0],
            [25.0, 75.0, 25.0, 53.8],
        ],
        // "right" et tout ce qui n'est pas reconnu — même défaut que le schéma côté app.
        _ => [
            [20.0, 50.0, 80.0, 50.0],
            [80.0, 50.0, 65.0, 35.0],
            [80.0, 50.0, 65.0, 65.0],
        ],
    }
}

/// Passe les segments du viewBox aux px locaux du quad, et rend la demi-épaisseur du trait.
///
/// Le SVG n'a pas de `preserveAspectRatio` explicite, donc il vaut `xMidYMid meet` : mise à
/// l'échelle **uniforme** au plus petit côté, centrée. La flèche n'est donc jamais étirée quand la
/// boîte n'est pas carrée, et `strokeWidth` suit la même échelle — c'est pour ça qu'il n'a pas
/// besoin de la convention de proportionnalité du `fontSize` : il est déjà exprimé dans le
/// viewBox, donc déjà relatif à la boîte.
pub fn arrow_local_geometry(
    direction: &str,
    stroke_width_viewbox: f32,
    quad_px: [f32; 2],
) -> ([[f32; 4]; 3], f32) {
    let scale = quad_px[0].min(quad_px[1]) / 100.0;
    let off = [
        (quad_px[0] - 100.0 * scale) * 0.5,
        (quad_px[1] - 100.0 * scale) * 0.5,
    ];
    let to_local = |v: [f32; 4]| {
        [
            off[0] + v[0] * scale,
            off[1] + v[1] * scale,
            off[0] + v[2] * scale,
            off[1] + v[3] * scale,
        ]
    };
    let segments = arrow_segments_viewbox(direction);
    let half_stroke = (stroke_width_viewbox.max(0.0) * scale) * 0.5;
    (
        [
            to_local(segments[0]),
            to_local(segments[1]),
            to_local(segments[2]),
        ],
        half_stroke,
    )
}

/// Focus effectif d'une région à `t` : sa position fixe, sauf en mode "auto" où elle suit la
/// télémétrie curseur (port de `getResolvedFocus`, sans le clamp — le crop-window de
/// `compositor.rs` clampe déjà après coup, cf. `su0.clamp(...)`, donc redondant ici).
///
/// Le focus se lit dans le recadrage `crop` du clip actif (`screen_source_rect`) : le suivi auto
/// y ramène donc la piste, qui est dans le repère de l'image entière.
fn resolve_focus(
    region: &SceneZoomRegion,
    t: f32,
    cursor: Option<&CursorTrack>,
    crop: [f32; 4],
    clock: &ScreenClock,
) -> [f32; 2] {
    // Sous la caméra réelle, le cadrage vient de sa visée (`orbit_at`), en auto comme en manuel :
    // la boîte zoome sur son centre, sans glissement 2D. Chaînée à une région plate, la
    // transition glisse donc vers le focus de celle-ci sans saut.
    if camera_for(&region.rotation) == Camera::Orbit {
        return [0.5, 0.5];
    }
    if region.focus_mode.as_deref() == Some("auto") {
        if let Some(track) = cursor {
            // La piste LISSÉE, avec une zone morte au centre de la vue zoomée (`follow_in_view`) :
            // la vue ne bouge que quand le pointeur en sort. Suivre la télémétrie brute, ou chaque
            // petit geste, donne un pan nerveux. Le filtre part du début de l'ease-in de la région,
            // un instant fixe : preview et export rejouent la même chose. L'ease-in se mesure à
            // l'écran (`zoom_region_strength`), son début se ramène donc à la source par l'horloge.
            let window = zoom_transition_s(region.scale);
            let t0 = clock.source_at(clock.at(region.start_sec as f32) - window);
            let t_end = if region.under_trim {
                region.end_sec as f32
            } else {
                clock.source_at(clock.at(region.end_sec as f32) + window)
            };
            if let Some((cx, cy)) = track.follow_in_view(t0, t, t_end, region.scale, crop) {
                return [cx, cy];
            }
        }
    }
    [region.focus_x, region.focus_y]
}

/// Paires de régions adjacentes assez proches pour être chaînées (port de
/// `getConnectedRegionPairs`, TS) : (index courant, index suivant, début transition, fin
/// transition), en secondes ÉCRAN (`ScreenClock`) — l'écart et le pan se mesurent à l'écran.
/// Indices dans `regions` (pas d'id nécessaire — contrairement au
/// web qui matche par `region.id` car il travaille sur des objets isolés, ici tout vient du
/// même slice donc les positions suffisent).
///
/// Les régions `under_trim` sont exclues du chaînage, des DEUX côtés : leur contenu est coupé au
/// rendu, donc un pan lissé vers (ou depuis) l'une d'elles ferait bouger des frames gardées au
/// nom d'une région que l'export ne joue pas. Elles restent des régions dominantes indépendantes,
/// sèches sur leur propre span (cf. `zoom_region_strength`).
fn connected_pairs(
    regions: &[SceneZoomRegion],
    clock: &ScreenClock,
) -> Vec<(usize, usize, f32, f32)> {
    let mut order: Vec<usize> = (0..regions.len())
        .filter(|&i| !regions[i].under_trim)
        .collect();
    order.sort_by(|&a, &b| {
        regions[a]
            .start_sec
            .partial_cmp(&regions[b].start_sec)
            .unwrap()
    });
    let mut pairs = Vec::new();
    for w in order.windows(2) {
        let (ci, ni) = (w[0], w[1]);
        let transition_start = clock.at(regions[ci].end_sec as f32);
        let gap = clock.at(regions[ni].start_sec as f32) - transition_start;
        if gap <= CHAINED_ZOOM_PAN_GAP_S {
            pairs.push((
                ci,
                ni,
                transition_start,
                transition_start + CONNECTED_ZOOM_PAN_DURATION_S,
            ));
        }
    }
    pairs
}

/// Whether the same uninterrupted zoom is still running after `since` (source time).
/// Uses the zoom sampler's envelope duration, screen clock and connected-pan graph.
/// Once the image settles, a later independent zoom must not inherit a former layout's clip.
pub fn zoom_continues_since(
    regions: &[SceneZoomRegion],
    since: f32,
    t: f32,
    clock: &ScreenClock,
) -> bool {
    if regions.is_empty() || t < since { return false; }
    let (since, t) = (clock.at(since), clock.at(t));
    let mut spans: Vec<(f32, f32)> = regions.iter().map(|r| {
        let window = if r.under_trim { 0.0 } else { zoom_transition_s(r.scale) };
        (clock.at(r.start_sec as f32) - window, clock.at(r.end_sec as f32) + window)
    }).collect();
    spans.extend(connected_pairs(regions, clock).into_iter().map(|(_, ni, start, end)|
        (start, end.max(clock.at(regions[ni].start_sec as f32)))));
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered_to: Option<f32> = None;
    for (start, end) in spans {
        match covered_to {
            Some(until) if start > until => return false,
            Some(until) => covered_to = Some(until.max(end)),
            None if start < since && since < end => covered_to = Some(end),
            None => continue,
        }
        if covered_to.is_some_and(|until| t < until) { return true; }
    }
    false
}

/// `zoom_state_in` sans speed region ni piste pour l'orbite : ce que les tests comparent.
#[cfg(test)]
pub fn zoom_state_at(
    regions: &[SceneZoomRegion],
    t: f32,
    cursor: Option<&CursorTrack>,
) -> ZoomState {
    zoom_state_in(
        regions,
        t,
        cursor,
        &CameraFrame::NONE,
        &ScreenClock::default(),
    )
}

/// État de zoom au temps `t` (secondes source du clip actif). Port de
/// `findDominantRegion` (TS) : régions chaînées d'abord (transition puis
/// hold), sinon la région "dominante" indépendante la plus forte (ties → la plus récente).
/// Hors de toute région → identité (échelle 1, focus centre, tilt nul).
///
/// `frame` est ce que lit l'orbite en focus auto (sans piste, elle vise le centre) ; `clock`
/// mesure les transitions à l'écran, cf. `ScreenClock`.
pub fn zoom_state_in(
    regions: &[SceneZoomRegion],
    t: f32,
    cursor: Option<&CursorTrack>,
    frame: &CameraFrame,
    clock: &ScreenClock,
) -> ZoomState {
    if regions.is_empty() {
        return IDENTITY_ZOOM;
    }
    let pairs = connected_pairs(regions, clock);
    let screen_t = clock.at(t);

    // 1) transition chaînée : pan lissé de la région courante vers la suivante.
    for &(ci, ni, t_start, t_end) in &pairs {
        if screen_t < t_start || screen_t > t_end {
            continue;
        }
        let progress =
            ease_connected_pan(clamp01((screen_t - t_start) / (t_end - t_start).max(1e-3)));
        let (cur, next) = (&regions[ci], &regions[ni]);
        let cur_focus = resolve_focus(cur, t, cursor, frame.crop, clock);
        let next_focus = resolve_focus(next, t, cursor, frame.crop, clock);
        // Entre deux présets DIFFÉRENTS, la base traverse des poses qu'aucun préset ne valide
        // (left→right passe par Y = 0) : la marge que l'échelle gelée laissait au budget n'y est
        // plus. La porte se ferme donc en milieu de course et ne se rouvre qu'au ras des bouts —
        // 1 − 4p(1−p) vaut 1 en p = 0 et p = 1, donc aucun saut avec la région d'avant ni avec
        // le palier d'après. Cf. `the_chained_sweep_keeps_every_edge_off_axis_and_inside`.
        let (cur_cam, next_cam) = (camera_for(&cur.rotation), camera_for(&next.rotation));
        let crossing = if cur_cam == next_cam {
            1.0
        } else {
            1.0 - 4.0 * progress * (1.0 - progress)
        };
        // Un angle fixe incline l'écran, la caméra réelle le laisse immobile : les deux modèles ne
        // se mélangent pas. Entre eux, la transition passe par l'écran droit à mi-course, l'un
        // s'éteignant sur la première moitié, l'autre s'allumant sur la seconde.
        let split = matches!(
            (cur_cam, next_cam),
            (Camera::Orbit, Camera::Fixed(_)) | (Camera::Fixed(_), Camera::Orbit)
        );
        let (rotation, camera) = if split {
            let (out, into) = (
                (1.0 - 2.0 * progress).max(0.0),
                (2.0 * progress - 1.0).max(0.0),
            );
            let r = fixed_rotation(cur).map(|a| a * out);
            let r = if r == [0.0; 3] {
                fixed_rotation(next).map(|a| a * into)
            } else {
                r
            };
            (r, orbit_flag(cur) * out + orbit_flag(next) * into)
        } else {
            (
                lerp_rotation3d(fixed_rotation(cur), fixed_rotation(next), progress),
                lerp(orbit_flag(cur), orbit_flag(next), progress),
            )
        };
        let (a, b) = (orbit_at(cur, t, frame), orbit_at(next, t, frame));
        let mix =
            |p: [f32; 2], q: [f32; 2]| [lerp(p[0], q[0], progress), lerp(p[1], q[1], progress)];
        return ZoomState {
            scale: scale_lerp(cur.scale, next.scale, progress),
            strength: 1.0,
            focus: [
                lerp(cur_focus[0], next_focus[0], progress),
                lerp(cur_focus[1], next_focus[1], progress),
            ],
            rotation,
            tilt: lerp(fixed_flag(cur), fixed_flag(next), progress) * crossing,
            camera,
            aim: weighted(mix(a.aim, b.aim), camera),
            orbit: weighted(mix(a.orbit, b.orbit), camera),
        };
    }

    // 2) palier chaîné : entre la fin de la transition et le début officiel de la région
    // suivante, celle-ci est déjà pleinement active (anticipe son propre ease-in).
    for &(_, ni, _, t_end) in &pairs {
        let next = &regions[ni];
        if screen_t > t_end && t < next.start_sec as f32 {
            let camera = orbit_flag(next);
            let seen = orbit_at(next, t, frame);
            return ZoomState {
                scale: next.scale,
                strength: 1.0,
                focus: resolve_focus(next, t, cursor, frame.crop, clock),
                rotation: fixed_rotation(next),
                tilt: fixed_flag(next),
                camera,
                aim: weighted(seen.aim, camera),
                orbit: weighted(seen.orbit, camera),
            };
        }
    }

    // 3) région dominante indépendante — exclut celles déjà couvertes par une transition/palier
    // chaîné ci-dessus (sinon leur propre ease-in/out "percerait" à travers la fenêtre chaînée).
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in regions.iter().enumerate() {
        let outgoing_past_end = pairs
            .iter()
            .any(|&(ci, _, _, _)| ci == i && t > regions[i].end_sec as f32);
        let incoming_before_transition_end = pairs
            .iter()
            .any(|&(_, ni, _, t_end)| ni == i && screen_t < t_end);
        if outgoing_past_end || incoming_before_transition_end {
            continue;
        }
        let s = zoom_region_strength(r, t, clock);
        if s <= 0.0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((bi, bs)) => s > bs || (s == bs && r.start_sec > regions[bi].start_sec),
        };
        if better {
            best = Some((i, s));
        }
    }
    match best {
        Some((i, strength)) => {
            let r = &regions[i];
            let focus = resolve_focus(r, t, cursor, frame.crop, clock);
            let scale = scale_lerp(1.0, r.scale, strength);
            // La référence (`zoomTransform.ts`) fait converger le point de focus vers le centre
            // de l'écran LINÉAIREMENT : screen(f) = 0.5 + (f - 0.5)(1 - strength). Passer
            // `lerp(0.5, f, strength)` comme centre de crop ne donne pas ça — le crop mappant
            // screen(f) = 0.5 + (f - centre) * scale, on obtient
            // 0.5 + (f - 0.5)(1 - strength) * scale, soit un facteur en trop qui retient le point
            // loin du centre en milieu de rampe puis le rattrape. Ce balayage parasite se lit
            // comme si une région manuelle suivait le curseur. On inverse donc le mapping pour
            // trouver le centre qui produit la trajectoire de référence.
            let ease = |f: f32| f - (f - 0.5) * (1.0 - strength) / scale.max(1e-3);
            let camera = orbit_flag(r) * strength;
            let seen = orbit_at(r, t, frame);
            ZoomState {
                scale,
                strength,
                focus: [ease(focus[0]), ease(focus[1])],
                rotation: lerp_rotation3d([0.0, 0.0, 0.0], fixed_rotation(r), strength),
                tilt: fixed_flag(r) * strength,
                camera,
                aim: weighted(seen.aim, camera),
                orbit: weighted(seen.orbit, camera),
            }
        }
        None => IDENTITY_ZOOM,
    }
}

/// Port de `computeCameraFullscreenRegionStrength` (TS), avant son ease : phase LINÉAIRE
/// EXACTEMENT contenue dans [startSec, endSec] (contrairement au zoom, qui anticipe avant
/// `startSec`) — montée depuis 0 pile à `startSec`, plein régime, descente jusqu'à 0 pile à
/// `endSec`. Fenêtres bornées à la moitié de la durée de la région pour que les régions courtes
/// s'animent pleinement sans déborder. Fenêtres mesurées à l'écran, comme celles du zoom
/// (`ScreenClock`). Le rect et la bulle y appliquent chacun leur courbe.
///
/// Un morceau coupé par un trim (`continues_before` / `continues_after`) n'a pas de transition
/// du côté de la coupe, bord compris : la région reste plein cadre à travers le trim, montée à
/// son vrai début seulement, descente à sa vraie fin seulement. Le côté restant prend alors tout
/// le span au lieu de sa moitié.
fn camera_fullscreen_region_phase(
    region: &SceneCameraFullscreenRegion,
    t: f32,
    clock: &ScreenClock,
) -> f32 {
    let start = region.start_sec as f32;
    let end = region.end_sec as f32;
    let before_start = if region.continues_before { t < start } else { t <= start };
    let after_end = if region.continues_after { t > end } else { t >= end };
    if before_start || after_end {
        return 0.0;
    }
    let (start, end, t) = (clock.at(start), clock.at(end), clock.at(t));
    let span = end - start;
    let half = span * 0.5;
    let (lead_in, lead_out) = match (region.continues_before, region.continues_after) {
        (false, false) => (TRANSITION_WINDOW_S.min(half), FULLSCREEN_LEAD_OUT_WINDOW_S.min(half)),
        (false, true) => (TRANSITION_WINDOW_S.min(span), 0.0),
        (true, false) => (0.0, FULLSCREEN_LEAD_OUT_WINDOW_S.min(span)),
        (true, true) => (0.0, 0.0),
    };
    let lead_in_end = start + lead_in;
    let lead_out_start = end - lead_out;
    if t < lead_in_end {
        return if lead_in > 0.0 {
            (t - start) / lead_in
        } else {
            1.0
        };
    }
    if t <= lead_out_start {
        return 1.0;
    }
    if lead_out > 0.0 {
        (end - t) / lead_out
    } else {
        0.0
    }
}

/// Phase Full Camera (0..1) au temps `t`. Régions superposées (ne devrait pas arriver, gardé
/// défensif comme le web) → la plus forte gagne.
fn camera_fullscreen_phase_at(
    regions: &[SceneCameraFullscreenRegion],
    t: f32,
    clock: &ScreenClock,
) -> f32 {
    let mut strongest = 0.0f32;
    for r in regions {
        let s = camera_fullscreen_region_phase(r, t, clock);
        if s > strongest {
            strongest = s;
        }
    }
    strongest
}

/// Progrès Full Camera (0..1) au temps `t` : 0 = webcam à sa taille normale, 1 = plein cadre.
pub fn camera_fullscreen_progress_at(
    regions: &[SceneCameraFullscreenRegion],
    t: f32,
    clock: &ScreenClock,
) -> f32 {
    ease_out_screen_studio(camera_fullscreen_phase_at(regions, t, clock))
}

/// Ce qui reste de la bulle PiP (coins arrondis, ombre) au temps `t` : 1 = bulle entière,
/// 0 = plein cadre net. Pas `1 - progrès` : le rect part en ease-out et a fait 90 % du chemin au
/// premier tiers de la montée, donc des coins qui le suivaient étaient carrés presque tout du
/// long, et ne se rearrondissaient qu'à l'arrivée au retour. La bulle tient toute la première
/// moitié de la montée et se dissout dans la seconde, quand la caméra touche déjà les bords ; au
/// retour, elle revient dans la première moitié, avant que la caméra ne quitte le cadre.
pub fn camera_fullscreen_shape_at(
    regions: &[SceneCameraFullscreenRegion],
    t: f32,
    clock: &ScreenClock,
) -> f32 {
    1.0 - smoothstep(0.5, 1.0, camera_fullscreen_phase_at(regions, t, clock))
}

// ============ Rotation 3D (tilt perspective, présets iso/left/right) ================
// Port de `computeRotation3DContainScale` (TS, `types.ts`) — même formule, même ordre de
// composition ("CSS rotateX rotateY rotateZ s'applique droite-à-gauche : Z d'abord, puis Y,
// puis X"). `compositor.rs` s'en sert pour construire le quad tilté (4 coins projetés) rendu
// via un warp bilinéaire inverse en pixel shader (mode 8) — ce module ne fait que la géométrie.

/// `true` si la rotation est (quasi) neutre — mêmes seuils que `isRotation3DIdentity` (TS).
pub fn is_identity_rotation(r: [f32; 3]) -> bool {
    r[0].abs() < 0.01 && r[1].abs() < 0.01 && r[2].abs() < 0.01
}

/// Projette un point local (x0,y0,0) par la rotation 3D `rot` (degrés X/Y/Z) puis la
/// perspective `perspective` (distance en px ; <=0 = orthographique). `None` si le point
/// passe derrière le plan de projection (cas pathologique, comme le `return 1` du TS).
fn project_corner(x0: f32, y0: f32, rot: [f32; 3], perspective: f32) -> Option<(f32, f32)> {
    let (mut px, mut py, pz) = rotate_corner(x0, y0, rot);
    if perspective > 0.0 {
        let denom = perspective - pz;
        if denom <= 0.0 {
            return None;
        }
        let f = perspective / denom;
        px *= f;
        py *= f;
    }
    Some((px, py))
}

/// La rotation seule de `project_corner` : le point local (x0,y0,0) tourné par `rot` (degrés
/// X/Y/Z), AVANT perspective. `z > 0` = vers la caméra (la perspective divise par
/// `perspective - z`, donc agrandit), < 0 recule.
fn rotate_corner(x0: f32, y0: f32, rot: [f32; 3]) -> (f32, f32, f32) {
    let [px, py, pz] = rotate_point([x0, y0, 0.0], rot);
    (px, py, pz)
}

/// `rotate_corner` pour un point QUELCONQUE du repère du plan (x droite, y bas, z vers la
/// caméra) : Z, puis Y, puis X, en degrés. Le curseur modélisé (mode 15) a besoin de points
/// hors du plan, et doit tourner exactement comme lui.
pub(crate) fn rotate_point(p: [f32; 3], rot: [f32; 3]) -> [f32; 3] {
    let (a, b, g) = (
        rot[0].to_radians(),
        rot[1].to_radians(),
        rot[2].to_radians(),
    );
    let (ca, sa) = (a.cos(), a.sin());
    let (cb, sb) = (b.cos(), b.sin());
    let (cg, sg) = (g.cos(), g.sin());
    let [mut px, mut py, mut pz] = p;
    // rotateZ
    let (zx, zy) = (px * cg - py * sg, px * sg + py * cg);
    px = zx;
    py = zy;
    // rotateY
    let (yx, yz) = (px * cb + pz * sb, -px * sb + pz * cb);
    px = yx;
    pz = yz;
    // rotateX
    let (xy, xz) = (py * ca - pz * sa, py * sa + pz * ca);
    py = xy;
    pz = xz;
    [px, py, pz]
}

/// L'inverse de `rotate_point` : du repère caméra vers celui du plan (X, puis Y, puis Z, chacun
/// transposé). Une rotation est orthonormée, sa transposée est son inverse.
pub(crate) fn rotate_point_inv(p: [f32; 3], rot: [f32; 3]) -> [f32; 3] {
    let (a, b, g) = (
        rot[0].to_radians(),
        rot[1].to_radians(),
        rot[2].to_radians(),
    );
    let (ca, sa) = (a.cos(), a.sin());
    let (cb, sb) = (b.cos(), b.sin());
    let (cg, sg) = (g.cos(), g.sin());
    let [mut px, mut py, mut pz] = p;
    let (xy, xz) = (py * ca + pz * sa, -py * sa + pz * ca);
    py = xy;
    pz = xz;
    let (yx, yz) = (px * cb - pz * sb, px * sb + pz * cb);
    px = yx;
    pz = yz;
    let (zx, zy) = (px * cg + py * sg, -px * sg + py * cg);
    px = zx;
    py = zy;
    [px, py, pz]
}

/// `(Kx, Ky)` tels que le `pz` de `rotate_corner(x0, y0, rot)` vaille `Kx·x0 + Ky·y0`.
///
/// Forme close du `pz` ci-dessus : le point part de z = 0, donc rotateZ ne touche pas z,
/// rotateY en tire `-x1·sb`, rotateX en tire `y1·sa + z·ca`, où (x1, y1) est le point après
/// rotateZ. En développant x1 = x0·cg − y0·sg et y1 = x0·sg + y0·cg, `pz` est linéaire en
/// (x0, y0) — d'où ces deux coefficients, sans rien de plus à calculer par pixel.
pub(crate) fn depth_coefficients(rot: [f32; 3]) -> (f32, f32) {
    let (a, b, g) = (
        rot[0].to_radians(),
        rot[1].to_radians(),
        rot[2].to_radians(),
    );
    let (ca, sa) = (a.cos(), a.sin());
    let sb = b.sin();
    let (cg, sg) = (g.cos(), g.sin());
    (sa * sg - sb * ca * cg, sa * cg + sb * ca * sg)
}

/// ROTATION_3D_PERSPECTIVE_FACTOR (TS) — à garder synchronisé avec `types.ts`, que la passe 3D
/// de l'exporteur canvas lit encore. Distance de fuite = facteur × min(w,h) : plus le facteur
/// est grand, plus la caméra est loin et plus la convergence des arêtes s'aplatit. À 2.6 elle
/// était si faible que l'inclinaison ne se lisait plus (le bord haut d'iso ressortait à 0.08° de
/// l'horizontale).
pub(crate) const PERSPECTIVE_FACTOR: f32 = 1.6;

/// Profondeur de champ du mode 8 : cercle de confusion, en texels SOURCE, par unité d'écart de
/// profondeur rapporté à la distance de fuite (`|z − z_focus| / P`).
///
/// Réglé une fois, en unités de P : cet écart ne dépend ni de la résolution ni du zoom (la
/// perspective se déduit de la taille du plan lui-même). Sur `left` en 16:9, focus au centre, le
/// coin lointain est à ~0.19 P, soit un flou de ~4.6 texels ; focus sur le coin proche, l'écart
/// double et le shader plafonne (`DOF_MAX_LOD`, niveau 1.5 de la pyramide demi-résolution, soit
/// ~5.7 texels). Un flou exprimé en texels suit le CONTENU : la même zone est aussi floue quel
/// que soit le zoom qui l'affiche.
pub const DOF_COC_PER_DEPTH: f32 = 24.0;

/// Les 4 coins d'un quad `width`×`height` réduit de `scale`, projetés. `None` si un coin part
/// derrière le plan de fuite.
fn project_scaled_corners(
    width: f32,
    height: f32,
    scale: f32,
    rot: [f32; 3],
    perspective: f32,
) -> Option<[(f32, f32); 4]> {
    let (hw, hh) = (width * 0.5 * scale, height * 0.5 * scale);
    let source = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    let mut out = [(0.0f32, 0.0f32); 4];
    for (i, &(x0, y0)) in source.iter().enumerate() {
        out[i] = project_corner(x0, y0, rot, perspective)?;
    }
    Some(out)
}

/// Demi-étendue des coins projetés sur chaque axe.
fn projected_extents(corners: &[(f32, f32); 4]) -> (f32, f32) {
    corners.iter().fold((0.0f32, 0.0f32), |(mx, my), &(x, y)| {
        (mx.max(x.abs()), my.max(y.abs()))
    })
}

/// Un écran incliné : ses 4 coins projetés, et la réduction qu'il a fallu pour qu'ils tiennent.
///
/// La caméra qu'il décrit : un point `p` du plan (px du plan, centre à l'origine, z vers la
/// caméra) est `w = R·p + (offset, 0)` dans le repère de la caméra, œil en `(0, 0, P)`, et se
/// projette en `P·w.xy / (P − w.z)`, relatif au CENTRE du rect d'origine, avec
/// `R = rotate_point(·, rot)` et `P = perspective`. Les angles fixes tournent l'écran autour de son
/// centre (`offset` nul) ; la caméra réelle (`camera.rs`) vise ailleurs.
#[derive(Clone, Copy)]
pub struct TiltedQuad {
    /// Coins TL, TR, BR, BL en px relatifs au CENTRE du rect d'origine.
    pub corners: [(f32, f32); 4],
    /// Facteur de containment. Le plan mesure donc `taille_du_rect × scale` dans son PROPRE repère,
    /// avant projection — ce qu'il faut connaître pour y poser un rayon de coin à la bonne échelle.
    pub scale: f32,
    /// `(Kx, Ky)` : la profondeur d'un point du plan, en px, vaut `Kx·x + Ky·y` pour (x, y) sa
    /// position en px dans le repère du plan, centre à l'origine, AVANT projection. Positive =
    /// vers la caméra. Nulle quand le quad est rendu à plat.
    pub depth_k: (f32, f32),
    /// La rotation RÉELLEMENT dessinée (base + dynamique, ou la base seule quand la pose
    /// complète passerait derrière le plan de fuite), en degrés X/Y/Z. Le curseur modélisé
    /// reconstruit la caméra avec : un angle voisin le décollerait du contenu.
    pub rot: [f32; 3],
    /// Distance caméra–plan `P`, en px.
    pub perspective: f32,
    /// Où tombe le centre du plan à l'image, en px relatifs au centre du rect d'origine.
    pub offset: [f32; 2],
    /// `true` : le plan se dessine par l'homographie EXACTE de ses coins ; `false` : par le warp
    /// bilinéaire des angles fixes, le rendu de la v1.13.0. La caméra réelle l'exige, et un cadre
    /// d'appareil aussi (le mode 17 lance ses rayons dans la perspective exacte,
    /// `FrameGeometry::screen_tilt`).
    pub projective: bool,
    /// `true` : une lampe posée sur la caméra éclaire un peu plus le côté proche du plan
    /// (`CAMERA_LIGHT_GAIN`, cf. `tilted_screen_cb`). Elle appartient à la caméra RÉELLE, pas au
    /// warp : sous un angle fixe, allumer l'un sans l'autre est précisément ce qu'il faut pour
    /// qu'un cadre d'appareil recale l'image sans la réexposer.
    pub lamp: bool,
}

/// Les 4 coins (TL, TR, BR, BL) du quad tilté en 3D, en px relatifs au CENTRE du rect d'origine
/// (0,0 = centre — l'appelant les recentre sur le centre réel à l'écran). `width`/`height` en
/// px = la taille du rect d'origine, aussi utilisée comme référence de perspective (comme le
/// web : la perspective/le containScale sont calculés sur la taille de l'élément lui-même).
///
/// `rot` = la rotation de BASE (préset × force), `rot_dyn` = la part dynamique (parallaxe,
/// cf. `dynamic_tilt`). L'échelle de containment se calcule sur la base SEULE ; la part
/// dynamique ne fait que re-projeter les coins à cette échelle gelée. Recalculer l'échelle
/// sur l'angle instantané faisait respirer tout le plan de 28 à 57 px à 1080p pour 3° de
/// mouvement — et l'arrondi de l'ombre et la boîte de clip du curseur avec lui. La marge que
/// la boucle laisse déjà (3,8 à 6 %) absorbe `DYNAMIC_TILT_BUDGET`
/// (cf. `the_budget_sweep_stays_inside_the_original_rect`).
pub fn rotated_quad_corners_px(
    width: f32,
    height: f32,
    rot: [f32; 3],
    rot_dyn: [f32; 3],
) -> TiltedQuad {
    let perspective = width.min(height) * PERSPECTIVE_FACTOR;
    let (half_w, half_h) = (width * 0.5, height * 0.5);
    let Some((scale, mut corners)) = contain_scale(width, height, rot, perspective) else {
        // Un coin derrière le plan de fuite : on rend le quad non tourné plutôt qu'une projection
        // absurde (même repli qu'avant).
        return TiltedQuad {
            corners: [
                (-half_w, -half_h),
                (half_w, -half_h),
                (half_w, half_h),
                (-half_w, half_h),
            ],
            scale: 1.0,
            depth_k: (0.0, 0.0),
            rot: [0.0; 3],
            perspective,
            offset: [0.0; 2],
            projective: false,
            lamp: false,
        };
    };
    // La profondeur suit l'angle RÉELLEMENT dessiné (base + dynamique), sinon le flou se
    // décollerait du plan pendant la parallaxe.
    let mut drawn = rot;
    if rot_dyn != [0.0; 3] {
        let full = [
            rot[0] + rot_dyn[0],
            rot[1] + rot_dyn[1],
            rot[2] + rot_dyn[2],
        ];
        // Un coin qui passerait derrière le plan de fuite : on garde la pose de base.
        if let Some(c) = project_scaled_corners(width, height, scale, full, perspective) {
            corners = c;
            drawn = full;
        }
    }
    TiltedQuad {
        corners,
        scale,
        depth_k: depth_coefficients(drawn),
        rot: drawn,
        perspective,
        offset: [0.0; 2],
        projective: false,
        lamp: false,
    }
}

/// L'échelle de containment de la pose `rot` et ses coins à cette échelle ; `None` si un coin
/// part derrière le plan de fuite dès l'échelle 1.
fn contain_scale(
    width: f32,
    height: f32,
    rot: [f32; 3],
    perspective: f32,
) -> Option<(f32, [(f32, f32); 4])> {
    let (half_w, half_h) = (width * 0.5, height * 0.5);

    // BUG corrigé : l'échelle de containment était calculée en projetant les coins PLEINE TAILLE,
    // puis on projetait les coins RÉDUITS. La division perspective n'étant pas linéaire en la
    // taille d'entrée — le `z` d'un coin bouge quand on le rapproche du centre —, réduire d'un
    // facteur mesuré sur le grand quad ne suffisait pas : le quad projeté débordait encore, et le
    // render target le coupait net (bords droits en haut et à droite d'un écran pourtant penché).
    //
    // On mesure donc sur les coins RÉELLEMENT projetés et on répète : chaque passe multiplie
    // l'échelle par le facteur de débordement observé. Ça converge en deux ou trois tours ; huit
    // est une borne large qui coûte quelques multiplications une fois par frame.
    let mut scale = 1.0f32;
    let mut corners = project_scaled_corners(width, height, scale, rot, perspective)?;
    for _ in 0..8 {
        let (max_x, max_y) = projected_extents(&corners);
        if max_x <= 0.0 || max_y <= 0.0 {
            break;
        }
        let fit = (half_w / max_x).min(half_h / max_y);
        // `fit >= 1` : le quad tient déjà. On ne l'agrandit jamais — le containment ne fait que
        // réduire, comme le web.
        if fit >= 0.999 {
            break;
        }
        scale *= fit;
        match project_scaled_corners(width, height, scale, rot, perspective) {
            Some(c) => corners = c,
            None => break,
        }
    }
    Some((scale, corners))
}

/// Amplitude maximale de la part dynamique du tilt, en degrés X/Y/Z. Partagée par tout ce qui
/// anime le plan (la parallaxe ici ; l'impact du clic ensuite) : les contributions s'ADDITIONNENT
/// puis la somme est bornée par `clamp_dynamic_tilt`.
///
/// - Z : 0. Jamais de roulis : une caméra qui bouge ne roule pas le métrage.
/// - X : ±1,9°, Y : ±3°. Les valeurs de la v1.13.0, au ras de son `left` [−8, −16, −1] : le
///   `left` d'aujourd'hui, son `iso`, garde ainsi sa parallaxe et son impact à l'identique. Il ne
///   sortirait d'une des deux règles (arête à moins de 2° d'un axe, ou débordement de sa boîte)
///   qu'à 1,46 fois ce balayage.
///
/// Reproduits par `the_budget_sweep_keeps_every_edge_off_axis`,
/// `the_budget_sweep_stays_inside_the_original_rect` et
/// `the_chained_sweep_keeps_every_edge_off_axis_and_inside` sur tout le balayage, pas seulement
/// aux présets.
pub const DYNAMIC_TILT_BUDGET: [f32; 3] = [1.9, 3.0, 0.0];

/// Borne une part dynamique au budget, axe par axe.
pub fn clamp_dynamic_tilt(rot: [f32; 3]) -> [f32; 3] {
    let b = DYNAMIC_TILT_BUDGET;
    [
        rot[0].clamp(-b[0], b[0]),
        rot[1].clamp(-b[1], b[1]),
        rot[2].clamp(-b[2], b[2]),
    ]
}

/// Force du préset sous laquelle la part dynamique est nulle ; elle s'installe en smoothstep
/// jusqu'à 1. La spec disait 0,5 ; les maths de ce crate disent autrement : l'ease-in part de
/// l'écran droit, dont les arêtes longent les axes, et `left`/`right` ne sortent de la bande des
/// 2° qu'à 0,48 de force. 0,85 est la porte de la v1.13.0, réglée pour son `left` plus serré
/// (sorti de la bande à 0,635 seulement). Cf. `the_budget_sweep_keeps_every_edge_off_axis`.
const PARALLAX_GATE_START: f32 = 0.85;
/// Degrés de parallaxe par unité de vitesse (largeurs — ou hauteurs — de coupe par seconde),
/// avant saturation. Un balayage d'une demi-largeur par seconde penche d'environ 2° en Y, une
/// dérive lente (un dixième par seconde) d'un demi-degré. Près de la base des présets, 1° de Y
/// ne déplace le bord droit que d'environ 2 px à 1080p (le cosinus compense en partie la
/// perspective) : un gain plus faible ne se voyait pas.
const PARALLAX_DEG_PER_SPEED: f32 = 5.0;
/// Demi-fenêtre de la différence centrée qui mesure la vitesse, en secondes. Bien plus large
/// que le pas de télémétrie (33 ms) : la dérivée d'une interpolation linéaire est en escalier,
/// la moyenner sur 200 ms la rend continue.
const PARALLAX_VELOCITY_HALF_WINDOW_S: f32 = 0.1;

/// La part dynamique du tilt au temps `t`, en degrés X/Y/Z, à AJOUTER à la rotation de base
/// (`rotated_quad_corners_px(.., base, dyn)`). Appelée UNE fois par frame, depuis `plan_frame`,
/// pour que l'écran, son ombre et le curseur portent le même angle.
///
/// - `track` : la piste curseur ; `None` (pas de sidecar) → rotation nulle.
/// - `cut` : la coupe visible, dans le repère NORMALISÉ du curseur (`[x0, y0, x1, y1]`). La
///   vitesse s'y mesure en coupes par seconde — ce que voit le spectateur.
/// - `strength` : à quel point le tilt est installé (0..1, cf. `ZoomState::tilt`). Rien sous
///   `PARALLAX_GATE_START` : pendant l'ease-in la base est encore dans (ou près de) la bande
///   des 2°, y ajouter du mouvement ferait longer un axe à une arête.
///
/// La vitesse est prise sur la piste de SUIVI (`follow_at`, déjà lissée), jamais sur `at()`, et
/// par différence centrée : aucune intégration d'une frame à l'autre, la frame reste une pure
/// fonction de `t` (cf. `smooth_follow_samples`).
///
/// Sens : le plan se penche vers le geste — curseur vers la droite → le bord droit recule
/// (+Y), vers le bas → le bord bas recule (−X). Même convention pour l'impact du clic.
///
/// `impact` : l'impact du clic (`click_impact`), déjà pondéré par ses propres portes. Il
/// s'ADDITIONNE au mouvement, la somme est bornée au budget, puis la porte d'ease-in
/// s'applique au tout : tous les effets passent par la même porte et le même budget.
pub fn dynamic_tilt(
    t: f32,
    track: Option<&CursorTrack>,
    cut: [f32; 4],
    strength: f32,
    impact: [f32; 3],
) -> [f32; 3] {
    let gate = tilt_gate(strength);
    if gate <= 0.0 {
        return [0.0; 3];
    }
    let h = PARALLAX_VELOCITY_HALF_WINDOW_S;
    let parallax = match track.map(|tr| (tr.follow_at(t - h), tr.follow_at(t + h))) {
        Some((Some(a), Some(b))) => {
            let (cw, ch) = ((cut[2] - cut[0]).max(1e-3), (cut[3] - cut[1]).max(1e-3));
            let (vx, vy) = ((b.0 - a.0) / (2.0 * h * cw), (b.1 - a.1) / (2.0 * h * ch));
            // Saturation douce : jamais au-delà du budget, sans plateau sec pendant un geste
            // rapide.
            let soft = |v: f32, budget: f32| budget * (PARALLAX_DEG_PER_SPEED * v / budget).tanh();
            let b = DYNAMIC_TILT_BUDGET;
            [soft(-vy, b[0]), soft(vx, b[1]), 0.0]
        }
        _ => [0.0; 3],
    };
    let sum = [
        parallax[0] + impact[0],
        parallax[1] + impact[1],
        parallax[2] + impact[2],
    ];
    clamp_dynamic_tilt(sum).map(|d| d * gate)
}

/// La porte de `dynamic_tilt` : 0 tant qu'un angle fixe n'est pas installé, 1 une fois en place.
/// Sur l'écran qu'elle laisse droit, l'impact du clic fait reculer l'écran à la place
/// (`frame_geometry::plan_frame`) : aucune bascule ne part de l'écran droit.
pub fn tilt_gate(strength: f32) -> f32 {
    smoothstep(PARALLAX_GATE_START, 1.0, strength)
}

/// Durée de l'impact du clic : la fenêtre de `CursorTrack::bounce`, pour que le plan et le
/// pointeur lisent comme un seul contact.
pub const CLICK_IMPACT_WINDOW_S: f32 = 0.26;
/// Amplitude `A` de l'impact, en degrés, au creux de `tap` pour un clic au bord de la coupe.
/// Calée sur le budget X (`DYNAMIC_TILT_BUDGET`, le plus serré) : un clic dans un coin pèse
/// autant sur les deux axes sans que X sature seul et ne tourne l'axe du pivot. Ce n'est PAS
/// le réglage `clickBounce` du curseur (brut sur [0, 5], 2,5 par défaut) : il rendrait le plan
/// 2,5 fois trop fort. Cf. `a_corner_click_moves_the_plane_visibly_at_a_frozen_scale`.
pub const CLICK_IMPACT_DEG: f32 = 1.9;
/// Valeur du pic de `sin(2πe)·(1−e)²` (en e ≈ 0,1904), pour que le creux de `tap` vaille −1.
const TAP_NORM: f32 = 0.610;

/// L'enveloppe de l'impact, `e` = temps depuis le clic / `CLICK_IMPACT_WINDOW_S`.
///
/// Courbe sœur de `CursorTrack::bounce`, qui reste intouchée : même instant de contact (creux
/// −1 à 49,5 ms) et même fenêtre (260 ms), mais sans la cassure de pente de `bounce` à 98,8 ms
/// (×2,45) — invisible sur un sprite de 30 px, brutale sur un plan entier. Rebond plus mou
/// (+0,164 à 165 ms contre 0,67) : un écran pèse plus qu'un pointeur. Retour à zéro avec une
/// pente nulle à 260 ms. Nulle hors de `[0, 1)`.
pub fn tap(e: f32) -> f32 {
    if !(0.0..1.0).contains(&e) {
        return 0.0;
    }
    let o = 1.0 - e;
    -(std::f32::consts::TAU * e).sin() * o * o / TAP_NORM
}

/// L'impact des clics au temps `t`, en degrés X/Y/Z, SANS ses portes (préset installé,
/// curseur visible, vitesse, masques : cf. `plan_frame`). À passer à `dynamic_tilt`.
///
/// Un pivot RIGIDE autour du centre : le côté cliqué recule, le plan ne se déforme pas
/// localement — la géométrie ne sait pas dessiner une bosse (`project_corner` part d'un point
/// z = 0, le warp est bilinéaire).
///
/// - `window` : la fenêtre source `[début, fin)` du clip actif. Un clic hors fenêtre est sur
///   une portion coupée : ses 260 ms déborderaient sur les frames gardées.
/// - `aim` : où tombe une position curseur dans la coupe VISIBLE (0..1 par axe), `None` hors
///   coupe — `frame_geometry::cursor_plane_point`, le test même de `plan_cursor`. Un clic hors
///   de ce qu'on voit ne bascule rien.
///
/// Loi : `A · Σ tap((t − t_c) / 0,26) · [+dy, −dx, 0]`, chaque composante de la somme bornée à
/// [−1, 1] avant `A` — un double clic à 33 ms d'écart atteindrait 1,81. `dx`, `dy` ∈ [−1, 1] :
/// le décalage du clic au centre de la coupe, y vers le bas, visé à `at(t_c)` sur la piste
/// brute (pas `at(t)` : un glisser ferait vaciller l'axe en plein impact). `tap` vaut −1 au
/// contact : clic à droite → +Y → le bord droit recule ; clic en bas → −X → le bord bas recule.
pub fn click_impact(
    t: f32,
    track: &CursorTrack,
    window: [f32; 2],
    aim: impl Fn((f32, f32)) -> Option<[f32; 2]>,
) -> [f32; 3] {
    let mut sum = [0.0f32; 2];
    for &tc in track.clicks_between(t - CLICK_IMPACT_WINDOW_S, t) {
        if tc < window[0] || tc >= window[1] {
            continue;
        }
        let Some([fx, fy]) = track.at(tc).and_then(&aim) else {
            continue;
        };
        let (dx, dy) = (
            (2.0 * fx - 1.0).clamp(-1.0, 1.0),
            (2.0 * fy - 1.0).clamp(-1.0, 1.0),
        );
        let k = tap((t - tc) / CLICK_IMPACT_WINDOW_S);
        sum[0] += k * dy;
        sum[1] -= k * dx;
    }
    [
        CLICK_IMPACT_DEG * sum[0].clamp(-1.0, 1.0),
        CLICK_IMPACT_DEG * sum[1].clamp(-1.0, 1.0),
        0.0,
    ]
}

/// Le recul au temps `t`, celui de l'œil sous la caméra réelle ou celui de l'écran droit : la somme
/// des `tap` des mêmes clics que `click_impact` (dans la fenêtre du clip, visibles), bornée à
/// [−1, 1], −1 au contact. Sans leur position : rien ne bascule, tout recule droit.
pub fn click_press(
    t: f32,
    track: &CursorTrack,
    window: [f32; 2],
    aim: impl Fn((f32, f32)) -> Option<[f32; 2]>,
) -> f32 {
    track
        .clicks_between(t - CLICK_IMPACT_WINDOW_S, t)
        .iter()
        .filter(|&&tc| tc >= window[0] && tc < window[1] && track.at(tc).and_then(&aim).is_some())
        .map(|&tc| tap((t - tc) / CLICK_IMPACT_WINDOW_S))
        .sum::<f32>()
        .clamp(-1.0, 1.0)
}

/// Le point `(u, v)` du carré unité par l'homographie qui l'envoie sur `c` (TL, TR, BR, BL) :
/// la forme de Heckbert, coordonnées relatives à TL. Miroir de `quad_inverse_projective` des
/// shaders, qui la résout à l'envers. En `f64` : l'appelant la prolonge hors du carré.
pub fn square_to_quad(c: &[(f32, f32); 4], u: f32, v: f32) -> (f32, f32) {
    let p = |i: usize| (c[i].0 as f64 - c[0].0 as f64, c[i].1 as f64 - c[0].1 as f64);
    let (p1, p2, p3) = (p(1), p(2), p(3));
    let d1 = (p1.0 - p2.0, p1.1 - p2.1);
    let d2 = (p3.0 - p2.0, p3.1 - p2.1);
    let d3 = (p2.0 - p1.0 - p3.0, p2.1 - p1.1 - p3.1);
    let den = d1.0 * d2.1 - d2.0 * d1.1;
    let g = (d3.0 * d2.1 - d2.0 * d3.1) / den;
    let h = (d1.0 * d3.1 - d3.0 * d1.1) / den;
    let (u, v) = (u as f64, v as f64);
    let w = g * u + h * v + 1.0;
    let x = (p1.0 * (1.0 + g) * u + p3.0 * (1.0 + h) * v) / w;
    let y = (p1.1 * (1.0 + g) * u + p3.1 * (1.0 + h) * v) / w;
    ((c[0].0 as f64 + x) as f32, (c[0].1 as f64 + y) as f32)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let u = clamp01((x - e0) / (e1 - e0));
    u * u * (3.0 - 2.0 * u)
}

impl TiltedQuad {
    /// Où tombe le point `(fx, fy)` du plan (0..1 depuis son coin haut-gauche), en px relatifs
    /// au CENTRE du rect d'origine — même repère que `corners`.
    ///
    /// C'est la correspondance DIRECTE du warp que le pixel shader du mode 8 parcourt à
    /// l'envers : lui part d'un pixel écran et cherche son (s, t) dans le quad, celle-ci part
    /// d'un (s, t) et donne le pixel. Bilinéaire des deux côtés — donc tout ce qu'on pose sur
    /// le plan incliné par cette fonction retombe exactement sur le contenu que le shader y a
    /// dessiné. Sans elle, un recouvrement comme le curseur reste sur le rect droit d'origine
    /// pendant que l'image, elle, est penchée.
    ///
    /// Sous la caméra réelle (`projective`), la correspondance est l'homographie des coins, que
    /// le shader inverse aussi : exacte, prolongements hors de 0..1 compris.
    pub fn point_px(&self, fx: f32, fy: f32) -> (f32, f32) {
        if self.projective {
            return square_to_quad(&self.corners, fx, fy);
        }
        let [tl, tr, br, bl] = self.corners;
        let top = (tl.0 + (tr.0 - tl.0) * fx, tl.1 + (tr.1 - tl.1) * fx);
        let bottom = (bl.0 + (br.0 - bl.0) * fx, bl.1 + (br.1 - bl.1) * fx);
        (
            top.0 + (bottom.0 - top.0) * fy,
            top.1 + (bottom.1 - top.1) * fy,
        )
    }

    /// Le `mb` du draw mode 8 : `[gx, gy, z_focus, k]`.
    ///
    /// La profondeur du point (s, t) du plan (0..1, ce que le warp inverse du shader retrouve)
    /// vaut `(s − 0.5)·gx + (t − 0.5)·gy`, en px, positive vers la caméra : deux multiply-add par
    /// pixel, aucune trigo. `z_focus` est cette profondeur au point de focus du zoom
    /// (`focus_plane`, 0..1 dans le plan — `FrameGeometry::focus_plane`).
    ///
    /// `k` convertit l'écart de profondeur en cercle de confusion : `coc = k·|z − z_focus|`, en
    /// texels source (`DOF_COC_PER_DEPTH / P`). `dof = false` le laisse à 0 : le shader ne
    /// quitte alors jamais son échantillon net, et la sortie est celle d'avant l'effet à l'octet.
    ///
    /// `screen_px` est la taille du rect d'origine, celle passée à `rotated_quad_corners_px` : le
    /// plan mesure `screen_px × scale` dans son propre repère, et la distance de fuite en dérive.
    pub fn depth_mb(&self, screen_px: [f32; 2], focus_plane: [f32; 2], dof: bool) -> [f32; 4] {
        let gx = screen_px[0] * self.scale * self.depth_k.0;
        let gy = screen_px[1] * self.scale * self.depth_k.1;
        let z_focus = (focus_plane[0] - 0.5) * gx + (focus_plane[1] - 0.5) * gy;
        let perspective = self.perspective;
        let k = if dof && perspective > 0.0 {
            DOF_COC_PER_DEPTH / perspective
        } else {
            0.0
        };
        [gx, gy, z_focus, k]
    }

    /// Le drapeau « warp projectif » des shaders (1) ou bilinéaire (0).
    pub fn warp_flag(&self) -> f32 {
        if self.projective {
            1.0
        } else {
            0.0
        }
    }

    /// Demi-largeur / demi-hauteur de la bounding box des coins projetés, en px.
    pub fn half_extents_px(&self) -> (f32, f32) {
        projected_extents(&self.corners)
    }
}

#[cfg(test)]
mod zoom_focus_tests {
    use super::*;
    use crate::scene::SceneZoomRegion;

    fn region(scale: f32, focus_x: f32) -> SceneZoomRegion {
        SceneZoomRegion {
            id: "z1".into(),
            clip_index: None,
            start_sec: 2.0,
            end_sec: 8.0,
            scale,
            focus_x,
            focus_y: 0.5,
            focus_mode: Some("manual".into()),
            rotation: None,
            under_trim: false,
            hide_cursor: false,
        }
    }

    #[test]
    fn layout_zoom_continuity_stops_before_a_later_independent_zoom() {
        let first = region(1.8, 0.5);
        let mut later = region(1.8, 0.5);
        later.start_sec = 14.0;
        later.end_sec = 16.0;
        let window = zoom_transition_s(first.scale);
        let regions = [first, later];
        let clock = ScreenClock::default();
        assert!(zoom_continues_since(&regions, 4.0, 8.0 + window * 0.9, &clock));
        assert!(!zoom_continues_since(&regions, 4.0, 8.0 + window, &clock));
        assert!(!zoom_continues_since(&regions, 4.0, 15.0, &clock));
        assert!(!zoom_continues_since(&regions, 4.0, 3.0, &clock));
        assert!(!zoom_continues_since(&regions, 0.0, 4.0, &clock));
    }

    #[test]
    fn layout_zoom_continuity_includes_the_connected_pan_and_hold() {
        let mut first = region(1.25, 0.5);
        first.end_sec = 3.0;
        let mut next = region(1.25, 0.7);
        next.start_sec = 4.49;
        next.end_sec = 6.0;
        let regions = [first, next];
        let clock = ScreenClock::default();
        // The independent envelopes leave a hole; the connected pan fills it.
        let middle = 3.745;
        assert_eq!(zoom_region_strength(&regions[0], middle, &clock), 0.0);
        assert_eq!(zoom_region_strength(&regions[1], middle, &clock), 0.0);
        assert!(zoom_state_at(&regions, middle, None).strength > 0.0);
        assert!(zoom_continues_since(&regions, 2.5, middle, &clock));
        assert!(zoom_continues_since(&regions, 2.5, 6.2, &clock));
    }

    #[test]
    fn layout_zoom_continuity_uses_the_same_speed_clock_and_trim_gate() {
        let zoom = region(1.8, 0.5);
        let window = zoom_transition_s(zoom.scale);
        let speeds = [SceneSpeedRegion { start_sec: 0.0, end_sec: 30.0, speed: 2.0, clip_index: Some(0) }];
        let clock = ScreenClock::new(&speeds, 0);
        assert!(zoom_continues_since(&[zoom.clone()], 4.0, 8.0 + window * 1.5, &clock));
        assert!(!zoom_continues_since(&[zoom.clone()], 4.0, 8.0 + window * 2.0 + 0.001, &clock));
        let trimmed = SceneZoomRegion { under_trim: true, ..zoom };
        assert!(zoom_continues_since(&[trimmed.clone()], 4.0, 7.99, &clock));
        assert!(!zoom_continues_since(&[trimmed], 4.0, 8.01, &clock));
    }

    /// Le focus automatique ne « perd » jamais la piste : hors de ses bornes, il tient la
    /// dernière (ou la première) position suivie au lieu de retomber sur le point statique de la
    /// région. Sans ça, le plan net sauterait d'un bout de l'écran à l'autre à la fin de la
    /// télémétrie — et la netteté avec lui, maintenant que `z_focus` en dépend.
    /// Le suivi auto part du début de l'ease-in MESURÉ À L'ÉCRAN : sous un ralenti avant la
    /// région, ce début tombe plus tard en source que `start − fenêtre`.
    #[test]
    fn auto_focus_starts_its_dead_zone_at_the_on_screen_ease_in() {
        let track = CursorTrack::new(
            (0..=240)
                .map(|i| (i as f32 / 30.0, 0.5 + 0.35 * (i as f32 / 15.0).sin(), 0.5))
                .collect(),
            vec![],
            vec![],
        );
        let mut r = region(2.0, 0.5);
        r.focus_mode = Some("auto".into());
        let slow = crate::scene::SceneSpeedRegion {
            clip_index: None,
            start_sec: 0.0,
            end_sec: 2.0,
            speed: 0.5,
        };
        let clock = ScreenClock::new(&[slow], 0);
        let window = zoom_transition_s(r.scale);
        let t0 = clock.source_at(clock.at(r.start_sec as f32) - window);
        assert!(
            t0 > r.start_sec as f32 - window + 0.1,
            "garde : le ralenti doit déplacer le départ ({t0})"
        );
        let t_end = clock.source_at(clock.at(r.end_sec as f32) + window);
        let (x, y) = track.follow_in_view(t0, 3.0, t_end, r.scale, WHOLE_FRAME).unwrap();
        assert_eq!(resolve_focus(&r, 3.0, Some(&track), WHOLE_FRAME, &clock), [x, y]);
    }

    #[test]
    fn auto_focus_holds_the_last_tracked_point_past_the_track() {
        let track = CursorTrack::new(
            vec![(3.0, 0.8, 0.2), (4.0, 0.9, 0.1)],
            Vec::new(),
            Vec::new(),
        );
        let mut r = region(1.5, 0.1);
        r.focus_mode = Some("auto".into());
        let t0 = r.start_sec as f32 - zoom_transition_s(r.scale);
        let clock = ScreenClock::default();
        let t_end = clock.source_at(clock.at(r.end_sec as f32) + zoom_transition_s(r.scale));
        let last = track.follow_in_view(t0, t_end, t_end, r.scale, WHOLE_FRAME).unwrap();
        for t in [4.5f32, 6.0, 7.9] {
            assert_eq!(
                resolve_focus(&r, t, Some(&track), WHOLE_FRAME, &clock),
                [last.0, last.1],
                "t = {t}"
            );
        }
        let first = track.follow_in_view(t0, 2.1, t_end, r.scale, WHOLE_FRAME).unwrap();
        assert_eq!(
            resolve_focus(&r, 2.1, Some(&track), WHOLE_FRAME, &clock),
            [first.0, first.1]
        );
    }

    /// Clip recadré (dialogue « Edit clip ») : le focus auto suit le pointeur dans le recadrage,
    /// le repère de la coupe zoomée, pas dans l'image entière. Recadrage [0,4 ; 0,8] en x,
    /// pointeur à 0,45 de l'image, donc à 0,125 de ce qu'on voit : au zoom 2 la vue se cale à
    /// gauche (focus 0,25) et le montre. Lu dans l'image entière, le focus valait 0,45 et la
    /// vue [0,2 ; 0,7] laissait le pointeur dehors (#1409).
    #[test]
    fn auto_focus_follows_the_pointer_in_the_crop() {
        let track = CursorTrack::new(
            (0..=300).map(|i| (i as f32 / 30.0, 0.45, 0.5)).collect(),
            Vec::new(),
            Vec::new(),
        );
        let mut r = region(2.0, 0.5);
        r.focus_mode = Some("auto".into());
        let clock = ScreenClock::default();
        let at = |crop: [f32; 4]| {
            let frame = CameraFrame { crop, ..CameraFrame::NONE };
            zoom_state_in(&[r.clone()], 5.0, Some(&track), &frame, &clock).focus
        };
        let cropped = at([0.4, 0.0, 0.8, 1.0]);
        assert!((cropped[0] - 0.25).abs() < 1e-4 && (cropped[1] - 0.5).abs() < 1e-4, "{cropped:?}");
        let pointer = (0.45 - 0.4) / 0.4;
        assert!((cropped[0] - pointer).abs() < 0.25, "pointeur hors de la vue : {cropped:?}");
        // Sans recadrage, rien ne change : le pointeur est déjà dans le repère de la vue.
        assert!((at(WHOLE_FRAME)[0] - 0.45).abs() < 1e-4);
    }

    #[test]
    fn zoom_cursor_alpha_hides_during_zoom() {
        let mut r = region(2.0, 0.5);
        r.start_sec = 3.0;
        r.end_sec = 6.0;
        r.hide_cursor = true;

        let regions = vec![r];

        // Bien avant le zoom (t=0.0) -> pleine opacité
        assert_eq!(
            zoom_cursor_alpha(&regions, 0.0, &ScreenClock::default()),
            1.0
        );

        // Plein milieu du zoom (t=4.5) -> complètement masqué
        assert_eq!(
            zoom_cursor_alpha(&regions, 4.5, &ScreenClock::default()),
            0.0
        );

        // Bien après le zoom (t=10.0) -> pleine opacité
        assert_eq!(
            zoom_cursor_alpha(&regions, 10.0, &ScreenClock::default()),
            1.0
        );
    }

    #[test]
    fn zoom_cursor_alpha_connected_regions_stay_hidden() {
        let mut r1 = region(2.0, 0.5);
        r1.start_sec = 2.0;
        r1.end_sec = 4.0;
        r1.hide_cursor = true;

        let mut r2 = region(2.5, 0.5);
        r2.start_sec = 4.5;
        r2.end_sec = 7.0;
        r2.hide_cursor = true;

        let regions = vec![r1, r2];

        // Pendant la région 1 (t=3.0) -> masqué
        assert_eq!(
            zoom_cursor_alpha(&regions, 3.0, &ScreenClock::default()),
            0.0
        );
        // Pendant la transition chaînée (connected pan entre t=4.0 et t=4.3) -> reste masqué
        assert_eq!(
            zoom_cursor_alpha(&regions, 4.15, &ScreenClock::default()),
            0.0
        );
        // Pendant le palier chaîné (t=4.4) -> reste masqué
        assert_eq!(
            zoom_cursor_alpha(&regions, 4.4, &ScreenClock::default()),
            0.0
        );
        // Pendant la région 2 (t=5.5) -> masqué
        assert_eq!(
            zoom_cursor_alpha(&regions, 5.5, &ScreenClock::default()),
            0.0
        );
    }

    #[test]
    fn zoom_cursor_alpha_connected_regions_transition() {
        let mut r1 = region(2.0, 0.5);
        r1.start_sec = 2.0;
        r1.end_sec = 4.0;
        r1.hide_cursor = true;

        let mut r2 = region(2.5, 0.5);
        r2.start_sec = 4.5;
        r2.end_sec = 7.0;
        r2.hide_cursor = false;

        let regions = vec![r1, r2];

        // Avant la transition (r1 actif) -> 0.0
        assert_eq!(
            zoom_cursor_alpha(&regions, 3.0, &ScreenClock::default()),
            0.0
        );
        // Après la transition (r2 actif avec hide_cursor=false) -> 1.0
        assert_eq!(
            zoom_cursor_alpha(&regions, 5.5, &ScreenClock::default()),
            1.0
        );
    }

    /// Où le point source `f` atterrit à l'écran (0..1) : le crop est centré sur `focus` et
    /// couvre `1/scale` de la source, donc l'écran mappe `0.5 + (f - focus) * scale`.
    fn screen_x(state: &ZoomState, f: f32) -> f32 {
        0.5 + (f - state.focus[0]) * state.scale
    }

    #[test]
    fn manual_focus_travels_to_centre_linearly_during_the_ramp() {
        // L'invariant de `zoomTransform.ts` : screen(f) = 0.5 + (f - 0.5)(1 - progress). La
        // régression corrigée ici ajoutait un facteur `scale`, qui retenait le point loin du
        // centre en milieu de rampe puis le rattrapait — lu comme un pan parasite sur une région
        // pourtant en mode manuel.
        let f = 0.8;
        let target_scale = 2.5;
        let regions = [region(target_scale, f)];
        // Plusieurs instants de la fenêtre d'ease-in, pour balayer les progressions partielles.
        for step in 0..=20 {
            let t = 1.0 + step as f32 * 0.15;
            let state = zoom_state_at(&regions, t, None);
            // `progress` déduit du scale rendu (interpolé en log), pour ne pas ré-implémenter
            // l'easing dans le test.
            let progress = state.scale.ln() / target_scale.ln();
            let expected = 0.5 + (f - 0.5) * (1.0 - progress);
            assert!(
                (screen_x(&state, f) - expected).abs() < 1e-4,
                "t={t} progress={progress} screen={} attendu={expected}",
                screen_x(&state, f)
            );
        }
    }

    /// Le rythme ne dépend plus du niveau (issue #683). À chaque échelle du sélecteur, le zoom part
    /// et repart à l'arrêt, ne dépasse pas 3 e-folds/s de vitesse perçue (|d ln échelle / dt|) et
    /// est en place pile au début de la région. L'ancienne fenêtre fixe montait à 16 à 5×, et dès
    /// la première frame.
    #[test]
    fn a_zoom_moves_at_a_comfortable_pace_at_every_level() {
        let dt = 1.0f32 / 240.0;
        for scale in [1.25f32, 1.5, 1.8, 2.2, 3.5, 5.0] {
            let r = [region(scale, 0.5)];
            let ln_scale = |t: f32| zoom_state_at(&r, t, None).scale.ln();
            let speed = |t: f32| (ln_scale(t + dt) - ln_scale(t)).abs() / dt;
            let lead_in = 2.0 - zoom_transition_s(scale);
            let peak = (0..=(zoom_transition_s(scale) / dt) as usize)
                .map(|i| speed(lead_in + i as f32 * dt))
                .fold(0.0f32, f32::max);
            assert!(peak < 3.0, "{scale}× : pic à {peak}/s");
            assert!(
                speed(lead_in) < 0.1 * peak,
                "{scale}× : départ à {}/s",
                speed(lead_in)
            );
            assert!(
                speed(8.0) < 0.1 * peak,
                "{scale}× : retour à {}/s",
                speed(8.0)
            );
            assert_eq!(
                zoom_state_at(&r, 2.0, None).scale,
                scale,
                "{scale}× en place au début"
            );
        }
    }

    #[test]
    fn manual_focus_is_dead_centre_at_full_strength() {
        let f = 0.8;
        let regions = [region(2.5, f)];
        let state = zoom_state_at(&regions, 5.0, None);
        assert!(
            (state.scale - 2.5).abs() < 1e-4,
            "plein régime attendu, scale={}",
            state.scale
        );
        assert!((screen_x(&state, f) - 0.5).abs() < 1e-4);
        assert!((state.focus[0] - f).abs() < 1e-4);
    }

    #[test]
    fn outside_every_region_the_frame_is_untouched() {
        let regions = [region(2.5, 0.8)];
        let state = zoom_state_at(&regions, 0.0, None);
        assert_eq!(state.scale, 1.0);
        assert_eq!(state.focus, [0.5, 0.5]);
    }

    /// Une région sous un trim est jouée SÈCHE : pleine échelle sur son span, identité juste
    /// avant et juste après. `region()` couvre [2,8] et son ease-in normal démarre 1,5 s avant
    /// `start_sec` — c'est exactement ce débordement qui atteindrait les frames GARDÉES autour
    /// de la coupe et ferait diverger la preview de l'export. Cf. issue #216.
    #[test]
    fn a_region_under_a_trim_has_no_transition_window() {
        let mut r = region(2.5, 0.5);
        r.under_trim = true;
        let regions = [r];
        assert_eq!(zoom_state_at(&regions, 1.5, None).scale, 1.0);
        assert_eq!(zoom_state_at(&regions, 2.0, None).scale, 2.5);
        assert_eq!(zoom_state_at(&regions, 7.9, None).scale, 2.5);
        assert_eq!(zoom_state_at(&regions, 8.0, None).scale, 1.0);
    }

    /// Et elle ne se chaîne pas avec sa voisine gardée : un pan lissé vers une région que
    /// l'export ne joue pas ferait bouger des frames qui, elles, sont rendues.
    #[test]
    fn a_region_under_a_trim_is_not_chained_with_its_neighbour() {
        let mut cut = region(3.0, 0.5);
        cut.under_trim = true;
        cut.start_sec = 9.0;
        cut.end_sec = 10.0;
        // Sans le filtre, l'écart de 1 s < CHAINED_ZOOM_PAN_GAP_S apparierait [2,8] et [9,10].
        assert!(connected_pairs(&[region(2.0, 0.5), cut], &ScreenClock::default()).is_empty());
    }

    fn speed(
        clip_index: Option<usize>,
        start_sec: f64,
        end_sec: f64,
        speed: f64,
    ) -> SceneSpeedRegion {
        SceneSpeedRegion {
            clip_index,
            start_sec,
            end_sec,
            speed,
        }
    }

    #[test]
    fn the_screen_clock_runs_slower_than_the_source_inside_a_speed_region() {
        let clock = ScreenClock::new(&[speed(None, 2.0, 6.0, 4.0)], 0);
        assert_eq!(clock.at(1.0), 1.0);
        assert_eq!(clock.at(4.0), 2.5);
        assert_eq!(clock.at(8.0), 5.0);
        for t in [0.5f32, 2.0, 3.3, 6.0, 7.25] {
            assert!(
                (clock.source_at(clock.at(t)) - t).abs() < 1e-5,
                "aller-retour à t = {t}"
            );
        }
        // Une frame d'écran en arrière depuis une frontière : le pas est celui du span d'AVANT.
        let back = |t: f32| clock.source_at(clock.at(t) - 1.0 / 60.0);
        assert!(
            (back(2.0) - (2.0 - 1.0 / 60.0)).abs() < 1e-5,
            "entrée du 4× : {}",
            back(2.0)
        );
        assert!(
            (back(6.0) - (6.0 - 4.0 / 60.0)).abs() < 1e-5,
            "sortie du 4× : {}",
            back(6.0)
        );
        // Autre clip ignoré ; recouvrement : la première région garde [4, 6), la seconde ne
        // compte que sur [6, 8). 2 + 1 + 1 à t = 8.
        let clock = ScreenClock::new(
            &[
                speed(Some(1), 0.0, 10.0, 2.0),
                speed(Some(0), 2.0, 6.0, 4.0),
                speed(Some(0), 4.0, 8.0, 2.0),
            ],
            0,
        );
        assert_eq!(clock.at(8.0), 4.0);
    }

    /// Un 4× uniforme est un pur changement d'échelle du temps POUR LE CONTENU : vu à l'écran, tout
    /// doit bouger exactement comme des régions quatre fois plus courtes à 1× — zooms chaînés
    /// (1 s d'écart à l'écran, foyers différents) et Full Camera compris.
    #[test]
    fn a_speed_region_scales_the_footage_not_the_camera_move() {
        let clock = ScreenClock::new(&[speed(None, 0.0, 1000.0, 4.0)], 0);
        let zooms = |k: f64| {
            let (mut a, mut b) = (region(2.5, 0.8), region(1.8, 0.3));
            (a.start_sec, a.end_sec, b.start_sec, b.end_sec) =
                (5.0 * k, 10.0 * k, 11.0 * k, 15.0 * k);
            [a, b]
        };
        let full_camera = |k: f64| {
            [SceneCameraFullscreenRegion {
                clip_index: None,
                start_sec: 18.0 * k,
                end_sec: 22.0 * k,
                continues_before: false,
                continues_after: false,
            }]
        };
        let (sped, plain) = (zooms(4.0), zooms(1.0));
        assert_eq!(
            connected_pairs(&sped, &clock).len(),
            1,
            "la paire doit se chaîner"
        );
        for step in 0..=1000 {
            let t = step as f32 * 0.1;
            let a = zoom_state_in(&sped, t, None, &CameraFrame::NONE, &clock);
            let b = zoom_state_at(&plain, t / 4.0, None);
            assert!(
                (a.scale - b.scale).abs() < 1e-4,
                "t={t} : {} vs {}",
                a.scale,
                b.scale
            );
            assert!((a.focus[0] - b.focus[0]).abs() < 1e-4, "t={t}");
            let a = camera_fullscreen_progress_at(&full_camera(4.0), t, &clock);
            let b =
                camera_fullscreen_progress_at(&full_camera(1.0), t / 4.0, &ScreenClock::default());
            assert!((a - b).abs() < 1e-4, "Full Camera t={t} : {a} vs {b}");
        }
    }

    fn full_camera_piece(
        clip_index: Option<usize>,
        start_sec: f64,
        end_sec: f64,
        continues_before: bool,
        continues_after: bool,
    ) -> SceneCameraFullscreenRegion {
        SceneCameraFullscreenRegion {
            clip_index,
            start_sec,
            end_sec,
            continues_before,
            continues_after,
        }
    }

    /// Un trim au milieu d'une région Full Camera la coupe en deux morceaux, un par segment gardé
    /// (`projectRegionsToSource`, TS). Chacun est filtré sur son clip (`for_clip_window`) : la
    /// webcam ne doit pas revenir dans son coin avant la coupe ni regrandir après. Montée au vrai
    /// début, descente à la vraie fin, plein cadre de part et d'autre du trim — comme un zoom.
    #[test]
    fn a_trim_inside_full_camera_keeps_it_full_across_the_cut() {
        // Source [10, 20], trim [14, 16] : morceaux [10, 14] (clip 0) et [16, 20] (clip 1).
        let before = [full_camera_piece(Some(0), 10.0, 14.0, false, true)];
        let after = [full_camera_piece(Some(1), 16.0, 20.0, true, false)];
        let clock = ScreenClock::default();
        let at = |r: &[SceneCameraFullscreenRegion], t: f32| {
            (camera_fullscreen_progress_at(r, t, &clock), camera_fullscreen_shape_at(r, t, &clock))
        };
        let frame = 1.0 / 60.0;
        assert_eq!(at(&before, 14.0 - frame), (1.0, 0.0), "dernière frame avant la coupe");
        assert_eq!(at(&before, 14.0), (1.0, 0.0), "bord de coupe, fin");
        assert_eq!(at(&after, 16.0), (1.0, 0.0), "première frame après la coupe");
        // Les vraies transitions restent, à leur durée pleine (pas la moitié d'un morceau).
        assert!(at(&before, 10.0 + TRANSITION_WINDOW_S / 2.0).0 < 1.0, "montée au vrai début");
        assert_eq!(at(&before, 10.0 + TRANSITION_WINDOW_S).0, 1.0);
        assert!(at(&after, 20.0 - frame).0 < 1.0, "descente à la vraie fin");
        assert_eq!(at(&after, 20.0 - FULLSCREEN_LEAD_OUT_WINDOW_S).0, 1.0);
        assert_eq!(at(&after, 20.0).0, 0.0);
    }

    /// Les coins suivent la phase, pas le rect. Avec `1 - progrès`, ils étaient carrés presque
    /// tout du long de la montée et ne revenaient qu'à la toute fin du retour.
    #[test]
    fn full_camera_corners_dissolve_late_and_come_back_early() {
        let r = [full_camera_piece(None, 10.0, 20.0, false, false)];
        let clock = ScreenClock::default();
        let at = |t: f32| {
            (camera_fullscreen_progress_at(&r, t, &clock), camera_fullscreen_shape_at(&r, t, &clock))
        };
        // Premier tiers de la montée : la caméra a fait l'essentiel du chemin, coins intacts.
        let (progress, shape) = at(10.0 + TRANSITION_WINDOW_S / 3.0);
        assert!(progress > 0.85 && shape == 1.0, "montée : {progress} / {shape}");
        // Mi-retour : les coins sont revenus, la caméra a à peine quitté le cadre.
        let (progress, shape) = at(20.0 - FULLSCREEN_LEAD_OUT_WINDOW_S / 2.0);
        assert!(progress > 0.95 && shape > 0.999, "retour : {progress} / {shape}");
        assert_eq!(at(15.0), (1.0, 0.0), "plein cadre : plus de coins");
        assert_eq!(at(5.0), (0.0, 1.0), "hors région : la bulle entière");
    }

    /// Le cas réel : la speed region commence au milieu de l'ease-in. Le zoom doit durer autant de
    /// frames de sortie qu'à 1× (l'export avance de `vitesse / fps` de source par frame), sans saut.
    #[test]
    fn a_zoom_straddling_a_speed_region_lasts_as_many_frames_as_at_1x() {
        let mut r = region(2.0, 0.5);
        (r.start_sec, r.end_sec) = (10.0, 12.0);
        let walk = |speeds: &[SceneSpeedRegion]| {
            let clock = ScreenClock::new(speeds, 0);
            let (mut frames, mut prev, mut worst_step) = (0usize, 1.0f32, 0.0f32);
            // Les instants que l'export compose : `début + k·vitesse/fps` dans chaque span.
            for seg in speed_segments_for_window(speeds, 0.0, 20.0, 0.0, 60.0) {
                for k in 0..seg.frame_count {
                    let t = seg.source_time(k, 60.0) as f32;
                    let scale =
                        zoom_state_in(&[r.clone()], t, None, &CameraFrame::NONE, &clock).scale;
                    if scale > 1.0 && scale < 2.0 {
                        frames += 1;
                    }
                    worst_step = worst_step.max((scale - prev).abs());
                    prev = scale;
                }
            }
            (frames, worst_step)
        };
        let (plain_frames, plain_step) = walk(&[]);
        let (sped_frames, sped_step) = walk(&[speed(None, 9.5, 11.0, 8.0)]);
        assert!(
            plain_frames.abs_diff(sped_frames) <= 2,
            "{plain_frames} vs {sped_frames} frames"
        );
        assert!(
            sped_step <= plain_step + 0.01,
            "saut de {sped_step} (1× : {plain_step})"
        );
    }
}

#[cfg(test)]
mod arrow_tests {
    use super::*;

    /// Ouverture d'une barbe par rapport au fût, en degrés. C'est ce paramètre — plus que la
    /// longueur — qui décide si une pointe ressemble à une flèche ou à un crochet.
    fn barb_opening_deg(dir: &str, barb: usize) -> f32 {
        let segs = arrow_segments_viewbox(dir);
        let tip = (segs[barb][0], segs[barb][1]);
        // direction du fût vue depuis la pointe : c'est celle de ses deux extrémités qui n'est
        // PAS la pointe.
        let shaft = segs[0];
        let back = if (shaft[0] - tip.0).abs() + (shaft[1] - tip.1).abs() < 1e-3 {
            (shaft[2] - tip.0, shaft[3] - tip.1)
        } else {
            (shaft[0] - tip.0, shaft[1] - tip.1)
        };
        let b = (segs[barb][2] - tip.0, segs[barb][3] - tip.1);
        let dot = back.0 * b.0 + back.1 * b.1;
        let mag = (back.0.hypot(back.1)) * (b.0.hypot(b.1));
        (dot / mag).clamp(-1.0, 1.0).acos().to_degrees()
    }

    #[test]
    fn every_arrowhead_opens_at_the_same_angle() {
        // La déformation des diagonales ne venait pas que de la taille : leurs barbes ouvraient à
        // ~25° du fût quand les cardinales ouvrent à 45°, ce qui donnait une pointe étroite,
        // avalée par le fût dès que le trait épaississait. Corriger la longueur seule ne suffisait
        // pas — ce test verrouille l'angle, qui est le paramètre réellement visible.
        for dir in [
            "up",
            "down",
            "left",
            "right",
            "up-right",
            "up-left",
            "down-right",
            "down-left",
        ] {
            for barb in 1..=2 {
                let deg = barb_opening_deg(dir, barb);
                assert!(
                    (deg - 45.0).abs() < 1.0,
                    "{dir} barbe {barb} ouvre à {deg:.1}°, attendu 45°"
                );
            }
        }
    }

    #[test]
    fn a_diagonal_head_is_as_large_as_a_cardinal_one() {
        // Les barbes diagonales faisaient 15,8 unités contre 21,2 pour les cardinales : une
        // flèche en diagonale avait une tête ~25 % plus petite que sa voisine horizontale, ce
        // qui se lisait comme une déformation. Ce test interdit la divergence de revenir.
        let barb_len =
            |seg: [f32; 4]| ((seg[2] - seg[0]).powi(2) + (seg[3] - seg[1]).powi(2)).sqrt();
        let cardinal = barb_len(arrow_segments_viewbox("up")[1]);
        for dir in ["up-right", "up-left", "down-right", "down-left"] {
            for barb in 1..=2 {
                let len = barb_len(arrow_segments_viewbox(dir)[barb]);
                assert!(
                    (len - cardinal).abs() < 0.2,
                    "{dir} barbe {barb} = {len:.2}, cardinale = {cardinal:.2}"
                );
            }
        }
    }

    #[test]
    fn the_geometry_is_the_svg_geometry_verbatim() {
        // Parité avec `ArrowSvgs.tsx` : si ces nombres divergent, le rendu et la preview
        // dessinent deux flèches différentes.
        assert_eq!(
            arrow_segments_viewbox("right"),
            [
                [20.0, 50.0, 80.0, 50.0],
                [80.0, 50.0, 65.0, 35.0],
                [80.0, 50.0, 65.0, 65.0]
            ]
        );
        assert_eq!(
            arrow_segments_viewbox("up"),
            [
                [50.0, 20.0, 50.0, 80.0],
                [50.0, 20.0, 35.0, 35.0],
                [50.0, 20.0, 65.0, 35.0]
            ]
        );
    }

    #[test]
    fn an_unknown_direction_falls_back_to_right() {
        // Même défaut que le schéma côté app, pour qu'une donnée abîmée dessine quelque chose
        // de sensé plutôt que rien.
        assert_eq!(
            arrow_segments_viewbox("sideways"),
            arrow_segments_viewbox("right")
        );
    }

    #[test]
    fn a_square_quad_maps_the_viewbox_one_to_one() {
        let (segments, half) = arrow_local_geometry("right", 10.0, [100.0, 100.0]);
        // échelle 1, aucun centrage à appliquer
        assert_eq!(segments[0], [20.0, 50.0, 80.0, 50.0]);
        assert!((half - 5.0).abs() < 1e-6);
    }

    #[test]
    fn a_wide_quad_scales_uniformly_and_centres() {
        // `preserveAspectRatio` vaut `xMidYMid meet` par défaut : la flèche tient dans le PLUS
        // PETIT côté et se centre — elle n'est jamais étirée. Ici 400x200 -> échelle 2, et
        // 200px de marge horizontale à répartir, donc +100 sur les x.
        let (segments, half) = arrow_local_geometry("right", 4.0, [400.0, 200.0]);
        assert_eq!(segments[0], [100.0 + 40.0, 100.0, 100.0 + 160.0, 100.0]);
        // l'épaisseur suit la même échelle uniforme
        assert!((half - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_tall_quad_centres_vertically() {
        let (segments, _) = arrow_local_geometry("up", 4.0, [100.0, 300.0]);
        // échelle 1 (plus petit côté = 100), 200px de marge verticale -> +100 sur les y
        assert_eq!(segments[0], [50.0, 100.0 + 20.0, 50.0, 100.0 + 80.0]);
    }

    #[test]
    fn a_negative_stroke_width_cannot_produce_a_negative_half_width() {
        let (_, half) = arrow_local_geometry("right", -5.0, [100.0, 100.0]);
        assert_eq!(half, 0.0);
    }

    /// L'éditeur encadre chaque flèche par l'enveloppe de ses traits (`ARROW_EXTENTS`,
    /// `src/lib/ai-edition/annotations/arrowBounds.ts`) : elle doit être celle que dessine ce
    /// module, sinon le gimbal ne tombe plus sur la flèche.
    #[test]
    fn the_editor_frames_each_arrow_by_its_strokes() {
        let ts = include_str!("../../../src/lib/ai-edition/annotations/arrowBounds.ts");
        let table = &ts[ts.find("ARROW_EXTENTS").expect("la table")..];
        let table = &table[..table.find("};").expect("sa fin")];
        for dir in ["up", "down", "left", "right", "up-right", "up-left", "down-right", "down-left"] {
            let key = if dir.contains('-') { format!("\"{dir}\":") } else { format!("\t{dir}:") };
            let row = &table[table.find(&key).unwrap_or_else(|| panic!("{dir} absente"))..];
            let row = &row[row.find('[').expect("[") + 1..row.find(']').expect("]")];
            let got: Vec<f32> = row.split(',').map(|v| v.trim().parse().expect("nombre")).collect();
            let segs = arrow_segments_viewbox(dir);
            let xs = segs.iter().flat_map(|s| [s[0], s[2]]);
            let ys = segs.iter().flat_map(|s| [s[1], s[3]]);
            let want = [
                xs.clone().fold(f32::MAX, f32::min),
                ys.clone().fold(f32::MAX, f32::min),
                xs.fold(f32::MIN, f32::max),
                ys.fold(f32::MIN, f32::max),
            ];
            assert_eq!(got, want, "{dir}");
        }
    }
}

#[cfg(test)]
mod tilt_tests {
    use super::*;
    use crate::scene::SceneZoomRegion;

    /// `point_px` doit rendre les coins du plan sur les coins projetés, sans quoi tout ce qu'on
    /// pose dessus (le curseur) se décale par rapport à l'image que le shader y a dessinée.
    #[test]
    fn the_plane_corners_map_to_the_projected_corners() {
        let quad = rotated_quad_corners_px(1920.0, 1080.0, preset("left"), [0.0; 3]);
        for (i, (fx, fy)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].into_iter().enumerate()
        {
            let (x, y) = quad.point_px(fx, fy);
            let (ex, ey) = quad.corners[i];
            assert!(
                (x - ex).abs() < 1e-3 && (y - ey).abs() < 1e-3,
                "coin {i}: {x},{y} != {ex},{ey}"
            );
        }
    }

    /// Et le milieu du plan tombe au barycentre des quatre coins — la propriété qui distingue le
    /// bilinéaire (ce que fait le shader) d'un simple placement dans la bounding box.
    #[test]
    fn the_plane_centre_maps_to_the_centroid() {
        let quad = rotated_quad_corners_px(1920.0, 1080.0, preset("left"), [0.0; 3]);
        let (x, y) = quad.point_px(0.5, 0.5);
        let cx = quad.corners.iter().map(|c| c.0).sum::<f32>() / 4.0;
        let cy = quad.corners.iter().map(|c| c.1).sum::<f32>() / 4.0;
        assert!((x - cx).abs() < 1e-3 && (y - cy).abs() < 1e-3);
    }

    /// La raison d'être du correctif : sur un écran incliné, la position tiltée n'est PAS la
    /// position dans le rect droit. Si ces deux-là coïncidaient, le bug d'origine n'existerait
    /// pas — et ce test tomberait le jour où quelqu'un remettrait le rect droit.
    #[test]
    fn a_tilted_plane_moves_the_cursor_off_the_upright_rect() {
        let (w, h) = (1920.0f32, 1080.0f32);
        let quad = rotated_quad_corners_px(w, h, rotation3d_for(&Some("left".into())), [0.0; 3]);
        let mut worst: f32 = 0.0;
        for (fx, fy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.0)] {
            let (x, y) = quad.point_px(fx, fy);
            // Le même point posé sur le rect droit, dans le même repère centré.
            let (ux, uy) = ((fx - 0.5) * w, (fy - 0.5) * h);
            worst = worst.max((x - ux).hypot(y - uy));
        }
        assert!(
            worst > 20.0,
            "ecart max au rect droit trop faible: {worst}px"
        );
    }

    /// Le contrat du containment : après projection, aucun coin ne sort du rect d'origine.
    /// C'est ce qui garantit que le quad incliné n'est jamais coupé par le bord du cadre.
    #[test]
    fn every_preset_stays_inside_the_original_rect() {
        for (name, rot) in [
            ("left", rotation3d_for(&Some("left".into()))),
            ("right", rotation3d_for(&Some("right".into()))),
        ] {
            // Plusieurs formes de boîte : le débordement dépend du ratio.
            for (w, h) in [(1920.0f32, 1080.0f32), (1080.0, 1920.0), (800.0, 800.0)] {
                let corners = rotated_quad_corners_px(w, h, rot, [0.0; 3]).corners;
                let (max_x, max_y) = projected_extents(&corners);
                // Tolérance d'un demi-pixel : l'itération s'arrête à 0.1 % près.
                assert!(
                    max_x <= w * 0.5 + 0.5 && max_y <= h * 0.5 + 0.5,
                    "{name} {w}x{h} : étendue ({max_x:.1}, {max_y:.1}) dépasse ({:.1}, {:.1})",
                    w * 0.5,
                    h * 0.5
                );
            }
        }
    }

    /// `left` est l'`iso` de la v1.13.0 à la valeur près, `iso` se lit comme lui, et `right` en est
    /// le miroir exact : lacet et roulis inversés.
    #[test]
    fn iso_reads_as_left_and_right_mirrors_it() {
        let left = rotation3d_for(&Some("left".into()));
        assert_eq!(left, [-12.0, -18.0, -2.0], "l'iso de la v1.13.0");
        assert_eq!(rotation3d_for(&Some("iso".into())), left);
        assert_eq!(rotation3d_for(&Some("right".into())), [left[0], -left[1], -left[2]]);
    }

    /// Aucune arête d'un préset ne doit longer un axe de l'image. C'est LE critère qui distingue
    /// « un écran incliné » d'« un enregistrement tronqué » : un bord parfaitement vertical qui
    /// coupe une phrase se lit comme un `overflow: hidden`, quelle que soit la justesse du reste.
    #[test]
    fn no_preset_has_an_axis_aligned_edge() {
        for (name, rot) in [
            ("left", rotation3d_for(&Some("left".into()))),
            ("right", rotation3d_for(&Some("right".into()))),
        ] {
            let c = rotated_quad_corners_px(1920.0, 1080.0, rot, [0.0; 3]).corners;
            // haut, bas (contre l'horizontale) ; gauche, droite (contre la verticale)
            let h_angle = |p: (f32, f32), q: (f32, f32)| (q.1 - p.1).atan2(q.0 - p.0).to_degrees();
            let v_angle = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0).atan2(q.1 - p.1).to_degrees();
            let edges = [
                ("haut", h_angle(c[0], c[1])),
                ("bas", h_angle(c[3], c[2])),
                ("gauche", v_angle(c[0], c[3])),
                ("droite", v_angle(c[1], c[2])),
            ];
            for (edge, angle) in edges {
                assert!(
                    angle.abs() >= 2.0,
                    "{name} : arête {edge} à {angle:.2}° de son axe — ça se lit comme une découpe"
                );
            }
        }
    }

    fn presets() -> [(&'static str, [f32; 3]); 2] {
        [
            ("left", rotation3d_for(&Some("left".into()))),
            ("right", rotation3d_for(&Some("right".into()))),
        ]
    }

    fn depth_at(mb: [f32; 4], s: f32, t: f32) -> f32 {
        (s - 0.5) * mb[0] + (t - 0.5) * mb[1]
    }

    /// La forme close de `depth_mb` doit redonner le `pz` que `project_corner` calcule — sur tout
    /// le plan, pas seulement aux coins, et dans le repère exact où les coins ont été projetés.
    #[test]
    fn the_closed_form_depth_matches_the_rotation() {
        for (name, rot) in presets() {
            for (w, h) in [(1920.0f32, 1080.0f32), (1080.0, 1920.0), (800.0, 800.0)] {
                let quad = rotated_quad_corners_px(w, h, rot, [0.0; 3]);
                let mb = quad.depth_mb([w, h], [0.5, 0.5], false);
                let perspective = w.min(h) * PERSPECTIVE_FACTOR;
                for (i, (s, t)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                    .into_iter()
                    .enumerate()
                {
                    let (x0, y0) = ((s - 0.5) * w * quad.scale, (t - 0.5) * h * quad.scale);
                    // Même repère que les coins : projeter ce point redonne le coin rendu.
                    let (px, py) = project_corner(x0, y0, rot, perspective).unwrap();
                    let (cx, cy) = quad.corners[i];
                    assert!(
                        (px - cx).abs() < 1e-2 && (py - cy).abs() < 1e-2,
                        "{name} coin {i}"
                    );
                }
                for i in 0..=8 {
                    for j in 0..=8 {
                        let (s, t) = (i as f32 / 8.0, j as f32 / 8.0);
                        let (x0, y0) = ((s - 0.5) * w * quad.scale, (t - 0.5) * h * quad.scale);
                        let (_, _, pz) = rotate_corner(x0, y0, rot);
                        let z = depth_at(mb, s, t);
                        assert!(
                            (z - pz).abs() <= 1e-3 * w.max(h),
                            "{name} {w}x{h} ({s},{t}) : forme close {z} != pz {pz}"
                        );
                    }
                }
            }
        }
    }

    /// Le signe. Pour iso, le coin haut-droit est le PROCHE (dessiné plus grand), le bas-gauche le
    /// lointain : z(BL) < z(TR). Un signe inversé flouterait le coin proche, et la règle des 2°
    /// ne le verrait pas — d'où le recoupement avec la taille réellement dessinée.
    #[test]
    fn iso_depth_rises_towards_the_corner_drawn_larger() {
        let (w, h) = (1920.0f32, 1080.0f32);
        let rot = rotation3d_for(&Some("left".into()));
        let quad = rotated_quad_corners_px(w, h, rot, [0.0; 3]);
        let mb = quad.depth_mb([w, h], [0.5, 0.5], false);
        let (z_tr, z_bl) = (depth_at(mb, 1.0, 0.0), depth_at(mb, 0.0, 1.0));
        assert!(z_bl < z_tr, "z(BL) = {z_bl} doit être < z(TR) = {z_tr}");
        // Grossissement perspective d'un coin = position projetée / position tournée.
        let magnification = |i: usize, s: f32, t: f32| {
            let (x0, y0) = ((s - 0.5) * w * quad.scale, (t - 0.5) * h * quad.scale);
            let (rx, ry, _) = rotate_corner(x0, y0, rot);
            quad.corners[i].0.hypot(quad.corners[i].1) / rx.hypot(ry)
        };
        let (m_tr, m_bl) = (magnification(1, 1.0, 0.0), magnification(3, 0.0, 1.0));
        assert!(
            m_tr > m_bl * 1.2,
            "TR x{m_tr} devrait être nettement plus grossi que BL x{m_bl}"
        );
    }

    /// Le focus au centre du plan est à la profondeur du centre (0), et `k` reste nul réglage
    /// coupé : le shader ne quitte alors jamais son échantillon net.
    #[test]
    fn the_depth_slot_is_inert_when_off_and_centred() {
        for (name, rot) in presets() {
            let quad = rotated_quad_corners_px(1920.0, 1080.0, rot, [0.0; 3]);
            let mb = quad.depth_mb([1920.0, 1080.0], [0.5, 0.5], false);
            assert_eq!(mb[2], 0.0, "{name}");
            assert_eq!(mb[3], 0.0, "{name}");
            let off = quad.depth_mb([1920.0, 1080.0], [0.9, 0.2], false);
            assert!((off[2] - depth_at(off, 0.9, 0.2)).abs() < 1e-4, "{name}");
        }
        let flat = rotated_quad_corners_px(1920.0, 1080.0, [0.0, 0.0, 0.0], [0.0; 3]);
        assert_eq!(flat.depth_mb([1920.0, 1080.0], [0.1, 0.9], false), [0.0; 4]);
        // À plat, allumer ne floute rien : gx = gy = 0, donc |z − z_focus| = 0 partout.
        let lit = flat.depth_mb([1920.0, 1080.0], [0.1, 0.9], true);
        assert_eq!([lit[0], lit[1], lit[2]], [0.0; 3]);
    }

    /// Le cercle de confusion que le shader calcule (`k·|z − z_focus|`, texels source) : nul au
    /// focus, croissant vers le coin LOINTAIN, et le même en 1080p qu'en 4K — il est réglé en
    /// unités de la distance de fuite, pas en pixels de sortie.
    #[test]
    fn the_circle_of_confusion_grows_away_from_the_focus_and_ignores_resolution() {
        let rot = rotation3d_for(&Some("left".into()));
        let coc = |w: f32, h: f32, focus: [f32; 2], s: f32, t: f32| {
            let quad = rotated_quad_corners_px(w, h, rot, [0.0; 3]);
            let mb = quad.depth_mb([w, h], focus, true);
            mb[3] * (depth_at(mb, s, t) - mb[2]).abs()
        };
        let centre = [0.5, 0.5];
        assert!(coc(1920.0, 1080.0, centre, 0.5, 0.5) < 1e-4);
        // Coin lointain (BL) : ~0.19 P, donc ~4.6 texels, bien au-dessus du seuil net (0.5).
        let far = coc(1920.0, 1080.0, centre, 0.0, 1.0);
        assert!((3.5..6.0).contains(&far), "coin lointain {far}");
        // Focus posé sur le coin proche (TR) : le lointain s'en éloigne encore.
        assert!(coc(1920.0, 1080.0, [1.0, 0.0], 0.0, 1.0) > far * 1.8);
        let far_4k = coc(3840.0, 2160.0, centre, 0.0, 1.0);
        assert!((far_4k - far).abs() < 1e-3 * far, "{far_4k} != {far}");
    }

    #[test]
    fn a_flat_quad_is_left_alone() {
        // Sans rotation, aucun containment ne doit s'appliquer : les coins sont ceux du rect.
        let corners = rotated_quad_corners_px(1000.0, 600.0, [0.0, 0.0, 0.0], [0.0; 3]).corners;
        let (max_x, max_y) = projected_extents(&corners);
        assert!((max_x - 500.0).abs() < 0.5 && (max_y - 300.0).abs() < 0.5);
    }

    #[test]
    fn the_tilt_actually_tilts() {
        // Garde-fou contre un containment trop zélé qui aplatirait l'effet : les quatre coins
        // d'un quad incliné ne peuvent pas rester alignés deux à deux comme un rectangle droit.
        let corners = rotated_quad_corners_px(1920.0, 1080.0, preset("left"), [0.0; 3]).corners;
        let top_edge_slope = (corners[1].1 - corners[0].1).abs();
        assert!(
            top_edge_slope > 1.0,
            "arête supérieure horizontale : le tilt a disparu"
        );
    }

    fn preset(name: &str) -> [f32; 3] {
        rotation3d_for(&Some(name.into()))
    }

    /// Plus petit écart d'une arête du quad à son axe, en degrés.
    pub(super) fn min_edge_angle(c: &[(f32, f32); 4]) -> f32 {
        let h = |p: (f32, f32), q: (f32, f32)| (q.1 - p.1).atan2(q.0 - p.0).to_degrees().abs();
        let v = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0).atan2(q.1 - p.1).to_degrees().abs();
        h(c[0], c[1])
            .min(h(c[3], c[2]))
            .min(v(c[0], c[3]))
            .min(v(c[1], c[2]))
    }

    /// Toutes les parts dynamiques d'un budget réduit de `g`, sur une grille qui inclut les
    /// coins de la boîte (le pire cas combine les deux axes).
    fn budget_sweep(g: f32) -> impl Iterator<Item = [f32; 3]> {
        let n = 6;
        let b = DYNAMIC_TILT_BUDGET;
        (-n..=n).flat_map(move |i| {
            (-n..=n).map(move |j| {
                [
                    b[0] * g * i as f32 / n as f32,
                    b[1] * g * j as f32 / n as f32,
                    0.0,
                ]
            })
        })
    }

    /// La règle des 2° tient sur TOUT le balayage du budget, et pas qu'aux présets : à force 1
    /// sur la boîte entière, et pendant l'ease-in, où la part dynamique ne doit jamais faire
    /// passer une arête sous min(2°, ce que la base seule donne). Sous ~0,48 de force, `left`
    /// et `right` sont DÉJÀ dans la bande (l'ease-in traverse 0°) ; on ne leur demande alors que
    /// de ne pas empirer.
    #[test]
    fn the_budget_sweep_keeps_every_edge_off_axis() {
        let (w, h) = (1920.0f32, 1080.0f32);
        for name in ["left", "right"] {
            for k in 0..=400 {
                let strength = k as f32 / 400.0;
                let base = lerp_rotation3d([0.0; 3], preset(name), strength);
                let floor =
                    min_edge_angle(&rotated_quad_corners_px(w, h, base, [0.0; 3]).corners).min(2.0);
                let gate = smoothstep(PARALLAX_GATE_START, 1.0, strength);
                for d in budget_sweep(gate) {
                    let a = min_edge_angle(&rotated_quad_corners_px(w, h, base, d).corners);
                    assert!(
                        a >= floor - 1e-4,
                        "{name} force {strength} dyn {d:?} : arête à {a:.3}°, plancher {floor:.3}°"
                    );
                }
            }
        }
    }

    /// Échelle gelée : la part dynamique ne fait que re-projeter les coins, et le quad ne
    /// déborde toujours pas du rect d'origine — sur les trois formes de boîte de
    /// `every_preset_stays_inside_the_original_rect`.
    #[test]
    fn the_budget_sweep_stays_inside_the_original_rect() {
        for name in ["left", "right"] {
            for (w, h) in [(1920.0f32, 1080.0f32), (1080.0, 1920.0), (800.0, 800.0)] {
                for k in 0..=40 {
                    let strength = k as f32 / 40.0;
                    let base = lerp_rotation3d([0.0; 3], preset(name), strength);
                    let gate = smoothstep(PARALLAX_GATE_START, 1.0, strength);
                    for d in budget_sweep(gate) {
                        let c = rotated_quad_corners_px(w, h, base, d).corners;
                        let (mx, my) = projected_extents(&c);
                        assert!(
                            mx <= w * 0.5 + 0.5 && my <= h * 0.5 + 0.5,
                            "{name} {w}x{h} force {strength} dyn {d:?} : ({mx:.1}, {my:.1})"
                        );
                    }
                }
            }
        }
    }

    /// Même double règle pendant une transition CHAÎNÉE, par le vrai `zoom_state_at` : entre
    /// deux présets différents, la base traverse des poses qu'aucun préset ne valide
    /// (left→right passe par Y = 0), et l'échelle gelée n'y laisse plus de marge. C'est la
    /// porte (`ZoomState::tilt`) qui doit tenir le budget à l'écart.
    #[test]
    fn the_chained_sweep_keeps_every_edge_off_axis_and_inside() {
        let region = |rotation: Option<&str>, start: f64, end: f64| SceneZoomRegion {
            id: "z".into(),
            clip_index: None,
            start_sec: start,
            end_sec: end,
            scale: 2.0,
            focus_x: 0.5,
            focus_y: 0.5,
            focus_mode: None,
            rotation: rotation.map(Into::into),
            under_trim: false,
            hide_cursor: false,
        };
        // `orbit` n'incline pas l'écran (caméra réelle, `camera.rs`) : chaînée à un angle
        // fixe, la transition passe par l'écran droit, que ce balayage couvre aussi.
        let presets = [None, Some("left"), Some("right"), Some("orbit")];
        for a in presets {
            for b in presets {
                // Transition chaînée sur [4, 5] s.
                let regions = [region(a, 1.0, 4.0), region(b, 4.5, 8.0)];
                for k in 0..=200 {
                    let t = 4.0 + k as f32 / 200.0;
                    let state = zoom_state_at(&regions, t, None);
                    let base = state.rotation;
                    // Jamais les deux modèles à la fois.
                    assert!(
                        state.camera == 0.0 || is_identity_rotation(base),
                        "{a:?}→{b:?} t {t}"
                    );
                    let gate = smoothstep(PARALLAX_GATE_START, 1.0, state.tilt);
                    for (w, h) in [(1920.0f32, 1080.0f32), (1080.0, 1920.0), (800.0, 800.0)] {
                        let still = rotated_quad_corners_px(w, h, base, [0.0; 3]).corners;
                        let floor = min_edge_angle(&still).min(2.0);
                        // La boucle de containment s'arrête à `fit >= 0.999` : la base seule peut
                        // déjà dépasser d'un pixel. On juge la part dynamique, pas cette tolérance.
                        let (sx, sy) = projected_extents(&still);
                        let (lx, ly) = (sx.max(w * 0.5) + 0.5, sy.max(h * 0.5) + 0.5);
                        for d in budget_sweep(gate) {
                            let c = rotated_quad_corners_px(w, h, base, d).corners;
                            let (mx, my) = projected_extents(&c);
                            assert!(
                                mx <= lx && my <= ly,
                                "{a:?}→{b:?} {w}x{h} t {t} dyn {d:?} : ({mx:.1}, {my:.1})"
                            );
                            // La règle des 2° n'est posée qu'en 16:9, comme pour les présets.
                            if w <= h {
                                continue;
                            }
                            let angle = min_edge_angle(&c);
                            assert!(
                                angle >= floor - 1e-4,
                                "{a:?}→{b:?} {w}x{h} t {t} dyn {d:?} : arête à {angle:.3}°, plancher {floor:.3}°"
                            );
                        }
                    }
                }
                // Garde : entre deux angles fixes identiques, la porte reste ouverte tout du long ;
                // entre deux caméras réelles, la caméra aussi.
                if a.is_some() && a == b {
                    let mid = zoom_state_at(&regions, 4.5, None);
                    let open = if a == Some("orbit") {
                        mid.camera
                    } else {
                        mid.tilt
                    };
                    assert_eq!(open, 1.0, "{a:?}");
                }
            }
        }
    }

    /// `quad.scale` ne dépend que de la base : ce qui se règle dessus (rayon de l'écran et de
    /// son ombre) ne respire pas avec la parallaxe.
    #[test]
    fn the_scale_is_frozen_while_only_the_dynamic_part_moves() {
        for name in ["left", "right"] {
            let base = preset(name);
            let frozen = rotated_quad_corners_px(1920.0, 1080.0, base, [0.0; 3]);
            for d in budget_sweep(1.0) {
                let q = rotated_quad_corners_px(1920.0, 1080.0, base, d);
                assert_eq!(q.scale, frozen.scale, "{name} {d:?}");
            }
            // Garde : la part dynamique bouge bien les coins.
            let moved = rotated_quad_corners_px(1920.0, 1080.0, base, [1.9, 3.0, 0.0]);
            assert!((moved.corners[1].0 - frozen.corners[1].0).abs() > 5.0);
            // La profondeur de champ suit l'angle DESSINÉ, pas la base seule.
            let d = [1.9, 3.0, 0.0];
            let full = [base[0] + d[0], base[1] + d[1], base[2] + d[2]];
            assert_eq!(moved.depth_k, depth_coefficients(full), "{name}");
            assert_ne!(moved.depth_k, frozen.depth_k, "{name}");
        }
    }

    /// Une piste qui file vers la droite à `speed` écrans/s puis s'arrête à `stop`.
    fn swipe(speed: f32, stop: f32) -> CursorTrack {
        let samples = (0..=300)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, 0.2 + speed * t.min(stop), 0.5)
            })
            .collect();
        CursorTrack::new(samples, vec![], vec![])
    }

    const FULL_CUT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn no_track_means_no_dynamic_tilt() {
        assert_eq!(dynamic_tilt(1.0, None, FULL_CUT, 1.0, [0.0; 3]), [0.0; 3]);
    }

    #[test]
    fn nothing_moves_during_the_ease_in() {
        let track = swipe(0.5, 1.5);
        for k in 0..=85 {
            let strength = k as f32 / 100.0;
            assert_eq!(
                dynamic_tilt(1.0, Some(&track), FULL_CUT, strength, [0.0; 3]),
                [0.0; 3],
                "force {strength}"
            );
        }
        assert_ne!(
            dynamic_tilt(1.0, Some(&track), FULL_CUT, 0.95, [0.0; 3]),
            [0.0; 3]
        );
    }

    /// Le geste penche le plan dans son sens, puis le plan revient à la pose du préset au repos.
    #[test]
    fn the_plane_leans_into_the_gesture_and_settles_at_rest() {
        let track = swipe(0.5, 1.5);
        let moving = dynamic_tilt(1.0, Some(&track), FULL_CUT, 1.0, [0.0; 3]);
        assert!(moving[1] > 0.5, "vers la droite → +Y : {moving:?}");
        assert!(moving[0].abs() < 1e-3 && moving[2] == 0.0, "{moving:?}");
        // La piste de suivi rattrape en quelques centaines de ms.
        let rest = dynamic_tilt(4.0, Some(&track), FULL_CUT, 1.0, [0.0; 3]);
        assert!(rest[1].abs() < 0.05, "au repos : {rest:?}");
        // Vers le bas → le bord bas recule (−X).
        let down = CursorTrack::new(
            (0..=60)
                .map(|i| (i as f32 / 30.0, 0.5, 0.1 + 0.4 * i as f32 / 30.0))
                .collect(),
            vec![],
            vec![],
        );
        assert!(dynamic_tilt(1.0, Some(&down), FULL_CUT, 1.0, [0.0; 3])[0] < -0.5);
    }

    /// Quelle que soit la vitesse, la parallaxe reste dans le budget. Une coupe serrée (crop
    /// utilisateur) grossit la vitesse perçue, pas l'amplitude permise.
    #[test]
    fn the_amplitude_is_bounded() {
        let b = DYNAMIC_TILT_BUDGET;
        for speed in [0.1f32, 1.0, 10.0, 1000.0, -1000.0] {
            let track = swipe(speed, 9.0);
            for cut in [FULL_CUT, [0.4, 0.4, 0.45, 0.45]] {
                let d = dynamic_tilt(1.0, Some(&track), cut, 1.0, [0.0; 3]);
                assert!(
                    d[0].abs() <= b[0] && d[1].abs() <= b[1] && d[2] == 0.0,
                    "{speed} {d:?}"
                );
            }
        }
        let fast = dynamic_tilt(1.0, Some(&swipe(1000.0, 9.0)), FULL_CUT, 1.0, [0.0; 3]);
        assert!(fast[1] > b[1] - 0.1, "saturation au budget : {fast:?}");
    }

    /// Pure fonction de `t` : l'ordre des appels (lecture, seek arrière) ne change rien.
    #[test]
    fn the_dynamic_tilt_is_a_pure_function_of_time() {
        let track = swipe(0.7, 2.0);
        let at = |i: usize| dynamic_tilt(i as f32 / 30.0, Some(&track), FULL_CUT, 1.0, [0.0; 3]);
        let forward: Vec<_> = (0..90).map(at).collect();
        for i in (0..90).rev() {
            assert_eq!(at(i), forward[i]);
        }
    }

    // ---- Impact du clic ----------------------------------------------------------------

    const MS: f32 = 1.0 / 260.0;

    /// Creux −1 à 49,5 ms, rebond +0,164 à 165 ms, zéro à pente nulle à 260 ms, rien hors
    /// fenêtre.
    #[test]
    fn the_tap_envelope_has_its_contact_rebound_and_flat_landing() {
        let (mut lo, mut lo_ms) = (f32::MAX, 0.0);
        let (mut hi, mut hi_ms) = (f32::MIN, 0.0);
        for i in 0..2600 {
            let ms = i as f32 * 0.1;
            let v = tap(ms * MS);
            if v < lo {
                (lo, lo_ms) = (v, ms);
            }
            if v > hi {
                (hi, hi_ms) = (v, ms);
            }
        }
        assert!(
            (lo + 1.0).abs() < 1e-3 && (lo_ms - 49.5).abs() < 0.3,
            "creux {lo} à {lo_ms} ms"
        );
        assert!(
            (hi - 0.164).abs() < 1e-3 && (hi_ms - 165.3).abs() < 0.5,
            "rebond {hi} à {hi_ms} ms"
        );
        assert_eq!(tap(1.0), 0.0);
        assert_eq!(tap(-1e-4), 0.0);
        assert_eq!(tap(0.0), 0.0);
        // Pente nulle à l'atterrissage : à 1 ms de la fin, la valeur est déjà sous 1e-4.
        assert!(tap(259.0 * MS).abs() < 1e-4, "{}", tap(259.0 * MS));
        // Pas de cassure de pente (celle de `bounce` à 98,8 ms) : dérivée seconde bornée partout.
        let d2 = |e: f32| (tap(e + 1e-3) - 2.0 * tap(e) + tap(e - 1e-3)) / 1e-6;
        for i in 2..998 {
            assert!(
                d2(i as f32 / 1000.0).abs() < 60.0,
                "cassure à e = {}",
                i as f32 / 1000.0
            );
        }
    }

    /// Une piste immobile au point `(x, y)`, avec des clics.
    fn still(x: f32, y: f32, clicks: Vec<f32>) -> CursorTrack {
        CursorTrack::new(
            (0..=90).map(|i| (i as f32 / 30.0, x, y)).collect(),
            clicks,
            vec![],
        )
    }

    /// La coupe entière, sans restriction : le point de la piste EST le point du plan.
    fn full_aim(p: (f32, f32)) -> Option<[f32; 2]> {
        ((0.0..=1.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)).then_some([p.0, p.1])
    }

    const WHOLE: [f32; 2] = [0.0, 100.0];

    /// Clic à droite → +Y ; en bas → −X ; au contact, le côté cliqué recule (z diminue).
    #[test]
    fn the_clicked_side_recedes() {
        let t = 1.0 + 49.5 / 1000.0;
        let right = click_impact(t, &still(1.0, 0.5, vec![1.0]), WHOLE, full_aim);
        assert!(
            (right[1] - CLICK_IMPACT_DEG).abs() < 1e-2 && right[0].abs() < 1e-6,
            "{right:?}"
        );
        let bottom = click_impact(t, &still(0.5, 1.0, vec![1.0]), WHOLE, full_aim);
        assert!(
            (bottom[0] + CLICK_IMPACT_DEG).abs() < 1e-2 && bottom[1].abs() < 1e-6,
            "{bottom:?}"
        );

        let z = |x: f32, y: f32, rot: [f32; 3]| rotate_corner(x, y, rot).2;
        for name in ["left", "right"] {
            let base = preset(name);
            let with = |d: [f32; 3]| [base[0] + d[0], base[1] + d[1], base[2] + d[2]];
            // Milieu du bord droit / du bord bas, et le bord opposé qui avance.
            assert!(
                z(960.0, 0.0, with(right)) < z(960.0, 0.0, base),
                "{name} droite"
            );
            assert!(
                z(-960.0, 0.0, with(right)) > z(-960.0, 0.0, base),
                "{name} gauche"
            );
            assert!(
                z(0.0, 540.0, with(bottom)) < z(0.0, 540.0, base),
                "{name} bas"
            );
            assert!(
                z(0.0, -540.0, with(bottom)) > z(0.0, -540.0, base),
                "{name} haut"
            );
        }
        // Au centre : pas d'axe, rien ne bouge.
        assert_eq!(
            click_impact(t, &still(0.5, 0.5, vec![1.0]), WHOLE, full_aim),
            [0.0; 3]
        );
    }

    /// Double clic : la somme est bornée — à 33 ms d'écart elle atteindrait 1,81.
    #[test]
    fn a_double_click_stays_bounded() {
        let track = still(1.0, 1.0, vec![1.0, 1.033]);
        let mut peak = 0.0f32;
        for i in 0..400 {
            let d = click_impact(1.0 + i as f32 / 1000.0, &track, WHOLE, full_aim);
            assert!(
                d[0].abs() <= CLICK_IMPACT_DEG && d[1].abs() <= CLICK_IMPACT_DEG,
                "{d:?}"
            );
            peak = peak.max(d[1]);
        }
        assert_eq!(
            peak, CLICK_IMPACT_DEG,
            "la somme brute dépasse 1 et se fait borner"
        );
    }

    /// Rien hors de la fenêtre du clic, du clip actif ou de la coupe visible.
    #[test]
    fn clicks_outside_the_window_the_clip_or_the_crop_do_nothing() {
        let track = still(1.0, 0.5, vec![1.0]);
        assert_eq!(
            click_impact(0.99, &track, WHOLE, full_aim),
            [0.0; 3],
            "avant le clic"
        );
        assert_eq!(
            click_impact(1.26, &track, WHOLE, full_aim),
            [0.0; 3],
            "après 260 ms"
        );
        let t = 1.05;
        assert_eq!(
            click_impact(t, &track, [1.01, 9.0], full_aim),
            [0.0; 3],
            "clic coupé avant"
        );
        assert_eq!(
            click_impact(t, &track, [0.0, 1.0], full_aim),
            [0.0; 3],
            "fin exclusive"
        );
        assert_ne!(
            click_impact(t, &track, [1.0, 9.0], full_aim),
            [0.0; 3],
            "début inclus"
        );
        assert_eq!(
            click_impact(t, &track, WHOLE, |_| None),
            [0.0; 3],
            "hors coupe"
        );
        assert_eq!(dynamic_tilt(t, None, FULL_CUT, 1.0, [0.0; 3]), [0.0; 3]);
    }

    /// L'axe est visé à l'instant du clic : un glisser qui suit ne le fait pas vaciller.
    #[test]
    fn the_aim_is_frozen_at_the_click() {
        let drag = CursorTrack::new(
            (0..=90)
                .map(|i| {
                    let t = i as f32 / 30.0;
                    (
                        t,
                        if t <= 1.0 {
                            1.0
                        } else {
                            (1.0 - 3.0 * (t - 1.0)).max(0.0)
                        },
                        0.5,
                    )
                })
                .collect(),
            vec![1.0],
            vec![],
        );
        let rest = still(1.0, 0.5, vec![1.0]);
        for i in 0..26 {
            let t = 1.0 + i as f32 / 100.0;
            assert_eq!(
                click_impact(t, &drag, WHOLE, full_aim),
                click_impact(t, &rest, WHOLE, full_aim),
                "{t}"
            );
        }
    }

    /// L'impact passe par la porte de la parallaxe : rien pendant l'ease-in, et la somme des
    /// deux reste dans le budget — donc dans le balayage des tests de la règle des 2°.
    #[test]
    fn the_impact_shares_the_parallax_gate_and_budget() {
        let impact = [-CLICK_IMPACT_DEG, CLICK_IMPACT_DEG, 0.0];
        for k in 0..=85 {
            let strength = k as f32 / 100.0;
            assert_eq!(
                dynamic_tilt(1.0, None, FULL_CUT, strength, impact),
                [0.0; 3]
            );
        }
        assert_eq!(dynamic_tilt(1.0, None, FULL_CUT, 1.0, impact), impact);
        let b = DYNAMIC_TILT_BUDGET;
        assert!(CLICK_IMPACT_DEG <= b[0] && CLICK_IMPACT_DEG <= b[1]);
        // Parallaxe saturée dans le même sens : la SOMME est bornée.
        let fast = swipe(1000.0, 9.0);
        let d = dynamic_tilt(1.0, Some(&fast), FULL_CUT, 1.0, impact);
        assert!(d[1] <= b[1] && d[1] > b[1] - 1e-3, "{d:?}");
        let d = dynamic_tilt(1.0, Some(&fast), FULL_CUT, 0.95, impact);
        let gate = smoothstep(PARALLAX_GATE_START, 1.0, 0.95);
        assert!(
            d[1] <= b[1] * gate + 1e-5 && d[0].abs() <= b[0] * gate + 1e-5,
            "{d:?}"
        );
    }

    /// Échelle gelée pendant l'impact : seuls les coins bougent, et assez pour se voir.
    #[test]
    fn a_corner_click_moves_the_plane_visibly_at_a_frozen_scale() {
        let track = still(1.0, 1.0, vec![1.0]);
        for name in ["left", "right"] {
            let base = rotated_quad_corners_px(1920.0, 1080.0, preset(name), [0.0; 3]);
            let mut worst = 0.0f32;
            for i in 0..=26 {
                let d = click_impact(1.0 + i as f32 / 100.0, &track, WHOLE, full_aim);
                let q = rotated_quad_corners_px(1920.0, 1080.0, preset(name), d);
                assert_eq!(q.scale, base.scale, "{name}");
                for (a, b) in q.corners.iter().zip(base.corners) {
                    worst = worst.max((a.0 - b.0).hypot(a.1 - b.1));
                }
            }
            // Mesuré à 1080p pour un clic dans un coin : voir la sortie en cas d'échec.
            assert!(worst > 15.0, "{name} : {worst:.1} px, invisible");
        }
    }

    /// `ZoomState::tilt` : la force pour une région à préset, 0 sans préset.
    #[test]
    fn the_tilt_gate_follows_the_region_strength_only_with_a_preset() {
        let region = |rotation: Option<&str>| SceneZoomRegion {
            id: "z".into(),
            clip_index: None,
            start_sec: 2.0,
            end_sec: 8.0,
            scale: 2.0,
            focus_x: 0.5,
            focus_y: 0.5,
            focus_mode: None,
            rotation: rotation.map(Into::into),
            under_trim: false,
            hide_cursor: false,
        };
        assert_eq!(zoom_state_at(&[region(Some("left"))], 5.0, None).tilt, 1.0);
        assert_eq!(zoom_state_at(&[region(None)], 5.0, None).tilt, 0.0);
        let easing = zoom_state_at(&[region(Some("left"))], 1.2, None);
        assert!(easing.tilt > 0.0 && easing.tilt < 1.0, "{}", easing.tilt);
        assert_eq!(zoom_state_at(&[region(Some("left"))], 0.0, None).tilt, 0.0);
    }

    // ---- Mapping inverse du mode 8, reproduit à l'identique -------------------------------
    // Le pixel shader retrouve (s,t) dans le quad projeté en résolvant un système quadratique.
    // Le miroir ci-dessous est une COPIE de `shaders.hlsl` (mode 8) : même algèbre, même choix
    // de racine, mêmes tolérances. Il sert à interroger ce mapping sans GPU — un bord droit qui
    // tranche un écran penché ne peut venir que de trois endroits (les coins, ce mapping, le
    // rect source), et c'est le seul des trois qu'on ne pouvait pas encore examiner.

    fn cross2(a: (f32, f32), b: (f32, f32)) -> f32 {
        a.0 * b.1 - a.1 * b.0
    }

    fn sub(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
        (a.0 - b.0, a.1 - b.1)
    }

    /// Point du quad pour un couple (s,t) — la direction que le shader inverse.
    fn forward_bilinear(corners: &[(f32, f32); 4], s: f32, t: f32) -> (f32, f32) {
        let (c00, c10, c11, c01) = (corners[0], corners[1], corners[2], corners[3]);
        let e = sub(c10, c00);
        let f = sub(c01, c00);
        let g = (c00.0 - c10.0 - c01.0 + c11.0, c00.1 - c10.1 - c01.1 + c11.1);
        (
            c00.0 + e.0 * s + f.0 * t + g.0 * s * t,
            c00.1 + e.1 * s + f.1 * t + g.1 * s * t,
        )
    }

    /// `None` = le shader rend ce pixel TRANSPARENT (donc un trou dans l'écran incliné).
    fn shader_inverse_bilinear(corners: &[(f32, f32); 4], p: (f32, f32)) -> Option<(f32, f32)> {
        let (c00, c10, c11, c01) = (corners[0], corners[1], corners[2], corners[3]);
        let e = sub(c10, c00);
        let f = sub(c01, c00);
        let g = (c00.0 - c10.0 - c01.0 + c11.0, c00.1 - c10.1 - c01.1 + c11.1);
        let h = sub(p, c00);
        let k2 = cross2(g, f);
        let k1 = cross2(e, f) + cross2(h, g);
        let k0 = cross2(h, e);
        // Pour une racine `t` candidate, le `s` correspondant — et si le couple tombe dans le quad.
        let st_for_root = |t: f32| -> Option<(f32, f32)> {
            let denom_x = e.0 + g.0 * t;
            let denom_y = e.1 + g.1 * t;
            let s = if denom_x.abs() > denom_y.abs() {
                (h.0 - f.0 * t) / denom_x
            } else {
                (h.1 - f.1 * t) / denom_y
            };
            ((-0.02..=1.02).contains(&s) && (-0.02..=1.02).contains(&t)).then_some((s, t))
        };
        // Seuil RELATIF. Un prését « left »/« right » est une rotation Y pure : le quad projeté
        // est un trapèze symétrique dont `f` et `g` sont tous deux verticaux, donc k2 = 0
        // exactement — au bruit d'arrondi près, et ce bruit vaut quelques centièmes sur des
        // produits en 10^6. Un seuil absolu de 0.001 le manquait, l'équation partait dans la
        // branche quadratique avec un k2 ≈ 0, et `(-k1 + sqrt(k1²)) / 2k2` y perd toute
        // précision : soustraire deux nombres presque égaux ne laisse que du bruit, divisé
        // ensuite par un k2 minuscule. C'est ça qui amputait l'écran incliné.
        if k2.abs() < 1e-5 * k1.abs() {
            let t = if k1.abs() < 1e-6 { 0.0 } else { -k0 / k1 };
            return st_for_root(t);
        }
        let disc = k1 * k1 - 4.0 * k2 * k0;
        if disc < 0.0 {
            return None;
        }
        // Forme stable : `q` évite la soustraction catastrophique, et les deux racines s'en
        // déduisent sans jamais retrancher deux quantités voisines. Le signe s'écrit en ternaire
        // et non via `signum`, pour coller au shader — où `sign()` vaut 0 en 0 et annulerait `q`.
        let sign_k1 = if k1 >= 0.0 { 1.0 } else { -1.0 };
        let q = -0.5 * (k1 + sign_k1 * disc.sqrt());
        let roots = [q / k2, if q.abs() > 0.0 { k0 / q } else { q / k2 }];
        // Les DEUX racines sont essayées : trancher sur `t` seul retenait parfois celle dont le
        // `s` tombe hors du quad, et le pixel était alors déclaré dehors alors que l'autre racine
        // le plaçait dedans.
        st_for_root(roots[0]).or_else(|| st_for_root(roots[1]))
    }

    #[test]
    fn the_shader_mapping_covers_the_whole_tilted_quad() {
        // Le bug rapporté : « une sorte d'overflow hidden qui tronque le screen recording ». Si le
        // mapping inverse perd des pixels pourtant intérieurs au quad, le trou a exactement cette
        // allure — un bord net, sans rapport avec la géométrie visible.
        for (name, rot) in [
            ("left", rotation3d_for(&Some("left".into()))),
            ("right", rotation3d_for(&Some("right".into()))),
        ] {
            let corners = rotated_quad_corners_px(1920.0, 1080.0, rot, [0.0; 3]).corners;
            let mut dropped = Vec::new();
            let n = 64;
            for i in 0..=n {
                for j in 0..=n {
                    // On reste à un cheveu des arêtes : le contour exact est une frontière où le
                    // rejet est légitime.
                    let s = 0.002 + (i as f32 / n as f32) * 0.996;
                    let t = 0.002 + (j as f32 / n as f32) * 0.996;
                    let p = forward_bilinear(&corners, s, t);
                    match shader_inverse_bilinear(&corners, p) {
                        None => dropped.push((s, t)),
                        Some((s2, t2)) => {
                            // Retrouver le mauvais (s,t) est aussi grave : l'écran afficherait
                            // alors un morceau de lui-même au mauvais endroit.
                            if (s2 - s).abs() > 0.01 || (t2 - t).abs() > 0.01 {
                                dropped.push((s, t));
                            }
                        }
                    }
                }
            }
            assert!(
                dropped.is_empty(),
                "{name} : {} points intérieurs perdus par le mapping, p.ex. {:?}",
                dropped.len(),
                &dropped[..dropped.len().min(5)]
            );
        }
    }
}

#[cfg(test)]
mod exporter_frame_totals {
    use super::*;
    use crate::scene::SceneSpeedRegion;

    fn region(start_sec: f64, end_sec: f64, speed: f64) -> SceneSpeedRegion {
        SceneSpeedRegion {
            clip_index: None,
            start_sec,
            end_sec,
            speed,
        }
    }

    fn frames(start_sec: f64, end_sec: f64, regions: &[SceneSpeedRegion], fps: f64) -> u64 {
        timeline_frames(&[(start_sec, end_sec, regions)], fps)
    }

    /// Des fenêtres enchaînées comme les clips de `walk_composited_timeline`.
    fn timeline_frames(windows: &[(f64, f64, &[SceneSpeedRegion])], fps: f64) -> u64 {
        let mut output_sec = 0.0;
        let mut total = 0;
        for &(start_sec, end_sec, regions) in windows {
            let segments = speed_segments_for_window(regions, start_sec, end_sec, output_sec, fps);
            total += segments.iter().map(|s| s.frame_count).sum::<u64>();
            if let Some(last) = segments.last() {
                output_sec = last.output_end_sec();
            }
        }
        total
    }

    /// Le total que la barre d'export doit viser, mesuré sur ce que `walk_composited_timeline`
    /// itère réellement.
    ///
    /// Le jumeau de ce test est `src/lib/exporter/outputFrameCount.test.ts`, avec la MÊME
    /// table de chiffres. Le natif n'envoie qu'un compteur de frames brut ; le total et donc
    /// le pourcentage sont calculés côté TS, et rien ne reliait les deux calculs. Résultat
    /// livré : le total TS ignorait les speed regions, donc un clip entièrement en 1,25×
    /// rendait 80 % des frames annoncées et la barre s'arrêtait à 80 % — le « figé à ~80 % »
    /// d'OpenScreen#371, au chiffre près. Toucher un côté doit faire rougir l'autre.
    #[test]
    fn speed_segments_match_the_exporter_frame_totals() {
        const FPS: f64 = 30.0;
        assert_eq!(frames(0.0, 10.0, &[], FPS), 300, "sans région");
        assert_eq!(
            frames(0.0, 10.0, &[region(0.0, 10.0, 1.25)], FPS),
            240,
            "1,25× : 80 % de 300, exactement le symptôme"
        );
        assert_eq!(
            frames(0.0, 10.0, &[region(0.0, 10.0, 0.5)], FPS),
            600,
            "0,5×"
        );
        assert_eq!(
            frames(0.0, 10.0, &[region(2.0, 4.0, 2.0)], FPS),
            60 + 30 + 180,
            "couverture partielle"
        );
        assert_eq!(
            frames(1.0, 5.0, &[region(0.0, 100.0, 2.0)], FPS),
            60,
            "région débordant la fenêtre gardée"
        );
        let issue_876_fps = 60.0;
        let first_clip = frames(
            0.0,
            44.81830642526596,
            &[region(44.818, 44.818, 1.5)],
            issue_876_fps,
        );
        assert_eq!(first_clip, 2690, "une région vide ne double pas le premier clip");
        assert_eq!(
            timeline_frames(
                &[
                    (0.0, 44.81830642526596, &[region(44.818, 44.818, 1.5)]),
                    (0.0, 47.833333, &[region(0.0, 1.87, 1.5)]),
                ],
                issue_876_fps
            ),
            5522,
            "total corrigé du repro #876 : 5521,7 frames programme"
        );
        assert_eq!(
            frames(
                0.0,
                10.0,
                &[region(2.0, 6.0, 2.0), region(4.0, 8.0, 4.0)],
                FPS
            ),
            60 + 60 + 15 + 60,
            "recouvrement : la première région garde la portion déjà couverte"
        );
        assert_eq!(
            frames(0.0, 10.0, &[region(0.0, 10.0, 0.0)], FPS),
            300,
            "vitesse non positive traitée comme 1×"
        );
        assert_eq!(frames(4.0, 4.0, &[], FPS), 0, "fenêtre vide");
        assert_eq!(frames(0.0, 10.0, &[], 0.0), 0, "fps non positif");
    }

    /// Le projet du QA de la v2.1.0 : deux clips du même fichier, six coupes, une région 1,5× et
    /// une 4× par clip. 2444,86 frames programme ; arrondir chacun des 14 spans vers le haut en
    /// rendait 2452.
    #[test]
    fn a_cut_up_timeline_lands_on_its_programme_duration() {
        let end = 48.789333;
        let speeds = [region(33.711, 36.202, 1.5), region(36.202, 38.693, 4.0)];
        let windows: Vec<(f64, f64, &[SceneSpeedRegion])> = [
            (0.0, 10.614275104787234),
            (13.105645300531915, 14.88),
            (16.03, 21.54),
            (21.85, 24.83),
            (26.53, 43.806592608510634),
            (46.34986635, end),
            (0.0, 10.614275104787234),
            (13.105645300531915, end),
        ]
        .into_iter()
        .map(|(start, end)| (start, end, &speeds[..]))
        .collect();
        assert_eq!(timeline_frames(&windows, 30.0), 2445);
    }

    /// L'erreur ne grossit plus avec le nombre de spans : 200 fenêtres de 0,35 s, chacune à
    /// moitié en 1,5×, font 1 750 frames programme. Arrondir par span en rendait 2 000.
    #[test]
    fn the_error_stays_under_a_frame_whatever_the_span_count() {
        let regions: Vec<SceneSpeedRegion> = (0..200)
            .map(|i| region(i as f64 + 0.1, i as f64 + 0.275, 1.5))
            .collect();
        let windows: Vec<(f64, f64, &[SceneSpeedRegion])> = (0..200)
            .map(|i| (i as f64, i as f64 + 0.35, &regions[..]))
            .collect();
        assert_eq!(timeline_frames(&windows, 30.0), 1750);
    }
}

#[cfg(test)]
mod programme_clock {
    use super::*;
    use crate::scene::Scene;

    const FPS: f64 = 30.0;

    /// Deux clips du même fichier, une région de vitesse chacun, et une région du clip 1 posée
    /// dans la fenêtre du clip 0 : seul son `clipIndex` dit qu'elle n'est pas à lui.
    fn scene() -> Scene {
        Scene::from_json(
            r##"{
            "clips":[{"screenPath":"/s.mp4","webcamPath":"","sourceStartSec":0,"sourceEndSec":4,"webcamOffsetSec":0,"hasAudio":false},
                     {"screenPath":"/s.mp4","webcamPath":"","sourceStartSec":10,"sourceEndSec":13,"webcamOffsetSec":0,"hasAudio":false}],
            "layout":{"preset":"no-webcam","webcamSize":1,"webcamShape":"rounded","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false},
            "effects":{"padding":0,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0},
            "background":{"kind":"color","color":"#000000"},
            "zoomRegions":[],
            "speedRegions":[{"clipIndex":0,"startSec":1.0,"endSec":2.0,"speed":2.0},
                            {"clipIndex":1,"startSec":0.5,"endSec":3.5,"speed":4.0},
                            {"clipIndex":1,"startSec":11.0,"endSec":12.0,"speed":0.5}],
            "cursor":{"show":false,"size":1,"smoothing":0,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"},
            "cropByClip":[null,null],
            "output":{"width":1920,"height":1080,"fps":null}
        }"##,
        )
        .expect("scène")
    }

    /// La preview et l'export tombent sur le même temps programme : pour chaque frame que la
    /// marche d'export compose (mêmes spans, même cible source, même `frames / out_fps`),
    /// l'horloge interrogée au seul temps source rend la même valeur.
    #[test]
    fn the_clock_matches_the_export_walk_at_every_frame() {
        let scene = scene();
        let mut frames: u64 = 0;
        let mut output_sec = 0.0;
        for (i, clip) in scene.clips.iter().enumerate() {
            let window = scene.for_clip_window(i, clip.source_start_sec, clip.source_end_sec);
            let clock = ProgrammeClock::for_clip(&scene, i, FPS).expect("horloge");
            let segments = speed_segments_for_window(
                &window.speed_regions,
                clip.source_start_sec,
                clip.source_end_sec,
                output_sec,
                FPS,
            );
            if let Some(last) = segments.last() {
                output_sec = last.output_end_sec();
            }
            for s in &segments {
                for k in 0..s.frame_count {
                    let target = s.source_time(k, FPS);
                    let export = (frames as f64 / FPS) as f32;
                    let preview = clock.at(target) as f32;
                    assert!(
                        (export - preview).abs() <= 1e-6,
                        "clip {i} frame {frames} (source {target}) : export {export}, preview {preview}"
                    );
                    frames += 1;
                }
            }
        }
        // 1 s à 1×, 1 s à 2×, 2 s à 1× ; puis 1 s à 1×, 1 s à 0,5×, 1 s à 1×.
        assert_eq!(
            frames,
            30 + 15 + 60 + 30 + 60 + 30,
            "garde : la région du clip 1 posée dans la fenêtre du clip 0 doit être ignorée"
        );
    }

    /// Le temps programme ne saute pas à la frontière de clip et ne recule jamais.
    #[test]
    fn the_clock_is_continuous_across_clips_and_clamped_to_the_window() {
        let scene = scene();
        let first = ProgrammeClock::for_clip(&scene, 0, FPS).expect("clip 0");
        let second = ProgrammeClock::for_clip(&scene, 1, FPS).expect("clip 1");
        assert_eq!(first.at(0.0), 0.0);
        assert_eq!(first.at(4.0), second.at(10.0));
        assert_eq!(second.at(10.0), 105.0 / FPS);
        // Hors fenêtre (sous une coupe) : borné, jamais extrapolé.
        assert_eq!(second.at(3.0), second.at(10.0));
        assert_eq!(second.at(99.0), 225.0 / FPS);
        let mut last = -1.0;
        for step in 0..=1300 {
            let t = second.at(step as f64 / 100.0);
            assert!(t >= last, "recul à {step}");
            last = t;
        }
        assert!(ProgrammeClock::for_clip(&scene, 2, FPS).is_none());
        assert!(ProgrammeClock::for_clip(&scene, 0, 0.0).is_none());
    }
}

#[cfg(test)]
mod orbit_camera_tests {
    use super::*;
    use crate::cursor::CursorTrack;
    use crate::scene::SceneZoomRegion;

    /// Une région en focus auto : c'est là que l'orbite suit le pointeur. Son point de focus,
    /// (0,2 ; 0,7), ne sert qu'en manuel.
    fn region(rotation: &str, start: f64, end: f64) -> SceneZoomRegion {
        SceneZoomRegion {
            id: "z".into(),
            clip_index: None,
            start_sec: start,
            end_sec: end,
            scale: 2.0,
            focus_x: 0.2,
            focus_y: 0.7,
            focus_mode: Some("auto".into()),
            rotation: Some(rotation.into()),
            under_trim: false,
            hide_cursor: false,
        }
    }

    /// Une piste de 20 s échantillonnée à 30 Hz, position donnée par `at(t)`.
    fn track(at: impl Fn(f32) -> (f32, f32)) -> CursorTrack {
        CursorTrack::new(
            (0..=600)
                .map(|i| {
                    let t = i as f32 / 30.0;
                    let (x, y) = at(t);
                    (t, x, y)
                })
                .collect(),
            vec![],
            vec![],
        )
    }

    fn whole(track: &CursorTrack) -> CameraFrame<'_> {
        CameraFrame {
            track: Some(track),
            crop: [0.0, 0.0, 1.0, 1.0],
            window: [0.0, 100.0],
        }
    }

    /// Sous l'orbite en focus auto, l'écran n'est pas incliné et ne glisse pas (focus au centre) :
    /// seule la caméra, de poids la force de la région, vise et tourne avec le pointeur. Hors
    /// région, l'état plat exact.
    #[test]
    fn the_auto_orbit_rides_the_zoom_envelope() {
        let tr = track(|_| (0.85, 0.5));
        let f = whole(&tr);
        let r = [region("orbit", 2.0, 8.0)];
        let full = zoom_state_in(&r, 5.0, Some(&tr), &f, &ScreenClock::default());
        assert_eq!(
            (full.rotation, full.tilt, full.camera),
            ([0.0; 3], 0.0, 1.0)
        );
        assert_eq!((full.scale, full.focus), (2.0, [0.5, 0.5]));
        assert!(
            full.aim[0] > 0.7 && (full.aim[1] - 0.5).abs() < 1e-3,
            "{:?}",
            full.aim
        );
        assert!(
            (full.orbit[0] - 0.85).abs() < 1e-3 && (full.orbit[1] - 0.5).abs() < 1e-3,
            "{:?}",
            full.orbit
        );
        let easing = zoom_state_in(&r, 1.5, Some(&tr), &f, &ScreenClock::default());
        assert!(
            easing.camera > 0.0 && easing.camera < 1.0,
            "{}",
            easing.camera
        );
        let raw = orbit_at(&r[0], 1.5, &f);
        assert_eq!(
            (easing.aim, easing.orbit),
            (
                weighted(raw.aim, easing.camera),
                weighted(raw.orbit, easing.camera)
            )
        );
        assert_eq!(easing.focus, [0.5, 0.5]);
        let out = zoom_state_in(&r, 0.0, Some(&tr), &f, &ScreenClock::default());
        assert_eq!(
            (out.scale, out.rotation, out.camera, out.aim, out.orbit),
            (1.0, [0.0; 3], 0.0, [0.5; 2], [0.5; 2])
        );
        // Sans piste, la caméra vise le centre, au repos.
        let blind = zoom_state_at(&r, 5.0, None);
        assert_eq!((blind.aim, blind.orbit), ([0.5, 0.5], [0.5, 0.5]));
        // Un angle fixe garde exactement son état.
        let left = zoom_state_in(&[region("left", 2.0, 8.0)], 5.0, Some(&tr), &f, &ScreenClock::default());
        assert_eq!((left.rotation, left.camera), ([-12.0, -18.0, -2.0], 0.0));
        let unknown =
            zoom_state_in(&[region("swing-clicks", 2.0, 8.0)], 5.0, Some(&tr), &f, &ScreenClock::default());
        assert_eq!((unknown.rotation, unknown.tilt, unknown.camera), ([0.0; 3], 0.0, 0.0));
    }

    /// En focus manuel, l'orbite ne suit pas le pointeur : son point de focus la pose comme un
    /// pointeur garé là (l'œil sur l'orbite du point, la visée bornée à la portée du zoom), et
    /// l'écran ne glisse pas. Sans piste, pareil : le manuel n'en a pas besoin.
    #[test]
    fn the_manual_orbit_sits_on_its_focus_point() {
        let tr = track(|t| (0.5 + 0.4 * (t * 1.3).sin(), 0.3));
        let parked = track(|_| (0.2, 0.7));
        let mut manual = region("orbit", 2.0, 8.0);
        manual.focus_mode = Some("manual".into());
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
        for t in [3.0f32, 5.0, 7.0] {
            let m = zoom_state_in(std::slice::from_ref(&manual), t, Some(&tr), &whole(&tr), &ScreenClock::default());
            assert_eq!((m.camera, m.focus), (1.0, [0.5, 0.5]), "t {t}");
            // Zoom 2 : la visée reste dans [0,25 ; 0,75], la portée du gimbal.
            assert!(near(m.orbit, [0.2, 0.7]) && near(m.aim, [0.25, 0.7]), "t {t} : {:?} {:?}", m.orbit, m.aim);
            let p = zoom_state_in(&[region("orbit", 2.0, 8.0)], t, Some(&parked), &whole(&parked), &ScreenClock::default());
            assert!(near(m.orbit, p.orbit) && near(m.aim, p.aim), "t {t} : {:?} {:?}", p.orbit, p.aim);
            let blind = zoom_state_at(std::slice::from_ref(&manual), t, None);
            assert_eq!((blind.aim, blind.orbit), (m.aim, m.orbit), "t {t} : sans piste");
        }
        // Garde : la même région en auto suit le pointeur.
        let auto = |t: f32| zoom_state_in(&[region("orbit", 2.0, 8.0)], t, Some(&tr), &whole(&tr), &ScreenClock::default());
        assert!(!near(auto(3.0).orbit, auto(5.0).orbit));
    }

    /// Chaînée à un angle fixe, la transition passe par l'écran droit sans jamais mélanger les
    /// deux modèles, et sans saut ; entre deux caméras réelles, la caméra reste pleine.
    #[test]
    fn chained_regions_never_mix_the_two_models() {
        let tr = track(|t| (0.2 + 0.05 * t, 0.5));
        let f = whole(&tr);
        for regions in [
            [region("left", 1.0, 4.0), region("orbit", 4.5, 8.0)],
            [region("orbit", 1.0, 4.0), region("right", 4.5, 8.0)],
            [
                region("orbit", 1.0, 4.0),
                region("orbit", 4.5, 8.0),
            ],
        ] {
            let both = regions[0].rotation == regions[1].rotation;
            let mut last: Option<ZoomState> = None;
            for k in 0..=400 {
                // La transition chaînée couvre [4, 5] s, le palier la suit jusqu'à 4,5 s.
                let t = 3.9 + k as f32 * 1.3 / 400.0;
                let s = zoom_state_in(&regions, t, Some(&tr), &f, &ScreenClock::default());
                assert!(
                    s.camera == 0.0 || is_identity_rotation(s.rotation),
                    "t {t} : {s:?}",
                    s = (s.camera, s.rotation)
                );
                if both {
                    assert_eq!(s.camera, 1.0, "t {t}");
                }
                if let Some(p) = &last {
                    let jump = (s.camera - p.camera).abs()
                        + (0..3)
                            .map(|i| (s.rotation[i] - p.rotation[i]).abs() / 20.0)
                            .sum::<f32>()
                        + (0..2)
                            .map(|i| (s.aim[i] - p.aim[i]).abs() + (s.orbit[i] - p.orbit[i]).abs())
                            .sum::<f32>();
                    assert!(jump < 0.05, "saut à t {t} : {jump}");
                }
                last = Some(s);
            }
        }
    }

    /// Seek arrière ou lecture : même état.
    #[test]
    fn the_follow_state_is_a_pure_function_of_time() {
        let tr = track(|t| (0.5 + 0.4 * (t * 1.3).sin(), 0.5 + 0.3 * (t * 0.7).cos()));
        let f = whole(&tr);
        let r = [region("orbit", 2.0, 8.0)];
        let at = |i: usize| {
            let s = zoom_state_in(
                &r,
                1.0 + i as f32 / 30.0,
                Some(&tr),
                &f,
                &ScreenClock::default(),
            );
            (s.camera, s.aim, s.orbit, s.scale)
        };
        let forward: Vec<_> = (0..240).map(at).collect();
        for i in (0..240).rev() {
            assert_eq!(at(i), forward[i], "frame {i}");
        }
    }
}
