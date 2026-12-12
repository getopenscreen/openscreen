//! Vue live : rend le compositing **hors-fenêtre** vers un `Vec<u8>` RGBA8
//! (taille `set_rect`) destiné à être streamé dans un `<canvas>` Electron via
//! `putImageData`. Option B (canvas) — l'ancienne option A (fenêtre D3D enfant
//! `WS_POPUP` + swapchain) supprimée : la glue TS n'a plus de surface native à
//! embarquer, elle draw chaque frame reçue comme une image bitmap.
//!
//! Pipeline interne : `Player` (decodeur lockstep screen/webcam) +
//! `Compositor::compose_frame` → RT RGBA rastérisé à la GÉOMÉTRIE DE RENDU (depuis la
//! refonte ratio : géométrie de sortie ramenée à la taille du panneau, plus le canvas
//! 16:9 figé d'avant). Le **post-traitement** :
//!   - avant : blit du RT vers le backbuffer du swapchain, `Present`.
//!   - maintenant : `comp.readback_direct()` copie le RT directement vers la staging
//!     `D3D11_USAGE_STAGING` (déjà dimensionnée à la résolution de rendu), `Map`/
//!     `D3D11_MAP_READ`, copie ligne par ligne qui respecte `RowPitch` (même idiome que
//!     `dump_nv12`/`dump_raw`), et stocke le `Vec<u8>` dans `Shared::latest_frame` pour
//!     le `read_frame` napi. Plus de resize intermédiaire (`blit_resized`) : le RT est
//!     déjà à la taille voulue, CSS met à l'échelle vers la boîte du panneau côté JS.
//!
//! Modèle de threads : la vue n'a plus de HWND/UI côté thread appelant. Le rendu vit
//! sur un thread dédié — le thread JS/UI n'est jamais bloqué. Les objets COM et la
//! staging restent sur ce thread de rendu ; la frame est publiée via un
//! `Mutex<Option<(u64 gen, u32 w, u32 h, Vec<u8>)>>` pour la traversée de threads vers
//! le napi — le `gen` est l'identité de la frame (cf. `LatestFrame`).

use crate::compositor::{Compositor, LiveParams};
use crate::regions::{speed_at, ProgrammeClock};
use crate::scene::{CursorBreaks, Scene};
use crate::config::{self, Cfg};
use crate::cursor::CursorTrack;
use crate::d3d::{Backend, Gpu};
use crate::frame_geometry::webcam_is_real;
use crate::pipeline::Decoder;
#[cfg(windows)]
use crate::shared_frames::SharedRing;
use crate::shared_frames::{SharedFrame, SlotBook};
use crate::timeline_walk::{frame_step, FrameStep, NextFrameTime};
use anyhow::Result;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// "#rrggbb" (ou "rrggbb") → [r, g, b, 1] en 0..1. None si invalide.
fn parse_hex_color(s: &str) -> Option<[f32; 4]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f32 / 255.0;
    Some([r, g, b, 1.0])
}

fn webcam_seek_time(screen_source_time_sec: f64, webcam_offset_sec: f64) -> f64 {
    (screen_source_time_sec - webcam_offset_sec).max(0.0)
}

/// The playback accumulator that puts the clock at `t` on a frame just positioned there. The
/// clock is the frame's pts plus `acc`, and a held frame's pts can be seconds before `t`.
fn anchor_acc(t: f64, pts: f64) -> f64 {
    (t - pts).max(0.0)
}

/// Décodeurs déjà ouverts ET positionnés au bon playhead pour un clip à venir — le résultat
/// d'un préchargement en tâche de fond (voir `open_and_seek_clip`/`maybe_start_prefetch`
/// dans `render_thread`). Appliquer ceci à un `Player` (`apply_prefetched`) ne fait plus
/// aucune E/S : c'est ce qui rend la bascule à la frontière d'un clip instantanée au lieu de
/// payer un `Decoder::open` (ouverture fichier + parsing FFmpeg) synchrone pile au moment de
/// la transition — la pause perceptible observée en usage réel.
struct PrefetchedClip {
    sdec: Decoder,
    wdec: Decoder,
    /// `wdec` est-il la VRAIE caméra, ou le remplaçant écran (pas de caméra déclarée, ou
    /// déclarée et illisible) ? Voyage avec la paire de décodeurs parce que c'est d'ELLE que
    /// la réponse dépend, pas de la scène : deux clips de la même timeline peuvent avoir l'un
    /// une caméra qui s'ouvre et l'autre un fichier mort, et le pool (`PooledClip`) réactive
    /// des paires ouvertes plusieurs bascules plus tôt. Cf. `open_webcam_or_stand_in`.
    webcam_decoder_is_real: bool,
    webcam_offset_sec: f64,
    idx: u32,
    /// Piste curseur du clip à venir, préchargée ici pour la même raison que les décodeurs :
    /// sans ça, la bascule à la frontière restait synchrone sur CE point précis (lecture +
    /// parsing JSON du `.cursor.json`, potentiellement des milliers d'échantillons pour un
    /// enregistrement long) même après que le préchargement des décodeurs a supprimé le gros
    /// de la pause perceptible — un second petit accroc au même endroit, pour la même raison
    /// (une E/S synchrone pile à la frontière) qu'on venait de corriger pour les décodeurs.
    cursor_track: Option<PrefetchedCursor>,
}

#[derive(Clone)]
struct PrefetchedCursor {
    stamp: (std::time::SystemTime, u64),
    track: CursorTrack,
}

impl PrefetchedCursor {
    fn stamp(path: &str) -> Option<(std::time::SystemTime, u64)> {
        let metadata = std::fs::metadata(path).ok()?;
        Some((metadata.modified().ok()?, metadata.len()))
    }

    fn load(path: &str) -> Option<Self> {
        // Take the stamp before reading so a rewrite during the read also invalidates it.
        let stamp = Self::stamp(path)?;
        let track = CursorTrack::load(path, 0.0, 24.0 * 3600.0).ok()?;
        Some(Self { stamp, track })
    }

    fn for_advance(
        prefetched: Option<Self>,
        path: &str,
        turned: bool,
        previous: Option<&CursorTrack>,
    ) -> Option<CursorTrack> {
        if let Some(prefetched) = &prefetched {
            if Self::stamp(path) == Some(prefetched.stamp) {
                return Some(oriented_cursor(prefetched.track.clone(), turned));
            }
        }
        match CursorTrack::load(path, 0.0, 24.0 * 3600.0) {
            Ok(track) => Some(oriented_cursor(track, turned)),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                None
            }
            // A rewrite can leave the file temporarily unreadable. Keep valid telemetry
            // from this source, and check the file again on the next advance.
            Err(_) => previous
                .cloned()
                .or_else(|| prefetched.map(|cursor| oriented_cursor(cursor.track, turned))),
        }
    }
}

/// Ouvre + positionne la paire de décodeurs d'un clip (même travail que
/// `Player::set_active_clip`, mais autonome — sans instance `Player` existante, pour pouvoir
/// tourner sur un thread dédié pendant que le `Player` réel joue encore le clip actif).
/// Ouvre le décodeur webcam, ou un remplaçant quand le clip n'a pas de caméra.
///
/// La question « ce chemin désigne-t-il une vraie caméra ? » a déjà une réponse dans ce
/// crate : `webcam_is_real`. Elle couvre le chemin vide, le chemin composé d'espaces, et le
/// cas où l'appelant renvoie le chemin de l'écran lui-même — ce que fait `ExportDialog.tsx`
/// et ce que contiennent les scènes plus anciennes. Un simple `is_empty()` en raterait deux
/// sur trois, et le commentaire de `webcam_is_real` rappelle que c'est exactement cet oubli
/// qui avait mis l'enregistrement d'écran dans la vignette caméra (#265).
///
/// Sans caméra, le remplaçant est l'écran : le moteur veut une paire de décodeurs toujours
/// valide plutôt qu'un `Option` à dérouler sur tout le chemin chaud, et rien ne le dessine
/// puisque la composition ne pose une vignette que si le document déclare une caméra.
///
/// Avec une caméra déclarée dont le fichier ne s'ouvre pas, le chemin, lui, reste parfaitement
/// plausible : `webcam_is_real` répond vrai, la vignette était donc dessinée — sur le
/// remplaçant, c'est-à-dire l'enregistrement d'écran dupliqué dans son propre coin. Vu en vrai
/// avec un `.mp4` webcam de 0 octet, laissé non finalisé par le helper de capture natif.
///
/// D'où le `bool` rendu à côté du décodeur : « ce que je te rends est-il VRAIMENT la caméra ? ».
/// Seule l'ouverture peut répondre — aucune inspection du chemin ne sait qu'un fichier est mort
/// — et c'est cette réponse, et pas le chemin, qui décide de dessiner la vignette (voir
/// `should_draw_webcam`).
///
/// ponytail: on garde le remplaçant plutôt que de passer `wdec` en `Option<Decoder>`, ce qui
/// toucherait 22 sites dont le pool de décodeurs et la boucle de composition `unsafe`. Il est
/// ouvert mais n'est plus jamais avancé ni recherché : la composition reçoit la frame écran à
/// sa place (`Player::webcam_frame`), l'image même qu'il aurait décodée. Le décoder à côté de
/// l'écran coûtait la moitié du débit de décodage, sans caméra, c'est-à-dire le cas courant :
/// une source 4K lue à 2× plafonnait à ~46 frames/s pour 97 que le décodeur seul tient, et la
/// preview prenait des secondes de retard dans les régions de vitesse. Reste à faire si la
/// VRAM des pools D3D11VA ou l'ouverture par clip se mesurent.
unsafe fn open_webcam_or_stand_in(
    screen_path: &str,
    webcam_path: &str,
    gpu: &Gpu,
) -> Result<(Decoder, bool)> {
    if !webcam_is_real(webcam_path, screen_path) {
        return Ok((Decoder::open(screen_path, gpu)?, false));
    }
    match Decoder::open(webcam_path, gpu) {
        Ok(d) => Ok((d, true)),
        Err(e) => {
            eprintln!(
                "WARNING: camera declared but unreadable ({webcam_path}): {e}. The camera overlay will not be drawn; the media needs relinking."
            );
            Ok((Decoder::open(screen_path, gpu)?, false))
        }
    }
}

/// Faut-il dessiner la vignette caméra ? Il faut les DEUX moitiés :
///
///   - le document déclare une caméra — `webcam_is_real`, un test de chemins ;
///   - et son décodeur s'est vraiment ouvert — `decoder_is_real`, ce que seul
///     `open_webcam_or_stand_in` sait, transporté jusqu'ici par `PrefetchedClip`/`Player`.
///
/// Le test de chemins seul ne suffit pas : il a répondu « vraie caméra » pour un `.mp4` webcam
/// de 0 octet (fichier non finalisé par le helper de capture), la vignette a été dessinée, et
/// le décodeur derrière elle était le remplaçant écran — l'utilisateur voyait son propre
/// enregistrement d'écran répliqué dans le petit rectangle caméra.
fn should_draw_webcam(webcam_path: &str, screen_path: &str, decoder_is_real: bool) -> bool {
    webcam_is_real(webcam_path, screen_path) && decoder_is_real
}

unsafe fn open_and_seek_clip(
    screen_path: &str,
    webcam_path: &str,
    webcam_offset_sec: f64,
    source_time_sec: f64,
    gpu: &Gpu,
) -> Result<PrefetchedClip> {
    let source_time_sec = source_time_sec.max(0.0);
    let mut sdec = Decoder::open(screen_path, gpu)?;
    let (mut wdec, webcam_decoder_is_real) = open_webcam_or_stand_in(screen_path, webcam_path, gpu)?;
    let sf = sdec.seek_to_or_last(source_time_sec)?;
    // La caméra aussi tient sa dernière image au-delà de sa fin. L'ancien repli `seek_to(0.0)`
    // y montrait sa PREMIÈRE image (#990).
    if webcam_decoder_is_real {
        wdec.seek_to_or_last(webcam_seek_time(source_time_sec, webcam_offset_sec))?;
    }
    if sf.is_null() {
        anyhow::bail!("clip préchargé vide au temps source {source_time_sec:.3}s (screen=\"{screen_path}\")");
    }
    let idx = (source_time_sec * sdec.fps()).round().max(0.0) as u32;
    let cursor_track = PrefetchedCursor::load(&format!("{screen_path}.cursor.json"));
    Ok(PrefetchedClip { sdec, wdec, webcam_decoder_is_real, webcam_offset_sec, idx, cursor_track })
}

/// Nombre de paires de décodeurs INACTIVES gardées ouvertes en plus de la paire active.
/// Franchir un clip cross-média rouvre sinon 2 décodeurs (~39 ms) et reseek depuis une image
/// clé (~81 ms) — mesuré ~120 ms/franchissement, le plus gros à-coup du scrub. Les garder
/// ouverts à leur dernière position transforme un RETOUR sur un clip (motif A→B→A ultra
/// fréquent au scrub) en simple reseek, souvent par le chemin rapide `decode_forward`.
/// ponytail: cap fixe. Chaque paire retient son pool de surfaces D3D11VA (VRAM) ; 3 couvre
/// les timelines 2-4 clips, à baisser si la VRAM serre.
const DECODER_POOL_CAP: usize = 3;

/// Une paire de décodeurs mise de côté, prête à être réactivée sans réouverture.
struct PooledClip {
    screen_path: String,
    webcam_path: String,
    webcam_offset_sec: f64,
    clip: PrefetchedClip,
}

/// Repositionne une paire (écran + webcam) au temps source voulu. `false` = un des deux flux
/// n'a pas de frame utilisable là (position hors flux, EOF non rembobinable) ; l'appelant DOIT
/// alors repartir sur une ouverture fraîche plutôt que de composer une frame vide (« frame sans
/// texture » → preview noire définitive). Partagé par `seek_active` (paire active) et le pool.
unsafe fn seek_pair(
    sdec: &mut Decoder,
    wdec: &mut Decoder,
    webcam_decoder_is_real: bool,
    source_time_sec: f64,
    webcam_offset_sec: f64,
) -> Result<bool> {
    let sf = sdec.seek_to_or_last(source_time_sec)?;
    if sf.is_null() {
        return Ok(false);
    }
    // Le remplaçant n'est jamais lu (`Player::webcam_frame`) : rien à positionner.
    if !webcam_decoder_is_real {
        return Ok(true);
    }
    // Au-delà de sa fin, la caméra tient sa dernière image, pas la première (#990).
    let wf = wdec.seek_to_or_last(webcam_seek_time(source_time_sec, webcam_offset_sec))?;
    if wf.is_null() {
        return Ok(false);
    }
    Ok(true)
}

/// Bascule cross-média en réutilisant le pool de décodeurs. Réactive la paire cible si elle
/// est déjà en pool (reseek au lieu de rouvrir), sinon ouvre à neuf ; dans les DEUX cas met en
/// pool la paire qu'on QUITTE (au lieu de la fermer), dédupliquée par clé et bornée en LRU.
/// Le vidage du cache de SRV reste à la charge de l'appelant (comme avant) — over-clear est
/// sûr et bon marché, ce qui écarte tout risque « image du clip précédent ».
/// `OPENSCREEN_CLIPSWITCH_TIMING=1` journalise hit/miss + durée.
unsafe fn swap_clip_pooled(
    player: &mut Player,
    pool: &mut Vec<PooledClip>,
    request: &ActiveClipRequest,
    active_screen: &str,
    active_webcam: &str,
    active_webcam_offset_sec: f64,
) -> Result<()> {
    let timing = std::env::var("OPENSCREEN_CLIPSWITCH_TIMING").is_ok();
    let t0 = std::time::Instant::now();
    let t = request.source_time_sec.max(0.0);
    let matches = |p: &PooledClip| {
        p.screen_path == request.screen_path
            && p.webcam_path == request.webcam_path
            && (p.webcam_offset_sec - request.webcam_offset_sec).abs() < 1e-9
    };
    let mut hit = false;
    let incoming: PrefetchedClip = match pool.iter().position(&matches) {
        Some(i) => {
            let mut pooled = pool.remove(i);
            // Reseek les décodeurs poolés AVANT de les installer. Échec → on les jette et on
            // ouvre à neuf (chemin connu sûr), jamais une frame vide.
            if seek_pair(
                &mut pooled.clip.sdec,
                &mut pooled.clip.wdec,
                pooled.clip.webcam_decoder_is_real,
                t,
                request.webcam_offset_sec,
            )? {
                pooled.clip.idx = (t * pooled.clip.sdec.fps()).round().max(0.0) as u32;
                hit = true;
                pooled.clip
            } else {
                drop(pooled);
                player.open_clip(&request.screen_path, &request.webcam_path, request.webcam_offset_sec, t)?
            }
        }
        None => player.open_clip(&request.screen_path, &request.webcam_path, request.webcam_offset_sec, t)?,
    };
    let outgoing = player.swap_active(incoming);
    // Met la paire quittée en pool : dédup par clé (jamais deux entrées d'un même média), puis
    // éviction LRU (le plus ancien, en tête, part en premier).
    pool.retain(|p| {
        !(p.screen_path == active_screen
            && p.webcam_path == active_webcam
            && (p.webcam_offset_sec - active_webcam_offset_sec).abs() < 1e-9)
    });
    pool.push(PooledClip {
        screen_path: active_screen.to_string(),
        webcam_path: active_webcam.to_string(),
        webcam_offset_sec: active_webcam_offset_sec,
        clip: outgoing,
    });
    while pool.len() > DECODER_POOL_CAP {
        pool.remove(0);
    }
    if timing {
        eprintln!(
            "[clipswitch] {} {:.1}ms (t_src={:.2}s, pool={})",
            if hit { "POOL_HIT reseek" } else { "OPEN     fresh " },
            t0.elapsed().as_secs_f64() * 1000.0,
            t,
            pool.len(),
        );
    }
    Ok(())
}

/// Lit deux sources en lockstep et compose la frame courante dans le RT du compositeur.
/// Partagé avec la GUI standalone (`app.rs`).
pub struct Player {
    sdec: Decoder,
    wdec: Decoder,
    gpu: Gpu,
    /// Même question que `PrefetchedClip::webcam_decoder_is_real`, pour la paire ACTIVE :
    /// `wdec` est-il la caméra ou le remplaçant écran ? Mis à jour à chaque bascule de clip
    /// (`swap_active`), lu par la boucle de rendu pour décider de dessiner la vignette.
    webcam_decoder_is_real: bool,
    webcam_offset_sec: f64,
    has_current_frame: bool,
    use_current_on_next_step: bool,
    idx: u32,
    /// Horloge programme du clip ACTIF, posée par `render_thread` à chaque changement de
    /// clip ou de scène (`set_programme_clock`). `None` = pas de scène : fixture.
    programme: Option<ProgrammeClock>,
    composed_time_sec: Cell<f64>,
}

impl Player {
    pub unsafe fn open(screen: &str, webcam: &str, gpu: &Gpu) -> Result<Player> {
        let (wdec, webcam_decoder_is_real) = open_webcam_or_stand_in(screen, webcam, gpu)?;
        Ok(Player {
            sdec: Decoder::open(screen, gpu)?,
            wdec,
            gpu: Gpu {
                device: gpu.device.clone(),
                context: gpu.context.clone(),
                feature_level: gpu.feature_level,
                backend: gpu.backend,
            },
            webcam_decoder_is_real,
            webcam_offset_sec: 0.0,
            has_current_frame: false,
            use_current_on_next_step: false,
            idx: 0,
            programme: None,
            composed_time_sec: Cell::new(0.0),
        })
    }

    /// Remplace atomiquement la paire de décodeurs du clip actif. Les nouvelles sources sont
    /// ouvertes et positionnées au playhead source courant avant de libérer l'ancienne paire.
    /// Synchrone (bloque le thread appelant le temps de l'ouverture) — `render_thread` préfère
    /// `apply_prefetched` quand un préchargement en tâche de fond est déjà prêt ; ceci reste le
    /// repli correct dans tous les autres cas (changement de clip explicite depuis l'app,
    /// préchargement pas encore prêt, etc).
    pub unsafe fn set_active_clip(
        &mut self,
        screen_path: &str,
        webcam_path: &str,
        webcam_offset_sec: f64,
        source_time_sec: f64,
    ) -> Result<()> {
        let prefetched =
            open_and_seek_clip(screen_path, webcam_path, webcam_offset_sec, source_time_sec, &self.gpu)?;
        self.apply_prefetched(prefetched);
        Ok(())
    }

