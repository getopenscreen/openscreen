//! Piste curseur depuis un `.cursor.json` openscreen. Fournit position interpolée
//! et facteur de « click bounce » — consommés par frame (temps fractionnaire), donc
//! le motion blur du curseur vient gratuitement du supersampling temporel.

use anyhow::{Context, Result};

// Paramètres de suivi auto — parité stricte avec
// `src/lib/zoomMath/constants.ts` (AUTO_FOLLOW_PARAMS), partagés
// là-bas entre preview et export pour que la caméra suive le curseur à l'identique.
const AUTO_FOLLOW_MIN_FACTOR: f32 = 0.1;
const AUTO_FOLLOW_MAX_FACTOR: f32 = 0.25;
const AUTO_FOLLOW_RAMP_DISTANCE: f32 = 0.15;
const AUTO_FOLLOW_REFERENCE_MS: f32 = 1000.0 / 40.0;

/// Part de la vue zoomée, par axe, où le pointeur bouge sans que la vue le suive : sa moitié
/// centrale (`follow_in_view`). Au-delà, la vue le rattrape juste assez pour le ramener au bord de
/// cette zone. Sans elle, la vue suivait chaque petit geste et le cadrage paraissait nerveux.
const FOLLOW_DEAD_ZONE: f32 = 0.5;

// Convergence du curseur dessiné sur le point cliqué (`pinned_at`). L'approche accompagne la
// plongée du curseur modélisé, et la tenue couvre son appui (du clic à 80 ms après).
const PIN_APPROACH_S: f32 = 0.25;
const PIN_HOLD_S: f32 = 0.1;
const PIN_RELEASE_S: f32 = 0.25;