    /// Repositionne les décodeurs DÉJÀ ouverts, sans en rouvrir aucun.
    ///
    /// Pendant de `set_active_clip` pour le cas — dominant — où les FICHIERS n'ont pas
    /// changé. L'app raisonne en *segments* (`resolveVisibleClips` découpe les clips aux
    /// trims), et deux segments consécutifs d'un même clip pointent sur le même fichier
    /// source : seule la fenêtre temporelle diffère. Y répondre par un `set_active_clip`
    /// complet, c'est refaire un `Decoder::open` + `avformat_find_stream_info` + une init
    /// D3D11VA, deux fois, pour rien.
    ///
    /// Mesuré : un scrub traversant deux clips a produit 31 bascules — 21 à moins de 500 ms
    /// l'une de l'autre — pour deux changements de média réels.
    /// Rend `false` quand le repositionnement n'aboutit pas — l'appelant DOIT alors
    /// retomber sur `set_active_clip`.
    ///
    /// Cette sortie existe parce que ce chemin hérite de décodeurs déjà ouverts, donc d'un
    /// état : fin de piste atteinte, position hors de la fenêtre, EOF déjà envoyé.
    /// `open_and_seek_clip` ne peut pas rencontrer ça (ses décodeurs sont neufs). Une
    /// première version marquait la frame comme utilisable sans vérifier les DEUX seeks ;
    /// `compose_frame` recevait alors un `AVFrame` vide, `nv12_srvs` échouait avec « frame
    /// sans texture D3D11 », et le thread de rendu s'arrêtait définitivement — preview noire
    /// jusqu'à recréation de la vue.
    pub unsafe fn seek_active(&mut self, source_time_sec: f64) -> Result<bool> {
        let source_time_sec = source_time_sec.max(0.0);
        // Les DEUX flux doivent avoir une frame : `compose_frame` les échantillonne tous les
        // deux sans condition, un seul manquant suffit à le faire échouer (d'où le `false` que
        // `seek_pair` peut rendre → l'appelant retombe sur l'ouverture complète).
        if !seek_pair(
            &mut self.sdec,
            &mut self.wdec,
            self.webcam_decoder_is_real,
            source_time_sec,
            self.webcam_offset_sec,
        )? {
            return Ok(false);
        }
        self.idx = (source_time_sec * self.sdec.fps()).round().max(0.0) as u32;
        self.has_current_frame = true;
        self.use_current_on_next_step = true;
        // Not composed yet: a `recompose` before the next frame must not reuse the old time.
        self.composed_time_sec.set(self.sdec.cur_time_sec());
        Ok(true)
    }

    /// Bascule instantanément sur une paire de décodeurs déjà ouverte + positionnée — aucune
    /// E/S ici, juste l'échange des champs. Utilisé par `set_active_clip` (juste après son
    /// propre `open_and_seek_clip`) et directement par `render_thread` quand un préchargement
    /// en tâche de fond est déjà prêt au moment de franchir la frontière du clip.
    unsafe fn apply_prefetched(&mut self, prefetched: PrefetchedClip) {
        // La paire sortante est droppée ici (comportement inchangé pour la lecture libre) ; le
        // pool du scrub, lui, récupère la sortante en appelant `swap_active` directement.
        let _ = self.swap_active(prefetched);
    }

    /// Échange la paire active contre `incoming` (déjà ouverte + positionnée) et REND la paire
    /// sortante — pour la mettre en pool au lieu de la fermer. Aucune E/S : juste des champs.
    unsafe fn swap_active(&mut self, incoming: PrefetchedClip) -> PrefetchedClip {
        let outgoing = PrefetchedClip {
            sdec: std::mem::replace(&mut self.sdec, incoming.sdec),
            wdec: std::mem::replace(&mut self.wdec, incoming.wdec),
            // Suit son décodeur dans les deux sens : la paire sortante emporte sa réponse vers
            // le pool (elle sera réactivée sans réouverture, donc sans personne pour la
            // recalculer), l'entrante impose la sienne au player.
            webcam_decoder_is_real: self.webcam_decoder_is_real,
            webcam_offset_sec: self.webcam_offset_sec,
            idx: self.idx,
            // Le curseur est re-dérivé du chemin à la réactivation ; inutile de le trimballer.
            cursor_track: None,
        };
        self.webcam_decoder_is_real = incoming.webcam_decoder_is_real;
        self.webcam_offset_sec = incoming.webcam_offset_sec;
        self.idx = incoming.idx;
        self.has_current_frame = true;
        self.use_current_on_next_step = true;
        // Not composed yet: a `recompose` before the next frame must not reuse the old clip's time.
        self.composed_time_sec.set(self.sdec.cur_time_sec());
        outgoing
    }

    /// Ouvre une nouvelle paire de décodeurs positionnée à `source_time_sec`, SANS l'installer
    /// (l'appelant l'échange via `swap_active`). Réutilise le device D3D11 du player.
    unsafe fn open_clip(
        &self,
        screen: &str,
        webcam: &str,
        webcam_offset_sec: f64,
        source_time_sec: f64,
    ) -> Result<PrefetchedClip> {
        open_and_seek_clip(screen, webcam, webcam_offset_sec, source_time_sec, &self.gpu)
    }

    /// Le décodeur webcam ACTIF est-il la vraie caméra ? `false` quand c'est le remplaçant
    /// écran — aucune caméra déclarée, ou une caméra déclarée dont le fichier ne s'ouvre pas.
    /// La boucle de rendu en a besoin parce que la seule autre source d'information dont elle
    /// dispose, le chemin webcam du clip, ment dans le second cas (cf. `should_draw_webcam`).
    pub fn webcam_decoder_is_real(&self) -> bool {
        self.webcam_decoder_is_real
    }

    /// La frame webcam à composer avec la frame écran `screen` : celle de la caméra, ou sans
    /// caméra la frame écran elle-même, que le remplaçant aurait décodée à l'identique et que
    /// la composition ne dessine pas (`should_draw_webcam`).
    unsafe fn webcam_frame(&self, screen: *mut crate::ffi::AVFrame) -> *mut crate::ffi::AVFrame {
        if self.webcam_decoder_is_real {
            self.wdec.cur_frame()
        } else {
            screen
        }
    }

    /// Temps source courant du décodeur écran — utilisé par `render_thread` pour détecter le
    /// franchissement de la fin de fenêtre du clip actif pendant la lecture libre, et pour
    /// calculer la cible de `step` en lecture libre. `pub` (pas `pub(crate)`) : le harnais
    /// `poc-d3d` (crate externe) en a besoin pour piloter sa propre boucle de lecture libre.
    pub unsafe fn screen_time_sec(&self) -> f64 {
        self.sdec.cur_time_sec()
    }

    /// Temps source courant du décodeur webcam, le remplaçant compris : sans caméra il ne doit
    /// jamais bouger (`tests/no_camera_stand_in.rs`).
    pub unsafe fn webcam_time_sec(&self) -> f64 {
        self.wdec.cur_time_sec()
    }

    /// The source time the last frame was composed at: the held frame's pts plus the clock's
    /// progress while it is held. This is the position each published frame reports; the
    /// screen pts alone made the renderer's drift watch see a held frame as a stalled view and
    /// re-seek it, snapping the cursor back.
    pub fn composed_time_sec(&self) -> f64 {
        self.composed_time_sec.get()
    }

    /// Recalcule l'horloge programme pour le clip `clip_index` de `scene` (la scène COMPLÈTE,
    /// pas la fenêtre d'un clip : il faut la durée de sortie des clips précédents).
    ///
    /// Cadence : `scene.output.fps`, sinon celle de la source, arrondie — le repli de l'export.
    /// ponytail: l'export prend la source du PREMIER clip et, depuis la modale, sa propre
    /// cadence ; un écart ne décale le temps programme que d'au plus une frame par span de
    /// vitesse (arrondi `ceil` des spans). À aligner si un effet devient sensible à la frame.
    pub unsafe fn set_programme_clock(&mut self, scene: Option<&Scene>, clip_index: usize) {
        self.programme = scene.and_then(|s| {
            let fps = s.output.fps.unwrap_or_else(|| self.sdec.fps().round().max(1.0));
            ProgrammeClock::for_clip(s, clip_index, fps)
        });
    }

    /// Temps programme de la frame écran courante : fonction de son seul pts, donc identique
    /// qu'on y arrive en lecture (`step`) ou par un seek (`present_frame`).
    pub unsafe fn programme_time(&self) -> Option<f32> {
        let t = self.sdec.cur_time_sec();
        self.programme.as_ref().map(|c| c.at(t) as f32)
    }

    /// La lecture libre est-elle au bout de la source écran ? Oui quand la frame courante,
    /// composée, atteint `end_sec` (la fin de la fenêtre du clip), quand la suivante, due d'ici
    /// `target_source_time`, tomberait hors de la fenêtre (`step` composerait une frame coupée),
    /// ou qu'aucune autre ne la suit dans le fichier : `step` y reboucle au début.
    unsafe fn reached_end(&mut self, end_sec: f64, target_source_time: f64) -> Result<bool> {
        // Une frame repositionnée (seek, bascule de clip) attend encore d'être composée.
        if self.use_current_on_next_step {
            return Ok(false);
        }
        if self.sdec.cur_time_sec() >= end_sec {
            return Ok(true);
        }
        Ok(match self.sdec.peek_next_time_sec()? {
            NextFrameTime::At(t) => t >= end_sec && t <= target_source_time,
            NextFrameTime::Eof => true,
            NextFrameTime::Unknown => false,
        })
    }

    /// Compose la PROCHAINE frame due (→ `comp.rt`), au plus une, si `target_source_time`
    /// (temps écran) est atteint. Sémantique de "hold" : `false` sans rien composer quand la
    /// frame suivante n'est pas encore due — l'appelant garde alors l'image déjà affichée,
    /// au lieu d'avancer aveuglément. Boucle sur EOF réel. `false` aussi si fixture vide.
    ///
    /// BUG corrigé : cette fonction consommait auparavant EXACTEMENT une frame réelle par
    /// appel (un `next()` inconditionnel), et `render_thread` l'appelait une fois par tranche
    /// de 1/60s de temps réel écoulé — une hypothèse de vidéo à ~60 fps constant. Or
    /// ScreenCaptureKit (et les captures équivalentes) ne livre une frame que quand l'écran
    /// change : un enregistrement de 26s avec de longs plans fixes peut ne contenir que
    /// quelques centaines de frames RÉELLES. Consommer 1 frame/tick épuisait alors le flux
    /// bien avant que le temps réel écoulé n'atteigne la durée de l'enregistrement — le
    /// décodeur retombait sur l'EOF, rebouclait sur `seek_to(0.0)`, et la preview semblait
    /// « accélérer puis sauter au début » en boucle. Le curseur/zoom, eux, suivent le pts réel
    /// (`sync_time`) et se retrouvaient donc en avance sur ce que l'œil voyait défiler.
    ///
    /// Le correctif : ne décoder/adopter (`commit_peek`) la frame suivante QUE si son pts a
    /// réellement été atteint par `target_source_time` (le temps réel écoulé, mis à l'échelle
    /// par la vitesse active — cf. `render_thread`) ; sinon on continue de tenir la frame
    /// courante, aussi longtemps qu'il le faut. Même principe que `advance_decoder_to`
    /// (`timeline_walk.rs`), déjà correct côté export.
    ///
    /// La webcam suit le MÊME principe indépendamment (son propre temps source =
    /// `screen_time - webcam_offset_sec`, pas un pas 1:1 avec l'écran) : deux pipelines de
    /// capture indépendants n'ont pas la même cadence ni les mêmes trous. Arrivée à son
    /// propre EOF — un clip webcam plus court que l'écran, cas normal quand la caméra
    /// s'arrête avant la capture — elle TIENT sa dernière image et laisse l'écran
    /// continuer seul, plutôt que de reboucler au début.
    pub unsafe fn step(&mut self, comp: &Compositor, cfg: &Cfg, target_source_time: f64) -> Result<bool> {
        let use_current = self.use_current_on_next_step;
        self.use_current_on_next_step = false;

        let sf = if use_current {
            self.sdec.cur_frame()
        } else {
            // Match direct sur `NextFrameTime` plutôt que via `frame_step` : la lecture
            // live a une politique d'EOF PROPRE (reboucler au début), là où l'export tient
            // la dernière frame. Le reste — « due » vs « pas encore due » — est la même
            // règle, `>`/`<=` compris.
            match self.sdec.peek_next_time_sec()? {
                NextFrameTime::At(t) if t <= target_source_time => self.sdec.commit_peek()?,
                NextFrameTime::At(_) => return Ok(false), // pas encore due : on tient la courante.
                // pts inexploitable : impossible de dire si elle est due. `step()` n'adopte
                // qu'une frame écran par appel, donc l'adopter revient exactement à
                // l'ancien « une frame par tick » — le repli correct pour un flux cassé.
                NextFrameTime::Unknown => self.sdec.commit_peek()?,
                NextFrameTime::Eof => {
                    // EOF réel (plus aucune frame à décoder) : reboucle sur le début.
                    self.idx = 0;
                    self.sdec.seek_to(0.0)?
                }
            }
        };
        if sf.is_null() {
            self.has_current_frame = false;
            return Ok(false);
        }

        let wf = if !self.webcam_decoder_is_real {
            // Pas de caméra : le remplaçant n'est pas décodé (cf. `open_webcam_or_stand_in`).
            sf
        } else if use_current {
            self.wdec.cur_frame()
        } else {
            self.advance_webcam_to(self.sdec.cur_time_sec())?
        };
        if wf.is_null() {
            self.has_current_frame = false;
            return Ok(false);
        }

        self.has_current_frame = true;
        if use_current {
            // A frame just positioned by a seek or a clip switch can be a held one, seconds
            // before the playhead: compose it at the clock, which the caller anchored there.
            self.sync_time_at(comp, target_source_time.max(self.sdec.cur_time_sec()));
        } else {
            self.sync_time(comp);
        }
        comp.compose_frame(sf, wf, self.idx as f32, cfg)?;
        self.idx = self.idx.wrapping_add(1);
        Ok(true)
    }

    /// Avance la vraie caméra jusqu'au temps écran `screen_source_time_sec` (décalage compris)
    /// et rend sa frame courante.
    unsafe fn advance_webcam_to(&mut self, screen_source_time_sec: f64) -> Result<*mut crate::ffi::AVFrame> {
        let target_webcam_t = webcam_seek_time(screen_source_time_sec, self.webcam_offset_sec);
        let cur = self.wdec.cur_frame();
        if cur.is_null() {
            // Jamais décodée (nouvelle ouverture) : on saute directement au temps synchronisé.
            return self.wdec.seek_to(target_webcam_t);
        }
        // Rattrape la webcam vers `target_webcam_t` par pts réel, jamais au-delà —
        // même sémantique de hold que l'écran dans `step` (et que `advance_decoder_to`) :
        // adopter une frame webcam dont le pts dépasse `target_webcam_t` l'afficherait
        // en avance sur son heure. Le garde-fou ne joue que contre un cas pathologique.
        //
        // BUG corrigé : à son EOF la webcam était reseekée à 0 alors que
        // `target_webcam_t` continue de croître avec le temps écran. Au tick
        // suivant, le rattrapage repartait donc de 0 et réavalait le fichier
        // entier vers une cible toujours aussi lointaine — 1000 frames par tick
        // (le plafond du garde-fou), en boucle, pour l'éternité. Un décodage
        // permanent à fond, pour afficher une webcam qui n'a plus rien à montrer.
        // Une fois l'EOF traité comme un hold, la décision webcam est EXACTEMENT
        // celle de l'écran à l'export : `frame_step` couvre les quatre cas sans
        // rien de spécifique, et ses tests couvrent donc aussi ce chemin.
        let mut wf = cur;
        let mut guard = 0u32;
        loop {
            match frame_step(self.wdec.peek_next_time_sec()?, 0.0, target_webcam_t) {
                FrameStep::Commit => wf = self.wdec.commit_peek()?,
                FrameStep::CommitAndStop => {
                    wf = self.wdec.commit_peek()?;
                    break;
                }
                FrameStep::Hold => break,
            }
            guard += 1;
            if guard > 1000 {
                break;
            }
        }
        Ok(wf)
    }

    /// `recompose_at` for a held screen frame during playback: the camera is advanced to
    /// `clock_sec` first. Otherwise it stood still through the hold and decoded the whole
    /// stretch at once on the next screen frame, a 50–90 ms stall after every long hold.
    pub unsafe fn hold_at(&mut self, comp: &Compositor, cfg: &Cfg, clock_sec: f64) -> Result<bool> {
        // A frame placed by a seek or a clip switch is composed as is by the next `step`.
        if self.has_current_frame && self.webcam_decoder_is_real && !self.use_current_on_next_step {
            self.advance_webcam_to(clock_sec)?;
        }
        self.recompose_at(comp, cfg, clock_sec)
    }

    /// Positionne `comp` sur le temps source RÉEL (pts) de la frame écran courante, pour que le
    /// curseur ET les zoom/full-camera regions du clip actif restent exacts quelle
    /// que soit la cadence réelle de l'enregistrement — BUG corrigé : tout dérivait auparavant
    /// de `frame / 60.0` (un compteur de frames supposant 60fps pile), qui dérive
    /// silencieusement de plus en plus au fil de la lecture dès que le fichier n'est pas
    /// exactement à 60fps (30/59.94/etc. sont courants), au lieu de suivre le pts réel du
    /// décodeur — exactement la cause du "zoom désynchronisé de la timeline" observé.
    unsafe fn sync_time(&self, comp: &Compositor) {
        self.sync_time_at(comp, self.sdec.cur_time_sec());
    }

    unsafe fn sync_time_at(&self, comp: &Compositor, t: f64) {
        self.composed_time_sec.set(t);
        comp.set_cursor_time(Some(t as f32));
        comp.set_timeline_time(Some(t as f32));
        comp.set_programme_time(self.programme.as_ref().map(|c| c.at(t) as f32));
    }

    /// Recompose la frame courante (déjà décodée) — rafraîchit après un changement de param.
    /// At the time it was last composed at, not at its pts: a held frame placed by a seek on
    /// Linux, or held when playback paused, is shown at the playhead, and a settle pass or a
    /// param change sent the cursor and the published position back to the pts.
    pub unsafe fn recompose(&self, comp: &Compositor, cfg: &Cfg) -> Result<bool> {
        self.recompose_at(comp, cfg, self.composed_time_sec.get())
    }

    /// Anchors the playhead at `t` on a frame positioned but not composed yet (a re-anchor or
    /// a clip change from the app): a `recompose` composes it there, and the returned
    /// accumulator puts the playback clock there (`anchor_acc`).
    pub unsafe fn anchor_at(&self, t: f64) -> f64 {
        let pts = self.sdec.cur_time_sec();
        self.composed_time_sec.set(t.max(pts));
        anchor_acc(t, pts)
    }

    /// Recomposes the current frame with the cursor, zooms and programme time at `clock_sec`
    /// instead of the frame's pts. ScreenCaptureKit only writes a frame when the screen
    /// changes, and the editable cursor is not part of it, so composing only on new screen
    /// frames froze the cursor through every still stretch (up to 1 s in real recordings).
    /// Export never had this: it sets the cursor time per output frame (`timeline_walk.rs`).
    pub unsafe fn recompose_at(&self, comp: &Compositor, cfg: &Cfg, clock_sec: f64) -> Result<bool> {
        if !self.has_current_frame {
            return Ok(false);
        }
        let sf = self.sdec.cur_frame();
        let wf = self.webcam_frame(sf);
        if sf.is_null() || wf.is_null() {
            return Ok(false);
        }
        self.sync_time_at(comp, clock_sec);
        let f = self.idx.saturating_sub(1);
        comp.compose_frame(sf, wf, f as f32, cfg)?;
        Ok(true)
    }

    /// Seek à `target_sec` (secondes source du clip actif) : keyframe-seek + décodage-avant
    /// (`Decoder::seek_to`, même mécanisme robuste que l'export) — remplace l'ancien modèle
    /// "compte de frames" qui rewindait tout au frame 0 pour le moindre seek arrière et n'avait
    /// aucun raccourci keyframe pour les seeks avant lointains (lent ET, combiné au bug de
    /// `set_time`, incorrect au-delà de 6s sur un enregistrement réel).
    pub unsafe fn present_frame(&mut self, comp: &Compositor, cfg: &Cfg, target_sec: f64) -> Result<bool> {
        let sf = self.sdec.seek_to_or_last(target_sec)?;
        // La caméra aussi, au-delà de sa dernière image comprise : sans frame webcam, la frame
        // ne serait pas composée. Sans caméra, la frame écran tient sa place.
        let wf = if self.webcam_decoder_is_real {
            self.wdec
                .seek_to_or_last(webcam_seek_time(target_sec, self.webcam_offset_sec))?
        } else {
            sf
        };
        if sf.is_null() || wf.is_null() {
            self.has_current_frame = false;
            return Ok(false);
        }
        self.has_current_frame = true;
        self.use_current_on_next_step = false;
        // At `target_sec`, not at the held frame's pts: the cursor and zooms show where the
        // playhead is, and the published position matches the app's.
        self.sync_time_at(comp, target_sec.max(self.sdec.cur_time_sec()));
        // "idx" ne sert plus qu'au fallback fixture (jamais lu si une scène est posée) — dérivé
        // du temps réel pour rester cohérent si jamais consulté.
        self.idx = (target_sec * self.sdec.fps()).round().max(0.0) as u32;
        comp.compose_frame(sf, wf, self.idx as f32, cfg)?;
        Ok(true)
    }
}

/// Retranche de l'accumulateur le temps source RÉELLEMENT consommé par la frame qui vient
/// d'être adoptée. C'est ce qui fait jouer une source à sa propre cadence : une frame de
/// 1/24 s consomme 1/24 s d'accumulateur, donc 24 frames par seconde réelle — là où
/// l'ancien pas fixe de 1/60 s en décodait 60, soit 2,5× trop vite sur du 24 fps.
///
/// `after < before` : `step()` a rebouclé sur l'EOF (le temps recule) — le delta n'a plus
/// de sens, on repart d'un accumulateur propre.
///
/// Fonction à part pour être testable : c'est l'arithmétique dont dépend la vitesse de
/// lecture, et elle vivait au milieu de la boucle de rendu.
pub(crate) fn consume_acc(acc: f64, before: f64, after: f64) -> f64 {
    if after >= before {
        (acc - (after - before)).max(0.0)
    } else {
        0.0
    }
}

/// Paramètres inspector pilotés depuis l'UI (setParam). Le thread de rendu les applique :
/// booléens/taps → reconstruits dans le `Cfg` ; valeurs continues → `set_live_params`.
#[derive(Clone, Copy, PartialEq)]
struct InspectorParams {
    bg_blur: f32,
    bg_color: [f32; 4],
    shadow_scale: f32,
    radius_scale: f32,
    mblur_taps: u32,
    padding: f32,
    webcam_size_scale: f32,
    webcam_mirror: bool,
    webcam_shape: u32,
    cursor_show: bool,
    cursor_size_scale: f32,
    cursor_bounce_scale: f32,
    /// 0..1 : force du lissage ressort-amortisseur de la position (0 = brut). Reconstruit la
    /// piste (voir `raw_cursor.smoothed()` dans `render_thread`) plutôt qu'un simple scalaire de
    /// dessin — d'où le suivi séparé de sa dernière valeur appliquée.
    cursor_smoothing: f32,
    /// 0..1 : force du flou de mouvement DU CURSEUR (indépendant du motion blur écran).
    cursor_motion_blur: f32,
    /// Flèche modélisée en 3D (mode 15).
    cursor_model3d: bool,
    cursor_auto_hide: bool,
}

impl Default for InspectorParams {
    fn default() -> Self {
        Self {
            bg_blur: 0.0,
            bg_color: [0.10, 0.11, 0.14, 1.0],
            shadow_scale: 1.0,
            radius_scale: 1.0,
            mblur_taps: 8,
            padding: 0.0,
            webcam_size_scale: 1.0,
            webcam_mirror: false,
            webcam_shape: 3,
            cursor_show: true,
            cursor_size_scale: 1.0,
            cursor_bounce_scale: 1.0,
            cursor_smoothing: 0.0,
            cursor_motion_blur: 0.0,
            cursor_model3d: false,
            cursor_auto_hide: false,
        }
    }
}

#[derive(Clone)]
struct ActiveClipRequest {
    screen_path: String,
    webcam_path: String,
    webcam_offset_sec: f64,
    /// Identité dans le flux `Scene.clips` trié (les chemins ne suffisent pas pour un asset partagé).
    clip_index: usize,
    /// Playhead exprimé sur l'horloge source écran du nouveau clip.
    source_time_sec: f64,
}

fn same_source_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn scene_clip_matches(
    clip: &crate::scene::SceneClip,
    screen_path: &str,
    webcam_path: &str,
    webcam_offset_sec: f64,
) -> bool {
    same_source_path(&clip.screen_path, screen_path)
        && same_source_path(&clip.webcam_path, webcam_path)
        && (clip.webcam_offset_sec - webcam_offset_sec).abs() <= 1e-6
}

fn find_scene_clip_index(
    scene: &Scene,
    screen_path: &str,
    webcam_path: &str,
    webcam_offset_sec: f64,
) -> Option<usize> {
    scene.clips.iter()
        .position(|clip| scene_clip_matches(clip, screen_path, webcam_path, webcam_offset_sec))
        .or_else(|| scene.clips.iter().position(|clip| {
            same_source_path(&clip.screen_path, screen_path)
                && same_source_path(&clip.webcam_path, webcam_path)
        }))
}

/// Paths and the asset-level webcam offset are identical for multiple cuts of one recording,
/// so path lookup alone always returns clip 0. Prefer the explicit timeline identity.
fn resolve_scene_clip_index(
    scene: &Scene,
    requested_clip_index: usize,
    screen_path: &str,
    webcam_path: &str,
    webcam_offset_sec: f64,
) -> Option<usize> {
    if scene.clips.get(requested_clip_index)
        .is_some_and(|clip| scene_clip_matches(clip, screen_path, webcam_path, webcam_offset_sec))
    {
        Some(requested_clip_index)
    } else {
        find_scene_clip_index(scene, screen_path, webcam_path, webcam_offset_sec)
    }
}

/// The cache key of a clip's cursor track. A turned clip uses the same telemetry file
/// mirrored (`CursorTrack::turned`), so the two must never share a cache entry.
pub(crate) fn cursor_key(screen_path: &str, turned: bool) -> String {
    let path = format!("{screen_path}.cursor.json");
    if turned { format!("{path}#turned") } else { path }
}

/// A clip's cursor track as the compositor reads it: mirrored for a turned clip, whose frame is
/// planned in what the viewer sees.
fn oriented_cursor(track: CursorTrack, turned: bool) -> CursorTrack {
    if turned { track.turned() } else { track }
}

/// What a smoothed track was built from: the telemetry (`cursor_key`), the smoothing, and where
/// the spring restarts (`Scene::cursor_breaks`).
#[derive(Clone, PartialEq)]
struct SmoothedCursorKey {
    track: String,
    smoothing: f32,
    breaks: Vec<f32>,
}

/// Whether a track smoothed with `breaks` shows the chain playing `window` exactly as the track
/// made for it: the spring restarts at the chain's start and nowhere inside it, so nothing
/// before or after the window reaches it. The camera reads the same unbroken track on both.
fn serves(breaks: &[f32], (start, end): (f32, f32)) -> bool {
    breaks.iter().any(|&b| (b - start).abs() < 1e-6)
        && !breaks.iter().any(|&b| b > start + 1e-6 && b < end - 1e-6)
}

/// The thread that smooths the tracks the scene will need (`SmoothedCursors::prebuild`), so the
/// render thread does not. One job per variant; a job whose telemetry was replaced is skipped, and
/// what it built anyway is not taken: it may come from telemetry read before the file was read
/// again. It also frees the tracks the render thread lets go: each is a whole recording, and
/// freeing one there cost 1.6 ms an hour of recording at every edit.
struct SmoothingWorker {
    requests: std::sync::mpsc::SyncSender<SmoothingJob>,
    built: std::sync::mpsc::Receiver<(u64, SmoothedCursorKey, Option<CursorTrack>)>,
    generation: Arc<AtomicU64>,
}

enum SmoothingJob {
    /// Smooth the raw track for `key`, unless a newer scene superseded the generation.
    Build(u64, SmoothedCursorKey, CursorTrack),
    Free(Vec<CursorTrack>),
}

impl SmoothingWorker {
    fn spawn() -> Option<SmoothingWorker> {
        let (requests, jobs) = std::sync::mpsc::sync_channel::<SmoothingJob>(2);
        let (done, built) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let latest = generation.clone();
        std::thread::Builder::new()
            .name("cursor-smoothing".into())
            .spawn(move || {
                for job in jobs {
                    let SmoothingJob::Build(generation, key, raw) = job else { continue };
                    let track = (generation == latest.load(Ordering::Relaxed))
                        .then(|| raw.smoothed_with_breaks(key.smoothing, &key.breaks))
                        .filter(|_| generation == latest.load(Ordering::Relaxed));
                    if done.send((generation, key, track)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| eprintln!("[live] cursor smoothing thread: {e}"))
            .ok()?;
        Some(SmoothingWorker { requests, built, generation })
    }
}

/// The smoothed cursor tracks of the playing file, one per break set its clips need
/// (`Scene::cursor_breaks`). With cuts that do not overlap that is one track for the whole file,
/// so crossing a cut, played or scrubbed, installs nothing. A track is shared, not copied: each
/// spans the whole recording at 240 Hz, about 20 MB an hour.
///
/// The active and next variants can be built ahead of time on `SmoothingWorker`. The render thread
/// builds one itself only when nothing it holds can show the active clip: a new file or a new
/// smoothing. After an edit, a track built for the old scene that still `serves` the active
/// chain stays on screen until the new one is ready.
#[derive(Default)]
struct SmoothedCursors {
    entries: Vec<(SmoothedCursorKey, CursorTrack)>,
    /// The telemetry, smoothing and break sets the scene needs now (`prebuild`).
    wanted: Option<(String, f32, Vec<Vec<f32>>)>,
    /// The track handed out last, and the one it stands in for until the worker builds it.
    installed: Option<SmoothedCursorKey>,
    awaited: Option<SmoothedCursorKey>,
    worker: Option<SmoothingWorker>,
    pending: Vec<(u64, SmoothedCursorKey)>,
    deferred: Option<SmoothedCursorKey>,
}

impl SmoothedCursors {
    fn is_wanted(&self, key: &SmoothedCursorKey) -> bool {
        matches!(&self.wanted, Some((track, smoothing, sets))
            if *track == key.track && *smoothing == key.smoothing && sets.contains(&key.breaks))
    }

    fn find(&self, key: &SmoothedCursorKey) -> Option<CursorTrack> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, track)| track.clone())
    }

    fn set_installed(&mut self, key: SmoothedCursorKey) {
        let replaced_obsolete = self.installed.as_ref().is_some_and(|previous| {
            previous != &key && !self.is_wanted(previous)
        });
        self.installed = Some(key);
        if replaced_obsolete {
            self.prune();
        }
    }

    /// Keeps what the scene needs and the track on screen, nothing else.
    fn prune(&mut self) {
        let entries = std::mem::take(&mut self.entries);
        let (kept, gone): (Vec<_>, Vec<_>) = entries
            .into_iter()
            .partition(|(k, _)| self.is_wanted(k) || self.installed.as_ref() == Some(k));
        self.entries = kept;
        self.free(gone.into_iter().map(|(_, track)| track).collect());
    }

    /// Lets `tracks` go on the worker, where freeing a whole recording costs the render thread
    /// nothing.
    fn free(&self, tracks: Vec<CursorTrack>) {
        if let (false, Some(worker)) = (tracks.is_empty(), &self.worker) {
            let _ = worker.requests.try_send(SmoothingJob::Free(tracks));
        }
    }

    /// Takes in what the worker built.
    fn drain(&mut self) {
        let Some(worker) = &self.worker else { return };
        let current = worker.generation.load(Ordering::Relaxed);
        let built: Vec<_> = worker.built.try_iter().collect();
        let mut unused = Vec::new();
        for (generation, key, track) in built {
            self.pending.retain(|(g, k)| *g != generation || *k != key);
            let Some(track) = track else { continue };
            if generation == current && self.is_wanted(&key) && self.find(&key).is_none() {
                self.entries.push((key, track));
            } else {
                unused.push(track);
            }
        }
        self.free(unused);
    }

    fn invalidate(&mut self) {
        if let Some(worker) = &self.worker {
            worker.generation.fetch_add(1, Ordering::Relaxed);
        }
        self.wanted = None;
        self.deferred = None;
        self.installed = None;
        self.awaited = None;
        self.prune();
    }

    fn is_pending(&self, key: &SmoothedCursorKey) -> bool {
        self.worker.as_ref().is_some_and(|worker| {
            let generation = worker.generation.load(Ordering::Relaxed);
            self.pending.iter().any(|(g, k)| *g == generation && k == key)
        })
    }

    /// Keep the active variant and, when its grid fits the budget, the next distinct variant.
    /// The installed stand-in can survive until its replacement arrives.
    fn prebuild(&mut self, raw: &CursorTrack, track: &str, smoothing: f32, sets: &[Vec<f32>]) {
        const GRID_BUDGET: usize = 64 * 1024 * 1024;
        let mut sets = &sets[..sets.len().min(2)];
        if sets.len() == 2
            && sets.iter().map(|b| raw.smoothing_grid_bytes(smoothing, b.len())).sum::<usize>()
                > GRID_BUDGET
        {
            sets = &sets[..1];
        }
        if !matches!(&self.wanted, Some((t, s, w)) if t == track && *s == smoothing && w == sets) {
            self.wanted = Some((track.to_string(), smoothing, sets.to_vec()));
            self.prune();
        }
        self.drain();
        self.deferred = None;
        if self.worker.is_none() {
            self.worker = SmoothingWorker::spawn();
        }
        let Some(worker) = &self.worker else { return };
        let generation = worker.generation.load(Ordering::Relaxed);
        for (priority, breaks) in sets.iter().enumerate() {
            let matches = |key: &SmoothedCursorKey| {
                key.track == track && key.smoothing == smoothing && key.breaks == *breaks
            };
            if self.entries.iter().any(|(key, _)| matches(key))
                || self.pending.iter().any(|(g, key)| *g == generation && matches(key))
            {
                continue;
            }
            let key = SmoothedCursorKey { track: track.to_string(), smoothing, breaks: breaks.clone() };
            use std::sync::mpsc::TrySendError;
            let sent = if self.pending.len() < 2 {
                worker.requests.try_send(SmoothingJob::Build(generation, key.clone(), raw.clone()))
            } else {
                if priority == 0 {
                    self.deferred = Some(key);
                }
                break;
            };
            match sent {
                Ok(()) => self.pending.push((generation, key)),
                Err(TrySendError::Full(_)) if priority == 0 => self.deferred = Some(key),
                Err(TrySendError::Disconnected(_)) => {
                    self.worker = None;
                    self.pending.clear();
                    break;
                }
                Err(TrySendError::Full(_)) => break,
            }
        }
    }

    /// `raw`, the telemetry `track` names, smoothed with `breaks` for the chain playing `window`.
    fn smoothed(
        &mut self,
        raw: &CursorTrack,
        track: &str,
        smoothing: f32,
        breaks: &[f32],
        window: (f32, f32),
        allow_edit_stand_in: bool,
    ) -> CursorTrack {
        self.drain();
        let key = SmoothedCursorKey { track: track.to_string(), smoothing, breaks: breaks.to_vec() };
        self.awaited = None;
        if let Some(found) = self.find(&key) {
            self.set_installed(key);
            return found;
        }
        if self.is_pending(&key) || self.deferred.as_ref() == Some(&key) {
            // The worker is building it. Until then, a track that serves the chain shows it
            // identically; failing that, the track on screen stands in (an edit moved the
            // chain's start): its spring restarts elsewhere for the few frames the worker takes,
            // where building here stalled the render thread for a whole spring pass, about
            // 100 ms an hour of recording.
            let same = |k: &SmoothedCursorKey| k.track == key.track && k.smoothing == key.smoothing;
            let stand_in = self
                .entries
                .iter()
                .find(|(k, _)| same(k) && serves(&k.breaks, window))
                .or_else(|| {
                    self.entries.iter().find(|(k, _)| allow_edit_stand_in && same(k) && self.installed.as_ref() == Some(k))
                });
            if let Some((k, found)) = stand_in {
                let installed = k.clone();
                let found = found.clone();
                self.set_installed(installed);
                self.awaited = Some(key);
                return found;
            }
        }
        let built = raw.smoothed_with_breaks(smoothing, breaks);
        self.entries.push((key.clone(), built.clone()));
        self.installed = Some(key);
        self.prune();
        built
    }

    /// The track a stand-in was shown for, once the worker built it.
    fn upgrade(&mut self) -> Option<CursorTrack> {
        self.awaited.as_ref()?;
        self.drain();
        let found = self.find(self.awaited.as_ref()?)?;
        self.installed = self.awaited.take();
        self.prune();
        Some(found)
    }
}

/// Rereads the active clip's cursor telemetry when its key changed (another file, or the same
/// file turned the other way) and hands it to the compositor already smoothed, so a paused
/// preview never shows one unsmoothed frame. Returns whether it reread.
#[allow(clippy::too_many_arguments)]
fn reload_cursor_if_changed(
    comp: &Compositor,
    raw_cursor: &mut Option<CursorTrack>,
    loaded_cursor_path: &mut String,
    smoothed_cursors: &mut SmoothedCursors,
    screen_path: &str,
    turned: bool,
    smoothing: f32,
    breaks: &(Vec<f32>, (f32, f32)),
) -> bool {
    let key = cursor_key(screen_path, turned);
    if key == *loaded_cursor_path {
        return false;
    }
    let cursor_path = format!("{screen_path}.cursor.json");
    smoothed_cursors.invalidate();
    *raw_cursor = CursorTrack::load(&cursor_path, 0.0, 24.0 * 3600.0)
        .ok()
        .map(|t| oriented_cursor(t, turned));
    // Journalisé ICI seulement : sinon la ligne annonce « loaded=ok » à
    // chaque changement de segment alors que rien n'a été relu, et le log
    // laisse croire à un travail qui n'a plus lieu.
    match raw_cursor {
        Some(track) => eprintln!(
            "[live] cursor: path={} turned={} loaded=ok samples={}",
            cursor_path,
            turned,
            track.sample_count(),
        ),
        None => eprintln!("[live] cursor: path={} loaded=FAIL — clear_cursor()", cursor_path),
    }
    *loaded_cursor_path = key;
    // Sans relecture, rien à reposer : un changement de taille garde le
    // curseur (`Compositor::resized`), et le relisser parcourt tout
    // l'enregistrement à chaque bascule d'un scrub.
    match raw_cursor {
        Some(track) => comp.set_cursor(smoothed_cursors.smoothed(
            track,
            loaded_cursor_path,
            smoothing,
            &breaks.0,
            breaks.1,
            false,
        )),
        None => comp.clear_cursor(),
    }
    true
}

/// Where the cursor spring restarts while clip `clip_index` plays (`Scene::cursor_breaks`).
fn cursor_breaks(scene: Option<&Scene>, clip_index: usize) -> Option<CursorBreaks> {
    scene.and_then(|s| s.cursor_breaks(clip_index))
}

/// The breaks the active clip's track is smoothed with, and its chain's source window.
fn active_breaks(breaks: &Option<CursorBreaks>) -> (Vec<f32>, (f32, f32)) {
    breaks
        .as_ref()
        .map_or((Vec::new(), (f32::NAN, f32::NAN)), |b| (b.active_set().to_vec(), b.window))
}

fn scene_for_clip(scene: &Scene, clip_index: usize) -> Scene {
    match scene.clips.get(clip_index) {
        Some(clip) => scene.for_clip_window(
            clip_index,
            clip.source_start_sec,
            clip.source_end_sec,
        ),
        None => scene.clone(),
    }
}

/// Dernière frame readback vers CPU, prête pour le napi `read_frame`.
///
/// `(gen, w, h, vec, métrage, position)` où `vec.len() == w*h*4` octets RGBA8 tightly-packed
/// (R, G, B, A en mémoire — cf. `Compositor::readback_resized`). `gen` est une génération monotone
/// (≥ 1, `0` réservé à « le consommateur n'a encore rien vu ») incrémentée à CHAQUE
/// publication, càd uniquement quand une nouvelle frame a réellement été composée (le
/// thread de rendu ne republie pas une frame identique — cf. `stepped || first`). Elle
/// est l'IDENTITÉ de la frame : le consommateur (`read_frame`) ne repaie le clone + l'IPC
/// que lorsqu'elle change. `None` = "aucune frame composée pour l'instant" (toutes les
/// lectures avant la 1re frame composée retournent `None` côté napi, jamais un buffer vide).
pub type LatestFrame = (
    u64,
    u32,
    u32,
    Vec<u8>,
    Option<crate::frame_geometry::FootageQuad>,
    FramePosition,
);

/// Où en est la vue quand elle compose une frame : le clip actif de la scène et le temps
/// source de la frame écran. Voyage avec chaque frame publiée, quel que soit le transport,
/// pour que l'app compare la position RÉELLE de la vue à sa propre tête de lecture au lieu
/// de la deviner à partir de l'horloge murale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePosition {
    /// Index du clip actif dans `scene.clips`.
    pub clip_index: u32,
    /// Source time the frame was composed at (`Player::composed_time_sec`), in seconds of the source file.
    pub source_time_sec: f64,
}