fn smoothstep01(x: f32) -> f32 {
    let u = x.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

#[derive(Clone)]
pub struct CursorTrack {
    /// (t_secondes, cx, cy) normalisés dans le cadre screen, triés. Shared between clones, like
    /// every list here: a smoothed track is the whole recording at 240 Hz, about 10 MB a list an
    /// hour, and the preview hands the same one out at every cut it crosses, and to its worker at
    /// every edit (`SmoothedCursors`). A clone copies nothing.
    samples: std::sync::Arc<Vec<(f32, f32, f32)>>,
    /// Même piste après lissage exponentiel adaptatif — ce que le suivi auto du zoom doit
    /// consommer. `samples` reste la piste BRUTE : le rendu du curseur lui-même et le click
    /// bounce doivent coller à la position réelle, seule la caméra est amortie.
    follow_samples: std::sync::Arc<Vec<(f32, f32, f32)>>,
    /// The track the auto-focus camera reads (`follow_samples` and `follow_in_view`): `samples`
    /// itself, except on a track smoothed with breaks (`smoothed_with_breaks`), where it is the
    /// track smoothed without them. Only the drawn cursor restarts at a cut; the camera frames
    /// exactly as it does without the restarts.
    camera_samples: std::sync::Arc<Vec<(f32, f32, f32)>>,
    /// instants de clic (secondes) dans la fenêtre.
    clicks: std::sync::Arc<Vec<f32>>,
    /// Left-button transitions, including the state inherited before a trimmed offset.
    presses: std::sync::Arc<Vec<(f32, bool)>>,
    /// Position BRUTE de chaque clic (même ordre que `clicks`) : le pixel où l'utilisateur a
    /// réellement cliqué. `smoothed()` la garde telle quelle, alors que la piste lissée passe
    /// ailleurs à cet instant (cf. `pinned_at`).
    click_points: std::sync::Arc<Vec<(f32, f32)>>,
    /// CHANGEMENTS de visibilité : `(instant, visible)`, triés. Comme `types`, c'est une
    /// fonction en escalier. Une piste ancienne sans champ `visible` reste visible.
    visibility: std::sync::Arc<Vec<(f32, bool)>>,
    /// CHANGEMENTS d'état du curseur : (instant, `"arrow"` / `"text"` / `"pointer"` / …), triés.
    /// Une fonction en escalier, pas une valeur par échantillon : l'état tient sur des secondes
    /// entières alors que la position est échantillonnée toutes les 33 ms (~30 Hz, cf.
    /// `CURSOR_SAMPLE_INTERVAL_MS` côté Electron), donc n'enregistrer que les
    /// transitions garde cette liste minuscule et rend `type_at` trivial.
    types: std::sync::Arc<Vec<(f32, String)>>,
    /// Les vues du suivi à zone morte déjà rejouées, par `(t0, fin, échelle)` : une par région auto
    /// (`follow_in_view`). Partagé entre clones, qui ont les mêmes échantillons.
    view_cache:
        std::sync::Arc<std::sync::Mutex<Vec<(ViewKey, std::sync::Arc<Vec<(f32, f32, f32)>>)>>>,
    /// Le pointeur est déjà PEINT dans les pixels (`<vidéo>.pointer.json`, cf. `load`) : la
    /// piste sert au suivi auto du zoom, mais rien ne la dessine, ni sprite ni impact de clic,
    /// sans quoi un second curseur se poserait sur le premier (`frame_geometry::cursor_alpha`).
    painted_in: bool,
}

type ViewKey = (u32, u32, u32, [u32; 4]);
/// L'image entière comme recadrage `[x0, y0, x1, y1]` : le repère de la piste elle-même.
pub const WHOLE_FRAME: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// Assez pour toutes les régions auto d'un clip ; au-delà, la plus ancienne est rejouée.
const VIEW_CACHE_LEN: usize = 32;

/// Interpolation linéaire dans une liste `(t, x, y)` triée ; saturation aux bornes.
fn sample_at(samples: &[(f32, f32, f32)], t: f32) -> Option<(f32, f32)> {
    if samples.is_empty() {
        return None;
    }
    if t <= samples[0].0 {
        let s = samples[0];
        return Some((s.1, s.2));
    }
    if t >= samples[samples.len() - 1].0 {
        let s = *samples.last().unwrap();
        return Some((s.1, s.2));
    }
    // recherche du segment encadrant
    let i = samples.partition_point(|s| s.0 <= t);
    let a = samples[i - 1];
    let b = samples[i];
    let f = if b.0 > a.0 {
        (t - a.0) / (b.0 - a.0)
    } else {
        0.0
    };
    Some((a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f))
}

/// Port de `advanceFollowFocus` (`cursorFollowUtils.ts`) : lissage exponentiel dont le facteur
/// croît avec la distance à la cible (loin = rattrape vite, près = décélère), corrigé en temps
/// pour être indépendant de la cadence.
///
/// La version TS est **séquentielle** : elle avance un `prev` d'une frame à l'autre. Rejouer ça
/// par frame ici ferait dépendre l'image du chemin parcouru pour l'atteindre — deux rendus du
/// même instant divergeraient selon qu'on y arrive en lecture ou par un seek, et la preview ne
/// correspondrait plus à l'export. On applique donc le même filtre UNE fois, sur les
/// échantillons de télémétrie eux-mêmes : le résultat est identique en lecture linéaire et reste
/// une pure fonction de `t`.
fn smooth_follow_samples(samples: &[(f32, f32, f32)]) -> Vec<(f32, f32, f32)> {
    let mut smoothed: Vec<(f32, f32, f32)> = Vec::with_capacity(samples.len());
    let mut prev: Option<(f32, f32, f32)> = None;
    for &(t, x, y) in samples {
        let Some((prev_t, px, py)) = prev else {
            smoothed.push((t, x, y));
            prev = Some((t, x, y));
            continue;
        };
        let dt_ms = (t - prev_t) * 1000.0;
        if !(dt_ms > 0.0) {
            // Horodatages dupliqués : on garde la valeur déjà lissée plutôt que de diviser par 0.
            smoothed.push((t, px, py));
            prev = Some((t, px, py));
            continue;
        }
        let (nx, ny) = follow_step((px, py), (x, y), dt_ms);
        smoothed.push((t, nx, ny));
        prev = Some((t, nx, ny));
    }
    smoothed
}

/// Un point de la piste dans le recadrage `[x0, y0, x1, y1]`, en 0..1 de celui-ci. Sans borne :
/// un pointeur hors du recadrage tire la vue vers ce bord, comme hors de l'écran. L'image
/// entière rend le point tel quel, au bit près.
fn in_crop(crop: [f32; 4], (x, y): (f32, f32)) -> (f32, f32) {
    let [x0, y0, x1, y1] = crop;
    ((x - x0) / (x1 - x0).max(1e-6), (y - y0) / (y1 - y0).max(1e-6))
}

/// Un pas du lissage de suivi : `from` avance vers `to` d'un facteur qui croît avec la distance
/// (loin = rattrape vite, près = décélère), corrigé en temps sur `dt_ms`.
fn follow_step(from: (f32, f32), to: (f32, f32), dt_ms: f32) -> (f32, f32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let distance = (dx * dx + dy * dy).sqrt();
    let ramp = (distance / AUTO_FOLLOW_RAMP_DISTANCE).min(1.0);
    let base = AUTO_FOLLOW_MIN_FACTOR + (AUTO_FOLLOW_MAX_FACTOR - AUTO_FOLLOW_MIN_FACTOR) * ramp;
    let factor = 1.0 - (1.0 - base).powf(dt_ms / AUTO_FOLLOW_REFERENCE_MS);
    (from.0 + dx * factor, from.1 + dy * factor)
}

impl CursorTrack {
    /// Seul point de construction : garantit que `follow_samples` est toujours dérivé des
    /// échantillons courants. Une piste re-lissée (`smoothed`) recalcule donc aussi son suivi,
    /// pour que la caméra suive la trajectoire que l'utilisateur voit réellement.
    pub(crate) fn new(
        samples: Vec<(f32, f32, f32)>,
        clicks: Vec<f32>,
        types: Vec<(f32, String)>,
    ) -> CursorTrack {
        CursorTrack::new_with_visibility(samples, clicks, types, Vec::new())
    }

    pub(crate) fn new_with_visibility(
        samples: Vec<(f32, f32, f32)>,
        clicks: Vec<f32>,
        types: Vec<(f32, String)>,
        visibility: Vec<(f32, bool)>,
    ) -> CursorTrack {
        let follow_samples = std::sync::Arc::new(smooth_follow_samples(&samples));
        let click_points = clicks
            .iter()
            .map(|&tc| sample_at(&samples, tc).unwrap_or((0.0, 0.0)))
            .collect();
        let samples = std::sync::Arc::new(samples);
        CursorTrack {
            camera_samples: samples.clone(),
            samples,
            follow_samples,
            clicks: std::sync::Arc::new(clicks),
            presses: std::sync::Arc::new(Vec::new()),
            click_points: std::sync::Arc::new(click_points),
            visibility: std::sync::Arc::new(visibility),
            types: std::sync::Arc::new(types),
            view_cache: Default::default(),
            painted_in: false,
        }
    }

    /// The same track seen on a picture turned by 180°: every position mirrored, times,
    /// clicks, visibility and cursor types unchanged. A turned clip is planned entirely in
    /// what the viewer sees, so its telemetry is turned once here rather than at every reader.
    pub fn turned(&self) -> CursorTrack {
        let flip = |v: &[(f32, f32, f32)]| -> std::sync::Arc<Vec<(f32, f32, f32)>> {
            std::sync::Arc::new(v.iter().map(|&(t, x, y)| (t, 1.0 - x, 1.0 - y)).collect())
        };
        let samples = flip(&self.samples);
        let camera_samples = if std::sync::Arc::ptr_eq(&self.samples, &self.camera_samples) {
            samples.clone()
        } else {
            flip(&self.camera_samples)
        };
        CursorTrack {
            samples,
            camera_samples,
            follow_samples: flip(&self.follow_samples),
            clicks: self.clicks.clone(),
            presses: self.presses.clone(),
            click_points: std::sync::Arc::new(
                self.click_points.iter().map(|&(x, y)| (1.0 - x, 1.0 - y)).collect(),
            ),
            visibility: self.visibility.clone(),
            types: self.types.clone(),
            view_cache: Default::default(),
            painted_in: self.painted_in,
        }
    }

    /// Vrai pour une piste chargée depuis un `.pointer.json` : voir le champ `painted_in`.
    pub fn painted_in(&self) -> bool {
        self.painted_in
    }

    /// Visibilité enregistrée au temps `t`. Les anciens sidecars qui n'ont pas ce champ sont
    /// visibles par défaut, comme les lecteurs TypeScript.
    pub fn visible_at(&self, t: f32) -> bool {
        let i = self.visibility.partition_point(|(tc, _)| *tc <= t);
        if i == 0 {
            true
        } else {
            self.visibility[i - 1].1
        }
    }

    /// État du curseur au temps `t` : la dernière transition à `t` ou avant. `None` avant la
    /// première (enregistrement sans état tagué → l'appelant retombe sur la flèche).
    pub fn type_at(&self, t: f32) -> Option<&str> {
        let i = self.types.partition_point(|(tc, _)| *tc <= t);
        (i > 0).then(|| self.types[i - 1].1.as_str())
    }

    /// Nombre d'échantillons de la piste (utile au diag de chargement).
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Charge la fenêtre [offset_ms, offset_ms + dur_s*1000] et la ramène à t=0.
    ///
    /// Un `<vidéo>.cursor.json` absent retombe sur `<vidéo>.pointer.json` : une prise dont le
    /// pointeur est peint dans l'image (Linux sous Hyprland, dont le portail ne sait pas l'en
    /// sortir) ne sait que où il était. Résolu ICI, pas à chaque appelant : l'aperçu, l'export
    /// MP4 et le GIF passent tous le chemin du `.cursor.json` et passent tous par ici.
    pub fn load(path: &str, offset_ms: f64, dur_s: f64) -> Result<CursorTrack> {
        match CursorTrack::load_file(path, offset_ms, dur_s) {
            Err(error) if !std::path::Path::new(path).exists() => {
                let Some(stem) = path.strip_suffix(".cursor.json") else {
                    return Err(error);
                };
                let pointer = format!("{stem}.pointer.json");
                if !std::path::Path::new(&pointer).exists() {
                    return Err(error);
                }
                let mut track = CursorTrack::load_file(&pointer, offset_ms, dur_s)?;
                track.painted_in = true;
                Ok(track)
            }
            loaded => loaded,
        }
    }

    fn load_file(path: &str, offset_ms: f64, dur_s: f64) -> Result<CursorTrack> {
        let txt = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
        let v: serde_json::Value = serde_json::from_str(&txt)?;
        let arr = v["samples"].as_array().context("samples[]")?;
        let mut samples = Vec::new();
        let mut clicks = Vec::new();
        let mut types: Vec<(f32, String)> = Vec::new();
        let mut visibility_at_offset = true;
        let mut visibility_sample_time = f64::NEG_INFINITY;
        // A clipped track inherits the last recorded state at its source offset. Using the first
        // later sample would reveal a cursor early when that sample is the transition to visible.
        for s in arr {
            let tm = s["timeMs"].as_f64().unwrap_or(-1.0);
            if tm >= 0.0 && tm <= offset_ms && tm >= visibility_sample_time {
                visibility_sample_time = tm;
                visibility_at_offset = s
                    .get("visible")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(true);
            }
        }
        let mut visibility = vec![(0.0, visibility_at_offset)];
        let mut presses = Vec::new();
        for s in arr {
            let tm = s["timeMs"].as_f64().unwrap_or(-1.0);
            // No upper bound: a mouseup after the window still ends a hold that runs past it,
            // instead of turning that hold into a short pulse.
            if tm < 0.0 {
                continue;
            }
            let down = match s["interactionType"].as_str() {
                Some("click" | "double-click") => true,
                Some("mouseup") => false,
                _ => continue,
            };
            presses.push((((tm - offset_ms) / 1000.0) as f32, down));
        }
        presses.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A press with no mouseup before the next press (or the end) was a short click: Windows
        // records a press and release inside one sample as a lone `click`, and old recordings
        // have no mouseup at all. Give each such press a short pulse instead of a hold that lasts
        // until some later release.
        let releases: Vec<_> = presses
            .iter()
            .enumerate()
            .filter(|(_, (_, down))| *down)
            .filter(|(i, (t, _))| {
                presses
                    .get(i + 1)
                    .is_none_or(|&(next, down)| down && next > t + 0.16)
            })
            .map(|(_, (t, _))| (t + 0.16, false))
            .collect();
        presses.extend(releases);
        presses.sort_by(|a, b| a.0.total_cmp(&b.0));
        let end = offset_ms + dur_s * 1000.0;
        for s in arr {
            let tm = s["timeMs"].as_f64().unwrap_or(-1.0);
            if tm < offset_ms || tm > end {
                continue;
            }
            let t = ((tm - offset_ms) / 1000.0) as f32;
            let cx = s["cx"].as_f64().unwrap_or(0.0) as f32;
            let cy = s["cy"].as_f64().unwrap_or(0.0) as f32;
            samples.push((t, cx, cy));
            let visible = s
                .get("visible")
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            if visibility.last().map(|(_, previous)| *previous) != Some(visible) {
                visibility.push((t, visible));
            }
            if visible && s["interactionType"].as_str() == Some("click") {
                clicks.push(t);
            }
            // Seules les TRANSITIONS sont retenues — voir `types`. Le helper
            // macOS rend nil hors texte/pointeur pour que le rendu retombe sur
            // la flèche. Le sidecar stocke ça en JSON null ou omet la clé.
            // Ignorer ces échantillons gardait le dernier type sémantique
            // (`pointer`/`text`) : un thème restait collé après le retour à la
            // flèche. Null / absence = reset vers `arrow`.
            let ct = match s.get("cursorType") {
                Some(v) => v
                    .as_str()
                    .filter(|label| !label.is_empty())
                    .unwrap_or("arrow"),
                None => "arrow",
            };
            if types.last().map(|(_, prev)| prev.as_str()) != Some(ct) {
                types.push((t, ct.to_string()));
            }
        }
        samples.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        clicks.sort_by(|a, b| a.partial_cmp(b).unwrap());
        types.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        visibility.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut track = CursorTrack::new_with_visibility(samples, clicks, types, visibility);
        track.presses = std::sync::Arc::new(presses);
        Ok(track)
    }

    pub fn visible_since(&self, t: f32) -> f32 {
        let i = self.visibility.partition_point(|(at, _)| *at <= t);
        if i == 0 {
            f32::NEG_INFINITY
        } else {
            self.visibility[i - 1].0
        }
    }

    /// Start of the current left-button hold. Position-only sidecars have no hold.
    pub fn pressed_since(&self, t: f32) -> Option<f32> {
        let i = self.presses.partition_point(|(at, _)| *at <= t);
        if i == 0 {
            return None;
        }
        let (at, down) = self.presses[i - 1];
        (down && self.visible_at(t)).then_some(at)
    }

    #[cfg(test)]
    pub(crate) fn touch_fixture(release: f32) -> CursorTrack {
        let mut track = CursorTrack::new(
            vec![
                (0.0, 0.2, 0.5),
                (0.5, 0.4, 0.3),
                (1.0, 0.8, 0.5),
                (2.0, 0.8, 0.5),
            ],
            vec![0.25],
            Vec::new(),
        );
        track.presses = std::sync::Arc::new(vec![(0.25, true), (release, false)]);
        track
    }

    /// Position lissée au temps `t`, pour le suivi auto du zoom. La télémétrie brute est
    /// échantillonnée trop finement pour piloter une caméra directement : la suivre au sample
    /// près donne un pan nerveux. Voir `smooth_follow_samples`.
    pub fn follow_at(&self, t: f32) -> Option<(f32, f32)> {
        sample_at(&self.follow_samples, t)
    }

    /// Le centre de la vue d'un zoom auto d'échelle `scale` à `t`, parti de `follow_at(t0)` en
    /// `t0` : `follow_at` avec une zone morte. La vue ne bouge pas tant que le pointeur reste dans
    /// la part `FOLLOW_DEAD_ZONE` de sa largeur autour de son centre ; il en sort, elle le
    /// rattrape avec le même lissage, juste assez pour le ramener au bord de la zone. Bornée à ce
    /// qu'une vue de `1/scale` peut atteindre, pour que la zone se mesure contre la vue affichée.
    ///
    /// Tout se joue dans le recadrage `crop` du clip (`[x0, y0, x1, y1]` dans le repère de la
    /// piste) : la vue zoomée en est une part, et le focus rendu s'y exprime en 0..1, comme le
    /// focus manuel. Lu dans l'image entière, le pointeur sortait de la vue dès qu'un recadrage
    /// la décentrait.
    ///
    /// Rejouée depuis `t0` sur les échantillons BRUTS, puis mise en cache jusqu'à `t_end` : une
    /// fonction pure de `(t0, t, t_end)`, donc la même en preview et à l'export, après un seek
    /// comme en lecture. Le cache ne garde rien après la fenêtre de la région.
    pub fn follow_in_view(
        &self,
        t0: f32,
        t: f32,
        t_end: f32,
        scale: f32,
        crop: [f32; 4],
    ) -> Option<(f32, f32)> {
        let t_end = t_end.max(t0);
        let t = t.clamp(t0, t_end);
        let states = self.view_states(t0, t_end, scale, crop)?;
        let half = 0.5 / scale.max(1.0);
        let reach = |v: f32| v.clamp(half, 1.0 - half);
        // Après le dernier échantillon, la vue continue de rattraper le pointeur resté immobile
        // jusqu'au bord de la zone, au lieu de se figer à mi-course.
        let &(at, vx, vy) = states.last()?;
        if t > at {
            let (_, x, y) = *self.camera_samples.last()?;
            let (x, y) = in_crop(crop, (x, y));
            let dead = half * FOLLOW_DEAD_ZONE;
            let pull = |cursor: f32, view: f32| cursor - (cursor - view).clamp(-dead, dead);
            let (nx, ny) = follow_step((vx, vy), (pull(x, vx), pull(y, vy)), (t - at) * 1000.0);
            return Some((reach(nx), reach(ny)));
        }
        if states.len() == 1 {
            return Some((vx, vy));
        }
        // Entre deux états, linéaire, comme `follow_at`.
        let i = states.partition_point(|s| s.0 < t).max(1);
        let (a, b) = (states[i - 1], states[i]);
        let f = if b.0 > a.0 {
            ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some((a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f))
    }

    /// Les états `(t, x, y)` de `t0` à la fin de la fenêtre d'une région. Le dernier point est
    /// interpolé à `t_end` si le curseur a encore des échantillons après cette fenêtre.
    fn view_states(
        &self,
        t0: f32,
        t_end: f32,
        scale: f32,
        crop: [f32; 4],
    ) -> Option<std::sync::Arc<Vec<(f32, f32, f32)>>> {
        let t_end = t_end.max(t0);
        let key = (t0.to_bits(), t_end.to_bits(), scale.to_bits(), crop.map(f32::to_bits));
        if let Some((_, v)) = self.view_cache.lock().ok()?.iter().find(|(k, _)| *k == key) {
            return Some(v.clone());
        }
        let half = 0.5 / scale.max(1.0);
        let dead = half * FOLLOW_DEAD_ZONE;
        let reach = |v: f32| v.clamp(half, 1.0 - half);
        // La cible : le point qui ramène le pointeur au bord de la zone, la vue elle-même dedans.
        let pull = |cursor: f32, view: f32| cursor - (cursor - view).clamp(-dead, dead);
        let (x0, y0) = in_crop(crop, self.follow_at(t0)?);
        let mut view = (reach(x0), reach(y0));
        let mut states = vec![(t0, view.0, view.1)];
        let first = self.camera_samples.partition_point(|s| s.0 <= t0);
        let end = self.camera_samples.partition_point(|s| s.0 <= t_end);
        for &(ts, x, y) in &self.camera_samples[first..end] {
            let (x, y) = in_crop(crop, (x, y));
            let at = states.last().map_or(t0, |s| s.0);
            let (nx, ny) =
                follow_step(view, (pull(x, view.0), pull(y, view.1)), (ts - at) * 1000.0);
            view = (reach(nx), reach(ny));
            states.push((ts, view.0, view.1));
        }
        let at = states.last().map_or(t0, |s| s.0);
        if at < t_end {
            if let Some(&(ts, x, y)) = self.camera_samples.get(end) {
                let (x, y) = in_crop(crop, (x, y));
                let (nx, ny) =
                    follow_step(view, (pull(x, view.0), pull(y, view.1)), (ts - at) * 1000.0);
                let f = ((t_end - at) / (ts - at)).clamp(0.0, 1.0);
                states.push((
                    t_end,
                    view.0 + (nx - view.0) * f,
                    view.1 + (ny - view.1) * f,
                ));
            }
        }
        let states = std::sync::Arc::new(states);
        let mut cache = self.view_cache.lock().ok()?;
        if cache.len() >= VIEW_CACHE_LEN {
            cache.remove(0);
        }
        cache.push((key, states.clone()));
        Some(states)
    }

    /// Position (cx, cy) au temps `t` (interpolation linéaire), ou None si hors piste. Brute, sauf
    /// sur une piste `smoothed()`.
    pub fn at(&self, t: f32) -> Option<(f32, f32)> {
        sample_at(&self.samples, t)
    }

    /// `at(t)`, ramenée sur la position brute de chaque clic autour de lui : la pointe du curseur
    /// modélisé doit toucher le pixel cliqué. Sur une piste lissée, le ressort traîne derrière la
    /// souris et le contact tombait à côté de la cible ; sans lissage, la piste brute dérive pendant
    /// le contact dès que la souris repart.
    ///
    /// Pour chaque clic `tc`, un poids vers son point : il monte en smoothstep sur
    /// `PIN_APPROACH_S`, vaut 1 sur `[tc, tc + PIN_HOLD_S]` (le contact), puis retombe en
    /// smoothstep sur `PIN_RELEASE_S`. Les clics s'appliquent dans l'ordre, le plus récent
    /// l'emporte. L'approche d'un clic ne commence qu'à la fin de la tenue du précédent : deux clics
    /// rapprochés posent chacun la pointe sur leur point. Sous `2 * PIN_HOLD_S` d'écart, la tenue et
    /// l'approche suivante se partagent l'écart à parts égales. Continue en `t` ; hors de ces
    /// fenêtres, `at(t)` à l'identique.
    pub fn pinned_at(&self, t: f32) -> Option<(f32, f32)> {
        let (mut x, mut y) = self.at(t)?;
        let lo = self
            .clicks
            .partition_point(|&tc| tc <= t - PIN_HOLD_S - PIN_RELEASE_S);
        let hi = self.clicks.partition_point(|&tc| tc < t + PIN_APPROACH_S);
        let hold = |i: usize| match self.clicks.get(i + 1) {
            Some(&next) => ((next - self.clicks[i]) * 0.5).min(PIN_HOLD_S),
            None => PIN_HOLD_S,
        };
        for i in lo..hi.max(lo) {
            let d = t - self.clicks[i];
            let w = if d < 0.0 {
                let approach = match i.checked_sub(1) {
                    Some(p) => (self.clicks[i] - self.clicks[p] - hold(p)).clamp(1e-3, PIN_APPROACH_S),
                    None => PIN_APPROACH_S,
                };
                smoothstep01(1.0 + d / approach)
            } else {
                1.0 - smoothstep01((d - hold(i)) / PIN_RELEASE_S)
            };
            let (cx, cy) = self.click_points[i];
            (x, y) = if w >= 1.0 {
                (cx, cy)
            } else {
                (x + (cx - x) * w, y + (cy - y) * w)
            };
        }
        Some((x, y))
    }

    /// Les clics de `(lo, hi]` avec leur position brute, triés.
    pub fn clicks_with_points(
        &self,
        lo: f32,
        hi: f32,
    ) -> impl Iterator<Item = (f32, (f32, f32))> + '_ {
        let a = self.clicks.partition_point(|&tc| tc <= lo);
        let b = self.clicks.partition_point(|&tc| tc <= hi).max(a);
        self.clicks[a..b]
            .iter()
            .copied()
            .zip(self.click_points[a..b].iter().copied())
    }

    /// Facteur d'échelle « click bounce ». Cette fonction est la SEULE référence de la courbe :
    /// son ancien jumeau TS (`nativeCursor.ts`) a été supprimé avec pixi.js, et
    /// `scripts/inspect-native-cursor-click-bounce.mjs` ne fait que la recopier. Le curseur
    /// PRESSE (rétrécit jusqu'à 0.76, 0..38% de la fenêtre d'animation) PUIS REBONDIT (grossit
    /// jusqu'à 1.16, 38..100%), pas un simple pop qui ne fait que grossir puis redécroître. Seul le clic le
    /// plus récent précédant `t` compte (au-delà de la fenêtre, un clic antérieur n'a plus
    /// aucun effet — contrairement à l'ancienne décroissance exponentielle à queue infinie qui
    /// masquait ce bug). L'amplitude utilisateur (clickBounce) s'applique dans `plan_cursor`.
    pub fn bounce(&self, t: f32) -> f32 {
        const ANIM_S: f32 = 0.26; // 260 ms
        const PRESS_FRAC: f32 = 0.38;
        let Some(tc) = self.last_click_at(t) else {
            return 1.0;
        };
        let elapsed = (t - tc) / ANIM_S;
        if elapsed >= 1.0 {
            return 1.0;
        }
        if elapsed < PRESS_FRAC {
            let press = (elapsed / PRESS_FRAC * std::f32::consts::PI).sin();
            1.0 - press * 0.24
        } else {
            let rebound =
                ((elapsed - PRESS_FRAC) / (1.0 - PRESS_FRAC) * std::f32::consts::PI).sin();
            1.0 + rebound * 0.16
        }
    }

    /// L'instant du dernier clic à `t` ou avant, `None` s'il n'y en a pas. C'est le point de
    /// départ commun du rebond d'échelle (`bounce`) et de l'abaissement de la hauteur du curseur
    /// modélisé — les deux doivent lire le MÊME contact, sinon le sprite s'écrase et se pose à
    /// deux instants différents. Les clics sont triés croissant (voir `CursorTrack::new`).
    pub(crate) fn last_click_at(&self, t: f32) -> Option<f32> {
        let i = self.clicks.partition_point(|&tc| tc <= t);
        if i == 0 {
            return None;
        }
        Some(self.clicks[i - 1])
    }

    /// Les instants de clic dans `(lo, hi]`, triés. L'impact du clic sur le plan
    /// (`regions::click_impact`) les somme tous, là où `bounce` ne garde que le dernier.
    pub fn clicks_between(&self, lo: f32, hi: f32) -> &[f32] {
        let a = self.clicks.partition_point(|&tc| tc <= lo);
        let b = self.clicks.partition_point(|&tc| tc <= hi);
        &self.clicks[a..b.max(a)]
    }

    /// Piste repositionnée par un ressort-amortisseur (parité `cursorPathSmoothing.ts` :
    /// resample à 240 Hz + intégration semi-implicite d'Euler). `factor` 0..1 = valeur brute
    /// du slider (0 = passthrough, retourne un clone). Les clics restent sur leurs instants
    /// bruts (le bounce est temporel, pas positionnel — ne doit pas suivre le lissage).
    pub fn smoothed(&self, factor: f32) -> CursorTrack {
        if self.samples.len() < 2 || factor <= 0.0 {
            return self.clone();
        }
        const STEP_S: f32 = 1.0 / 240.0;
        let start = self.samples[0].0;
        let end = self.samples[self.samples.len() - 1].0;
        let step_count = (((end - start) / STEP_S).round() as usize).max(1);
        let n = step_count + 1;
        let mut times = Vec::with_capacity(n);
        let mut raw_x = Vec::with_capacity(n);
        let mut raw_y = Vec::with_capacity(n);
        for i in 0..n {
            let t = if i == n - 1 {
                end
            } else {
                start + i as f32 * STEP_S
            };
            let (cx, cy) = self.at(t).unwrap_or((0.0, 0.0));
            times.push(t);
            raw_x.push(cx);
            raw_y.push(cy);
        }
        let (stiffness, damping, mass) = cursor_spring_config(factor);
        // Une phase masquée coupe le ressort. Au retour, le curseur repart du premier point
        // réellement visible au lieu de traverser la trajectoire cachée avec du retard.
        let mut xs = Vec::with_capacity(n);
        let mut ys = Vec::with_capacity(n);
        let mut run_start = 0;
        while run_start < n {
            let visible = self.visible_at(times[run_start]);
            let mut run_end = run_start + 1;
            while run_end < n && self.visible_at(times[run_end]) == visible {
                run_end += 1;
            }
            xs.extend(spring_smooth(
                &raw_x[run_start..run_end],
                stiffness,
                damping,
                mass,
                STEP_S,
            ));
            ys.extend(spring_smooth(
                &raw_y[run_start..run_end],
                stiffness,
                damping,
                mass,
                STEP_S,
            ));
            run_start = run_end;
        }
        let samples = times
            .into_iter()
            .zip(xs)
            .zip(ys)
            .map(|((t, x), y)| (t, x, y))
            .collect();
        // Comme les clics, les changements d'état gardent leurs instants bruts : le lissage
        // déplace la trajectoire, pas la chronologie de ce que faisait l'utilisateur. Les points
        // cliqués restent ceux de la piste brute.
        CursorTrack {
            clicks: self.clicks.clone(),
            presses: self.presses.clone(),
            click_points: self.click_points.clone(),
            visibility: self.visibility.clone(),
            types: self.types.clone(),
            painted_in: self.painted_in,
            ..CursorTrack::new_with_visibility(samples, Vec::new(), Vec::new(), Vec::new())
        }
    }

    /// `smoothed(factor)`, with the drawn cursor's spring also restarted at each of `breaks`
    /// (source seconds), as it already restarts when the cursor reappears. The callers pass the
    /// starts of the clip chains this track serves (`Scene::cursor_breaks`): without them the
    /// spring ran across the footage a trim or a clip boundary removed, and the drawn cursor
    /// teleported at the cut to wherever that hidden path had dragged it.
    ///
    /// Only the drawn cursor restarts. The camera (`follow_at`, `follow_in_view`) reads the track
    /// smoothed without the breaks, the one a timeline without cuts gets: restarting what it
    /// follows moved the auto-focus framing after a cut up to 68 px from where it was. Both
    /// springs follow the same pointer, so the restarted one rejoins the other within a second or
    /// two; from there the drawn track is a copy of it, and a track with cuts costs about one
    /// spring pass, like one without.
    pub fn smoothed_with_breaks(&self, factor: f32, breaks: &[f32]) -> CursorTrack {
        let camera = self.smoothed(factor);
        if self.samples.len() < 2 || factor <= 0.0 {
            return camera;
        }
        const STEP_S: f32 = 1.0 / 240.0;
        let start = self.samples[0].0;
        let end = self.samples[self.samples.len() - 1].0;
        let mut breaks: Vec<f32> =
            breaks.iter().copied().filter(|&b| b.is_finite() && b > start + 1e-6).collect();
        breaks.sort_by(f32::total_cmp);
        breaks.dedup_by(|later, earlier| *later - *earlier < 1e-6);
        if breaks.is_empty() {
            return camera;
        }
        let (stiffness, damping, mass) = cursor_spring_config(factor);
        let unbroken = &camera.samples;
        let mut drawn = Vec::with_capacity(unbroken.len() + 2 * breaks.len());
        let mut i = 0;
        let mut outgoing = None;
        for (k, &at) in breaks.iter().enumerate() {
            if at >= end - 1e-6 {
                break;
            }
            let first = unbroken.partition_point(|s| s.0 < at && at - s.0 >= 1e-6).max(i);
            drawn.extend_from_slice(&unbroken[i..first]);
            i = first;
            // The break is a sample of its own, the first of its run: a clip rarely starts on the
            // 240 Hz grid, and restarting at the next grid sample instead left the clip's first
            // frame interpolating from the run before, still trailing. The one step this shortens
            // is integrated as a whole one; the run starts on its target, so nothing visible
            // changes. The spring leaves it already moving with the pointer: the footage goes on
            // moving at a cut, and a spring started at rest trailed a fast pointer for a second
            // or more.
            let (mut x, mut y) = self.at(at).unwrap_or((0.0, 0.0));
            let (mut vx, mut vy) = self.velocity_after(at, end);
            let (left_x, left_y) =
                outgoing.take().unwrap_or_else(|| sample_at(unbroken, at).unwrap_or((x, y)));
            drawn.push((at, left_x, left_y));
            drawn.push((at, x, y));
            if unbroken.get(i).is_some_and(|s| (s.0 - at).abs() < 1e-6) {
                i += 1;
            }
            let next = breaks.get(k + 1).copied().unwrap_or(f32::INFINITY);
            let visible = self.visible_at(at);
            while i < unbroken.len() {
                let (t, ux, uy) = unbroken[i];
                // A phase that hides the cursor restarts both springs there, at rest on the
                // pointer: they are one from that sample on.
                if self.visible_at(t) != visible {
                    if t >= next {
                        outgoing = sample_at(&[*drawn.last().unwrap(), (t, ux, uy)], next);
                    }
                    break;
                }
                let (tx, ty) = self.at(t).unwrap_or((0.0, 0.0));
                (x, vx) = spring_step(x, vx, tx, stiffness, damping, mass, STEP_S);
                (y, vy) = spring_step(y, vy, ty, stiffness, damping, mass, STEP_S);
                if t >= next {
                    // Evaluate the outgoing spring at the cut using its enclosing grid step.
                    let previous = *drawn.last().unwrap();
                    outgoing = sample_at(&[previous, (t, x, y)], next);
                    break;
                }
                drawn.push((t, x, y));
                i += 1;
                // The unbroken spring's velocity is its last step over the step's length.
                let (_, px, py) = unbroken[i - 2];
                let rejoined = (x - ux).abs() < 1e-6
                    && (y - uy).abs() < 1e-6
                    && (vx - (ux - px) / STEP_S).abs() < 1e-4
                    && (vy - (uy - py) / STEP_S).abs() < 1e-4;
                if rejoined {
                    break;
                }
            }
        }
        drawn.extend_from_slice(&unbroken[i..]);
        // A cut at or after the last sample keeps the pointer where telemetry left it: from the
        // cut on, the raw pointer, not a spring still on its way there. Up to the cut, the spring
        // as it was, so an earlier clip that plays past the telemetry end keeps its own path
        // whatever later cut the timeline holds: the step happens at the cut, not before it.
        if let Some(&b) = breaks.iter().find(|&&b| b >= end - 1e-6) {
            if let (Some((sx, sy)), Some(&(_, x, y))) =
                (outgoing.or_else(|| sample_at(&drawn, b)), self.samples.last())
            {
                drawn.truncate(drawn.partition_point(|s| s.0 < b));
                drawn.push((b, sx, sy));
                drawn.push((b, x, y));
            }
        }
        CursorTrack { samples: std::sync::Arc::new(drawn), ..camera }
    }

    /// Compare the inputs to smoothing, excluding the derived view cache.
    pub(crate) fn same_telemetry(&self, other: &Self) -> bool {
        self.samples == other.samples
            && self.clicks == other.clicks
            && self.presses == other.presses
            && self.click_points == other.click_points
            && self.visibility == other.visibility
            && self.types == other.types
            && self.painted_in == other.painted_in
    }

    /// Approximate allocation for the drawn, camera and follow grids of a variant.
    pub(crate) fn smoothing_grid_bytes(&self, factor: f32, breaks: usize) -> usize {
        if self.samples.len() < 2 || factor <= 0.0 {
            return 0;
        }
        let duration = self.samples.last().unwrap().0 - self.samples[0].0;
        let points = (duration * 240.0).ceil() as usize + 2;
        (3 * points + 2 * breaks) * std::mem::size_of::<(f32, f32, f32)>()
    }

    /// Whether the two tracks share their samples rather than each holding a copy.
    #[cfg(test)]
    pub(crate) fn shares_samples_with(&self, other: &CursorTrack) -> bool {
        std::sync::Arc::ptr_eq(&self.samples, &other.samples)
    }

    /// The pointer's velocity (per second) just after `t`, over one telemetry interval (~30 Hz)
    /// or what is left before `end`: only footage after `t`, the part a cut at `t` keeps.
    fn velocity_after(&self, t: f32, end: f32) -> (f32, f32) {
        let h = (1.0 / 30.0f32).min(end - t);
        match (self.at(t), self.at(t + h)) {
            (Some(a), Some(b)) if h > 0.0 => ((b.0 - a.0) / h, (b.1 - a.1) / h),
            _ => (0.0, 0.0),
        }
    }

    /// Opacité du curseur (0.0..1.0) selon l'inactivité (auto-hide).
    /// Si `auto_hide` est faux, retourne toujours 1.0.
    /// Si `auto_hide` est vrai :
    /// - Le curseur reste à 1.0 tant qu'il bouge ou clique, et pendant 1.5s après le dernier mouvement/clic.
    /// - Entre 1.5s et 1.8s d'inactivité, il s'estompe linéairement de 1.0 à 0.0 (fade-out 300ms).
    /// - Au-delà de 1.8s, opacité 0.0.
    pub fn opacity_at(&self, t: f32, auto_hide: bool) -> f32 {
        // The unbroken spring tracks movement without synthetic cut restarts.
        let samples = &self.camera_samples;
        if !auto_hide || samples.is_empty() {
            return 1.0;
        }

        const IDLE_TIMEOUT_S: f32 = 1.5;
        const FADE_DURATION_S: f32 = 0.3;
        const MOVE_THRESH_SQ: f32 = 0.015 * 0.015;

        let last_click = match self.clicks.partition_point(|&tc| tc <= t) {
            0 => None,
            i => Some(self.clicks[i - 1]),
        };

        let (cx, cy) = match sample_at(samples, t) {
            Some(p) => p,
            None => return 1.0,
        };

        let idx = samples.partition_point(|s| s.0 <= t);
        let start_t = samples[0].0;

        let mut arrival_t = if idx > 0 {
            samples[idx - 1].0
        } else {
            start_t
        };

        if idx > 0 {
            let mut i = idx - 1;
            while i > 0 {
                let prev = samples[i - 1];
                let dx = cx - prev.1;
                let dy = cy - prev.2;
                if dx * dx + dy * dy > MOVE_THRESH_SQ {
                    arrival_t = samples[i].0;
                    break;
                }
                if t - prev.0 > IDLE_TIMEOUT_S + FADE_DURATION_S {
                    arrival_t = prev.0;
                    break;
                }
                i -= 1;
                if i == 0 {
                    arrival_t = start_t;
                }
            }
        }

        if idx > 1 {
            let s1 = samples[idx - 1];
            let s0 = samples[idx - 2];
            let d_step = (s1.1 - s0.1) * (s1.1 - s0.1) + (s1.2 - s0.2) * (s1.2 - s0.2);
            if d_step > 0.005 * 0.005 && (t - s1.0).abs() < 0.1 {
                arrival_t = t;
            }
        }

        let mut last_activity = arrival_t;
        if let Some(tc) = last_click {
            if tc > last_activity {
                last_activity = tc;
            }
        }

        let idle_time = (t - last_activity).max(0.0);
        if idle_time <= IDLE_TIMEOUT_S {
            1.0
        } else if idle_time >= IDLE_TIMEOUT_S + FADE_DURATION_S {
            0.0
        } else {
            1.0 - (idle_time - IDLE_TIMEOUT_S) / FADE_DURATION_S
        }
    }
}

/// Ressort-amortisseur, intégration semi-implicite (symplectique) d'Euler — stable pour ces
/// raideurs à la grille 240 Hz (port direct de `springSmooth` en TS).
fn spring_smooth(
    targets: &[f32],
    stiffness: f32,
    damping: f32,
    mass: f32,
    step_s: f32,
) -> Vec<f32> {
    let mut out = vec![0.0f32; targets.len()];
    if targets.is_empty() {
        return out;
    }
    let mut x = targets[0];
    let mut v = 0.0f32;
    out[0] = x;
    for i in 1..targets.len() {
        (x, v) = spring_step(x, v, targets[i], stiffness, damping, mass, step_s);
        out[i] = x;
    }
    out
}

/// One step of `spring_smooth` towards `target`: the position and velocity after it.
fn spring_step(
    x: f32,
    v: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    mass: f32,
    step_s: f32,
) -> (f32, f32) {
    let accel = (-stiffness * (x - target) - damping * v) / mass;
    let v = v + accel * step_s;
    (x + v * step_s, v)
}

/// Port direct de `getCursorSpringConfig` (TS) → (stiffness, damping, mass). N'accepte que
/// 0..1 (plage réelle du slider, cf. `RightPanes.tsx` : `smoothing * 100` sur un slider 0..100).
fn cursor_spring_config(smoothing_factor: f32) -> (f32, f32, f32) {
    let clamped = smoothing_factor.clamp(0.0, 2.0);
    if clamped <= 0.0 {
        return (1000.0, 100.0, 1.0);
    }
    const LEGACY_MAX: f32 = 0.5;
    if clamped <= LEGACY_MAX {
        let n = (clamped / LEGACY_MAX).clamp(0.0, 1.0);
        return (760.0 - n * 420.0, 34.0 + n * 24.0, 0.55 + n * 0.45);
    }
    let n = ((clamped - LEGACY_MAX) / (2.0 - LEGACY_MAX)).clamp(0.0, 1.0);
    (340.0 - n * 180.0, 58.0 + n * 22.0, 1.0 + n * 0.35)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_before_visibility_reset_keeps_the_outgoing_spring() {
        let raw = CursorTrack::new_with_visibility(
            vec![
                (0.0, 0.1, 0.0),
                (0.45, 0.1, 0.0),
                (0.49, 0.9, 0.0),
                (0.502, 0.9, 0.0),
                (1.0, 0.9, 0.0),
            ],
            vec![],
            vec![],
            vec![(0.502, false)],
        );
        let one = raw.smoothed_with_breaks(0.5, &[0.49]);
        let two = raw.smoothed_with_breaks(0.5, &[0.49, 0.5018]);
        let (before, _) = one.at(0.5017).unwrap();
        let (after, _) = two.at(0.5017).unwrap();
        assert!((before - after).abs() < 1e-6);
        assert_eq!(two.at(0.5018), raw.at(0.5018));
    }

    #[test]
    fn terminal_restart_does_not_wake_an_idle_cursor() {
        let samples = vec![(0.0, 0.1, 0.0), (0.1, 0.9, 0.0)];
        let raw = CursorTrack::new(samples.clone(), vec![], vec![]);
        let cut = raw.smoothed_with_breaks(0.5, &[3.0]);
        assert_ne!(cut.at(2.99), cut.at(3.0));
        assert_eq!(cut.opacity_at(3.0, true), 0.0);
        let clicked = CursorTrack::new(samples, vec![2.9], vec![]);
        assert_eq!(
            clicked
                .smoothed_with_breaks(0.5, &[3.0])
                .opacity_at(3.0, true),
            1.0
        );
    }

    #[test]
    fn turned_track_mirrors_positions_and_keeps_times() {
        let t = CursorTrack::new(
            vec![(0.0, 0.2, 0.3), (1.0, 0.6, 0.9)],
            vec![0.5],
            vec![(0.0, "arrow".to_string())],
        );
        let r = t.turned();
        let (x, y) = r.at(0.0).unwrap();
        assert!((x - 0.8).abs() < 1e-6 && (y - 0.7).abs() < 1e-6, "({x}, {y})");
        assert_eq!(r.clicks_between(0.0, 1.0), t.clicks_between(0.0, 1.0));
        assert_eq!(r.type_at(0.0), t.type_at(0.0));
        let (fx, fy) = r.follow_at(1.0).unwrap();
        let (gx, gy) = t.follow_at(1.0).unwrap();
        assert!((fx - (1.0 - gx)).abs() < 1e-5 && (fy - (1.0 - gy)).abs() < 1e-5);
        // The click point turns with the picture: the click at 0.5 s was at (0.4, 0.6).
        let (px, py) = r.click_points[0];
        assert!((px - 0.6).abs() < 1e-6 && (py - 0.4).abs() < 1e-6, "({px}, {py})");
    }

    /// Zone morte du suivi auto : un pointeur qui tremble au centre de la vue ne la bouge pas ;
    /// un pointeur qui part loin est rattrapé, jusqu'au bord de la zone et pas au-delà.
    /// Les vues d'une région sont rejouées une fois puis relues : même réponse dans n'importe quel
    /// ordre, et la même qu'une piste neuve qui les rejoue.
    #[test]
    fn the_cached_follow_view_answers_like_a_fresh_replay() {
        let make = || {
            CursorTrack::new(
                (0..=150)
                    .map(|i| {
                        let t = i as f32 / 30.0;
                        (t, 0.5 + 0.3 * (t * 1.3).sin(), 0.5 + 0.2 * (t * 0.7).cos())
                    })
                    .collect(),
                vec![],
                vec![],
            )
        };
        let (cached, times) = (make(), [4.9f32, 0.2, 3.3, 0.0, 2.71, 4.0]);
        for t in times {
            let _ = cached.follow_in_view(0.4, t, 5.0, 2.0, WHOLE_FRAME);
        }
        for t in times {
            assert_eq!(
                cached.follow_in_view(0.4, t, 5.0, 2.0, WHOLE_FRAME),
                make().follow_in_view(0.4, t, 5.0, 2.0, WHOLE_FRAME),
                "t {t}"
            );
        }
        // Une autre région (autre départ, autre échelle) a ses propres vues.
        assert_ne!(
            cached.follow_in_view(1.0, 3.0, 5.0, 3.0, WHOLE_FRAME),
            cached.follow_in_view(0.4, 3.0, 5.0, 2.0, WHOLE_FRAME)
        );
    }

    #[test]
    fn the_follow_view_cache_stops_at_its_region_end() {
        let track = CursorTrack::new(
            (0..=300)
                .map(|i| {
                    let t = i as f32 / 30.0;
                    (t, 0.5 + 0.2 * (t * 0.7).sin(), 0.5)
                })
                .collect(),
            vec![],
            vec![],
        );

        let at_end = track.follow_in_view(0.0, 2.0, 2.0, 2.0, WHOLE_FRAME).unwrap();
        assert_eq!(track.follow_in_view(0.0, 8.0, 2.0, 2.0, WHOLE_FRAME), Some(at_end));

        let cache = track.view_cache.lock().unwrap();
        let states = &cache[0].1;
        assert!(states.iter().all(|(t, _, _)| *t <= 2.0));
        assert_eq!(states.last().unwrap().0, 2.0);
    }

    /// Après le dernier échantillon, la vue continue de rattraper un pointeur immobile hors de la
    /// zone morte, jusqu'à son bord, au lieu de se figer.
    #[test]
    fn the_follow_view_keeps_settling_after_the_last_sample() {
        // Le pointeur saute à 0,8 au dernier échantillon (2 s) ; bord de la zone à ×2 : 0,675.
        let track = CursorTrack::new(
            (0..=60)
                .map(|i| (i as f32 / 30.0, if i == 60 { 0.8 } else { 0.5 }, 0.5))
                .collect(),
            vec![],
            vec![],
        );
        let at = |t: f32| track.follow_in_view(0.0, t, 9.0, 2.0, WHOLE_FRAME).unwrap().0;
        assert!(
            at(2.0) < at(2.5) && at(2.5) < at(4.0),
            "{} {} {}",
            at(2.0),
            at(2.5),
            at(4.0)
        );
        assert!((at(8.0) - 0.675).abs() < 1e-3, "{}", at(8.0));
    }

    #[test]
    fn the_auto_follow_holds_still_inside_its_dead_zone() {
        // ×2 : vue de 0,5, zone morte de ±0,125 autour de son centre.
        let track = |f: fn(f32) -> f32| {
            CursorTrack::new(
                (0..=300)
                    .map(|i| {
                        let t = i as f32 / 30.0;
                        (t, f(t), 0.5)
                    })
                    .collect(),
                vec![],
                vec![],
            )
        };
        let jitter = track(|t| 0.5 + 0.08 * (t * 7.0).sin());
        for i in 0..=90 {
            let (x, y) = jitter
                .follow_in_view(0.0, i as f32 / 10.0, 9.0, 2.0, WHOLE_FRAME)
                .unwrap();
            assert!(
                (x - 0.5).abs() < 1e-6 && (y - 0.5).abs() < 1e-6,
                "t {} : {x}",
                i as f32 / 10.0
            );
        }
        // Sans zone morte, le suivi lissé, lui, tremble.
        let swing = (0..=90)
            .map(|i| jitter.follow_at(i as f32 / 10.0).unwrap().0)
            .fold(0.0f32, |m, x| m.max((x - 0.5).abs()));
        assert!(swing > 0.02, "{swing}");

        // Un saut à 0,8 à 2 s : la vue rattrape jusqu'à laisser le pointeur au bord de la zone.
        let jump = track(|t| if t < 2.0 { 0.5 } else { 0.8 });
        let settled = jump.follow_in_view(0.0, 9.0, 9.0, 2.0, WHOLE_FRAME).unwrap().0;
        assert!((settled - (0.8 - 0.125)).abs() < 1e-3, "{settled}");
        let early = jump.follow_in_view(0.0, 2.1, 9.0, 2.0, WHOLE_FRAME).unwrap().0;
        assert!(
            early > 0.5 && early < settled,
            "rattrapage progressif : {early}"
        );
        // Une pure fonction de (t0, t, t_end) : l'ordre des appels ne change rien.
        assert_eq!(jump.follow_in_view(0.0, 2.1, 9.0, 2.0, WHOLE_FRAME).unwrap().0, early);
    }

    /// L'état du curseur est une fonction en escalier : il tient jusqu'à la transition
    /// suivante, il n'est pas interpolé, et avant la première il n'y en a pas.
    #[test]
    fn cursor_type_holds_until_the_next_transition() {
        let track = CursorTrack::new(
            vec![(0.0, 0.0, 0.0), (2.0, 1.0, 1.0)],
            vec![],
            vec![
                (0.5, "arrow".into()),
                (1.0, "text".into()),
                (1.5, "pointer".into()),
            ],
        );

        assert_eq!(track.type_at(0.0), None, "avant la première transition");
        assert_eq!(
            track.type_at(0.5),
            Some("arrow"),
            "à l'instant même de la transition"
        );
        assert_eq!(
            track.type_at(0.9),
            Some("arrow"),
            "tient jusqu'à la suivante"
        );
        assert_eq!(track.type_at(1.2), Some("text"));
        assert_eq!(
            track.type_at(99.0),
            Some("pointer"),
            "la dernière tient jusqu'à la fin"
        );
    }

    /// Le lissage déplace la trajectoire, pas la chronologie : les états doivent survivre
    /// intacts à `smoothed()`, comme les clics.
    #[test]
    fn smoothing_preserves_cursor_types() {
        let track = CursorTrack::new(
            vec![(0.0, 0.0, 0.0), (0.5, 0.4, 0.4), (1.0, 1.0, 1.0)],
            vec![0.25],
            vec![(0.0, "arrow".into()), (0.6, "text".into())],
        );

        let smoothed = track.smoothed(0.4);
        assert_eq!(smoothed.type_at(0.1), Some("arrow"));
        assert_eq!(smoothed.type_at(0.7), Some("text"));
    }

    #[test]
    fn load_preserves_hidden_intervals_and_ignores_hidden_clicks() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "openscreen-cursor-visibility-{}-{}.json",
            std::process::id(),
            unique
        ));
        std::fs::write(
            &path,
            r#"{"samples":[
                {"timeMs":0,"cx":0.1,"cy":0.1,"visible":true},
                {"timeMs":100,"cx":0.2,"cy":0.2,"visible":false,"interactionType":"click"},
                {"timeMs":600,"cx":0.9,"cy":0.9,"visible":true,"interactionType":"click"}
            ]}"#,
        )
        .expect("write temp sidecar");
        let path_str = path.to_str().expect("utf-8 temp path");
        let track = CursorTrack::load(path_str, 0.0, 1.0).expect("load sidecar");
        let clipped = CursorTrack::load(path_str, 200.0, 0.5).expect("load clipped sidecar");
        let _ = std::fs::remove_file(&path);

        assert!(track.visible_at(0.0));
        assert!(!track.visible_at(0.1));
        assert!(!track.visible_at(0.59));
        assert!(track.visible_at(0.6));
        assert_eq!(
            *track.clicks,
            vec![0.6],
            "le clic masqué ne doit pas animer le curseur"
        );
        assert!(
            !clipped.visible_at(0.0),
            "la fenêtre commence dans la phase masquée"
        );
        assert!(
            !clipped.visible_at(0.39),
            "l'état masqué tient jusqu'à la transition"
        );
        assert!(
            clipped.visible_at(0.4),
            "la transition visible garde son temps relatif"
        );

        let smoothed = track.smoothed(0.5);
        assert!(
            !smoothed.visible_at(0.3),
            "le lissage garde la phase masquée"
        );
        assert!(smoothed.visible_at(0.6));
        let reappeared = smoothed.at(0.6).expect("position at reappearance");
        assert!(
            (reappeared.0 - 0.9).abs() < 0.02 && (reappeared.1 - 0.9).abs() < 0.02,
            "le ressort redémarre au point visible, sans traîne: {reappeared:?}"
        );
    }

    #[test]
    fn legacy_tracks_without_visibility_stay_visible() {
        let track = CursorTrack::new(vec![(0.0, 0.1, 0.1), (1.0, 0.9, 0.9)], vec![], vec![]);
        assert!(track.visible_at(0.0));
        assert!(track.visible_at(0.5));
        assert!(track.visible_at(10.0));
    }

    /// JSON null et une clé `cursorType` absente resetent vers la flèche,
    /// au lieu de garder le dernier `pointer`/`text`.
    #[test]
    fn null_cursor_type_resets_to_arrow() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "openscreen-cursor-null-reset-{}-{}.json",
            std::process::id(),
            unique
        ));
        std::fs::write(
            &path,
            r#"{"samples":[
                {"timeMs":0,"cx":0.1,"cy":0.1,"cursorType":"pointer"},
                {"timeMs":100,"cx":0.2,"cy":0.2,"cursorType":null},
                {"timeMs":200,"cx":0.3,"cy":0.3,"cursorType":"pointer"},
                {"timeMs":300,"cx":0.4,"cy":0.4}
            ]}"#,
        )
        .expect("write temp sidecar");
        let path_str = path.to_str().expect("utf-8 temp path");
        let track = CursorTrack::load(path_str, 0.0, 1.0).expect("load sidecar");
        let _ = std::fs::remove_file(&path);

        assert_eq!(track.type_at(0.00), Some("pointer"));
        assert_eq!(
            track.type_at(0.10),
            Some("arrow"),
            "JSON null must reset to arrow"
        );
        assert_eq!(
            track.type_at(0.20),
            Some("pointer"),
            "pointer after null must hold until the omitted-key sample"
        );
        assert_eq!(
            track.type_at(0.30),
            Some("arrow"),
            "omitted cursorType after pointer must reset to arrow independently"
        );
    }

    /// Deux clics à 60 ms, sur deux points distincts : la pointe se pose sur chacun à son instant, et
    /// passe de l'un à l'autre sans sauter d'une image à l'autre.
    #[test]
    fn close_clicks_on_distinct_points_glide_between_them() {
        let samples = vec![(0.0, 0.2, 0.2), (1.0, 0.2, 0.2), (1.06, 0.6, 0.5), (2.0, 0.6, 0.5)];
        let track = CursorTrack::new(samples, vec![1.0, 1.06], vec![]).smoothed(0.67);
        let (a, b): ((f32, f32), (f32, f32)) = ((0.2, 0.2), (0.6, 0.5));
        assert_eq!(track.pinned_at(1.0), Some(a));
        assert_eq!(track.pinned_at(1.06), Some(b));
        let gap = (b.0 - a.0).hypot(b.1 - a.1);
        for k in 1000..1060 {
            let p = track.pinned_at(k as f32 * 0.001).unwrap();
            let q = track.pinned_at((k + 1) as f32 * 0.001).unwrap();
            let step = (q.0 - p.0).hypot(q.1 - p.1);
            assert!(step < 0.06 * gap, "{k} ms : saut de {step}");
        }
    }

    /// `pinned_at` pose le curseur sur le point BRUT du clic pendant le contact, même quand la
    /// piste lissée traîne loin derrière, reste continue, et rend `at()` loin des clics.
    #[test]
    fn the_pinned_position_holds_the_raw_click_point() {
        // Un geste rapide de 0,1 à 0,7 qui s'arrête pile sur le clic, puis repart vers le bas.
        let samples: Vec<(f32, f32, f32)> = (0..=60)
            .map(|k| {
                let t = k as f32 / 30.0;
                let x = 0.1 + 0.6 * (t / 1.0).min(1.0);
                let y = 0.5 + 0.3 * ((t - 1.0) / 0.3).clamp(0.0, 1.0);
                (t, x, y)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![1.0], vec![]);
        let clicked = raw.at(1.0).unwrap();
        for track in [raw.smoothed(0.0), raw.smoothed(0.5), raw.smoothed(1.0)] {
            let lag = track.at(1.0).unwrap();
            for ms in 0..=100 {
                let t = 1.0 + ms as f32 / 1000.0;
                assert_eq!(track.pinned_at(t), Some(clicked), "{ms} ms après le clic");
            }
            // Loin des clics : la piste telle quelle.
            for t in [0.5, 0.74, 1.36, 1.8] {
                assert_eq!(track.pinned_at(t), track.at(t), "t = {t}");
            }
            // Continue : pas de saut d'une milliseconde à l'autre.
            for k in 0..2000 {
                let (a, b) = (
                    track.pinned_at(k as f32 * 0.001).unwrap(),
                    track.pinned_at((k + 1) as f32 * 0.001).unwrap(),
                );
                assert!(
                    (a.0 - b.0).abs() < 4e-3 && (a.1 - b.1).abs() < 4e-3,
                    "saut en {k} ms : {a:?} -> {b:?}"
                );
            }
            println!("au clic, piste en {lag:?}, point cliqué {clicked:?}");
        }
        // Le lissage traîne bel et bien : sans la convergence, le contact tomberait à côté.
        assert!(raw.smoothed(0.5).at(1.0).unwrap().0 < 0.69);
    }

    /// Enveloppe du click bounce : neutre hors fenêtre, continue aux jonctions, creux à 0.76 et
    /// pic à 1.16 aux bons instants, et un nouveau clic redémarre la courbe.
    #[test]
    fn click_bounce_envelope() {
        let near = |a: f32, b: f32, tol: f32| (a - b).abs() < tol;
        let track = CursorTrack::new(vec![], vec![1.0], vec![]);
        let b = |t: f32| track.bounce(t);

        // Exactement neutre avant le premier clic et après la fenêtre de 260 ms.
        assert_eq!(b(0.0), 1.0);
        assert_eq!(b(0.999), 1.0);
        assert_eq!(b(1.2601), 1.0);
        assert_eq!(b(5.0), 1.0);

        // Continuité aux jonctions (fraction 0, 0.38 et 1) : ±0.1 ms autour reste à ~1.
        const DT: f32 = 1e-4;
        assert_eq!(b(1.0), 1.0, "fraction 0");
        assert!(near(b(1.0 + DT), 1.0, 2e-3));
        let press_end = 1.0 + 0.38 * 0.26;
        assert!(
            near(b(press_end - DT), 1.0, 2e-3),
            "fraction 0.38⁻ : {}",
            b(press_end - DT)
        );
        assert!(
            near(b(press_end + DT), 1.0, 2e-3),
            "fraction 0.38⁺ : {}",
            b(press_end + DT)
        );
        assert!(
            near(b(1.26 - DT), 1.0, 2e-3),
            "fraction 1⁻ : {}",
            b(1.26 - DT)
        );

        // Creux de la pression (fraction 0.19 → +49.4 ms), pic du rebond (0.69 → +179.4 ms).
        assert!(near(b(1.0494), 0.76, 1e-4), "creux : {}", b(1.0494));
        assert!(near(b(1.1794), 1.16, 1e-4), "pic : {}", b(1.1794));
        assert!(b(1.03) > 0.76 && b(1.07) > 0.76, "le creux est un minimum");
        assert!(b(1.15) < 1.16 && b(1.21) < 1.16, "le pic est un maximum");

        // Seul le clic le plus récent compte : le second redémarre la courbe. À 1.1 s le premier
        // serait encore dans son rebond (≈1.0037), le second l'écrase à 1.0 pile.
        let double = CursorTrack::new(vec![], vec![1.0, 1.1], vec![]);
        assert_eq!(double.bounce(1.1), 1.0, "redémarrage à la fraction 0");
        assert!(
            near(double.bounce(1.1494), 0.76, 1e-4),
            "nouveau creux : {}",
            double.bounce(1.1494)
        );
        assert!(
            near(double.bounce(1.2794), 1.16, 1e-4),
            "nouveau pic : {}",
            double.bounce(1.2794)
        );
        assert_eq!(
            double.bounce(1.3601),
            1.0,
            "neutre après la fenêtre du second clic"
        );
    }

    #[test]
    fn auto_hide_disabled_always_full_opacity() {
        let track = CursorTrack::new(vec![(0.0, 0.5, 0.5), (10.0, 0.5, 0.5)], vec![], vec![]);
        assert_eq!(track.opacity_at(0.0, false), 1.0);
        assert_eq!(track.opacity_at(5.0, false), 1.0);
        assert_eq!(track.opacity_at(10.0, false), 1.0);
    }

    #[test]
    fn auto_hide_fades_out_after_idle_timeout() {
        // Le curseur est stationnaire à (0.5, 0.5) de 0 à 5s.
        let track = CursorTrack::new(
            vec![
                (0.0, 0.5, 0.5),
                (1.0, 0.5, 0.5),
                (2.0, 0.5, 0.5),
                (3.0, 0.5, 0.5),
                (4.0, 0.5, 0.5),
            ],
            vec![],
            vec![],
        );
        // Pendant 1.5s, opacité 1.0
        assert_eq!(track.opacity_at(0.0, true), 1.0);
        assert_eq!(track.opacity_at(1.0, true), 1.0);
        assert_eq!(track.opacity_at(1.5, true), 1.0);

        // Entre 1.5s et 1.8s, estompage linéaire
        let op_mid = track.opacity_at(1.65, true);
        assert!(
            (op_mid - 0.5).abs() < 0.05,
            "mi-parcours d'estompage: {op_mid}"
        );

        // À 1.8s et au-delà, opacité 0.0
        assert_eq!(track.opacity_at(1.8, true), 0.0);
        assert_eq!(track.opacity_at(3.0, true), 0.0);
    }

    #[test]
    fn auto_hide_wakes_on_movement_or_click() {
        // Reste immobile jusqu'à 2s, bouge à 2.5s, s'arrête, clic à 4.0s
        let track = CursorTrack::new(
            vec![
                (0.0, 0.1, 0.1),
                (1.0, 0.1, 0.1),
                (2.0, 0.1, 0.1),
                (2.5, 0.8, 0.8), // mouvement net
                (2.6, 0.8, 0.8),
                (4.0, 0.8, 0.8),
                (5.0, 0.8, 0.8),
            ],
            vec![4.0], // clic à 4.0s
            vec![],
        );

        // À 1.9s, inactif depuis 0s -> 0.0
        assert_eq!(track.opacity_at(1.9, true), 0.0);

        // À 2.5s, vient de bouger -> réveil à 1.0
        assert_eq!(track.opacity_at(2.5, true), 1.0);
        // À 3.5s, 1s après le mouvement -> toujours 1.0
        assert_eq!(track.opacity_at(3.5, true), 1.0);

        // Sans le clic à 4.0, à 4.5s (2s après 2.5) il serait éteint.
        // Mais le clic à 4.0s le réveille -> 1.0
        assert_eq!(track.opacity_at(4.2, true), 1.0);
        // Et s'éteint 1.8s après le clic (4.0 + 1.8 = 5.8s)
        assert_eq!(track.opacity_at(5.9, true), 0.0);
    }
}