/// État partagé thread appelant → thread de rendu (commandes sans blocage).
struct Shared {
    /// Résolution cible du preview (largeur, hauteur) en pixels devices — ce que la
    /// zone canvas Electron affiche. Plus de HWND/HWND-parent : la preview est une
    /// image bitmap posée sur un `<canvas>`, la position CSS est gérée entièrement
    /// côté web. Lecture/écriture exclusive via `Mutex`.
    preview_size: Mutex<(u32, u32)>,
    inspector: Mutex<InspectorParams>,
    /// Temps source (secondes) demandé par l'app pour le clip actif (presentTime/seek), prioritaire
    /// sur la lecture libre. En SECONDES (pas un index de frame) : `Player::present_frame` fait un
    /// vrai seek keyframe (`Decoder::seek_to`, comme l'export) au lieu de compter des frames —
    /// BUG corrigé : l'ancien `set_time` convertissait en index de frame à 60fps fixe PUIS le
    /// wrappait modulo `FIXTURE_FRAMES` (360 = 6s) — un reliquat du bench fixture qui faisait
    /// boucler silencieusement tout seek au-delà de 6s sur un enregistrement réel, exactement
    /// la cause du "zoom timeline désynchronisé" observé.
    requested_frame: Mutex<Option<f64>>,
    /// Changement de sources consommé par le thread de rendu, seul propriétaire des décodeurs.
    active_clip_request: Mutex<Option<ActiveClipRequest>>,
    /// scène de l'app (contrat) ; appliquée au compositeur quand `scene_dirty`.
    scene: Mutex<Option<Scene>>,
    scene_dirty: AtomicBool,
    playing: AtomicBool,
    stop: AtomicBool,
    /// Dernière frame RGBA8 readback (taille + pixels R,G,B,A tightly-packed). Écrit
    /// par le thread de rendu après chaque `compose_frame` réussi, lu par le napi
    /// `read_frame` depuis le thread Node principal. `Mutex<Option<LatestFrame>>` —
    /// Option pour distinguer "pas de frame encore composée" (avant le 1er compose,
    /// `read_frame` retourne `Ok(None)`) d'un buffer vide (qui n'arrive jamais).
    latest_frame: Mutex<Option<LatestFrame>>,
    /// Génération de la dernière frame publiée. Tenue À PART de `latest_frame` : la
    /// livraison sans copie vide le slot en le lisant, et dériver la génération d'un slot
    /// vide la ferait repartir à 1 — donc rejouer des générations déjà peintes. Monotone,
    /// jamais remise à zéro.
    frame_gen: AtomicU64,
    /// La vue livre ses frames dans l'anneau de textures partagées (`take_shared_frame`) au
    /// lieu de les relire en RAM (`latest_frame_since`). Posé par JS ; le thread de rendu le
    /// rabat à `false` si l'anneau ne peut pas servir, et les frames repassent par la RAM.
    shared_frames: AtomicBool,
    /// Tenue des cases de l'anneau, entre le thread de rendu et le thread Node.
    slot_book: Mutex<SlotBook>,
    /// Republier la frame courante au prochain tour, même en pause : posé quand le transport
    /// change, pour que le consommateur ait une image sans attendre que quelque chose bouge.
    republish: AtomicBool,
    /// Erreur fatale du thread de rendu (device D3D11 introuvable, décodeur qui refuse
    /// le fichier…). Le thread meurt sur la première erreur ; sans ce champ, elle
    /// finissait dans un `eprintln!` que personne ne lit et l'utilisateur n'avait
    /// qu'un canvas noir — exactement le « on dirait que l'app rame » de la PR #162.
    /// `read_frame` la relaie en `Err` au prochain tour de la boucle de pull (~33 ms),
    /// donc elle remonte jusqu'à l'UI par le chemin d'erreur qui existe déjà.
    fatal: Mutex<Option<String>>,
}

/// Handle d'une vue live. `Drop` arrête le rendu.
///
/// Plus de fenêtre/OS : le handle ne porte plus de `HWND`. Toute la machinerie Win32
/// (CreateWindowEx / SetWindowPos / DestroyWindow / register_overlay_class) a été
/// retirée — la preview est désormais purement hors-fenêtre, transportable via
/// mémoire.
pub struct LiveView {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

// `LiveView` ne référence plus aucune ressource Win32 non-`Send`. `Shared` non plus
// (`Mutex`, `AtomicBool`, `Option<Vec<u8>>`). Le `JoinHandle` est `Send`/`!Sync`
// mais on n'en extrait rien côté napi. Tout ce qui vit dans le thread de rendu
// (compositor, décodeurs, staging, GPU) y reste confiné.
unsafe impl Send for LiveView {}

impl LiveView {
    /// Crée une vue offscreen : pas de HWND/UI côté thread appelant. Démarre juste
    /// le thread de rendu qui va composer chaque frame et publier le readback dans
    /// `Shared::latest_frame` pour le napi `read_frame`.
    ///
    /// `w`/`h` sont la **résolution cible du preview** (taille du `<canvas>` Electron
    /// affichant la preview, en pixels device) — anciennement c'était le rect de la
    /// fenêtre overlay ; maintenant c'est juste la taille du bitmap RGBA produit.
    /// Ajustable à chaud via `set_rect(w, h)`.
    pub fn create(
        w: u32,
        h: u32,
        screen: &str,
        webcam: &str,
        cursor_json: &str,
    ) -> Result<LiveView> {
        let shared = Arc::new(Shared {
            preview_size: Mutex::new((w.max(1), h.max(1))),
            inspector: Mutex::new(InspectorParams::default()),
            requested_frame: Mutex::new(None),
            active_clip_request: Mutex::new(None),
            scene: Mutex::new(None),
            scene_dirty: AtomicBool::new(false),
            playing: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            latest_frame: Mutex::new(None),
            frame_gen: AtomicU64::new(0),
            shared_frames: AtomicBool::new(false),
            slot_book: Mutex::new(SlotBook::default()),
            republish: AtomicBool::new(false),
            fatal: Mutex::new(None),
        });
        let sh = shared.clone();
        let (s, wc, cj) = (screen.to_string(), webcam.to_string(), cursor_json.to_string());
        let thread = std::thread::spawn(move || {
            if let Err(e) = unsafe { render_thread(sh.clone(), &s, &wc, &cj) } {
                eprintln!("[live] render thread error: {e:#}");
                if let Ok(mut fatal) = sh.fatal.lock() {
                    *fatal = Some(format!("{e:#}"));
                }
            }
        });

        Ok(LiveView { shared, thread: Some(thread) })
    }

    /// Met à jour la résolution cible du preview. Force le redimensionnement des
    /// ressources GPU de readback (`Compositor::ensure_resize_target` /
    /// `live_readback_staging`) au prochain tour du thread de rendu.
    ///
    /// Signature : `(w, h)` — l'ancienne `(x, y, w, h)` de la fenêtre overlay n'a
    /// plus de sens (la position est gérée par CSS côté Electron). `set_rect` côté
    /// napi doit s'aligner sur ce 2-param (la largeur/hauteur seule).
    pub fn set_rect(&self, w: u32, h: u32) {
        if let Ok(mut s) = self.shared.preview_size.lock() {
            *s = (w.max(1), h.max(1));
        }
    }

    /// Message de l'erreur qui a tué le thread de rendu, `None` tant qu'il tourne.
    /// Définitif : le thread ne redémarre pas.
    pub fn fatal_error(&self) -> Option<String> {
        self.shared.fatal.lock().ok().and_then(|guard| guard.clone())
    }

    /// Récupère la dernière frame readback (gen + taille + RGBA8 tightly-packed).
    /// `None` si rien n'a encore été composé (jamais écrit). **Coût : O(w·h)**
    /// (copie du `Vec<u8>` — nécessaire pour traverser la frontière thread + le
    /// FFI vers le Buffer napi). Le `Vec<u8>` retourné a `len() == w*h*4`.
    /// Préférer `latest_frame_since` sur le chemin chaud : il évite ce clone quand
    /// le consommateur possède déjà la génération courante.
    pub fn latest_frame(&self) -> Option<LatestFrame> {
        self.shared
            .latest_frame
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
    }

    /// Récupère la dernière frame UNIQUEMENT si sa génération est postérieure à
    /// `since_gen`. `None` couvre les DEUX cas où le consommateur n'a rien à peindre :
    ///   - rien n'a encore été composé (aucune frame publiée), ou
    ///   - il possède déjà la génération courante (`gen <= since_gen`).
    /// Dans ce second cas — l'essentiel du temps d'édition, preview en pause sur une
    /// frame figée — on n'exécute PAS le clone `O(w·h)` : c'est tout l'intérêt du
    /// compteur. Le consommateur passe la dernière génération qu'il a peinte (`0` au
    /// départ) ; `None` ⇒ il ne fait rien, `Some` ⇒ il peint et retient `gen`.
    pub fn latest_frame_since(&self, since_gen: u64) -> Option<LatestFrame> {
        let mut guard = self.shared.latest_frame.lock().ok()?;
        match guard.as_ref() {
            // Le buffer est EMPORTÉ, pas copié. Le thread de rendu le remplace à chaque
            // frame composée et le consommateur garde ses pixels peints sur le canvas :
            // personne ne relit jamais la même génération. Le `clone()` d'avant était un
            // memcpy `O(w·h)` — 1,5 ms à 1280×720, 3,4 ms à 1920×1080 — payé sur le THREAD
            // PRINCIPAL de Node, celui-là même qui doit rester libre pour que React peigne
            // la tête de lecture.
            //
            // Contrepartie assumée : une relecture forcée (`since_gen = 0`) après la
            // première ne retrouve rien tant qu'une nouvelle frame n'est pas composée. Sans
            // conséquence ici — le seul consommateur ne l'utilise qu'au montage, et un
            // redimensionnement provoque de toute façon une recomposition.
            Some((gen, ..)) if *gen > since_gen => guard.take(),
            _ => None,
        }
    }

    /// Livrer les frames par textures partagées plutôt que par readback. Seul le backend
    /// matériel de Windows sait le faire : ailleurs la demande est refusée et la vue continue
    /// de relire en RAM. Rend l'état obtenu.
    pub fn set_shared_frames(&self, enabled: bool) -> bool {
        let on = enabled && cfg!(windows) && Gpu::probe() == Some(Backend::Hardware);
        if self.shared.shared_frames.swap(on, Ordering::Relaxed) != on {
            if !on {
                if let Ok(mut book) = self.shared.slot_book.lock() {
                    book.clear_ready();
                }
            }
            self.shared.republish.store(true, Ordering::Relaxed);
        }
        on
    }

    /// La dernière frame posée dans l'anneau, si elle est plus récente que `since_gen`. Sa
    /// case reste tenue jusqu'à `release_shared_frame`. `None` aussi quand la vue relit en RAM.
    pub fn take_shared_frame(&self, since_gen: u64) -> Option<SharedFrame> {
        self.shared.slot_book.lock().ok()?.take(since_gen, Instant::now())
    }

    /// Chromium a relâché la frame `gen` de la case `slot` : le thread de rendu peut y réécrire.
    pub fn release_shared_frame(&self, slot: u32, gen: u64) {
        if let Ok(mut book) = self.shared.slot_book.lock() {
            book.release(slot, gen);
        }
    }

    /// Switch inspector (booléen).
    pub fn set_param_bool(&self, key: &str, value: bool) {
        if let Ok(mut p) = self.shared.inspector.lock() {
            match key {
                "webcamMirror" => p.webcam_mirror = value,
                "cursorShow" => p.cursor_show = value,
                "cursorAutoHide" => p.cursor_auto_hide = value,
                "cursorModel3d" => p.cursor_model3d = value,
                _ => {}
            }
        }
    }

    /// Slider inspector (numérique). Conventions : `shadow`/`roundness`/`webcamSize`/
    /// `cursorSize`/`cursorClickBounce` = échelle (1 = défaut) ; `padding` = 0..1 ;
    /// `backgroundBlur` = force 0..1 du flou du fond (0 = net) ;
    /// `motionBlur` = 0..1 mappé sur 1..16 taps.
    pub fn set_param_num(&self, key: &str, value: f64) {
        if let Ok(mut p) = self.shared.inspector.lock() {
            let v = value as f32;
            match key {
                "shadow" => p.shadow_scale = v.max(0.0),
                "roundness" => p.radius_scale = v.max(0.0),
                "motionBlur" => p.mblur_taps = (1.0 + value.clamp(0.0, 1.0) * 15.0).round() as u32,
                "padding" => p.padding = v.clamp(0.0, 1.0),
                "backgroundBlur" => p.bg_blur = v.clamp(0.0, 1.0),
                "webcamSize" => p.webcam_size_scale = v.max(0.05),
                "cursorSize" => p.cursor_size_scale = v.max(0.0),
                "cursorClickBounce" => p.cursor_bounce_scale = v.max(0.0),
                "cursorSmoothing" => p.cursor_smoothing = v.clamp(0.0, 1.0),
                "cursorMotionBlur" => p.cursor_motion_blur = v.clamp(0.0, 1.0),
                _ => {}
            }
        }
    }

    /// Sélection de chaîne : couleur de fond "#rrggbb" ou forme webcam.
    pub fn set_param_str(&self, key: &str, value: &str) {
        if let Ok(mut p) = self.shared.inspector.lock() {
            match key {
                "backgroundColor" => {
                    if let Some(c) = parse_hex_color(value) {
                        p.bg_color = c;
                    }
                }
                "webcamShape" => {
                    p.webcam_shape = crate::compositor::webcam_shape_code(value);
                }
                _ => {}
            }
        }
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.playing.store(playing, Ordering::Relaxed);
    }

    /// Ce que la vue est en train de faire : lecture libre (`true`) ou pause (`false`).
    /// Lu par l'export, qui met les previews en pause le temps d'encoder et doit pouvoir
    /// leur rendre CET état plutôt que d'en supposer un (voir `PausedPreviews`).
    pub fn playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    /// Installe la scène de l'app (JSON `SceneDescription`). Parsé ici (hors thread de rendu) ;
    /// appliqué au compositeur au prochain tour via le flag `scene_dirty`. JSON invalide → ignoré.
    pub fn set_scene(&self, json: &str) {
        match Scene::from_json(json) {
            Ok(scene) => {
                if let Ok(mut p) = self.shared.inspector.lock() {
                    p.cursor_show = scene.cursor.show;
                    p.cursor_auto_hide = scene.cursor.auto_hide;
                }
                if let Ok(mut s) = self.shared.scene.lock() {
                    *s = Some(scene);
                    self.shared.scene_dirty.store(true, Ordering::Relaxed);
                }
            }
            Err(e) => eprintln!("[live] set_scene: invalid JSON: {e:#}"),
        }
    }

    /// Positionne la vue sur le temps source `seconds` du clip actif — plus de conversion en
    /// index de frame ni de wrap fixture ici (voir `requested_frame`).
    pub fn set_time(&self, seconds: f64) {
        if let Ok(mut r) = self.shared.requested_frame.lock() {
            *r = Some(seconds.max(0.0));
        }
    }

    /// Programme le remplacement de la paire screen/webcam sur le thread de rendu. L'identité
    /// du clip et son playhead source voyagent avec les chemins pour rendre le switch atomique.
    pub fn set_active_clip(
        &self,
        screen_path: &str,
        webcam_path: &str,
        webcam_offset_sec: f64,
        clip_index: usize,
        source_time_sec: f64,
    ) {
        if let Ok(mut request) = self.shared.active_clip_request.lock() {
            *request = Some(ActiveClipRequest {
                screen_path: screen_path.to_string(),
                webcam_path: webcam_path.to_string(),
                webcam_offset_sec,
                clip_index,
                source_time_sec: source_time_sec.max(0.0),
            });
        }
    }
}

impl Drop for LiveView {
    fn drop(&mut self) {
        // 1. Stoper le thread (il observe `stop` en tête de boucle et sort proprement).
        self.shared.stop.store(true, Ordering::SeqCst);
        // 2. Join. À la sortie, le thread a relâché toutes ses ressources GPU (compositor,
        //    décodeurs, resize_target, staging) ; le `Shared` reste vivant tant qu'on n'a
        //    pas droppé notre `Arc` final.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // Plus rien à détruire côté Win32 — pas de HWND.
    }
}

/// A preview's transport — free-run or paused — readable AND writable without touching the
/// GPU. It is the only slice of `LiveView` an export needs: it pauses the previews to free
/// the 3D engine, then hands the transport back. A trait rather than `LiveView` itself so
/// that `PausedPreviews` can be tested with no D3D device (see this file's tests).
pub trait PreviewTransport {
    fn playing(&self) -> bool;
    fn set_playing(&self, playing: bool);
}

impl PreviewTransport for LiveView {
    fn playing(&self) -> bool {
        // Fully-qualified on purpose: inside a trait impl, `self.playing()` resolving to the
        // inherent method is a silent coincidence of method resolution, not a guarantee.
        LiveView::playing(self)
    }