#[cfg(test)]
mod break_tests {
    use super::*;

    #[test]
    fn smoothed_without_breaks_is_unchanged() {
        let samples: Vec<_> = (0..=60).map(|i| (i as f32 / 30.0, 0.1 + 0.01 * i as f32, 0.5)).collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        for t in [0.0, 0.7, 1.3, 2.0] {
            assert_eq!(raw.smoothed_with_breaks(0.4, &[]).at(t), raw.smoothed(0.4).at(t));
        }
    }

    #[test]
    fn a_break_restarts_the_spring_so_a_cut_does_not_teleport_late() {
        // Still at x = 0.1 until 2 s, then at x = 0.9: what a cut to later footage looks like.
        let samples: Vec<_> = (0..=120)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, if t < 2.0 { 0.1 } else { 0.9 }, 0.5)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let lagging = raw.smoothed(0.5).at(2.05).unwrap().0;
        let restarted = raw.smoothed_with_breaks(0.5, &[2.0]).at(2.05).unwrap().0;
        assert!(lagging < 0.8, "without a break the spring still trails: {lagging}");
        assert!((restarted - 0.9).abs() < 1e-3, "after a break it starts on the pointer: {restarted}");
    }

    #[test]
    fn a_break_between_grid_samples_restarts_exactly_on_it() {
        // The clip starts at 2.001 s, off the 240 Hz grid: its first frame must already be on the
        // pointer, not interpolated from the run before the break.
        let samples: Vec<_> = (0..=120)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, if t < 2.0 { 0.1 } else { 0.9 }, 0.5)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let at_break = 2.001;
        let target = raw.at(at_break).unwrap().0;
        let restarted = raw.smoothed_with_breaks(0.5, &[at_break]).at(at_break).unwrap().0;
        assert!((restarted - target).abs() < 1e-4, "{restarted} vs the pointer at {target}");
    }

    #[test]
    fn a_cut_just_outside_grid_tolerance_keeps_samples_sorted() {
        let raw = CursorTrack::new(vec![(0.0, 0.1, 0.5), (1.0, 0.9, 0.5)], vec![], vec![]);
        let cut = f32::from_bits(0.5_f32.to_bits() + 17);
        let track = raw.smoothed_with_breaks(0.5, &[cut]);
        assert!(track.samples.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert_eq!(track.at(cut), raw.at(cut));
    }

    #[test]
    fn the_clips_of_a_chain_draw_one_path_across_their_split() {
        // A pointer that keeps moving after a cut at 2 s. Both clips of the chain [2, 2.05] and
        // [2.05, 4] are smoothed with the restart at 2, so the path has no step at the split,
        // where a track without that restart is still far behind.
        let samples: Vec<_> = (0..=120)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, if t < 2.0 { 0.1 } else { 0.5 + 0.2 * (t - 2.0) }, 0.5)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let chain = raw.smoothed_with_breaks(0.5, &[2.0]);
        let before = chain.at(2.05 - 1.0 / 60.0).unwrap().0;
        let after = chain.at(2.05).unwrap().0;
        assert!((after - before).abs() < 0.01, "a step of {} at the split", after - before);
        let without_restart = raw.smoothed(0.5).at(2.05).unwrap().0;
        assert!((after - without_restart).abs() > 0.05, "the restart is what keeps it on the pointer");
    }

    /// A pointer still moving at the cut: the spring leaves the break moving with it, so the
    /// cursor trails it no more than the spring's own lag, never as far as a spring started at
    /// rest did.
    #[test]
    fn after_a_break_the_spring_moves_with_the_pointer() {
        let x = |t: f32| if t < 2.0 { 0.9 - 0.2 * t } else { 0.1 + 0.2 * (t - 2.0) };
        let samples: Vec<_> = (0..=120).map(|i| (i as f32 / 30.0, x(i as f32 / 30.0), 0.5)).collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let track = raw.smoothed_with_breaks(0.5, &[2.0]);
        // A spring started at rest on the pointer, which is what the restart did before.
        let (stiffness, damping, mass) = cursor_spring_config(0.5);
        let targets: Vec<f32> = (0..=240).map(|i| x(2.0 + i as f32 / 240.0)).collect();
        let at_rest = spring_smooth(&targets, stiffness, damping, mass, 1.0 / 240.0);
        // The lag of a spring long in motion behind a pointer at 0.2 per second.
        let steady_lag = damping / stiffness * 0.2;
        for i in [12usize, 48, 120, 240] {
            let t = 2.0 + i as f32 / 240.0;
            let off = (track.at(t).unwrap().0 - x(t)).abs();
            assert!(off < (at_rest[i] - x(t)).abs(), "no closer than at rest at {t}: {off}");
            assert!(off <= steady_lag + 1e-4, "trails more than the spring's own lag at {t}: {off}");
        }
    }

    /// The auto-focus camera frames after a cut exactly as without the restart. Restarting what
    /// it follows put a zoom that eases in just after a cut up to 68 px further from where it
    /// framed (#1651's proof on 274d451): the restart is for the drawn cursor only.
    #[test]
    fn a_break_leaves_the_auto_focus_camera_as_it_was() {
        // The pointer sweeps one way before the cut and flicks back after it.
        let x = |t: f32| if t < 2.0 { 0.2 + 0.3 * t } else { 0.9 - 0.6 * (t - 2.0).min(1.0) };
        let samples: Vec<_> = (0..=150).map(|i| (i as f32 / 30.0, x(i as f32 / 30.0), 0.5)).collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let unbroken = raw.smoothed(0.5);
        let track = raw.smoothed_with_breaks(0.5, &[2.0]);
        assert_ne!(track.at(2.1), unbroken.at(2.1), "the drawn cursor restarts");
        for i in 0..=60 {
            let t = 2.0 + i as f32 / 30.0;
            assert_eq!(track.follow_at(t), unbroken.follow_at(t), "camera target at {t}");
            // A 1.6x zoom whose ease-in starts just after the cut, and one across it.
            for t0 in [2.14, 1.5] {
                assert_eq!(
                    track.follow_in_view(t0, t, 4.5, 1.6, WHOLE_FRAME),
                    unbroken.follow_in_view(t0, t, 4.5, 1.6, WHOLE_FRAME),
                    "auto-focus view at {t} from {t0}"
                );
            }
        }
    }

    /// A clip that starts after the last telemetry sample shows the pointer where telemetry left
    /// it, not a spring still on its way there.
    #[test]
    fn a_break_after_the_last_sample_ends_on_the_pointer() {
        let samples: Vec<_> = (0..=60)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, if t < 1.9 { 0.1 } else { 0.9 }, 0.5)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        assert!(raw.smoothed(0.5).at(2.5).unwrap().0 < 0.85, "the spring has not arrived");
        for at in [2.0, 2.5] {
            let x = raw.smoothed_with_breaks(0.5, &[at]).at(at).unwrap().0;
            assert!((x - 0.9).abs() < 1e-6, "{x} after a cut at {at}");
        }
    }

    #[test]
    fn a_cut_preserves_the_outgoing_spring_up_to_its_timestamp() {
        let raw = CursorTrack::new(
            vec![(0.0, 0.1, 0.5), (1.0, 0.9, 0.5)],
            vec![],
            vec![],
        );
        let before = raw.smoothed_with_breaks(0.5, &[0.6]);
        for cut in [0.601, 0.617, 1.0] {
            let track = raw.smoothed_with_breaks(0.5, &[0.6, cut]);
            let (x, _) = track.at(cut - 0.0001).unwrap();
            let (expected, _) = before.at(cut - 0.0001).unwrap();
            assert!((x - expected).abs() < 1e-6, "outgoing spring before {cut}");
            assert_eq!(track.at(cut), raw.at(cut));
        }
    }

    /// A cut after the telemetry end leaves the earlier clip's spring as it was: a clip that plays
    /// past the last sample holds the smoothed endpoint until the later cut.
    #[test]
    fn a_break_after_the_last_sample_keeps_the_smoothed_endpoint_before_it() {
        let samples: Vec<_> = (0..=60)
            .map(|i| {
                let t = i as f32 / 30.0;
                (t, if t < 1.9 { 0.1 } else { 0.9 }, 0.5)
            })
            .collect();
        let raw = CursorTrack::new(samples, vec![], vec![(0.0, "arrow".to_string())]);
        let unbroken = raw.smoothed(0.5);
        let track = raw.smoothed_with_breaks(0.5, &[2.5]);
        for t in [1.0, 2.0, 2.25, 2.49] {
            assert_eq!(track.at(t), unbroken.at(t), "before the cut at {t}");
        }
        for t in [2.5, 3.0] {
            assert!((track.at(t).unwrap().0 - 0.9).abs() < 1e-6, "after the cut at {t}");
        }
    }

    #[test]
    fn falls_back_to_the_pointer_sidecar_of_a_painted_in_take() {
        let dir = std::env::temp_dir().join(format!("pointer-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let video = dir.join("take.mp4");
        let cursor_json = format!("{}.cursor.json", video.to_str().expect("utf-8 path"));
        let pointer_json = format!("{}.pointer.json", video.to_str().expect("utf-8 path"));
        std::fs::write(
            &pointer_json,
            r#"{"samples":[{"timeMs":0,"cx":0.2,"cy":0.2},{"timeMs":1000,"cx":0.8,"cy":0.8}]}"#,
        )
        .expect("write pointer sidecar");

        let track = CursorTrack::load(&cursor_json, 0.0, 2.0).expect("falls back");
        assert!(track.painted_in());
        assert!(track.at(1.0).is_some());
        // Le lissage (slider « smoothing ») garde le marqueur : sinon le curseur réapparaît.
        assert!(track.smoothed(0.5).painted_in());
        // Lissage coupé (0) : le chemin court garde le marqueur, lui aussi.
        assert!(track.smoothed(0.0).painted_in());
        // `smoothed_with_breaks` et `turned` gardent aussi le marqueur.
        assert!(track.smoothed_with_breaks(0.5, &[0.5]).painted_in());
        assert!(track.turned().painted_in());

        // Un `.cursor.json` présent l'emporte, et se dessine.
        std::fs::write(&cursor_json, r#"{"samples":[{"timeMs":0,"cx":0.5,"cy":0.5}]}"#)
            .expect("write cursor sidecar");
        let drawn = CursorTrack::load(&cursor_json, 0.0, 2.0).expect("loads the drawable one");
        assert!(!drawn.painted_in());
        let _ = std::fs::remove_dir_all(&dir);

        // Ni l'un ni l'autre : l'erreur d'origine, comme avant.
        assert!(CursorTrack::load(&cursor_json, 0.0, 2.0).is_err());
    }

    #[test]
    fn touch_press_loads_release_and_survives_trimming_and_smoothing() {
        let path = std::env::temp_dir().join(format!("openscreen-touch-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"samples":[
            {"timeMs":0,"cx":0.2,"cy":0.5},
            {"timeMs":250,"cx":0.3,"cy":0.4,"interactionType":"click"},
            {"timeMs":600,"cx":0.5,"cy":0.3},
            {"timeMs":750,"cx":1.0,"cy":0.3,"visible":false},
            {"timeMs":900,"cx":0.7,"cy":0.4,"visible":true},
            {"timeMs":1000,"cx":0.8,"cy":0.5,"interactionType":"mouseup"}
        ]}"#).unwrap();
        let track = CursorTrack::load(path.to_str().unwrap(), 500.0, 1.0).unwrap();
        std::fs::remove_file(path).unwrap();
        for track in [track.clone(), track.smoothed(0.5), track.smoothed(0.0)] {
            assert_eq!(track.pressed_since(0.0), Some(-0.25));
            assert_eq!(track.pressed_since(0.49), Some(-0.25));
            assert_eq!(track.pressed_since(0.3), None, "hidden");
            assert_eq!(track.pressed_since(0.45), Some(-0.25), "hold resumes on re-entry");
            assert!((track.visible_since(0.45) - 0.4).abs() < 1e-5);
            assert_eq!(track.pressed_since(0.5), None);
            assert_eq!(track.pressed_since(0.1), Some(-0.25), "seek backwards");
        }
    }

    #[test]
    fn old_click_only_recordings_release_the_touch_press() {
        let path = std::env::temp_dir().join(format!("openscreen-touch-old-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"samples":[
            {"timeMs":0,"cx":0.2,"cy":0.5,"interactionType":"click"},
            {"timeMs":100,"cx":0.3,"cy":0.5,"interactionType":"click"},
            {"timeMs":1000,"cx":0.8,"cy":0.5}
        ]}"#).unwrap();
        let track = CursorTrack::load(path.to_str().unwrap(), 0.0, 1.0).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(track.pressed_since(0.05), Some(0.0));
        assert_eq!(track.pressed_since(0.2), Some(0.1), "earlier release must not cut the next pulse short");
        assert_eq!(track.pressed_since(0.3), None);
    }

    #[test]
    fn a_click_without_its_mouseup_does_not_hold_until_a_later_release() {
        let path = std::env::temp_dir().join(format!("openscreen-touch-mixed-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"samples":[
            {"timeMs":0,"cx":0.2,"cy":0.5,"interactionType":"click"},
            {"timeMs":500,"cx":0.3,"cy":0.5},
            {"timeMs":1000,"cx":0.4,"cy":0.5,"interactionType":"click"},
            {"timeMs":1200,"cx":0.6,"cy":0.5},
            {"timeMs":1500,"cx":0.8,"cy":0.5,"interactionType":"mouseup"},
            {"timeMs":1800,"cx":0.9,"cy":0.5,"interactionType":"click"},
            {"timeMs":2000,"cx":0.9,"cy":0.6}
        ]}"#).unwrap();
        let track = CursorTrack::load(path.to_str().unwrap(), 0.0, 2.0).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(track.pressed_since(0.1), Some(0.0));
        assert_eq!(track.pressed_since(0.5), None, "short click released");
        assert_eq!(track.pressed_since(1.4), Some(1.0), "real drag held to its mouseup");
        assert_eq!(track.pressed_since(1.6), None);
        assert_eq!(track.pressed_since(1.97), None, "last click without mouseup released");
    }

    #[test]
    fn a_hold_past_the_window_end_stays_held_and_turns_with_the_clip() {
        let path = std::env::temp_dir().join(format!("openscreen-touch-cut-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"samples":[
            {"timeMs":0,"cx":0.2,"cy":0.5},
            {"timeMs":200,"cx":0.3,"cy":0.5,"interactionType":"click"},
            {"timeMs":1000,"cx":0.6,"cy":0.5},
            {"timeMs":2000,"cx":0.8,"cy":0.5,"interactionType":"mouseup"}
        ]}"#).unwrap();
        let track = CursorTrack::load(path.to_str().unwrap(), 0.0, 1.0).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(track.pressed_since(0.9), Some(0.2));
        assert_eq!(track.turned().pressed_since(0.9), Some(0.2));
    }
}