    fn set_playing(&self, playing: bool) {
        LiveView::set_playing(self, playing);
    }
}

/// What every preview was doing when an export paused them — enough to give EACH ONE back the
/// state it was found in, instead of resuming them all.
///
/// That distinction is the fix for a visible bug, not a nicety. While editing, the preview is
/// PAUSED; the renderer only pushes `setPlaying` when the transport actually changes, so
/// nothing ever came along to re-pause a preview an export had resumed on its own authority.
/// It went back to free-running for its own account: its playhead left the moment the app
/// believed was on screen (the zoom then sampled at the wrong source time), and at the first
/// clip boundary it crossed, it swapped its scene over to ANOTHER clip
/// (`scene_for_clip`) — after which the zoom regions of the clip actually being displayed were
/// filtered out of the scene, and no amount of seeking brought them back (the app only pushes
/// `set_active_clip` when ITS active clip changes, and its own had not changed). Only a window
/// reload, which recreates the view, repaired it.
///
/// `K` is the caller's identity for a view (the napi registry id). Previews created AFTER the
/// pause are absent from the snapshot and are left strictly alone: their transport belongs to
/// whoever created them.
pub struct PausedPreviews<K> {
    was_playing: Vec<(K, bool)>,
}

impl<K> Default for PausedPreviews<K> {
    fn default() -> Self {
        Self { was_playing: Vec::new() }
    }
}

impl<K: Copy + PartialEq> PausedPreviews<K> {
    /// Pauses every preview and reports what each one was doing.
    pub fn pause<'a, V: PreviewTransport + 'a>(views: impl IntoIterator<Item = (K, &'a V)>) -> Self {
        let mut was_playing = Vec::new();
        for (key, view) in views {
            was_playing.push((key, view.playing()));
            view.set_playing(false);
        }
        Self { was_playing }
    }

    /// Gives every preview the snapshot knows about the state it was found in.
    pub fn restore<'a, V: PreviewTransport + 'a>(&self, views: impl IntoIterator<Item = (K, &'a V)>) {
        for (key, view) in views {
            if let Some((_, was_playing)) = self.was_playing.iter().find(|(k, _)| *k == key) {
                view.set_playing(*was_playing);
            }
        }
    }
}

/// Un préchargement en cours : quel `next_index` (dans `Scene.clips`) il prépare, et le canal
/// par lequel le thread de fond livre le résultat une fois prêt.
type PendingPrefetch = (usize, std::sync::mpsc::Receiver<Result<PrefetchedClip>>);

/// Combien de secondes avant la fin du clip actif on lance le préchargement du suivant en
/// tâche de fond. Assez large pour couvrir un `Decoder::open` typique (ouverture fichier +
/// `avformat_find_stream_info` + init D3D11VA), assez court pour ne pas garder deux paires de
/// décodeurs ouvertes plus longtemps que nécessaire.
const PREFETCH_LEAD_SEC: f64 = 0.75;

/// Durée pendant laquelle la boucle continue de recomposer après un changement en pause, le
/// temps qu'un effet asynchrone (segmentation webcam) livre son résultat. Généreuse : à
/// l'échelle d'une pause, une demi-seconde de recomposes ne coûte rien, alors qu'une fenêtre
/// trop courte laisse l'effet invisible sur une machine lente — exactement le bug d'origine.
const SETTLE_WINDOW: Duration = Duration::from_millis(500);
/// Cadence des recomposes dans cette fenêtre : celle de la segmentation (`SEGMENTATION_HZ`),
/// pas celle de la boucle — recomposer à 250 Hz n'accélérerait pas une inférence limitée à 30 Hz.
const SETTLE_STEP: Duration = Duration::from_millis(33);

/// Ouvre (ou rouvre) la fenêtre de stabilisation. Les deux appelants — changement en pause et
/// seek en pause — doivent poser la MÊME paire : un `last_settle` oublié ferait recomposer à la
/// cadence de la boucle au lieu de celle de la segmentation.
fn open_settle_window(now: Instant) -> (Option<Instant>, Instant) {
    (Some(now + SETTLE_WINDOW), now)
}

/// Faut-il recomposer alors que RIEN n'a changé ? Oui tant que la fenêtre de stabilisation
/// court et que la cadence le permet. Extrait de la boucle pour être vérifiable sans GPU.
fn should_settle(now: Instant, settle_until: Option<Instant>, last_settle: Instant) -> bool {
    settle_until.is_some_and(|deadline| now < deadline)
        && now.duration_since(last_settle) >= SETTLE_STEP
}

const HOLD_RECOMPOSE_STEP: Duration = Duration::from_micros(16_667);

fn hold_clock_sec(screen_time_sec: f64, acc: f64, clip_end_sec: Option<f64>) -> f64 {
    let t = screen_time_sec + acc;
    clip_end_sec.map_or(t, |end| t.min(end)).max(screen_time_sec)
}

/// Only when the clock moved past the last composed time: once it stops at the end of the
/// clip, the same frame should not be recomposed at 60 Hz.
fn should_recompose_hold(
    now: Instant,
    last_compose: Instant,
    clock_sec: f64,
    composed_sec: f64,
) -> bool {
    clock_sec > composed_sec && now.duration_since(last_compose) >= HOLD_RECOMPOSE_STEP
}

/// Le clip que la lecture libre enchaîne après `active`. Aucun après le dernier : le programme
/// s'arrête là, comme la tête de lecture de l'app. Reboucler sur le premier emmenait la vue
/// où l'app ne la suivait pas, et ses seeks suivants, qui ne nomment pas de clip, cherchaient
/// alors dans le fichier du premier (#997).
fn next_clip_index(scene: &Scene, active: usize) -> Option<usize> {
    (active + 1 < scene.clips.len()).then_some(active + 1)
}

/// Démarre le préchargement du clip suivant sur un thread dédié dès qu'on entre dans la
/// fenêtre `PREFETCH_LEAD_SEC` avant la fin du clip actif — pour que la bascule à la
/// frontière (`advance_to_next_scene_clip`) trouve les décodeurs déjà ouverts et positionnés
/// au lieu de payer l'E/S + le parsing FFmpeg sur le thread de rendu pile au moment de la
/// transition (la pause perceptible observée en usage réel). No-op si un préchargement est
/// déjà en cours, ou sur le dernier clip (voir `next_clip_index`).
unsafe fn maybe_start_prefetch(
    scene: &Scene,
    active_clip_index: usize,
    screen_time_sec: f64,
    gpu: &Gpu,
    prefetch: &mut Option<PendingPrefetch>,
) {
    if prefetch.is_some() {
        return;
    }
    let Some(next_index) = next_clip_index(scene, active_clip_index) else {
        return;
    };
    let Some(clip) = scene.clips.get(active_clip_index) else {
        return;
    };
    let remaining = clip.source_end_sec - screen_time_sec;
    if !(0.0..PREFETCH_LEAD_SEC).contains(&remaining) {
        return;
    }
    let next_clip = scene.clips[next_index].clone();
    // Copie légère (COM refcount, pas de nouveau device) — même motif que `Player::open`.
    let gpu_clone = Gpu {
        device: gpu.device.clone(),
        context: gpu.context.clone(),
        feature_level: gpu.feature_level,
        backend: gpu.backend,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = unsafe {
            open_and_seek_clip(
                &next_clip.screen_path,
                &next_clip.webcam_path,
                next_clip.webcam_offset_sec,
                next_clip.source_start_sec,
                &gpu_clone,
            )
        };
        // L'appelant a pu abandonner ce préchargement entre-temps (changement de clip
        // explicite, scène remplacée) — un receiver droppé fait juste échouer `send`
        // silencieusement ; les décodeurs déjà ouverts sont libérés normalement (`Drop`).
        let _ = tx.send(result);
    });
    *prefetch = Some((next_index, rx));
}

/// Bascule le `Player` + le compositeur sur le clip suivant de `scene`. No-op sur le dernier
/// clip, que rien ne suit (`next_clip_index`) : la boucle de rendu y tient la dernière image.
///
/// Partagée entre le déclenchement PROACTIF (seuil `source_end_sec` franchi) et le filet de
/// sécurité RÉACTIF de `render_thread` (le temps du décodeur a reculé — `Player::step` a
/// bouclé sur l'EOF RÉEL du fichier avant que le seuil ne soit jamais atteint : cas d'un clip
/// NON trimmé dont la dernière frame réelle a un PTS strictement inférieur au
/// `source_end_sec` déclaré, qui égale alors la durée totale du fichier — le seuil `>=` ne se
/// déclenche jamais dans ce cas, d'où le "ça boucle sur le 1er clip" observé malgré le
/// déclenchement proactif).
///
/// Si `maybe_start_prefetch` a eu le temps de préparer ce même `next_index` à l'avance, la
/// bascule est instantanée (juste un échange de champs, `Player::apply_prefetched`) ; sinon
/// on retombe sur l'ouverture synchrone habituelle (`Player::set_active_clip`) — correct dans
/// tous les cas, juste plus lent quand le préchargement n'a pas eu le temps de finir.
///
/// Returns the source time the next clip starts at when the switch happened, for the caller to
/// anchor its clock there (`anchor_acc`): the clip can start inside a still stretch.
#[allow(clippy::too_many_arguments)]
unsafe fn advance_to_next_scene_clip(
    player: &mut Player,
    comp: &Compositor,
    scene: &Scene,
    prefetch: &mut Option<PendingPrefetch>,
    active_screen_path: &mut String,
    active_webcam_path: &mut String,
    active_webcam_offset_sec: &mut f64,
    active_clip_index: &mut usize,
    raw_cursor: &mut Option<CursorTrack>,
    loaded_cursor_path: &mut String,
    smoothed_cursors: &mut SmoothedCursors,
    smoothing: f32,
    last_smoothing: &mut f32,
    last_breaks: &mut Vec<f32>,
) -> Option<f64> {
    let Some(next_index) = next_clip_index(scene, *active_clip_index) else {
        return None;
    };
    let next_clip = &scene.clips[next_index];

    // N'importe quel préchargement en cours ne concerne plus que CETTE frontière (on vient
    // de la franchir, bien ou mal ciblée) — on le consomme s'il correspond, on l'abandonne
    // sinon, dans tous les cas il ne doit pas survivre à cet appel.
    let ready = prefetch.take().and_then(|(idx, rx)| {
        if idx == next_index { rx.try_recv().ok() } else { None }
    });

    // Le curseur préchargé (voir `PrefetchedClip::cursor_track`) doit être extrait AVANT de
    // passer `prefetched` (par valeur) à `apply_prefetched`, qui ne s'occupe que des
    // décodeurs — sinon ce champ serait silencieusement perdu avec le reste de la struct.
    let prefetched_cursor = match &ready {
        Some(Ok(p)) => p.cursor_track.clone(),
        _ => None,
    };

    let applied = match ready {
        Some(Ok(prefetched)) => {
            player.apply_prefetched(prefetched);
            Ok(())
        }
        Some(Err(e)) => {
            eprintln!("[live] preloading the next clip: {e:#} — falling back to a synchronous open");
            player.set_active_clip(
                &next_clip.screen_path,
                &next_clip.webcam_path,
                next_clip.webcam_offset_sec,
                next_clip.source_start_sec,
            )
        }
        None => player.set_active_clip(
            &next_clip.screen_path,
            &next_clip.webcam_path,
            next_clip.webcam_offset_sec,
            next_clip.source_start_sec,
        ),
    };

    match applied {
        Ok(()) => {
            // Jeu de décodeurs remplacé ici aussi (franchissement pendant la lecture libre) :
            // même raison qu'au traitement d'`active_clip_request` — le cache de SRV est keyé
            // sur l'adresse de la texture, et garder des entrées d'un décodeur fermé fait
            // fuir de la VRAM puis, en cas de réutilisation d'adresse, rendre l'image du clip
            // précédent.
            comp.clear_srv_cache();
            *active_screen_path = next_clip.screen_path.clone();
            *active_webcam_path = next_clip.webcam_path.clone();
            *active_webcam_offset_sec = next_clip.webcam_offset_sec;
            *active_clip_index = next_index;
            let clip_scene = scene_for_clip(scene, *active_clip_index);
            let turned = clip_scene.screen_turned();
            comp.set_scene(Some(clip_scene));
            player.set_programme_clock(Some(scene), *active_clip_index);
            // Réutilise le curseur préchargé s'il est disponible (voir plus haut) — sinon
            // (préchargement pas encore prêt / raté) on retombe sur la lecture synchrone
            // habituelle, comme avant cette optimisation. The prefetched track is the raw
            // file: it is turned here, where the clip it belongs to is known.
            let cursor_path = format!("{}.cursor.json", active_screen_path);
            let key = cursor_key(active_screen_path, turned);
            let previous = (*loaded_cursor_path == key)
                .then(|| raw_cursor.as_ref())
                .flatten();
            let reread =
                PrefetchedCursor::for_advance(prefetched_cursor, &cursor_path, turned, previous);
            let unchanged = match (&*raw_cursor, &reread) {
                (Some(previous), Some(next)) => previous.same_telemetry(next),
                (None, None) => true,
                _ => false,
            };
            if *loaded_cursor_path != key || !unchanged {
                smoothed_cursors.invalidate();
                *raw_cursor = reread;
            } else {
                smoothed_cursors.free(reread.into_iter().collect());
            }
            *loaded_cursor_path = key;
            // Smoothed for the clip it lands on before its first frame is composed: installing
            // the raw track and correcting it on the next loop turn showed one frame elsewhere.
            let (breaks, window) = active_breaks(&cursor_breaks(Some(scene), next_index));
            match raw_cursor {
                Some(track) => comp.set_cursor(smoothed_cursors.smoothed(
                    track,
                    loaded_cursor_path,
                    smoothing,
                    &breaks,
                    window,
                    false,
                )),
                None => comp.clear_cursor(),
            }
            *last_smoothing = smoothing;
            *last_breaks = breaks;
            Some(next_clip.source_start_sec)
        }
        Err(e) => {
            eprintln!("[live] auto-advance clip: {e:#}");
            None
        }
    }
}

const PREVIEW_MIN_LONG_EDGE_PX: u32 = 640;
const PLAYBACK_SLOW_FRAME_MS: f64 = 22.0;
const PLAYBACK_FAST_FRAME_MS: f64 = 12.0;
const PLAYBACK_DOWNGRADE_STREAK: u32 = 6;
const PLAYBACK_UPGRADE_STREAK: u32 = 120;
const PLAYBACK_UPGRADE_COOLDOWN_FRAMES: u32 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackScaleTier {
    Full,
    Medium,
    Low,
}

impl PlaybackScaleTier {
    fn scale(self) -> f64 {
        match self {
            Self::Full => 1.0,
            Self::Medium => 0.75,
            Self::Low => 0.5,
        }
    }

    fn downgrade(self) -> Self {
        match self {
            Self::Full => Self::Medium,
            Self::Medium | Self::Low => Self::Low,
        }
    }

    fn upgrade(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium | Self::Full => Self::Full,
        }
    }
}

/// Dynamically degrades preview render resolution (`1.0 -> 0.75 -> 0.5`) during playback
/// when measured frame time or dropped frames exceed budget, and recovers after sustained
/// headroom. Paused and seek frames bypass this and always render at `1.0`.
#[derive(Debug)]
struct PlaybackScaleController {
    tier: PlaybackScaleTier,
    slow_streak: u32,
    fast_streak: u32,
    upgrade_cooldown: u32,
}

impl PlaybackScaleController {
    fn new() -> Self {
        Self {
            tier: PlaybackScaleTier::Full,
            slow_streak: 0,
            fast_streak: 0,
            upgrade_cooldown: 0,
        }
    }

    fn scale(&self) -> f64 {
        self.tier.scale()
    }

    fn reset(&mut self) {
        self.tier = PlaybackScaleTier::Full;
        self.slow_streak = 0;
        self.fast_streak = 0;
        self.upgrade_cooldown = 0;
    }

    /// Records a composed+published playback frame. Returns `Some((prev, next))` when tier changes.
    fn record_playback_frame(
        &mut self,
        frame_ms: f64,
        dropped_frames: u32,
    ) -> Option<(PlaybackScaleTier, PlaybackScaleTier)> {
        if dropped_frames > 0 || frame_ms >= PLAYBACK_SLOW_FRAME_MS {
            self.fast_streak = 0;
            let weight = 1 + dropped_frames.min(3);
            self.slow_streak = self.slow_streak.saturating_add(weight);
            if self.slow_streak >= PLAYBACK_DOWNGRADE_STREAK {
                let next = self.tier.downgrade();
                self.slow_streak = 0;
                if next != self.tier {
                    let prev = self.tier;
                    self.tier = next;
                    self.upgrade_cooldown = PLAYBACK_UPGRADE_COOLDOWN_FRAMES;
                    return Some((prev, next));
                }
            }
            return None;
        }

        self.slow_streak = 0;
        if self.tier == PlaybackScaleTier::Full {
            return None;
        }
        if self.upgrade_cooldown > 0 {
            self.upgrade_cooldown -= 1;
            return None;
        }
        if frame_ms <= PLAYBACK_FAST_FRAME_MS {
            self.fast_streak = self.fast_streak.saturating_add(1);
            if self.fast_streak >= PLAYBACK_UPGRADE_STREAK {
                let prev = self.tier;
                let next = self.tier.upgrade();
                self.tier = next;
                self.fast_streak = 0;
                return Some((prev, next));
            }
        } else {
            self.fast_streak = 0;
        }
        None
    }
}

/// Taille à laquelle la preview doit rastériser : la **géométrie de sortie** (donc
/// le ratio réel de l'export — la preview doit montrer ce qui sera rendu), ramenée
/// à ce que le canvas affiche réellement.
///
/// Deux bornes, pour deux raisons distinctes :
///   - jamais plus grand que le **panneau** : les pixels en trop seraient réduits
///     dans la foulée par `readback_resized`, c'est du coût pur (sur un projet 4K
///     ce serait 8 Mpx rastérisés pour un canvas qui en affiche moins d'un) ;
///   - jamais plus grand que la **sortie** : au-delà, la preview serait plus
///     détaillée que l'export, donc mensongère.
///
/// During playback, `playback_scale` (`0.75` or `0.5`) can scale down the render size while
/// keeping the longer edge at least `640 px` (or unscaled if already `<= 640 px`).
///
/// Sans scène, on ne connaît pas encore le ratio : on prend la taille du panneau
/// telle quelle (aucune composition n'a lieu tant que la scène n'est pas posée).
fn preview_render_size(
    scene: Option<&Scene>,
    pw: u32,
    ph: u32,
    playback_scale: f64,
) -> (u32, u32) {
    let (pw, ph) = (pw.max(2), ph.max(2));
    let Some(scene) = scene else {
        return (pw, ph);
    };
    let (ow, oh) = (scene.output.width.max(1) as f64, scene.output.height.max(1) as f64);
    // "contain" : le plus grand cadre au ratio de sortie qui tienne dans le panneau.
    let fit_scale = (pw as f64 / ow).min(ph as f64 / oh).min(1.0);
    // Arrondi via la MÊME règle que `new_sized` : la boucle de rendu compare cette
    // taille à `comp.render_size()` (qui renvoie la valeur arrondie) pour décider de
    // reconstruire. Sans ce passage par `normalize_render_size`, une cible impaire
    // ne serait jamais égalée → reconstruction du compositeur à chaque frame.
    let (base_w, base_h) = Compositor::normalize_render_size(
        (ow * fit_scale).round() as u32,
        (oh * fit_scale).round() as u32,
    );
    if !playback_scale.is_finite() || playback_scale >= 1.0 {
        return (base_w, base_h);
    }
    let base_long = base_w.max(base_h) as f64;
    let min_long = (PREVIEW_MIN_LONG_EDGE_PX as f64).min(base_long);
    let clamped_scale = playback_scale.max(min_long / base_long).min(1.0);
    let (sw, sh) = Compositor::normalize_render_size(
        (ow * fit_scale * clamped_scale).round() as u32,
        (oh * fit_scale * clamped_scale).round() as u32,
    );
    (sw.min(base_w), sh.min(base_h))
}

/// Boucle de rendu (thread dédié) : décode → compose → resize → readback → publie
/// dans `Shared::latest_frame`.
unsafe fn render_thread(
    shared: Arc<Shared>,
    screen: &str,
    webcam: &str,
    cursor_json: &str,
) -> Result<()> {
    // Chemin de PRODUCTION : matériel si possible, backend CPU sinon (voir `create_auto`).
    let gpu = Gpu::create_auto(false)?;
    let mut comp = Compositor::new(&gpu)?;
    // La preview ne bloque jamais sur la compilation d'un effet shader : elle le saute le temps
    // qu'il compile (voir `shader_fx_landed` plus bas). L'export, lui, attend.
    comp.set_shader_fx_blocking(false);
    // Vue live = le VRAI enregistrement, pas la fenêtre fixture (100s@6s, taillée pour l'ancien
    // fixture POC). On charge toute la piste depuis t=0 ; 24h couvre large toute recording réelle.
    // Gardée à part (raw_cursor) pour pouvoir régénérer une variante lissée sans relire le
    // fichier à chaque changement du slider "smoothing" (voir la boucle plus bas).
    let mut raw_cursor = CursorTrack::load(cursor_json, 0.0, 24.0 * 3600.0).ok();
    /// Chemin de la télémétrie curseur actuellement chargée dans `raw_cursor` — évite de
    /// relire le même fichier à chaque changement de segment (voir plus bas). Compared with
    /// `cursor_key`: no scene has arrived yet, so this first track is upright.
    let mut loaded_cursor_path = cursor_json.to_string();
    if let Some(track) = &raw_cursor {
        comp.set_cursor(track.smoothed(0.0));
    }
    let mut player = Player::open(screen, webcam, &gpu)?;
    let mut active_screen_path = screen.to_string();
    let mut active_webcam_path = webcam.to_string();
    let mut active_webcam_offset_sec = 0.0f64;
    let mut active_clip_index = 0usize;
    // Copie de la Scene complète (tous les clips), tenue à jour à chaque push de l'app —
    // permet à la boucle de lecture libre de connaître la fenêtre source
    // [source_start_sec, source_end_sec) du clip actif et d'enchaîner elle-même sur le
    // clip suivant (voir plus bas), sans dépendre d'un aller-retour JS par frontière de
    // clip : la timeline est un niveau d'abstraction AU-DESSUS des clips, elle se lit
    // dans son entièreté et l'utilisateur ne doit jamais remarquer la frontière.
    let mut full_scene: Option<Scene> = None;
    // Préchargement du clip suivant en cours (voir `maybe_start_prefetch`) — `None` la
    // plupart du temps, `Some` seulement dans la fenêtre `PREFETCH_LEAD_SEC` avant une
    // frontière de clip. Invalidé (mis à `None`) dès que le contexte qui l'a déclenché
    // devient obsolète (nouvelle scène, changement de clip explicite) pour ne jamais risquer
    // d'appliquer les décodeurs d'un préchargement qui ne correspond plus à la situation.
    let mut prefetch: Option<PendingPrefetch> = None;
    // Pool de décodeurs INACTIFS gardés ouverts entre franchissements de clip (scrub). Vidé
    // quand le thread de rendu meurt (vue détruite / document rechargé). Voir `swap_clip_pooled`
    // et `DECODER_POOL_CAP` — c'est le remède au ~120 ms/franchissement mesuré.
    let mut decoder_pool: Vec<PooledClip> = Vec::new();

    // config de base = C8 (tous effets) ; le fond flouté est piloté par le param live.
    let mut cfg = config::all().pop().expect("at least one config");
    // Migration D3D : le layout et le zoom viennent de l'app (contrat de scène), pas du planning
    // fixture. On désactive l'animation de layout A↔B et le zoom codés en dur de `timeline()` —
    // sinon la preview d'un vrai enregistrement joue la « scène fixture » (le bug d'animation vu).
    // Layout statique (PiP) par défaut ; les zoom regions / presets seront rebranchés via la scène.
    cfg.zoom = false;
    cfg.layout_anim = false;

    let mut last = Instant::now();
    let mut acc = 0.0f64;
    let mut last_play_compose = Instant::now();
    let mut first = true;
    let mut last_preview_size: (u32, u32) = (0, 0);
    let mut last_base_size: (u32, u32) = (0, 0);
    let mut scale_ctrl = PlaybackScaleController::new();
    let mut pending_seek: Option<f64> = None;
    let mut last_ip: Option<InspectorParams> = None;
    let mut last_smoothing: f32 = -1.0; // force la 1re application (0.0 est une valeur valide)
    // The breaks the current track was smoothed with (`cursor_breaks`).
    let mut last_breaks: Vec<f32> = Vec::new();
    let mut cursor_clip = None;
    let mut cursor_window = (0.0, 0.0);
    let mut cursor_priority: Vec<Vec<f32>> = Vec::new();
    let mut smoothed_cursors = SmoothedCursors::default();
    // Fenêtre de stabilisation après un changement EN PAUSE. Un seul recompose ne suffit pas
    // quand l'effet demandé est asynchrone : la segmentation webcam (détourage / flou / fond
    // personnalisé) démarre son worker au 1er compose, ne SOUMET la frame qu'au 2e et ne
    // téléverse le masque qu'au 3e — d'où l'effet qui n'apparaissait qu'au scrub suivant, le
    // scrub étant la seule chose qui recomposait encore.
    // ponytail: fenêtre fixe plutôt qu'un vrai signal « masque en attente » exposé par les
    // trois compositeurs ; à remplacer si une machine met plus que ça à inférer.
    let mut settle_until: Option<Instant> = None;
    let mut last_settle = Instant::now();
    // La vue live est TOUJOURS pilotée par la scène de l'app. Tant qu'aucune scène n'a été
    // appliquée, on refuse de jouer le layout fixture (POC) : un fallback fixture ne ferait que
    // MASQUER un scene-push cassé. On attend la scène avant de produire le 1er frame.
    let mut scene_applied = false;
    // Textures partagées de la preview, créées au premier besoin (voir `publish_shared`).
    let mut ring = Ring::default();
    // Une frame composée qui n'a trouvé aucune case libre dans l'anneau : le RT la garde, elle
    // repart dès qu'une case se libère. Sans ça, une frame composée en pause (seek, réglage)
    // restait invisible jusqu'au changement suivant — en lecture, la suivante la remplace.
    let mut publish_pending = false;

    while !shared.stop.load(Ordering::SeqCst) {
        // This thread lives as long as the view: drain what each frame autoreleases (#1693).
        // SAFETY: a local guard dropped at the end of this scope, so pools pop in LIFO order.
        let _pool = unsafe { crate::autorelease::FramePool::new() };
        // Le transport vient de changer : le consommateur doit recevoir la frame courante
        // sans attendre qu'une autre soit composée (en pause, il n'y en aurait pas).
        if shared.republish.swap(false, Ordering::Relaxed) {
            first = true;
        }
        // params inspector : booléens/taps → cfg ; valeurs continues → live_params
        let ip = *shared.inspector.lock().unwrap();
        let mut clip_changed = false;
        let clip_request = shared.active_clip_request.lock().unwrap().take();
        if let Some(request) = clip_request {
            // Un changement de clip explicite depuis l'app rend obsolète tout préchargement
            // en cours (il visait la suite du clip qu'on est en train de quitter maintenant
            // autrement) — sans ça, `advance_to_next_scene_clip` pourrait plus tard appliquer
            // des décodeurs qui ne correspondent plus au contexte réel.
            prefetch = None;
            // Mêmes fichiers que ceux déjà ouverts → seule la fenêtre temporelle change
            // (segments d'un même clip séparés par un trim). On repositionne au lieu de
            // rouvrir : voir `Player::seek_active` pour ce que ça évite.
            let same_media = request.screen_path == active_screen_path
                && request.webcam_path == active_webcam_path
                && (request.webcam_offset_sec - active_webcam_offset_sec).abs() < 1e-9;
            // Le repositionnement n'est tenté que sur médias identiques, et son échec n'est
            // JAMAIS fatal : on retombe sur l'ouverture complète, chemin connu comme sûr.
            // L'optimisation ne s'applique donc que là où elle fonctionne démontrablement.
            let repositioned = same_media && matches!(player.seek_active(request.source_time_sec), Ok(true));
            let switch_result = if repositioned {
                Ok(())
            } else {
                // Cross-média : passe par le pool de décodeurs — réutilise une paire déjà
                // ouverte si possible (reseek au lieu de rouvrir) et met en pool celle qu'on
                // quitte, au lieu du couple ouvrir-puis-fermer. Voir `swap_clip_pooled` et la
                // mesure de ~120 ms/franchissement qui l'a motivé.
                swap_clip_pooled(
                    &mut player,
                    &mut decoder_pool,
                    &request,
                    &active_screen_path,
                    &active_webcam_path,
                    active_webcam_offset_sec,
                )
            };
            match switch_result {
                Ok(()) => {
                    // The app's re-anchor names the playhead: the clock restarts there, and a
                    // paused recompose (the `clip_changed` branch below) composes there.
                    acc = player.anchor_at(request.source_time_sec);
                    // Condition sur `repositioned`, pas sur `same_media` : un repositionnement
                    // qui a échoué est retombé sur l'ouverture complète, donc des décodeurs
                    // ONT été fermés et le cache doit être vidé malgré des médias identiques.
                    if !repositioned {
                        // Les anciens décodeurs viennent d'être fermés : leurs textures ne
                        // doivent plus figurer dans le cache de SRV, qui est keyé sur
                        // l'ADRESSE de la texture. Sans ce vidage, deux défauts se cumulent —
                        // le cache grandit sans borne et retient les textures via les SRV
                        // clonés ; et un décodeur neuf peut allouer à une adresse déjà vue,
                        // donner une collision de clé, et faire rendre l'image du clip
                        // PRÉCÉDENT. `clear_srv_cache` existait pour ça et n'avait aucun
                        // appelant.
                        comp.clear_srv_cache();
                    }
                    active_screen_path = request.screen_path;
                    active_webcam_path = request.webcam_path;
                    active_webcam_offset_sec = request.webcam_offset_sec;
                    let scene = shared.scene.lock().unwrap().clone();
                    full_scene = scene.clone();
                    let mut turned = false;
                    if let Some(base_scene) = scene {
                        if let Some(index) = resolve_scene_clip_index(
                            &base_scene,
                            request.clip_index,
                            &active_screen_path,
                            &active_webcam_path,
                            active_webcam_offset_sec,
                        ) {
                            active_clip_index = index;
                        } else {
                            eprintln!(
                                "[live] set_active_clip: sources missing from the scene (screen=\"{}\", webcam=\"{}\")",
                                active_screen_path, active_webcam_path
                            );
                        }
                        let clip_scene = scene_for_clip(&base_scene, active_clip_index);
                        turned = clip_scene.screen_turned();
                        comp.set_scene(Some(clip_scene));
                        scene_applied = true;
                    }
                    // Relire la télémétrie curseur seulement si le FICHIER change. Elle était
                    // rechargée — ouverture disque + parse JSON — à chaque demande de clip, y
                    // compris quand seul le segment changeait, où le chemin est par
                    // construction identique. Mesuré : 66 bascules sur un scrub de deux clips,
                    // donc 66 relectures du même fichier.
                    // The key also carries the clip's turn: the same file turned is another track.
                    let breaks = active_breaks(&cursor_breaks(full_scene.as_ref(), active_clip_index));
                    if reload_cursor_if_changed(
                        &comp,
                        &mut raw_cursor,
                        &mut loaded_cursor_path,
                        &mut smoothed_cursors,
                        &active_screen_path,
                        turned,
                        ip.cursor_smoothing,
                        &breaks,
                    ) {
                        last_smoothing = ip.cursor_smoothing;
                        last_breaks = breaks.0;
                    }
                    clip_changed = true;
                    // Drop any seek staged before the clip switch so the old clip's playhead
                    // is not applied to the newly opened clip.
                    pending_seek = None;
                }
                Err(e) => eprintln!("[live] set_active_clip: {e:#}"),
            }
        }
        cfg.bg_blur = ip.bg_blur;
        cfg.mblur_n = ip.mblur_taps;
        cfg.cursor = ip.cursor_show;
        // A clip with no camera must not draw the PiP box — the decoder behind it is the
        // screen video, so drawing it duplicates the recording into its own corner. The
        // paths alone cannot answer that: a declared camera whose file will not open (the
        // 0-byte MP4 an unfinalized capture leaves behind) keeps a perfectly plausible
        // path, and the decoder behind its box is the screen fallback just the same. So
        // ask the player what it actually opened.
        let has_real_webcam = should_draw_webcam(
            &active_webcam_path,
            &active_screen_path,
            player.webcam_decoder_is_real(),
        );
        comp.set_live_params(LiveParams {
            bg_color: ip.bg_color,
            shadow_scale: ip.shadow_scale,
            radius_scale: ip.radius_scale,
            padding: ip.padding,
            webcam_size_scale: ip.webcam_size_scale,
            webcam_mirror: ip.webcam_mirror,
            webcam_shape: ip.webcam_shape,
            cursor_size_scale: ip.cursor_size_scale,
            cursor_bounce_scale: ip.cursor_bounce_scale,
            cursor_motion_blur: ip.cursor_motion_blur,
            cursor_model3d: ip.cursor_model3d,
            cursor_auto_hide: ip.cursor_auto_hide,
            has_webcam: has_real_webcam,
        });
        // un changement de param doit se voir même en pause (édition live des sliders) :
        // on recompose la frame courante dans la branche pause ci-dessous.
        let ip_changed = last_ip != Some(ip);
        last_ip = Some(ip);

        // scène de l'app : appliquée au compositeur quand elle change (dirty).
        let scene_changed = shared.scene_dirty.swap(false, Ordering::Relaxed);
        if scene_changed {
            // La nouvelle scène peut avoir réordonné/modifié les clips — tout index visé par
            // un préchargement en cours n'est plus fiable.
            prefetch = None;
            let scene = shared.scene.lock().unwrap().clone();
            full_scene = scene.clone();
            let scene = scene.map(|base_scene| {
                scene_applied = true;
                if let Some(index) = resolve_scene_clip_index(
                    &base_scene,
                    active_clip_index,
                    &active_screen_path,
                    &active_webcam_path,
                    active_webcam_offset_sec,
                ) {
                    active_clip_index = index;
                }
                scene_for_clip(&base_scene, active_clip_index)
            });
            // Turning the active clip changes no file, only the scene: its track is reread
            // here, mirrored the new way.
            let turned = scene.as_ref().is_some_and(Scene::screen_turned);
            comp.set_scene(scene);
            let breaks = active_breaks(&cursor_breaks(full_scene.as_ref(), active_clip_index));
            if reload_cursor_if_changed(
                &comp,
                &mut raw_cursor,
                &mut loaded_cursor_path,
                &mut smoothed_cursors,
                &active_screen_path,
                turned,
                ip.cursor_smoothing,
                &breaks,
            ) {
                last_smoothing = ip.cursor_smoothing;
                last_breaks = breaks.0;
            }
        }
        // Lissage ressort-amortisseur : re-génère la piste (240 Hz) uniquement quand la valeur
        // change (pas à chaque frame — le resample+ressort parcourt tout l'enregistrement).
        // The clip breaks reshape it the same way, when the scene changes them: read here, after
        // the scene update above, so the frame composed below already uses the new ones.
        // Prebuild the active variant and look ahead one clip on the same oriented source.
        let mut cursor_landed = false;
        if scene_changed {
            cursor_clip = None;
        }
        if let Some(raw) = &raw_cursor {
            if cursor_clip != Some(active_clip_index) {
                cursor_clip = Some(active_clip_index);
                let all = cursor_breaks(full_scene.as_ref(), active_clip_index);
                let (breaks, window) = active_breaks(&all);
                cursor_window = window;
                cursor_priority.clear();
                cursor_priority.push(breaks);
                let next_index = active_clip_index + 1;
                if let Some(scene) = &full_scene {
                    let rotation = |i| scene.rotation_by_clip.get(i) == Some(&180);
                    if scene.clips.get(next_index).is_some_and(|next| {
                        next.screen_path == active_screen_path
                            && rotation(next_index) == rotation(active_clip_index)
                    }) {
                        if let Some(next) = scene.cursor_breaks(next_index) {
                            if next.active_set() != cursor_priority[0] {
                                cursor_priority.push(next.active_set().to_vec());
                            }
                        }
                    }
                }
            }
            smoothed_cursors.prebuild(raw, &loaded_cursor_path, ip.cursor_smoothing, &cursor_priority);
            let breaks = &cursor_priority[0];
            if ip.cursor_smoothing != last_smoothing || *breaks != last_breaks {
                comp.set_cursor(smoothed_cursors.smoothed(
                    raw,
                    &loaded_cursor_path,
                    ip.cursor_smoothing,
                    breaks,
                    cursor_window,
                    !clip_changed,
                ));
                last_smoothing = ip.cursor_smoothing;
                last_breaks.clone_from(breaks);
            } else if let Some(track) = smoothed_cursors.upgrade() {
                // The stand-in may have restarted its spring elsewhere: a paused frame is
                // composed again with the track it stood in for.
                comp.set_cursor(track);
                cursor_landed = true;
            }
        }
        // Le temps programme dépend du clip actif ET de la scène entière (durées des clips
        // précédents) : à recalculer dès que l'un des deux change.
        if clip_changed || scene_changed {
            player.set_programme_clock(full_scene.as_ref(), active_clip_index);
        }

        // résolution cible du preview (le canvas Electron) → force le recadrage des
        // ressources GPU si elle change. BUG évité : sans ce suivi, redimensionner le
        // panneau preview PENDANT une pause ne redéclenchait ni recompose ni readback
        // (aucune des autres conditions de la branche pause ne couvrait "juste la
        // résolution a changé") — le canvas restait figé à l'ancienne taille jusqu'à la
        // reprise de lecture ou un autre changement de param/scène.
        let (pw, ph) = *shared.preview_size.lock().unwrap();
        let resized = (pw, ph) != last_preview_size;
        last_preview_size = (pw, ph);

        // Le compositeur rastérise à la géométrie de SORTIE (ramenée à la taille du
        // canvas) et non plus dans un canvas 16:9 figé. Cette géométrie change quand
        // l'utilisateur change de ratio, redimensionne le panneau, ou bouge le padding
        // d'un format Auto, dont la forme suit chaque cran. Seules les cibles du
        // compositeur sont alors réallouées (`Compositor::resized`) : scène, params,
        // curseur et segmentation webcam restent posés, donc rien à réappliquer.
        if pending_seek.is_none() {
            pending_seek = shared.requested_frame.lock().unwrap().take();
        }
        let is_playing_step = shared.playing.load(Ordering::Relaxed) && pending_seek.is_none();
        let base_want = preview_render_size(full_scene.as_ref(), pw, ph, 1.0);
        if base_want != last_base_size {
            last_base_size = base_want;
            scale_ctrl.reset();
        }
        let active_scale = if is_playing_step { scale_ctrl.scale() } else { 1.0 };
        let want = preview_render_size(full_scene.as_ref(), pw, ph, active_scale);
        if want != comp.render_size() {
            comp = comp.resized(want.0, want.1)?;
            if scene_applied {
                let _ = player.recompose(&comp, &cfg);
            }
            first = true;
            continue;
        }

        // Pas encore de scène → on ne compose RIEN (pas de fixture masquante). On attend
        // la scène. Un scene-push cassé reste ainsi visible (preview silencieuse — le
        // canvas reste sur sa frame précédente côté JS, ce qui est mieux qu'un fallback
        // masquant).
        if !scene_applied {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }

        // Un effet shader vient de finir de compiler : la frame en pause doit le montrer.
        let fx_landed = comp.shader_fx_landed();

        // avance : seek app-piloté (presentTime) prioritaire, sinon lecture libre (60 fps)
        let requested = pending_seek.take();
        let now = Instant::now();
        let dt = (now - last).as_secs_f64().min(0.1);
        last = now;
        let frame_work_start = now;
        let mut stepped = false;
        let mut playing_step_tick = false;
        let mut dropped_frames = 0u32;
        if let Some(target) = requested {
            if player.present_frame(&comp, &cfg, target)? {
                stepped = true;
                // Un seek en pause compose UNE fois, exactement comme un changement de param :
                // la frame webcam a changé, donc son masque aussi, et il arrivera deux composes
                // plus tard. Sans cette fenêtre, le masque de la position PRÉCÉDENTE reste
                // affiché jusqu'à ce qu'une autre action provoque un compose.
                (settle_until, last_settle) = open_settle_window(now);
            }
            // Resynchronise l'accumulateur de lecture libre après un seek : l'horloge repart du
            // temps demandé, pas du pts de la frame tenue (`anchor_acc`).
            acc = anchor_acc(target, player.screen_time_sec());
        } else if shared.playing.load(Ordering::Relaxed) {
            // BUG corrigé : la lecture libre décodait auparavant exactement 1 frame RÉELLE par
            // tranche de 1/60s de temps réel écoulé, quelle que soit la densité effective de
            // frames de la source. ScreenCaptureKit (et les captures équivalentes) ne livre une
            // frame que quand l'écran change : un enregistrement avec de longs plans fixes peut
            // ne contenir que quelques centaines de frames RÉELLES sur toute sa durée. Consommer
            // 1 frame/tick épuisait alors le flux bien avant que le temps réel écoulé n'atteigne
            // la durée de l'enregistrement — `step()` retombait sur l'EOF et rebouclait sur
            // `seek_to(0.0)`, d'où la preview qui semblait « accélérer puis sauter au début » en
            // boucle (cf. doc de `step()` pour le détail).
            //
            // Le correctif : `acc` (mis à l'échelle par la speed region active, cf. mod 3 plus
            // bas pour le fps-mismatch webcam/écran) n'est plus consommé par tranches fixes de
            // 1/60s — c'est une CIBLE de temps source (`target = temps courant + acc`) que
            // `step()` n'atteint qu'en adoptant une frame dont le pts est réellement dû (hold
            // sinon). `acc` n'est décrémenté que du temps source RÉELLEMENT consommé par chaque
            // frame adoptée, jamais d'un pas fixe — donc les plans fixes ne consomment aucune
            // frame et n'avancent le décodeur que quand une frame due existe vraiment.
            // Speed at the clock (`pts + acc`), not at the pts: a held frame's pts stands still,
            // and a speed region starting during the hold would otherwise apply only once the
            // next screen frame arrives.
            let speed = full_scene
                .as_ref()
                .map(|scene| {
                    speed_at(&scene.speed_regions, active_clip_index, player.screen_time_sec() + acc)
                })
                .unwrap_or(1.0);
            acc += dt * speed;
            let mut n = 0;
            // Cap sur le nombre de frames RÉELLEMENT adoptées par tick (pas sur le nombre de
            // ticks) : à vitesse élevée sur du contenu dense, plus de frames doivent être
            // décodées par tick réel pour ne pas prendre du retard sur l'accumulateur.
            let max_steps = ((3.0 * speed.max(1.0)).ceil() as i32).min(64);
            loop {
                // Timeline = niveau d'abstraction AU-DESSUS des clips : dès que le décodeur
                // écran atteint la fin de fenêtre du clip actif, on enchaîne nous-mêmes sur
                // le clip suivant (après le dernier, on tient sa dernière image) — sans
                // dépendre d'un `active_clip_request` poussé par le JS en réaction au
                // franchissement. Ce round-trip arrivait toujours trop tard : le décodeur
                // avait déjà dépassé la fin de la fenêtre, voire atteint l'EOF brut du
                // fichier et rebouclé sur lui-même — d'où le "retour au 1er clip" observé.
                if let Some(scene) = &full_scene {
                    // Approche de la frontière : lance (ou laisse tourner) le préchargement
                    // du clip suivant en tâche de fond, pour que la bascule ci-dessous soit
                    // instantanée plutôt que de payer un `Decoder::open` synchrone pile au
                    // moment de la transition — la pause perceptible observée en usage réel.
                    maybe_start_prefetch(
                        scene,
                        active_clip_index,
                        player.screen_time_sec(),
                        &gpu,
                        &mut prefetch,
                    );
                    if let Some(clip) = scene.clips.get(active_clip_index) {
                        // Fin du programme : la vue s'y arrête comme la tête de lecture de l'app,
                        // au lieu de reboucler sur un clip où l'app ne la suit pas (#997).
                        if next_clip_index(scene, active_clip_index).is_none()
                            && player.reached_end(clip.source_end_sec, player.screen_time_sec() + acc)?
                        {
                            // The last frame is held until the clock reaches the clip's end,
                            // so a still ending keeps its cursor and zooms moving. The clock
                            // stops there.
                            acc = acc.min(clip.source_end_sec - player.screen_time_sec()).max(0.0);
                            break;
                        }
                        if player.screen_time_sec() >= clip.source_end_sec {
                            if let Some(start) = advance_to_next_scene_clip(
                                &mut player,
                                &comp,
                                scene,
                                &mut prefetch,
                                &mut active_screen_path,
                                &mut active_webcam_path,
                                &mut active_webcam_offset_sec,
                                &mut active_clip_index,
                                &mut raw_cursor,
                                &mut loaded_cursor_path,
                                &mut smoothed_cursors,
                                ip.cursor_smoothing,
                                &mut last_smoothing,
                                &mut last_breaks,
                            ) {
                                acc = anchor_acc(start, player.screen_time_sec());
                            }
                        }
                    }
                }
                let screen_time_before_step = full_scene.as_ref().map(|_| player.screen_time_sec());
                let before = player.screen_time_sec();
                let target = before + acc;
                let committed = player.step(&comp, &cfg, target)?;
                // Filet de sécurité : un clip NON trimmé (source_end_sec == durée totale du
                // fichier) peut ne jamais franchir le seuil ci-dessus si la dernière frame
                // réelle a un PTS strictement inférieur à `source_end_sec` déclaré — `step()`
                // finit alors par boucler tout seul sur l'EOF réel (temps qui recule
                // brutalement). On détecte ce recul et on corrige immédiatement en enchaînant
                // sur le clip suivant, plutôt que de rester bloqué sur le 1er clip.
                let mut crossed_anchor = None;
                if let (Some(scene), Some(t_before)) = (&full_scene, screen_time_before_step) {
                    if player.screen_time_sec() < t_before {
                        crossed_anchor = advance_to_next_scene_clip(
                            &mut player,
                            &comp,
                            scene,
                            &mut prefetch,
                            &mut active_screen_path,
                            &mut active_webcam_path,
                            &mut active_webcam_offset_sec,
                            &mut active_clip_index,
                            &mut raw_cursor,
                            &mut loaded_cursor_path,
                            &mut smoothed_cursors,
                            ip.cursor_smoothing,
                            &mut last_smoothing,
                            &mut last_breaks,
                        )
                        .map(|start| anchor_acc(start, player.screen_time_sec()));
                    }
                }
                if let Some(anchored) = crossed_anchor {
                    acc = anchored;
                }
                if !committed {
                    // Rien n'est dû pour l'instant (hold) : `acc` reste tel quel — il continue
                    // de s'accumuler aux ticks suivants jusqu'à ce qu'une vraie frame arrive.
                    break;
                }
                stepped = true;
                let after = player.screen_time_sec();
                // A switch just anchored the clock on the new clip: nothing of the old one to consume.
                acc = crossed_anchor.unwrap_or_else(|| consume_acc(acc, before, after));
                n += 1;
                if n >= max_steps {
                    // Rattrapage plafonné : le contenu dû est plus dense que ce qu'on peut décoder
                    // en un tick réel. On laisse tomber le reliquat plutôt que de creuser une
                    // dette qui s'accumulerait indéfiniment d'un tick à l'autre.
                    acc = 0.0;
                    dropped_frames = dropped_frames.max(1);
                    break;
                }
            }
            playing_step_tick = true;
            dropped_frames = dropped_frames.max((n as u32).saturating_sub(1));
            if !stepped {
                let clip_end_sec = full_scene
                    .as_ref()
                    .and_then(|scene| scene.clips.get(active_clip_index))
                    .map(|clip| clip.source_end_sec);
                let clock_sec = hold_clock_sec(player.screen_time_sec(), acc, clip_end_sec);
                if should_recompose_hold(now, last_play_compose, clock_sec, player.composed_time_sec())
                {
                    if let Ok(true) = player.hold_at(&comp, &cfg, clock_sec) {
                        stepped = true;
                    }
                }
            }
            if stepped {
                last_play_compose = now;
            }
        } else if first
            || ip_changed
            || scene_changed
            || clip_changed
            || resized
            || fx_landed
            || cursor_landed
        {
            // pause : recompose la frame courante (param / scène / clip / résolution changés).
            (settle_until, last_settle) = open_settle_window(now);
            let _ = player.recompose(&comp, &cfg);
            stepped = true;
        } else if should_settle(now, settle_until, last_settle) {
            // Rien n'a changé, mais un masque de segmentation peut encore être en vol : on
            // recompose à la cadence de la segmentation (pas à celle de la boucle) jusqu'à ce
            // que la fenêtre expire.
            last_settle = now;
            let _ = player.recompose(&comp, &cfg);
            stepped = true;
        }

        if stepped || first || publish_pending {
            if pw > 0 && ph > 0 {
                let position = FramePosition {
                    clip_index: active_clip_index as u32,
                    source_time_sec: player.composed_time_sec(),
                };
                let published = match publish_shared(&shared, &gpu, &comp, &mut ring, position) {
                    SharedPublish::Published => {
                        first = false;
                        publish_pending = false;
                        true
                    }
                    // Chromium tient toutes les cases : la frame attend dans le RT, et la boucle
                    // ne tourne pas à vide le temps qu'il en relâche une.
                    SharedPublish::NoFreeSlot => {
                        publish_pending = true;
                        std::thread::sleep(Duration::from_millis(2));
                        false
                    }
                    // Step complet : `compose_frame` (déjà appelé par `step`/`present_frame`/
                    // `recompose`) a rastérisé le RT à la géométrie de sortie ramenée au panneau.
                    // On lit ce RT DIRECTEMENT à sa résolution de rendu (`readback_direct` : copy
                    // rt → staging → Map/Unmap), sans le resize `blit_resized` qui, depuis la
                    // refonte ratio, n'était plus qu'une copie identité + une alloc NV12 inutile.
                    SharedPublish::Off => match comp.readback_direct() {
                        Ok((rw, rh, rgba)) => {
                            // Publie dans `latest_frame` : on remplace le buffer précédent
                            // (le canvas ne montre que la dernière frame, peu importe combien
                            // le renderer en a raté entre deux lectures napi). On incrémente
                            // la génération sous le MÊME lock que l'écriture du buffer, pour
                            // qu'un lecteur ne puisse jamais voir un `gen` neuf appairé à un
                            // buffer périmé (ou l'inverse). `+ 1` depuis la précédente, `1` au
                            // premier publish. Les dims publiées sont celles du RENDU (`rw`×`rh`) :
                            // le canvas JS s'y dimensionne (packet auto-descriptif) puis CSS met à
                            // l'échelle vers la boîte du panneau — plus de resize GPU intermédiaire.
                            // La génération vient d'un compteur atomique et non du slot : la
                            // livraison sans copie VIDE le slot en le lisant, et un
                            // `unwrap_or(1)` repartirait alors de 1 — le consommateur recevrait
                            // des générations déjà peintes et boucherait. Séquence identique à
                            // l'ancienne dérivation tant que le slot n'est pas vidé.
                            let next_gen = shared.frame_gen.fetch_add(1, Ordering::Relaxed) + 1;
                            if let Ok(mut slot) = shared.latest_frame.lock() {
                                *slot = Some((next_gen, rw, rh, rgba, comp.footage_quad(), position));
                            }
                            first = false;
                            publish_pending = false;
                            true
                        }
                        Err(e) => {
                            eprintln!("[live] readback_direct: {e:#}");
                            std::thread::sleep(Duration::from_millis(8));
                            false
                        }
                    },
                };
                if published && playing_step_tick && stepped {
                    let frame_ms = frame_work_start.elapsed().as_secs_f64() * 1000.0;
                    if let Some((from, to)) =
                        scale_ctrl.record_playback_frame(frame_ms, dropped_frames)
                    {
                        eprintln!(
                            "[live] preview playback scale: {:.2} -> {:.2} (frame_ms={:.1}, dropped={})",
                            from.scale(),
                            to.scale(),
                            frame_ms,
                            dropped_frames,
                        );
                    }
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    Ok(())
}

/// Ce que la publication dans l'anneau partagé a fait de la frame composée.
enum SharedPublish {
    /// Posée dans une case de l'anneau.
    Published,
    /// Chromium tient toutes les cases : la frame attend dans le RT qu'il en relâche une.
    NoFreeSlot,
    /// Transport partagé coupé ou indisponible : la frame repasse par le readback.
    Off,
}

#[cfg(windows)]
type Ring = Option<SharedRing>;
#[cfg(not(windows))]
type Ring = ();

/// Pose la frame composée dans l'anneau de textures partagées, si la vue livre ainsi.
///
/// Toute panne coupe le transport (`shared_frames` à `false`) et rend `Off` : la frame part
/// par le readback, et le service, qui lit les deux, n'a rien à décider.
#[cfg(windows)]
unsafe fn publish_shared(
    shared: &Shared,
    gpu: &Gpu,
    comp: &Compositor,
    ring: &mut Ring,
    position: FramePosition,
) -> SharedPublish {
    if !shared.shared_frames.load(Ordering::Relaxed) {
        return SharedPublish::Off;
    }
    let turn_off = |why: String| {
        eprintln!("[live] shared textures turned off ({why}) — back to readback");
        shared.shared_frames.store(false, Ordering::Relaxed);
        SharedPublish::Off
    };
    // WARP ne partage rien avec le device de Chromium.
    if gpu.backend != Backend::Hardware {
        return turn_off("software backend".into());
    }
    if ring.is_none() {
        match SharedRing::new(gpu) {
            Ok(created) => *ring = Some(created),
            Err(e) => return turn_off(format!("{e:#}")),
        }
    }
    let Some(ring) = ring.as_mut() else {
        return SharedPublish::Off;
    };
    let (claimed, lost) = match shared.slot_book.lock() {
        Ok(mut book) => (book.claim(crate::shared_frames::RING_SLOTS), book.lost(Instant::now())),
        Err(_) => (None, false),
    };
    let Some(slot) = claimed else {
        // Chromium relâche d'ordinaire une case dans la milliseconde. Une case perdue ne
        // reviendra plus : la réécrire déchirerait peut-être une image qu'il lit encore, et
        // l'attendre figerait la preview.
        if lost {
            return turn_off("a slot Chromium never released".into());
        }
        return SharedPublish::NoFreeSlot;
    };
    let (width, height) = comp.render_size();
    match ring.write(slot, comp.render_target(), width, height) {
        Ok(handle) => {
            if let Ok(mut book) = shared.slot_book.lock() {
                // Le compteur du readback : une seule suite de générations quel que soit le
                // transport, incrémentée sous le lock de la publication comme là-bas.
                let gen = shared.frame_gen.fetch_add(1, Ordering::Relaxed) + 1;
                book.publish(SharedFrame {
                    gen,
                    slot,
                    handle,
                    width,
                    height,
                    footage: comp.footage_quad(),
                    position,
                });
            }
            SharedPublish::Published
        }
        Err(e) => turn_off(format!("{e:#}")),
    }
}

#[cfg(not(windows))]
unsafe fn publish_shared(
    _: &Shared,
    _: &Gpu,
    _: &Compositor,
    _: &mut Ring,
    _: FramePosition,
) -> SharedPublish {
    SharedPublish::Off
}

// ---------- harnais standalone (poc-d3d.exe --live) ----------
//
// Le harnais crée une fenêtre Win32 simple qui héberge la preview live ; c'est un
// outil de dev, pas un chemin de production (le production est 100 % offscreen et
// passe par `LiveView::create`, cf. plus haut). Sur macOS le harnais n'a pas
// d'équivalent — `poc-d3d` ne tourne que sur Windows — et l'intégralité de cette
// section est cfg-gatée pour que le crate compile sur les deux plateformes.
//
// `run_standalone` reste à portée du module `live` (poc-d3d l'appelle via
// `live::run_standalone`); les helpers internes (`host_proc`, `wide`,
// `client_size`) sont mis dans un sous-module privé pour que les types Win32 ne
// polluent pas le scope module-level.

#[cfg(windows)]
pub mod standalone_harness {

use crate::live::LiveView;
use anyhow::Result;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Test hors Electron : fenêtre hôte top-level (juste pour drainer les messages Windows
/// du main thread) + une `LiveView` offscreen qui produit des frames RGBA8 dans un
/// `<canvas>` HTML via le harnais d'affichage standalone. Valide le rendu threadé
/// + le readback CPU sans dépendre d'Electron.
pub fn run_standalone(screen: &str, webcam: &str, cursor_json: &str) -> Result<()> {
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        let cls = wide("PocD3DLiveHost");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(host_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls.as_ptr()),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(std::ptr::null_mut()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let title = wide("poc-d3d — live embed test (offscreen RGBA8 readback)");
        let host = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            760,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )?;

        // Résolution preview = client de la fenêtre host. Ajustable au resize du host.
        let mut last = (0u32, 0u32);
        let (mut w, mut h) = client_size(host);
        last = (w, h);
        let view = LiveView::create(w, h, screen, webcam, cursor_json)?;
        let _ = ShowWindow(host, SW_SHOW);
        println!("live embed: offscreen view created, render thread started");
        println!("  keys: [B] background blur (param → D3D)   [Space] pause/play");

        // état des paramètres pilotés au clavier (le MÊME set_param que l'addon napi appelle)
        let mut blur = false;
        let mut playing = true;
        let set_title = |b: bool, p: bool| unsafe {
            let t = wide(&format!(
                "poc-d3d — live embed  ·  blur: {}  ·  {}   (B / Space)",
                if b { "ON" } else { "off" },
                if p { "PLAY" } else { "PAUSE" }
            ));
            let _ = SetWindowTextW(host, PCWSTR(t.as_ptr()));
        };
        set_title(blur, playing);

        let mut msg = MSG::default();
        let mut running = true;
        while running {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    running = false;
                    break;
                }
                if msg.message == WM_KEYDOWN {
                    match msg.wParam.0 as u32 {
                        0x42 => {
                            // 'B' : bascule le fond flouté via set_param — chemin param → D3D
                            blur = !blur;
                            view.set_param_num("backgroundBlur", if blur { 0.5 } else { 0.0 });
                            set_title(blur, playing);
                        }
                        0x20 => {
                            // Espace : pause/lecture
                            playing = !playing;
                            view.set_playing(playing);
                            set_title(blur, playing);
                        }
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !running {
                break;
            }
            let (cw, ch) = client_size(host);
            if (cw, ch) != last {
                view.set_rect(cw, ch);
                last = (cw, ch);
                w = cw;
                h = ch;
            }
            // Force `first=false` côté render thread : si la preview était en pause
            // totale, on n'a pas publié de frame. On laisse le canvas vide ; le harnais
            // standalone n'affiche pas réellement les pixels ici (l'embed Electron est
            // le consumer réel). On imprime juste une frame de temps en temps pour
            // confirmer que la chaîne fonctionne.
            if let Some((_gen, fw, fh, _pixels, _, _)) = view.latest_frame() {
                if (fw, fh) != (w, h) {
                    // garde-fou : la staging de readback suit `set_rect` côté thread
                    // de rendu, donc ce serait une désynchro transitoire — acceptable.
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        drop(view);
        Ok(())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    ((rc.right - rc.left).max(0) as u32, (rc.bottom - rc.top).max(0) as u32)
}

} // fin du mod standalone_harness — pas d'équivalent macOS, c'est un harnais dev Windows.

// Ré-export pour que `live::run_standalone` reste l'API stable appelée par `poc-d3d`.
#[cfg(windows)]
pub use standalone_harness::run_standalone;

/// Stub no-op pour que le crate compile sur macOS sans laisser de chemin mort
/// derrière le cfg(windows) ci-dessus. À supprimer si un harnais AppKit/Carbon
/// est ajouté dans un commit ultérieur.
#[cfg(target_os = "macos")]
pub fn run_standalone(_screen: &str, _webcam: &str, _cursor_json: &str) -> anyhow::Result<()> {
    anyhow::bail!("run_standalone: pas d'équivalent macOS — `poc-d3d` est un outil dev Windows")
}

#[cfg(test)]
mod tests {
    use super::{
        cursor_key, open_settle_window, serves, should_settle, SmoothedCursorKey,
        SmoothedCursors, SETTLE_STEP, SETTLE_WINDOW,
    };
    use crate::cursor::CursorTrack;
    use std::time::Instant;

    #[test]
    fn cursor_key_tells_a_turned_clip_from_an_upright_one() {
        assert_eq!(cursor_key("a.mp4", false), "a.mp4.cursor.json");
        assert_ne!(cursor_key("a.mp4", false), cursor_key("a.mp4", true));
    }

    /// A pointer crossing the frame in four seconds, sampled at 30 Hz.
    fn moving_cursor() -> CursorTrack {
        let samples = (0..=120).map(|i| (i as f32 / 30.0, i as f32 / 120.0, 0.5)).collect();
        CursorTrack::new(samples, Vec::new(), Vec::new())
    }

    fn key(breaks: &[f32]) -> SmoothedCursorKey {
        SmoothedCursorKey { track: "a".to_string(), smoothing: 0.5, breaks: breaks.to_vec() }
    }

    /// Waits for the worker to deliver `breaks`.
    fn wait_built(cache: &mut SmoothedCursors, breaks: &[f32]) -> CursorTrack {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            cache.drain();
            if let Some(track) = cache.find(&key(breaks)) {
                return track;
            }
            assert!(Instant::now() < deadline, "the worker never built {breaks:?}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn a_track_serves_a_chain_whose_window_holds_no_other_break() {
        assert!(serves(&[0.0, 3.0, 7.0], (3.0, 5.0)));
        assert!(!serves(&[0.0, 7.0], (3.0, 5.0)), "no restart at the chain's start");
        assert!(!serves(&[0.0, 3.0, 4.0], (3.0, 5.0)), "a restart inside the chain");
        assert!(serves(&[3.0, 5.0], (3.0, 5.0)), "a restart where it ends is the next chain's");
    }

    /// The cost this removes: every crossing of a cut paid a spring pass over the whole
    /// recording, then a copy of it. The tracks are built ahead off the render thread, and
    /// handed out shared.
    #[test]
    fn only_the_two_highest_priority_tracks_are_built_ahead_and_shared() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        let sets: Vec<Vec<f32>> = (0..6).map(|i| vec![i as f32 * 0.5]).collect();
        cache.prebuild(&raw, "a", 0.5, &sets);
        let built: Vec<CursorTrack> = sets[..2].iter().map(|b| wait_built(&mut cache, b)).collect();
        assert_eq!(cache.entries.len(), 2);
        for _ in 0..3 {
            for (breaks, ahead) in sets.iter().zip(&built) {
                let got = cache.smoothed(&raw, "a", 0.5, breaks, (breaks[0], breaks[0] + 0.5), true);
                assert!(got.shares_samples_with(ahead), "{breaks:?} rebuilt or copied");
            }
        }
        let expected = raw.smoothed_with_breaks(0.5, &[0.5]);
        for t in [0.5f32, 1.0, 1.1, 3.5] {
            assert_eq!(built[1].at(t), expected.at(t), "the worker's track at {t}");
        }
    }

    /// After an edit, the track of the old scene still shows the active chain, identically,
    /// while the worker builds the new one; nothing is built on the render thread.
    #[test]
    fn an_edit_keeps_a_track_that_still_serves_until_the_new_one_is_ready() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        cache.prebuild(&raw, "a", 0.5, &[vec![0.0, 2.0]]);
        let before = wait_built(&mut cache, &[0.0, 2.0]);
        assert!(cache.smoothed(&raw, "a", 0.5, &[0.0, 2.0], (0.0, 1.5), true).shares_samples_with(&before));
        // Another cut moved from 2 to 3: the chain [0, 1.5] reads the same positions either way.
        cache.prebuild(&raw, "a", 0.5, &[vec![0.0, 3.0]]);
        let shown = cache.smoothed(&raw, "a", 0.5, &[0.0, 3.0], (0.0, 1.5), true);
        let after = wait_built(&mut cache, &[0.0, 3.0]);
        if !shown.shares_samples_with(&after) {
            assert!(shown.shares_samples_with(&before), "a stand-in, not a build");
            assert!(cache.upgrade().unwrap().shares_samples_with(&after));
        }
        for t in [0.0f32, 0.5, 1.0, 1.4] {
            assert_eq!(shown.at(t), after.at(t), "the stand-in at {t}");
        }
        assert_eq!(cache.entries.len(), 1, "the old track is let go once replaced");
    }

    #[test]
    fn an_edit_discards_the_old_track_when_its_replacement_is_already_built() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        let before = [0.0, 2.0];
        let after = [0.0, 3.0];
        let window = (0.0, 1.5);
        cache.smoothed(&raw, "a", 0.5, &before, window, true);
        cache.prebuild(&raw, "a", 0.5, &[after.to_vec()]);
        // Force a cache hit on the replacement instead of waiting for an upgrade.
        let built = wait_built(&mut cache, &after);
        assert!(cache.find(&key(&before)).is_some());

        let shown = cache.smoothed(&raw, "a", 0.5, &after, window, true);
        assert!(shown.shares_samples_with(&built));
        assert!(cache.upgrade().is_none());
        assert_eq!(cache.entries.len(), 1, "the old track is let go once replaced");
    }

    /// An edit that moves the playing chain's start: no built track serves the new chain, so the
    /// track on screen stands in while the worker builds the new one. Building it here cost the
    /// render thread a spring pass over the whole recording, 90 to 126 ms on a 1-hour take.
    #[test]
    fn an_edit_moving_the_chains_start_builds_nothing_on_the_render_thread() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        cache.prebuild(&raw, "a", 0.5, &[vec![1.0]]);
        let before = wait_built(&mut cache, &[1.0]);
        assert!(cache.smoothed(&raw, "a", 0.5, &[1.0], (1.0, 3.0), true).shares_samples_with(&before));
        cache.prebuild(&raw, "a", 0.5, &[vec![1.5]]);
        let shown = cache.smoothed(&raw, "a", 0.5, &[1.5], (1.5, 3.0), true);
        let after = wait_built(&mut cache, &[1.5]);
        assert!(
            shown.shares_samples_with(&before) || shown.shares_samples_with(&after),
            "built on the render thread"
        );
        if shown.shares_samples_with(&before) {
            assert!(cache.upgrade().unwrap().shares_samples_with(&after));
        }
        assert!(cache.upgrade().is_none());
        assert_eq!(cache.entries.len(), 1, "the old track is let go once replaced");
    }

    #[test]
    fn a_failed_dispatch_does_not_leave_a_stand_in() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        cache.smoothed(&raw, "a", 0.5, &[1.0], (1.0, 3.0), true);
        let (requests, jobs) = std::sync::mpsc::sync_channel(2);
        drop(jobs);
        let (_done, built) = std::sync::mpsc::channel();
        cache.worker = Some(SmoothingWorker {
            requests,
            built,
            generation: Arc::new(AtomicU64::new(0)),
        });
        cache.prebuild(&raw, "a", 0.5, &[vec![1.5]]);
        let shown = cache.smoothed(&raw, "a", 0.5, &[1.5], (1.5, 3.0), true);
        assert_eq!(shown.at(1.5), raw.at(1.5));
        assert!(cache.awaited.is_none());
    }

    #[test]
    fn a_full_queue_defers_an_edit_but_a_clip_advance_uses_the_right_restart() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        let before = cache.smoothed(&raw, "a", 0.5, &[0.0], (0.0, 1.0), false);
        let (requests, jobs) = std::sync::mpsc::sync_channel(2);
        let (done, built) = std::sync::mpsc::channel();
        cache.worker = Some(SmoothingWorker {
            requests,
            built,
            generation: Arc::new(AtomicU64::new(0)),
        });
        cache.prebuild(&raw, "a", 0.5, &[vec![1.0], vec![2.0]]);
        let cuts = [vec![3.0]];
        cache.prebuild(&raw, "a", 0.5, &cuts);
        let shown = cache.smoothed(&raw, "a", 0.5, &cuts[0], (3.0, 4.0), true);
        assert!(shown.shares_samples_with(&before));

        let SmoothingJob::Build(generation, obsolete, _) = jobs.try_recv().unwrap() else {
            panic!("expected an obsolete smoothing build");
        };
        done.send((generation, obsolete, None)).ok().unwrap();
        cache.prebuild(&raw, "a", 0.5, &cuts);
        assert!(cache.is_pending(&key(&cuts[0])));

        let shown = cache.smoothed(&raw, "a", 0.5, &cuts[0], (3.0, 4.0), false);
        assert_eq!(shown.at(3.0), raw.at(3.0));
        assert!(cache.awaited.is_none());
    }

    #[test]
    fn clip_advance_reads_a_sidecar_rewritten_after_prefetch() {
        let path = std::env::temp_dir().join(format!(
            "openscreen-cursor-prefetch-{}.json",
            std::process::id()
        ));
        let path = path.to_str().unwrap();
        std::fs::write(path, r#"{"samples":[{"timeMs":0,"cx":0.1,"cy":0.2}]}"#).unwrap();
        let prefetched = super::PrefetchedCursor::load(path).unwrap();
        let unchanged =
            super::PrefetchedCursor::for_advance(Some(prefetched.clone()), path, false, None)
                .unwrap();
        assert_eq!(unchanged.at(0.0), Some((0.1, 0.2)));

        std::fs::write(path, "{").unwrap();
        let fallback =
            super::PrefetchedCursor::for_advance(Some(prefetched.clone()), path, false, None)
                .unwrap();
        assert_eq!(fallback.at(0.0), Some((0.1, 0.2)));
        let fallback =
            super::PrefetchedCursor::for_advance(None, path, false, Some(&unchanged)).unwrap();
        assert_eq!(fallback.at(0.0), Some((0.1, 0.2)));

        std::fs::write(path, r#"{"samples":[{"timeMs":0,"cx":0.875,"cy":0.2}]}"#).unwrap();
        let advanced =
            super::PrefetchedCursor::for_advance(Some(prefetched), path, false, None).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(advanced.at(0.0), Some((0.875, 0.2)));
        assert!(super::PrefetchedCursor::for_advance(None, path, false, Some(&advanced)).is_none());
    }

    #[test]
    fn a_late_result_from_replaced_telemetry_is_discarded() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        let (requests, jobs) = std::sync::mpsc::sync_channel(2);
        let (done, built) = std::sync::mpsc::channel();
        cache.worker = Some(SmoothingWorker {
            requests,
            built,
            generation: Arc::new(AtomicU64::new(0)),
        });
        let cuts = [vec![1.0]];
        cache.prebuild(&raw, "a", 0.5, &cuts);
        let SmoothingJob::Build(generation, key, _) = jobs.try_recv().unwrap() else {
            panic!("expected a smoothing build");
        };
        cache.invalidate();
        let reread = raw.turned();
        assert!(!raw.same_telemetry(&reread));
        cache.prebuild(&reread, "a", 0.5, &cuts);
        done.send((generation, key.clone(), Some(raw.smoothed_with_breaks(0.5, &cuts[0]))))
            .ok()
            .unwrap();
        cache.drain();
        assert!(cache.find(&key).is_none());
        let shown = cache.smoothed(&reread, "a", 0.5, &cuts[0], (1.0, 3.0), true);
        assert_eq!(shown.at(1.0), reread.at(1.0));
    }

    /// A track no built track can stand in for (a new smoothing) is built on the spot.
    #[test]
    fn a_track_nothing_can_stand_in_for_is_built_on_the_spot() {
        let raw = moving_cursor();
        let mut cache = SmoothedCursors::default();
        let got = cache.smoothed(&raw, "a", 0.8, &[2.0], (2.0, 4.0), true);
        assert_eq!(got.at(2.5), raw.smoothed_with_breaks(0.8, &[2.0]).at(2.5));
        assert!(cache.upgrade().is_none());
    }

    /// Le bug d'origine : en pause, un seul recompose par changement, donc le masque de
    /// segmentation (asynchrone, 3 composes de latence) n'arrivait jamais avant un scrub.
    #[test]
    fn settle_recomposes_within_the_window_at_the_segmentation_rate() {
        let t0 = Instant::now();
        let deadline = Some(t0 + SETTLE_WINDOW);

        assert!(!should_settle(t0, None, t0), "aucune fenêtre ouverte : rien à faire");
        assert!(
            !should_settle(t0 + SETTLE_STEP / 2, deadline, t0),
            "dans la fenêtre mais trop tôt : on ne recompose pas à la cadence de la boucle",
        );
        assert!(
            should_settle(t0 + SETTLE_STEP, deadline, t0),
            "dans la fenêtre et la cadence est due : c'est le tour qui livre le masque",
        );
        assert!(
            !should_settle(t0 + SETTLE_WINDOW, deadline, t0),
            "fenêtre expirée : on retombe en pause inerte plutôt que de recomposer sans fin",
        );
    }

    /// Un seek en pause compose aussi UNE seule fois : la frame webcam a changé, son masque
    /// arrive deux composes plus tard. Le chemin `present_frame` doit donc ouvrir la même
    /// fenêtre que le chemin « un param a changé », sans recomposer immédiatement.
    #[test]
    fn a_paused_seek_opens_the_same_window() {
        let t0 = Instant::now();
        let (until, last) = open_settle_window(t0);

        assert!(!should_settle(t0, until, last), "pas de recompose en boucle juste après le seek");
        assert!(should_settle(t0 + SETTLE_STEP, until, last), "le tour suivant livre le masque");
        assert!(!should_settle(t0 + SETTLE_WINDOW, until, last), "puis la fenêtre se referme");
    }

    #[test]
    fn a_held_frame_is_composed_at_the_playback_clock() {
        assert_eq!(hold_clock_sec(10.0, 0.4, Some(20.0)), 10.4);
        assert_eq!(hold_clock_sec(10.0, 0.4, None), 10.4, "no scene: no clip window");
    }

    #[test]
    fn the_hold_clock_stops_at_the_end_of_the_clip() {
        assert_eq!(hold_clock_sec(10.0, 0.4, Some(10.25)), 10.25);
        assert_eq!(hold_clock_sec(10.0, 0.4, Some(9.0)), 10.0, "never before the held frame's pts");
    }

    #[test]
    fn a_held_frame_is_recomposed_at_60_hz_and_only_when_the_clock_moved() {
        let t0 = Instant::now();
        let step = t0 + HOLD_RECOMPOSE_STEP;
        assert!(!should_recompose_hold(t0 + HOLD_RECOMPOSE_STEP / 2, t0, 10.1, 10.0), "too early");
        assert!(should_recompose_hold(step, t0, 10.1, 10.0), "due");
        assert!(
            !should_recompose_hold(step, t0, 10.25, 10.25),
            "end of the clip: the clock no longer moves"
        );
    }

    use super::*;

    #[test]
    fn the_clock_restarts_at_the_requested_time_on_a_held_frame() {
        // Before: the clock restarted at the held frame's pts, 0.9 s behind the playhead.
        assert_eq!(hold_clock_sec(0.1, anchor_acc(1.0, 0.1), Some(5.0)), 1.0);
        assert_eq!(anchor_acc(1.0, 1.02), 0.0, "never behind the frame's own pts");
    }

    fn multiclip_scene() -> Scene {
        Scene::from_json(r##"{
            "clips": [
                {"screenPath":"/shared-screen.mp4","webcamPath":"/shared-webcam.mp4","sourceStartSec":0,"sourceEndSec":4,"webcamOffsetSec":1.25,"hasAudio":true},
                {"screenPath":"/shared-screen.mp4","webcamPath":"/shared-webcam.mp4","sourceStartSec":20,"sourceEndSec":24,"webcamOffsetSec":1.25,"hasAudio":true},
                {"screenPath":"/distinct-screen.mp4","webcamPath":"/distinct-webcam.mp4","sourceStartSec":100,"sourceEndSec":104,"webcamOffsetSec":0.5,"hasAudio":true}
            ],
            "layout":{"preset":"picture-in-picture","webcamSize":1,"webcamShape":"rectangle","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false},
            "effects":{"padding":0,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0},
            "background":{"kind":"color","color":"#000000"},
            "zoomRegions":[],
            "cursor":{"show":false,"size":1,"smoothing":0,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"},
            "cropByClip":[null,null,null],
            "output":{"width":1920,"height":1080,"fps":30}
        }"##).expect("multiclip scene")
    }

    #[test]
    fn acc_is_reduced_by_the_source_time_the_frame_actually_consumed() {
        // 1/24 s d'accumulateur par frame de 24 fps : c'est ce qui fait jouer une source à
        // SA cadence. L'ancien pas fixe retranchait 1/60 s quelle que soit la source, d'où
        // 60 frames décodées par seconde réelle — 2,5× trop vite sur du 24 fps.
        let acc = consume_acc(0.05, 10.0, 10.0 + 1.0 / 24.0);
        assert!((acc - (0.05 - 1.0 / 24.0)).abs() < 1e-12);
    }

    #[test]
    fn acc_never_goes_negative() {
        // Une frame plus longue que le retard accumulé ne doit pas creuser une dette
        // négative qui ferait sauter la frame suivante.
        assert_eq!(consume_acc(0.01, 10.0, 10.5), 0.0);
    }

    #[test]
    fn acc_resets_when_playback_loops_back_to_the_start() {
        // `after < before` : `step()` a rebouclé sur l'EOF. Le delta serait négatif et
        // gonflerait l'accumulateur — lecture emballée juste après la boucle.
        assert_eq!(consume_acc(0.02, 1950.0, 0.0), 0.0);
    }

    #[test]
    fn explicit_index_disambiguates_clips_sharing_sources() {
        let scene = multiclip_scene();
        assert_eq!(find_scene_clip_index(&scene, "/shared-screen.mp4", "/shared-webcam.mp4", 1.25), Some(0));
        assert_eq!(resolve_scene_clip_index(&scene, 1, "/shared-screen.mp4", "/shared-webcam.mp4", 1.25), Some(1));
    }

    #[test]
    fn explicit_index_tracks_a_distinct_asset() {
        let scene = multiclip_scene();
        assert_eq!(resolve_scene_clip_index(&scene, 2, "/distinct-screen.mp4", "/distinct-webcam.mp4", 0.5), Some(2));
    }

    #[test]
    fn webcam_seek_uses_screen_source_time_and_offset() {
        assert_eq!(webcam_seek_time(22.5, 1.25), 21.25);
        assert_eq!(webcam_seek_time(0.5, 1.25), 0.0);
    }

    #[test]
    fn a_clip_without_a_camera_has_no_webcam_to_draw() {
        // What the app actually sends for an asset with no `cameraTrack`. Treating
        // this as a real camera drew the screen recording inside the PiP box, since
        // the webcam decoder falls back to the screen file when the path won't open.
        assert!(!webcam_is_real("", "/rec/recording-1.mp4"));
        assert!(!webcam_is_real("   ", "/rec/recording-1.mp4"));
        // The older sentinel: webcam path == screen path.
        assert!(!webcam_is_real("/rec/recording-1.mp4", "/rec/recording-1.mp4"));
        assert!(!webcam_is_real("/rec/RECORDING-1.mp4", "/rec/recording-1.mp4"));
    }

    #[test]
    fn a_clip_with_a_camera_draws_it() {
        assert!(webcam_is_real("/rec/recording-1-webcam.webm", "/rec/recording-1.mp4"));
    }

    #[test]
    fn a_camera_whose_file_would_not_open_draws_nothing() {
        // Reproduced on a real machine: the native capture helper left a 0-byte webcam
        // MP4, so `Decoder::open` failed and the webcam decoder fell back to the SCREEN
        // file — while the path stayed as plausible as any other, which is why the string
        // test still says "real camera" on the very same input.
        assert!(webcam_is_real("/rec/recording-1-webcam.mp4", "/rec/recording-1.mp4"));
        assert!(!should_draw_webcam(
            "/rec/recording-1-webcam.mp4",
            "/rec/recording-1.mp4",
            false,
        ));
    }

    #[test]
    fn a_camera_that_did_open_is_drawn() {
        assert!(should_draw_webcam(
            "/rec/recording-1-webcam.webm",
            "/rec/recording-1.mp4",
            true,
        ));
    }

    #[test]
    fn a_clip_without_a_camera_draws_nothing_however_well_its_decoder_opened() {
        // The stand-in decoder always opens — it IS the screen file — so the path test
        // remains the half of the answer that catches "this clip has no camera at all".
        assert!(!should_draw_webcam("", "/rec/recording-1.mp4", true));
        assert!(!should_draw_webcam("/rec/recording-1.mp4", "/rec/recording-1.mp4", true));
    }

    // --- transport handed to an export and back -------------------------------
    // A real `LiveView` needs a D3D device and a decoder; the transport is the only
    // part an export touches, so these exercise it through `PreviewTransport` alone.

    /// A preview reduced to its transport flag — no GPU, no render thread.
    struct FakePreview(std::cell::Cell<bool>);

    impl FakePreview {
        fn new(playing: bool) -> Self {
            Self(std::cell::Cell::new(playing))
        }
    }

    impl PreviewTransport for FakePreview {
        fn playing(&self) -> bool {
            self.0.get()
        }

        fn set_playing(&self, playing: bool) {
            self.0.set(playing);
        }
    }

    /// The regression this exists for: an export used to resume every preview it had
    /// paused, so exporting while the editor sat paused left the preview free-running —
    /// it drifted off the app's playhead and out of the zoom region the inspector still
    /// showed, and only a window reload brought the zoom back.
    #[test]
    fn an_export_leaves_a_paused_preview_paused() {
        let paused = FakePreview::new(false);
        let snapshot = PausedPreviews::pause([(7, &paused)]);
        assert!(!paused.playing(), "the export must free the GPU while it encodes");

        snapshot.restore([(7, &paused)]);
        assert!(!paused.playing(), "the app never asked for playback — it must still be paused");
    }

    /// The other half of "as found": a preview that WAS playing gets its playback back,
    /// which is what the blanket resume happened to get right.
    #[test]
    fn an_export_gives_a_playing_preview_its_playback_back() {
        let playing = FakePreview::new(true);
        let snapshot = PausedPreviews::pause([(1, &playing)]);
        assert!(!playing.playing(), "paused for the duration of the encode");

        snapshot.restore([(1, &playing)]);
        assert!(playing.playing());
    }

    /// Each preview gets ITS state back, not the majority's.
    #[test]
    fn each_preview_is_restored_independently() {
        let (a, b) = (FakePreview::new(true), FakePreview::new(false));
        let snapshot = PausedPreviews::pause([(1, &a), (2, &b)]);
        snapshot.restore([(1, &a), (2, &b)]);
        assert_eq!((a.playing(), b.playing()), (true, false));
    }

    /// A preview born mid-export was never paused by it, so the export has no state of
    /// its own to hand back — forcing one would overwrite what its creator just pushed.
    #[test]
    fn a_preview_created_during_an_export_keeps_its_own_transport() {
        let existing = FakePreview::new(false);
        let snapshot = PausedPreviews::pause([(1, &existing)]);

        let newborn = FakePreview::new(true);
        snapshot.restore([(1, &existing), (2, &newborn)]);
        assert!(newborn.playing(), "untouched: it is not in the snapshot");
        assert!(!existing.playing());
    }

    /// A preview destroyed during the export simply isn't there to restore — no panic,
    /// and the survivors are still handled.
    #[test]
    fn a_preview_destroyed_during_an_export_is_skipped() {
        let (kept, doomed) = (FakePreview::new(true), FakePreview::new(true));
        let snapshot = PausedPreviews::pause([(1, &kept), (2, &doomed)]);
        drop(doomed);
        snapshot.restore([(1, &kept)]);
        assert!(kept.playing());
    }

    // --- taille de rastérisation de la preview ---------------------------
    // Ces tests remplacent le filet géométrique qui verrouillait la
    // compensation anisotrope : celle-ci n'existe plus (le RT porte la
    // géométrie de sortie), donc la logique qui reste à couvrir est le choix
    // de la taille. La non-régression pixel, elle, vit dans le golden
    // (`tests/output_geometry_golden.rs`).

    fn scene_with_output(w: u32, h: u32) -> Scene {
        Scene::from_json(&format!(
            r##"{{"clips":[],"layout":{{"preset":"no-webcam","webcamSize":1,"webcamShape":"rectangle","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false}},"effects":{{"padding":0,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0}},"background":{{"kind":"color","color":"#000000"}},"zoomRegions":[],"cursor":{{"show":false,"size":1,"smoothing":0,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"}},"cropByClip":[],"output":{{"width":{w},"height":{h},"fps":null}}}}"##
        ))
        .expect("scene valide")
    }

    /// Sans scène on ne connaît pas encore le ratio de sortie : on prend le
    /// panneau tel quel (rien n'est composé tant que la scène n'est pas posée).
    #[test]
    fn preview_size_without_a_scene_is_the_panel() {
        assert_eq!(preview_render_size(None, 800, 450, 1.0), (800, 450));
        assert_eq!(preview_render_size(None, 800, 450, 0.5), (800, 450));
    }

    /// Le ratio rendu est celui de la SORTIE, pas celui du panneau — sinon la
    /// preview montrerait un cadrage que l'export ne produira pas.
    #[test]
    fn preview_size_follows_the_output_shape_not_the_panel_shape() {
        let portrait = scene_with_output(1080, 1920);
        let (w, h) = preview_render_size(Some(&portrait), 1600, 900, 1.0);
        assert!(h > w, "sortie portrait dans un panneau paysage → cadre portrait, obtenu {w}x{h}");
        let got = w as f64 / h as f64;
        assert!((got - 1080.0 / 1920.0).abs() < 0.01, "ratio {got}, attendu 0.5625");
    }

    /// Jamais plus grand que le panneau : les pixels en trop seraient réduits
    /// dans la foulée par le readback — c'est du coût pur.
    #[test]
    fn preview_size_never_exceeds_the_panel() {
        let uhd = scene_with_output(3840, 2160);
        let (w, h) = preview_render_size(Some(&uhd), 960, 540, 1.0);
        assert!(w <= 960 && h <= 540, "{w}x{h} depasse le panneau 960x540");
    }

    /// Jamais plus grand que la sortie : au-delà, la preview serait plus nette
    /// que l'export, donc mensongère.
    #[test]
    fn preview_size_never_exceeds_the_output() {
        let small = scene_with_output(640, 360);
        let (w, h) = preview_render_size(Some(&small), 3000, 2000, 1.0);
        assert_eq!((w, h), (640, 360));
    }

    /// Anti-régression du bug de reconstruction en boucle : la taille produite
    /// doit être un POINT FIXE de `normalize_render_size`. Si ce n'est pas le cas,
    /// `want != comp.render_size()` reste vrai indéfiniment et le compositeur se
    /// reconstruit à chaque frame (média qui disparaissent, VRAM qui sature).
    /// On balaie beaucoup de tailles de panneau : une seule qui produit une
    /// dimension impaire suffirait à faire boucler la preview en vrai.
    #[test]
    fn preview_size_is_always_a_fixed_point_of_the_render_size_rounding() {
        let scene = scene_with_output(1920, 1080);
        for scale in [1.0, 0.75, 0.5] {
            for pw in 200..1400 {
                let (w, h) = preview_render_size(Some(&scene), pw, 900, scale);
                assert_eq!(
                    (w, h),
                    Compositor::normalize_render_size(w, h),
                    "panneau {pw}x900 scale={scale} → {w}x{h} n'est pas stable → reconstruction en boucle",
                );
            }
        }
    }

    #[test]
    fn preview_playback_scale_steps_down_but_respects_640px_floor() {
        let hd = scene_with_output(1920, 1080);
        assert_eq!(preview_render_size(Some(&hd), 1280, 720, 1.0), (1280, 720));
        assert_eq!(preview_render_size(Some(&hd), 1280, 720, 0.75), (960, 540));
        assert_eq!(preview_render_size(Some(&hd), 1280, 720, 0.5), (640, 360));

        // 960x540 at 0.5 would drop below 640px wide; clamped to 640x360.
        assert_eq!(preview_render_size(Some(&hd), 960, 540, 0.5), (640, 360));

        // Already <= 640px long edge: stays unscaled.
        assert_eq!(preview_render_size(Some(&hd), 600, 400, 0.5), (600, 338));

        // Portrait Reels 9:16 in 960x900 panel: long edge stays >= 640px.
        let portrait = scene_with_output(1080, 1920);
        let (pw, ph) = preview_render_size(Some(&portrait), 960, 900, 0.5);
        assert!(pw.max(ph) >= 640, "expected >= 640px long edge, got {pw}x{ph}");
    }

    #[test]
    fn playback_scale_controller_degrades_on_slow_and_dropped_frames_and_recovers() {
        let mut ctrl = PlaybackScaleController::new();
        assert_eq!(ctrl.scale(), 1.0);

        for _ in 0..(PLAYBACK_DOWNGRADE_STREAK - 1) {
            assert_eq!(ctrl.record_playback_frame(28.0, 0), None);
        }
        assert_eq!(
            ctrl.record_playback_frame(28.0, 0),
            Some((PlaybackScaleTier::Full, PlaybackScaleTier::Medium))
        );
        assert_eq!(ctrl.scale(), 0.75);

        // Dropped frames accelerate degradation from 0.75 -> 0.5.
        assert_eq!(ctrl.record_playback_frame(10.0, 2), None);
        assert_eq!(
            ctrl.record_playback_frame(10.0, 2),
            Some((PlaybackScaleTier::Medium, PlaybackScaleTier::Low))
        );
        assert_eq!(ctrl.scale(), 0.5);

        // Fast frames wait out cooldown before stepping back up to 0.75.
        for _ in 0..PLAYBACK_UPGRADE_COOLDOWN_FRAMES {
            assert_eq!(ctrl.record_playback_frame(6.0, 0), None);
        }
        for _ in 0..(PLAYBACK_UPGRADE_STREAK - 1) {
            assert_eq!(ctrl.record_playback_frame(6.0, 0), None);
        }
        assert_eq!(
            ctrl.record_playback_frame(6.0, 0),
            Some((PlaybackScaleTier::Low, PlaybackScaleTier::Medium))
        );
        assert_eq!(ctrl.scale(), 0.75);
    }
}
