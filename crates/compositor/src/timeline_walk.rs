//! La marche de timeline partagée par tous les exports composités.
//!
//! Ce module ne contient QUE du code portable : il ne parle qu'au `Decoder` et au
//! `Compositor` ré-exportés par `lib.rs` (`crate::pipeline`, `crate::compositor`), donc
//! D3D11VA sur Windows et VideoToolbox sur macOS sans une seule ligne de `cfg`.
//!
//! Il vivait dans `pipeline_windows.rs`, ce qui n'était pas tenable une fois le port
//! macOS entré : `gif_export.rs` importe `crate::pipeline::walk_composited_timeline`, et
//! `crate::pipeline` pointe sur `pipeline_macos` sur un Mac — l'export GIF ne compilait
//! donc pas du tout côté macOS. Les deux réponses possibles étaient recopier ~170 lignes
//! dans `pipeline_macos.rs`, ou les sortir ici. La duplication est précisément ce que la
//! doc de `walk_composited_timeline` interdit — « a GIF driven by its own loop is how the
//! slow-motion truncation bug happened » — et l'argument vaut autant entre deux
//! plateformes qu'entre deux formats de sortie.

use crate::compositor::Compositor;
use crate::config::Cfg;
use crate::cursor::CursorTrack;
use crate::d3d::Gpu;
use crate::export_seg_prefetch::{ClipPrefetchSpec, ExportSegmentationPrefetch};
#[cfg(any(windows, target_os = "macos"))]
use crate::ffi::AVFrame;
use crate::frame_geometry::webcam_is_real;
use crate::live::cursor_key;
use crate::pipeline::{ClipSource, Decoder};
use crate::regions::{speed_segments_for_window, SpeedSegment};
use crate::scene::Scene;
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, VecDeque};

/// Ce que le décodeur sait de la PROCHAINE frame, sans l'adopter.
///
/// Un simple `Option<f64>` ne suffisait pas : il confondait « pts inexploitable » et
/// « pts = 0 ». `peek_next_time_sec` renvoyait `0.0` quand `best_effort_timestamp` vaut
/// `i64::MIN` (ou que la time_base est nulle), et `0.0` satisfait TOUJOURS la condition
/// d'adoption — un flux sans pts fiable se faisait donc vider frame après frame jusqu'à
/// l'EOF, exactement le défaut que la sémantique de hold est censée corriger, en pire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NextFrameTime {
    /// pts exploitable de la frame en attente, en secondes.
    At(f64),
    /// Une frame attend, mais son pts est inexploitable : impossible de dire si elle est
    /// due. Le seul repli honnête est d'avancer d'UNE frame puis de rendre la main —
    /// c'est le comportement d'avant la sémantique de hold, restreint au flux cassé qui
    /// le mérite au lieu d'être la règle générale.
    Unknown,
    /// Plus aucune frame à décoder.
    Eof,
}

/// Ce que la boucle d'avance doit faire de la frame en attente.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FrameStep {
    /// Adopter la frame, puis continuer à chercher.
    Commit,
    /// Adopter la frame puis s'arrêter (cas `Unknown`, cf. ci-dessus).
    CommitAndStop,
    /// Ne rien adopter : on tient la frame courante.
    Hold,
}

/// The same instant can differ by a few ULPs after subtracting a clip start
/// or adding a webcam offset. Allow one nanosecond for those roundoff errors.
pub(crate) fn frame_is_due(pts_sec: f64, target_sec: f64) -> bool {
    pts_sec <= target_sec + 1e-9
}

/// Décision pure de la sémantique de hold — extraite pour être testable sans ffmpeg ni
/// fichier, parce que c'est ici que vivent les cas limites (EOF, pts inconnu, et la
/// frontière exacte « due » vs « pas encore due »).
///
/// `offset_sec` remet le pts dans le référentiel de la cible (`webcam + offset = écran`).
pub(crate) fn frame_step(next: NextFrameTime, offset_sec: f64, target_sec: f64) -> FrameStep {
    match next {
        // Plus rien à décoder : on tient la dernière frame connue. C'est ce qui permet à
        // un clip dont la dernière frame RÉELLE précède la fin déclarée d'occuper quand
        // même toute sa fenêtre — cf. `walk_composited_timeline`.
        NextFrameTime::Eof => FrameStep::Hold,
        NextFrameTime::Unknown => FrameStep::CommitAndStop,
        // `>` et non `>=` : une frame dont le pts vaut EXACTEMENT la cible est due
        // (« la dernière frame dont le pts est ≤ t »).
        NextFrameTime::At(t) if !frame_is_due(t + offset_sec, target_sec) => FrameStep::Hold,
        NextFrameTime::At(_) => FrameStep::Commit,
    }
}

/// Durée disponible d'une source vidéo : le plus long de la durée annoncée par le flux et de
/// celle du conteneur (`container_us`, en µs, négatif si inconnue).
///
/// Une capture d'écran statique (ScreenCaptureKit ne livre rien tant que l'écran ne change
/// pas) ne contient parfois qu'UNE frame : `duration=0.067` pour un fichier de 87 s dont la
/// piste audio, elle, couvre tout. Borner le clip à la durée du flux le raccourcissait à une
/// frame, voire l'écartait sans bruit s'il commençait après. La sémantique de hold de
/// `advance_decoder_to` tient déjà la dernière frame jusqu'au bout de la fenêtre ; la borne
/// doit donc être celle du conteneur, qui couvre aussi l'audio.
pub(crate) fn cover_container_duration(stream_sec: Option<f64>, container_us: i64) -> Option<f64> {
    let container_sec = (container_us > 0)
        .then(|| container_us as f64 / 1_000_000.0)
        .filter(|s| s.is_finite() && *s > 0.0);
    match (stream_sec, container_sec) {
        (Some(stream), Some(container)) => Some(stream.max(container)),
        (stream, container) => stream.or(container),
    }
}

/// Avance un décodeur vers `target_source_time`, sémantique de "hold" : à l'instant t on
/// affiche la DERNIÈRE frame dont le pts est ≤ t, jamais une frame dont le pts est encore à
/// venir. `timeline_offset_sec` remet les pts webcam dans le référentiel écran
/// (`webcam + offset = screen`) : chaque source garde ainsi sa cadence propre au lieu
/// d'être consommée 1:1 avec l'autre.
///
/// BUG corrigé : l'ancienne version avançait tant que `cur_time_sec() < target`, un pas de
/// `next()` à la fois, et s'arrêtait dès que la frame COURANTE dépassait la cible — mais
/// `next()` saute à la prochaine frame RÉELLEMENT capturée, qui peut être très en avance
/// sur `target` quand la source a un trou (ex. ScreenCaptureKit qui ne livre rien tant que
/// l'écran ne change pas). Un seul `next()` pouvait alors faire passer le décodeur d'un pts
/// proche de la cible à un pts bien après elle, et la condition d'arrêt considérait ça comme
/// "atteint" — la frame FUTURE se retrouvait affichée bien avant son heure. Ici, `next()`
/// n'est plus appelé à l'aveugle : on regarde d'abord le pts de la frame suivante
/// (`peek_next_time_sec`, décodée dans un buffer séparé) et on ne l'adopte
/// (`commit_peek`) que si elle est réellement due ; sinon on continue de tenir la frame
/// courante, aussi longtemps qu'il le faut.
///
/// CHANGEMENT DE COMPORTEMENT À L'EXPORT, délibéré : à l'EOF cette fonction renvoie
/// désormais `true` (on tient la dernière frame) là où elle renvoyait `false`, ce qui
/// coupait la boucle du clip (`break 'clip_frames`). Un clip dont la fenêtre déclarée
/// dépasse le dernier pts réel — dernière frame légèrement avant `source_end_sec`, ou
/// piste webcam plus courte que l'écran — ne se termine donc plus en avance : il occupe
/// toute sa fenêtre en tenant sa dernière image. C'est ce que l'audio suppose déjà :
/// `on_clip_end` reçoit le nombre de frames du clip et l'audio est étiré sur la durée
/// DÉCLARÉE (`stretch_clip_pcm_by_speed`), donc une vidéo qui s'arrêtait tôt décalait la
/// jonction audio/vidéo du clip suivant. La contrepartie assumée : une source réellement
/// tronquée produit maintenant une image figée jusqu'au bout de sa fenêtre au lieu de
/// s'arrêter net.
/// Returns `Some(&clip.webcam)` when the clip has an independent camera stream, or `None`
/// for screen-only clips so we never open a second `Decoder` on `clip.screen` or decode every
/// screen frame twice (`EXP-P0-2`).
pub(crate) fn clip_webcam_path(clip: &ClipSource) -> Option<&str> {
    webcam_is_real(&clip.webcam, &clip.screen).then_some(clip.webcam.as_str())
}

pub(crate) unsafe fn advance_decoder_to(
    decoder: &mut Decoder,
    target_source_time: f64,
    timeline_offset_sec: f64,
) -> Result<bool> {
    Ok(advance_decoder_to_tracking(decoder, target_source_time, timeline_offset_sec)?.0)
}

unsafe fn advance_decoder_to_tracking(
    decoder: &mut Decoder,
    target_source_time: f64,
    timeline_offset_sec: f64,
) -> Result<(bool, bool)> {
    if decoder.cur_frame().is_null() {
        return Ok((false, false));
    }
    // Defer GPU/IOSurface presentation until the target frame is selected: during 2x-16x
    // speed regions we skip intermediate decoded frames without paying redundant sws_scale
    // or GPU uploads, and we guarantee `CpuFrames::present` runs at most once per output frame.
    let mut advanced = false;
    loop {
        let next = decoder.peek_next_time_sec()?;
        match frame_step(next, timeline_offset_sec, target_source_time) {
            FrameStep::Hold => {
                if advanced {
                    return Ok((!decoder.present_committed()?.is_null(), true));
                }
                return Ok((true, false));
            }
            FrameStep::Commit => {
                decoder.adopt_peek_without_present()?;
                advanced = true;
            }
            FrameStep::CommitAndStop => {
                decoder.adopt_peek_without_present()?;
                return Ok((!decoder.present_committed()?.is_null(), true));
            }
        }
    }
}

/// The format-agnostic half of a multiclip export: clip iteration, decoder
/// reuse, availability clamping, per-clip scene windowing, keyframe seeks,
/// cursor binding, speed segments, and — the part that matters — advancing the
/// decoders by OUTPUT time rather than by source frames.
///
/// MP4 and GIF differ only in what they do with a composed frame (hardware NV12
/// encode vs CPU readback + palette quantize), so that is all they supply here.
/// Sharing this walk is what keeps "which source frame belongs at output frame
/// N" defined exactly once: a GIF driven by its own loop is how the slow-motion
/// truncation bug happened.
///
/// `on_clip_start` runs once per clip after its start frame seeks cleanly and
/// before frame 0 is composed (so audio decode/stretch overlaps video rendering);
/// `on_frame` runs after `compose_frame` with the running output index;
/// `on_clip_end` runs once per clip with its clamped source window, the frames
/// it produced, and the speed segments used (MP4 needs those for audio).
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn walk_composited_timeline(
    clips: &[ClipSource],
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    out_fps: i32,
    scene: &Option<Scene>,
    screen_decs: &mut HashMap<String, Decoder>,
    webcam_decs: &mut HashMap<String, Decoder>,
    on_clip_start: &mut dyn FnMut(usize, f64, &[SpeedSegment]) -> Result<()>,
    on_frame: &mut dyn FnMut(u64) -> Result<()>,
    on_clip_end: &mut dyn FnMut(usize, f64, u64, &[SpeedSegment]) -> Result<()>,
) -> Result<u64> {
    let frames = walk_timeline(
        clips,
        gpu,
        comp,
        cfg,
        out_fps,
        scene,
        screen_decs,
        webcam_decs,
        None,
        on_clip_start,
        on_frame,
        on_clip_end,
    )?;
    if frames == 0 {
        bail!("No video frames were exported. Check that the clips contain readable video before exporting again.");
    }
    Ok(frames)
}

/// Une frame de sortie relue par `render_frames`.
pub struct RenderedFrame {
    /// Son indice sur la grille de sortie (`out_fps`).
    pub index: u64,
    pub width: u32,
    pub height: u32,
    /// RGBA8, `width * height * 4` octets.
    pub rgba: Vec<u8>,
}

impl RenderedFrame {
    /// En JPEG (qualité 85), réduite à `max_width` pixels de large au plus : la forme d'une image
    /// de `getFrames`. Rend (largeur, hauteur, octets).
    pub fn to_jpeg(self, max_width: u32) -> Result<(u32, u32, Vec<u8>)> {
        let (index, width, height) = (self.index, self.width, self.height);
        let img = image::RgbaImage::from_raw(width, height, self.rgba)
            .ok_or_else(|| anyhow::anyhow!("frame {index}: the readback does not hold {width}x{height} pixels"))?;
        let img = if max_width > 0 && width > max_width {
            let h = ((height as u64 * max_width as u64) / width as u64).max(1) as u32;
            image::imageops::resize(&img, max_width, h, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&rgb)?;
        Ok((rgb.width(), rgb.height(), jpeg))
    }
}

/// Les frames de sortie `wanted` (indices sur la grille `out_fps`), composées comme l'export les
/// compose et relues en RGBA, par indice croissant. C'est la marche de l'export : mêmes clips,
/// mêmes vitesses, même frame source à chaque instant. Seules les autres frames ne sont ni
/// décodées ni composées. Un indice au-delà de la timeline ne rend rien.
pub unsafe fn render_frames(
    clips: &[ClipSource],
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    out_fps: i32,
    wanted: &[u64],
) -> Result<Vec<RenderedFrame>> {
    let mut only = wanted.to_vec();
    only.sort_unstable();
    only.dedup();
    let scene = comp.scene_snapshot();
    let mut out = Vec::new();
    walk_timeline(
        clips,
        gpu,
        comp,
        cfg,
        out_fps,
        &scene,
        &mut HashMap::new(),
        &mut HashMap::new(),
        Some(&only),
        &mut |_, _, _| Ok(()),
        &mut |index| {
            let (width, height, rgba) = comp.readback_direct()?;
            out.push(RenderedFrame { index, width, height, rgba });
            Ok(())
        },
        &mut |_, _, _, _| Ok(()),
    )?;
    Ok(out)
}

/// Combien de secondes de vidéo un décodeur déroule, plutôt que de repartir d'une image clé, pour
/// rattraper les frames qu'une marche partielle (`only`) a sautées.
const CATCH_UP_DECODE_SEC: f64 = 2.0;

/// Rattrape un décodeur laissé derrière `target` par les frames sautées, sans changer la frame que
/// la sémantique de hold y montrera. `seek_to` rend la première frame à ou après le point demandé :
/// on recule ce point jusqu'à tomber au plus sur `target`, ou sur le début du clip, là où la marche
/// s'est placée. `advance_decoder_to` adopte ensuite la dernière frame dont le pts est ≤ `target`,
/// celle qu'une marche sans saut aurait montrée. `target` et `clip_start` sont dans le temps du
/// décodeur (la webcam retranche son offset).
unsafe fn catch_up(dec: &mut Decoder, target: f64, clip_start: f64) -> Result<()> {
    if target - dec.cur_time_sec() <= CATCH_UP_DECODE_SEC {
        return Ok(());
    }
    // Far behind in time, but nothing to catch up: the source has no frame until after `target`
    // (a still screen), so the held frame is already the one a walk without skips shows. A seek
    // would round forward onto that future update.
    match dec.peek_next_time_sec()? {
        NextFrameTime::At(next) if !frame_is_due(next, target) => return Ok(()),
        NextFrameTime::Eof => return Ok(()),
        // Due: adopt it now. A seek clears the lookahead, and one that reuses the current
        // frame (`seek_to`'s same-frame path) would then skip this update for good.
        NextFrameTime::At(_) => {
            dec.commit_peek()?;
            if target - dec.cur_time_sec() <= CATCH_UP_DECODE_SEC {
                return Ok(());
            }
        }
        NextFrameTime::Unknown => {}
    }
    let mut back = CATCH_UP_DECODE_SEC;
    loop {
        let from = (target - back).max(clip_start);
        let frame = dec.seek_to(from)?;
        if from <= clip_start || (!frame.is_null() && frame_is_due(dec.cur_time_sec(), target)) {
            return Ok(());
        }
        back *= 2.0;
    }
}

/// Normal recordings can have audio up to roughly half a second longer than
/// video. Hold the last frame of a camera only in that margin: an unbounded
/// fallback would hide a genuinely truncated camera recording. A screen whose
/// container covers the clip start is held without bound (see `walk_timeline`),
/// and so is a camera across a hole it comes back from (see `seek_clip_start`).
pub(crate) const CLIP_START_TAIL_TOLERANCE_SEC: f64 = 0.5;

/// The demuxer can index a keyframe by DTS even when its PTS is after the seek target.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) unsafe fn seek_indexed(
    decoder: &mut Decoder,
    target: f64,
    timebase: f64,
) -> Result<*mut AVFrame> {
    let mut back: f64 = 0.0;
    loop {
        let from = (target - back).max(0.0);
        let first = decoder.seek_keyframe(from, timebase)?;
        if first.is_null() || timebase <= 0.0 || (*first).best_effort_timestamp == i64::MIN {
            return Ok(first);
        }
        let current = decoder.cur_time_sec();
        if current < target - timebase * 0.5 {
            return decode_seek_forward(decoder, target, timebase);
        }
        if frame_is_due(current, target) || from == 0.0 {
            return Ok(first);
        }
        back = (back * 2.0).max(CLIP_START_TAIL_TOLERANCE_SEC);
    }
}

#[cfg(any(windows, target_os = "macos", test))]
trait SeekForwardDecoder {
    type Frame;
    unsafe fn peek_next_time_sec(&mut self) -> Result<NextFrameTime>;
    unsafe fn cur_time_sec(&self) -> f64;
    unsafe fn cur_frame(&self) -> Self::Frame;
    unsafe fn adopt_peek_without_present(&mut self) -> Result<()>;
    unsafe fn present_committed(&mut self) -> Result<Self::Frame>;
    fn null_frame() -> Self::Frame;
}

#[cfg(any(windows, target_os = "macos"))]
impl SeekForwardDecoder for Decoder {
    type Frame = *mut AVFrame;

    unsafe fn peek_next_time_sec(&mut self) -> Result<NextFrameTime> {
        Decoder::peek_next_time_sec(self)
    }

    unsafe fn cur_time_sec(&self) -> f64 {
        Decoder::cur_time_sec(self)
    }

    unsafe fn cur_frame(&self) -> Self::Frame {
        Decoder::cur_frame(self)
    }

    unsafe fn adopt_peek_without_present(&mut self) -> Result<()> {
        Decoder::adopt_peek_without_present(self)
    }

    unsafe fn present_committed(&mut self) -> Result<Self::Frame> {
        Decoder::present_committed(self)
    }

    fn null_frame() -> Self::Frame {
        std::ptr::null_mut()
    }
}

#[cfg(any(windows, target_os = "macos", test))]
unsafe fn decode_seek_forward_with<D: SeekForwardDecoder>(
    decoder: &mut D,
    target: f64,
    timebase: f64,
) -> Result<D::Frame> {
    // Defer `present_committed()` (sws_scale / GPU upload) across skipped frames and present
    // only the single final frame selected at `target`.
    let mut adopted = false;
    loop {
        let next = match decoder.peek_next_time_sec() {
            Ok(next) => next,
            Err(err) => {
                // Keep presented software surface in sync with `cur_pts` if an earlier frame
                // was adopted without presenting, so a retry seek never returns stale pixels.
                if adopted {
                    let _ = decoder.present_committed();
                }
                return Err(err);
            }
        };
        let current = decoder.cur_time_sec();
        match next {
            NextFrameTime::At(next)
                if frame_is_due(current, target)
                    && !frame_is_due(next, target)
                    && next - current > CLIP_START_TAIL_TOLERANCE_SEC =>
            {
                return if adopted {
                    decoder.present_committed()
                } else {
                    Ok(decoder.cur_frame())
                };
            }
            NextFrameTime::Eof => {
                // Keep presented software surface synchronized with the last adopted PTS so
                // a subsequent plain `seek_to` never hits the same-frame fast path with stale
                // pixels (and clears fast-path state if presentation fails).
                if adopted {
                    let _ = decoder.present_committed();
                }
                return Ok(D::null_frame());
            }
            _ => {}
        }
        decoder.adopt_peek_without_present()?;
        adopted = true;
        if !matches!(next, NextFrameTime::At(pts) if pts < target - timebase * 0.5) {
            return decoder.present_committed();
        }
    }
}

/// Decode toward an indexed seek target, preserving the next frame when the target falls
/// between two sparse updates. Ordinary seeks still select the first frame at the target.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) unsafe fn decode_seek_forward(
    decoder: &mut Decoder,
    target: f64,
    timebase: f64,
) -> Result<*mut AVFrame> {
    decode_seek_forward_with(decoder, target, timebase)
}

/// Whether the frame a clip-start seek landed on (`current`) can stand in at
/// `target`, or `None` when only the first frame can tell. `hold_tail_sec` is how
/// far past the last frame the hold may reach.
pub(crate) fn accepts_clip_start(current: f64, target: f64, hold_tail_sec: f64) -> Option<bool> {
    if current <= target && target - current <= hold_tail_sec + 1e-6 {
        return Some(true);
    }
    if (target - current).abs() <= CLIP_START_TAIL_TOLERANCE_SEC + 1e-6 {
        return Some(true);
    }
    if current <= target {
        return Some(false);
    }
    None
}

/// How far before a clip start the next look-behind reaches, or `None` once the
/// previous window already reached `hole_reach_sec` or the stream start. The
/// first window is the tail margin; each later one doubles, so a stream held
/// without bound finds its last frame in a few seeks even when it delivered
/// nothing for minutes.
pub(crate) fn next_look_behind(back: f64, from: f64, hole_reach_sec: f64) -> Option<f64> {
    if from <= 0.0 || back >= hole_reach_sec {
        return None;
    }
    Some((back * 2.0).min(hole_reach_sec))
}

/// Whether a seek to `from` lands on a frame at or before `target`.
unsafe fn lands_by(decoder: &mut Decoder, from: f64, target: f64) -> Result<bool> {
    let frame = decoder.seek_to(from)?;
    Ok(!frame.is_null() && decoder.cur_time_sec() <= target)
}

/// Seek a clip start. `seek_to` rounds forward, so a cut inside a stretch where
/// the source delivered nothing lands on the NEXT update. ScreenCaptureKit
/// writes no frame at all while the screen does not change, so on macOS that
/// stretch can last minutes. Look behind for the last frame before the cut and
/// hold it, as playback and the rest of the walk do (`advance_decoder_to`),
/// without showing the future update early. `hold_tail_sec` limits the hold at EOF.
/// `hole_reach_sec` bounds the look-behind when a later frame confirms an interior gap.
/// A stream that only starts after the cut keeps the first-frame hold.
unsafe fn seek_clip_start(
    decoder: &mut Decoder,
    target: f64,
    hold_tail_sec: f64,
    hole_reach_sec: f64,
) -> Result<bool> {
    let frame = decoder.seek_to_or_last(target)?;
    if frame.is_null() {
        return Ok(false);
    }
    let current = decoder.cur_time_sec();
    if let Some(accepted) = accepts_clip_start(current, target, hold_tail_sec) {
        if !accepted && target - current <= hole_reach_sec + 1e-6 {
            // The decoder already holds the preceding frame. A timestamped frame
            // after the cut confirms an interior gap in the stream.
            return Ok(matches!(
                decoder.peek_next_time_sec()?,
                NextFrameTime::At(next) if !frame_is_due(next, target)
            ));
        }
        return Ok(accepted);
    }
    seek_before_gap(decoder, target, hole_reach_sec)
}

/// Recover a preceding frame after an indexed seek lands beyond an interior gap.
pub(crate) unsafe fn seek_before_gap(
    decoder: &mut Decoder,
    target: f64,
    hole_reach_sec: f64,
) -> Result<bool> {
    // `hi`: a seek there lands past the cut. `lo`: a seek there lands at or before it.
    let mut hi = target;
    let mut back = CLIP_START_TAIL_TOLERANCE_SEC;
    loop {
        let from = (target - back).max(0.0);
        if lands_by(decoder, from, target)? {
            // The last update before the cut is in [from, hi). Narrow that window to the
            // tail margin before decoding forward: on a long recording it can start minutes
            // before a still stretch, and decoding all of that would stall the export.
            let mut lo = from;
            while hi - lo > CLIP_START_TAIL_TOLERANCE_SEC {
                let mid = (lo + hi) / 2.0;
                if lands_by(decoder, mid, target)? {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            decoder.seek_to(lo)?;
            return advance_decoder_to(decoder, target, 0.0);
        }
        hi = from;
        match next_look_behind(back, from, hole_reach_sec) {
            Some(wider) => back = wider,
            None => break,
        }
    }
    // Nothing before the cut within reach. Distinguish a late stream origin from
    // a missing interior interval using the actual first frame, without changing
    // decoder timestamps or the normal seek path.
    let first = decoder.seek_to(0.0)?;
    Ok(!first.is_null() && decoder.cur_time_sec() > target)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameWalk {
    Continue,
    EndClip,
    StopTimeline,
}

/// Drive a single clip's lifecycle hooks (`on_clip_start` before frame 0, then
/// `emit_frame` over `speed_segments`, then `on_clip_end` with produced frames).
fn walk_clip_segments(
    clip_index: usize,
    source_end_sec: f64,
    speed_segments: &[SpeedSegment],
    frames: &mut u64,
    on_clip_start: &mut dyn FnMut(usize, f64, &[SpeedSegment]) -> Result<()>,
    mut emit_frame: impl FnMut(&mut u64, &SpeedSegment, u64) -> Result<FrameWalk>,
    on_clip_end: &mut dyn FnMut(usize, f64, u64, &[SpeedSegment]) -> Result<()>,
) -> Result<bool> {
    on_clip_start(clip_index, source_end_sec, speed_segments)?;
    let frames_before_clip = *frames;
    'clip_frames: for segment in speed_segments {
        for segment_frame in 0..segment.frame_count {
            match emit_frame(frames, segment, segment_frame)? {
                FrameWalk::Continue => *frames += 1,
                FrameWalk::EndClip => break 'clip_frames,
                FrameWalk::StopTimeline => return Ok(false),
            }
        }
    }
    on_clip_end(
        clip_index,
        source_end_sec,
        *frames - frames_before_clip,
        speed_segments,
    )?;
    Ok(true)
}

/// `walk_composited_timeline`, qui ne compose que les frames de sortie `only` (triées) quand il y
/// en a : les autres avancent le compteur sans décoder ni composer, et la marche s'arrête après
/// la dernière. Un flux sans pts fiable avance d'une frame par frame de sortie : sauter le rend
/// inexact, le cas est assez rare pour ne pas le traiter.
#[allow(clippy::too_many_arguments)]
unsafe fn walk_timeline(
    clips: &[ClipSource],
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    out_fps: i32,
    scene: &Option<Scene>,
    screen_decs: &mut HashMap<String, Decoder>,
    webcam_decs: &mut HashMap<String, Decoder>,
    only: Option<&[u64]>,
    on_clip_start: &mut dyn FnMut(usize, f64, &[SpeedSegment]) -> Result<()>,
    on_frame: &mut dyn FnMut(u64) -> Result<()>,
    on_clip_end: &mut dyn FnMut(usize, f64, u64, &[SpeedSegment]) -> Result<()>,
) -> Result<u64> {
    // La piste se charge même curseur MASQUÉ : le focus auto des zooms la suit, comme en preview
    // (qui la charge toujours). Sans elle, un zoom auto suivait en preview et restait figé à
    // l'export. Ce qui ne doit rien voir d'un curseur masqué a sa propre porte sur `cursor.show` :
    // le dessin (`cursor_alpha`), la parallaxe, l'impact du clic et l'orbite en focus auto.
    let cursor_enabled = scene.is_some();
    let cursor_smoothing = scene.as_ref().map(|s| s.cursor.smoothing).unwrap_or(0.0);
    // Keep the two most recently used track variants, keyed by file, turn and break set.
    let mut cursor_tracks: VecDeque<(String, Vec<f32>, CursorTrack)> = VecDeque::new();
    // `None`: the file has no readable telemetry, so it is not read again for the next clip.
    let mut raw_cursor_tracks: HashMap<String, Option<CursorTrack>> = HashMap::new();
    let mut cursor_active_path: Option<(String, Vec<f32>)> = None;

    let mut frames: u64 = 0;
    // Temps programme continu où commence le prochain clip : toute la timeline partage une
    // seule grille de frames (cf. `speed_segments_for_window`).
    let mut programme_sec = 0.0f64;

    // L'export doit être reproductible : deux rendus du même projet, les mêmes pixels. Cette
    // boucle avance aussi vite que la machine décode, sans rapport avec le temps réel, alors que
    // la segmentation est cadencée à l'horloge et calculée sur un worker — deux choix faits pour
    // la preview, et qui deviennent ici des bugs : le nombre de frames couvertes par un masque
    // suivrait la charge machine, et les premières frames sortiraient AVANT le premier masque,
    // donc avec le vrai arrière-plan de la webcam gravé dans le fichier.
    comp.set_segmentation_deterministic(true);
    comp.reset_segmentation_temporal();
    let mut webcam_frame_seq: u64 = 0;

    // Lookahead deterministic AI webcam segmentation pool: spawned ONLY for full exports when the
    // scene requests AI segmentation (zero overhead when Cutout is OFF or Chroma Key is ON!) and
    // at least one clip has an independent camera stream.
    let seg_model_path = only.is_none().then(|| {
        scene
            .as_ref()
            .and_then(|s| s.webcam_effect.as_ref())
            .filter(|e| e.needs_ai_segmentation())
            .and_then(|e| e.model_path.as_deref())
    }).flatten();
    let mut seg_prefetch = if let Some(model_path) = seg_model_path {
        if clips.iter().any(|c| clip_webcam_path(c).is_some())
            && crate::segmentation::runtime_available()
        {
            match ExportSegmentationPrefetch::spawn(std::path::Path::new(model_path)) {
                Ok(p) => Some(p),
                Err(e) => {
                    eprintln!("[segmentation] lookahead pool disabled (sync fallback): {e}");
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    'clips: for (clip_index, clip) in clips.iter().enumerate() {
        comp.reset_segmentation_temporal();
        webcam_frame_seq = webcam_frame_seq.wrapping_add(1);
        // A completed inspection must not open or seek an unrelated later clip.
        if let Some(only) = only {
            if only.last().is_none_or(|&last| frames > last) {
                break 'clips;
            }
        }
        // Le preset de layout est GLOBAL (un seul panneau pour toute la timeline) mais la
        // caméra est PAR CLIP : un projet mélange sans problème un enregistrement avec webcam
        // et un import qui n'en a pas. Le preset ne doit donc s'appliquer qu'aux clips qui ont
        // vraiment une caméra — sinon la boîte PiP est dessinée avec, derrière, le décodeur de
        // repli, c'est-à-dire l'écran lui-même recopié dans son propre coin (issue #248).
        // La preview vive fait exactement ça dans `live.rs` ; c'est ici l'équivalent export.
        // Source webcam, clé de cache et dessin de la PiP sont décidés ENSEMBLE, sinon
        // ils divergent :
        //
        //  - Un clip SANS caméra arrive avec un chemin webcam vide, que `Decoder::open`
        //    refuse. Le décodeur n'existe que parce que `compose_frame` échantillonne
        //    deux flux inconditionnellement, donc on lui redonne l'écran (même repli que
        //    `live.rs::open_and_seek_clip`) et la PiP n'est pas dessinée. Sans ça,
        //    exporter un projet sans caméra échouerait net — le cas le plus courant
        //    (issue #348).
        //  - La clé DOIT être le fichier réellement ouvert. Tous les clips sans caméra
        //    portent le même chemin vide : indexer dessus faisait que le deuxième
        //    récupérait le décodeur du premier, donc l'écran d'un AUTRE clip. Pas
        //    anodin même sans PiP, `webcam_available_duration` plus bas borne
        //    `source_end_sec` — un clip de 60s derrière un clip de 41s finissait à 41s.
        //  - Un chemin NON vide qui refuse de s'ouvrir n'est pas un repli : c'est une
        //    caméra que le document réclame et qu'on ne peut pas fournir. L'erreur
        //    remonte, comme avant l'ajout du repli. La rattraper par l'écran donnerait
        //    exactement #265 — `webcam_is_real` reste vrai pour ce chemin, donc l'écran
        //    serait recopié dans sa propre vignette.
        // Single-decoder screen-only path (`EXP-P0-2`): when a clip has no independent camera
        // (`!has_camera`), never open a second `Decoder` on `clip.screen` or decode every screen
        // frame twice. `compose_frame` receives `(sf, sf)` while `comp.set_has_webcam(false)`
        // suppresses PiP and webcam segmentation; the compositors also short-circuit `screen == webcam`
        // so zero redundant GPU copies or texture lookups occur. Multi-clip timelines transitioning
        // between screen-only and webcam clips re-evaluate `clip_webcam_path` per clip cleanly.
        let webcam_path = clip_webcam_path(clip);
        let has_camera = webcam_path.is_some();
        comp.set_has_webcam(has_camera);
        if !screen_decs.contains_key(&clip.screen) {
            screen_decs.insert(clip.screen.clone(), Decoder::open_for_export(&clip.screen, gpu)?);
        }
        if let Some(webcam_key) = webcam_path {
            if !webcam_decs.contains_key(webcam_key) {
                webcam_decs.insert(webcam_key.to_string(), Decoder::open_for_export(webcam_key, gpu)?);
            }
        }
        let sdec = screen_decs.get_mut(&clip.screen).unwrap();
        let mut wdec = webcam_path.and_then(|k| webcam_decs.get_mut(k));

        let screen_available_duration = sdec.available_duration_sec();
        let webcam_available_duration = wdec.as_ref().and_then(|d| d.available_duration_sec());
        if screen_available_duration.is_none()
            || (has_camera && webcam_available_duration.is_none())
        {
            eprintln!(
                "[pipeline] warning: clip #{}: stream duration unknown (screen={}, webcam={}); the requested bound {:.3}s cannot be fully checked",
                clip_index,
                screen_available_duration
                    .map(|v| format!("{v:.3}s"))
                    .unwrap_or_else(|| "unknown".to_string()),
                if has_camera {
                    webcam_available_duration
                        .map(|v| format!("{v:.3}s"))
                        .unwrap_or_else(|| "unknown".to_string())
                } else {
                    "none".to_string()
                },
                clip.source_end_sec,
            );
        }
        // Les bornes de clip sont en temps écran. La disponibilité webcam est donc translatée
        // par le même offset que le seek (`webcam_time = screen_time - offset`).
        let webcam_available_screen_end =
            webcam_available_duration.map(|duration| duration + clip.webcam_offset_sec);
        if has_camera && webcam_available_screen_end.is_some_and(|end| end + CLIP_START_TAIL_TOLERANCE_SEC < clip.source_start_sec) {
            bail!(
                "Cannot export clip {}: the camera video ends before this clip starts. Record the camera again or remove its track before exporting.",
                clip_index + 1,
            );
        }
        // Only the screen bounds the clip. A camera that ends first holds its last frame
        // (`advance_decoder_to`), as the preview does: the recorder stamps the camera with the
        // HUD's wall-clock length, a few hundred ms short of the native screen file, and
        // clamping to it cut that tail off every recorded take and shifted every later clip.
        let mut source_end_sec = clip.source_end_sec;
        if let Some(duration) = screen_available_duration {
            source_end_sec = source_end_sec.min(duration);
        }
        if source_end_sec + 1e-6 < clip.source_end_sec {
            eprintln!(
                "[pipeline] warning: clip #{} shortened by {:.3}s (requested end {:.3}s, available end {:.3}s; screen=\"{}\", webcam=\"{}\")",
                clip_index,
                clip.source_end_sec - source_end_sec,
                clip.source_end_sec,
                source_end_sec,
                clip.screen,
                clip.webcam,
            );
        }
        if source_end_sec <= clip.source_start_sec {
            continue;
        }

        let clip_scene = scene.as_ref().map(|base_scene| {
            base_scene.for_clip_window(clip_index, clip.source_start_sec, source_end_sec)
        });
        let speed_segments = speed_segments_for_window(
            clip_scene
                .as_ref()
                .map(|s| s.speed_regions.as_slice())
                .unwrap_or(&[]),
            clip.source_start_sec,
            source_end_sec,
            programme_sec,
            out_fps as f64,
        );
        // A turned clip is planned in what the viewer sees: its cursor track is the mirrored one.
        let turned = clip_scene.as_ref().is_some_and(|s| s.screen_turned());
        if clip_scene.is_some() {
            comp.set_scene(clip_scene);
        }

        // un seul seek keyframe, puis chaque décodeur avance selon son propre pts jusqu'aux
        // temps source demandés par les spans de vitesse.
        // La fin du clip est déjà bornée par la durée disponible : si le conteneur couvre le
        // début du clip, la dernière frame du flux écran peut être tenue jusque-là.
        let screen_hold_tail = if screen_available_duration.is_some_and(|d| d > clip.source_start_sec) {
            f64::INFINITY
        } else {
            CLIP_START_TAIL_TOLERANCE_SEC
        };
        if !seek_clip_start(sdec, clip.source_start_sec, screen_hold_tail, screen_hold_tail)
            .with_context(|| format!("Cannot export clip {}: could not read the screen video.", clip_index + 1))?
        {
            bail!("Cannot export clip {}: the screen video has no readable frame at the clip's start.", clip_index + 1);
        }
        let mut last_supplied_seg_seq: Option<u64> = None;
        if let Some(wdec) = wdec.as_deref_mut() {
            let webcam_start = (clip.source_start_sec - clip.webcam_offset_sec).max(0.0);
            let webcam_error = format!(
                "Cannot export clip {}: the camera video has no readable frame at the clip's start. Record the camera again or remove its track before exporting.",
                clip_index + 1
            );
            // A camera that stops for good is held only in the tail margin; one that resumes
            // after the cut is held across the hole, however long (see `seek_clip_start`).
            if !seek_clip_start(wdec, webcam_start, CLIP_START_TAIL_TOLERANCE_SEC, f64::INFINITY)
                .with_context(|| webcam_error.clone())?
            {
                bail!(webcam_error);
            }
            if let (Some(prefetch), Some(wpath)) = (seg_prefetch.as_mut(), webcam_path) {
                prefetch.start_clip(ClipPrefetchSpec {
                    webcam_path: wpath.to_string(),
                    webcam_start,
                    initial_pts_sec: wdec.cur_time_sec(),
                    webcam_offset_sec: clip.webcam_offset_sec,
                    speed_segments: speed_segments.clone(),
                    out_fps,
                    base_seq: webcam_frame_seq,
                });
            }
        } else if let Some(prefetch) = seg_prefetch.as_mut() {
            prefetch.stop_clip();
        }

        if cursor_enabled {
            // Keyed by file AND turn: the same file turned is another track. The raw file is read
            // once; the smoothed track is also keyed by where its spring restarts
            // (`Scene::cursor_breaks`, as in preview): one track for every chain of the file
            // unless two of them overlap, so one clip's start never resets the cursor inside
            // another clip on the same file.
            let raw_key = cursor_key(&clip.screen, turned);
            let breaks: Vec<f32> = scene
                .as_ref()
                .and_then(|s| s.cursor_breaks(clip_index))
                .map(|b| b.active_set().to_vec())
                .unwrap_or_default();
            let key = (raw_key.clone(), breaks.clone());
            if cursor_active_path.as_ref() != Some(&key) {
                let cached = cursor_tracks.iter().position(|(file, cuts, _)| {
                    *file == raw_key && *cuts == breaks
                });
                let entry = if let Some(index) = cached {
                    cursor_tracks.remove(index)
                } else {
                    let raw = raw_cursor_tracks.entry(raw_key.clone()).or_insert_with(|| {
                        let screen_path = std::path::Path::new(&clip.screen);
                        let mut candidates = vec![format!("{}.cursor.json", clip.screen)];
                        if let Some(stem) = screen_path.file_stem().and_then(|s| s.to_str()) {
                            if let Some(parent) = screen_path.parent() {
                                candidates.push(
                                    parent
                                        .join(format!("{stem}.cursor.json"))
                                        .to_string_lossy()
                                        .into_owned(),
                                );
                                candidates.push(
                                    parent
                                        .join("cursor.json")
                                        .to_string_lossy()
                                        .into_owned(),
                                );
                            }
                        }
                        candidates
                            .into_iter()
                            .find_map(|path| CursorTrack::load(&path, 0.0, 24.0 * 3600.0).ok())
                            .map(|raw| if turned { raw.turned() } else { raw })
                    });
                    raw.as_ref().map(|raw| {
                        if cursor_tracks.len() == 2 {
                            cursor_tracks.pop_back();
                        }
                        let track = raw.smoothed_with_breaks(cursor_smoothing, &breaks);
                        (raw_key, breaks, track)
                    })
                };
                if let Some(entry) = entry {
                    comp.set_cursor(entry.2.clone());
                    cursor_tracks.push_front(entry);
                    cursor_active_path = Some(key);
                } else {
                    comp.clear_cursor();
                    comp.set_cursor_time(None);
                    cursor_active_path = None;
                }
            }
        }

        let frames_before_clip = frames;
        let keep_walking = walk_clip_segments(
            clip_index,
            source_end_sec,
            &speed_segments,
            &mut frames,
            on_clip_start,
            |frames, segment, segment_frame| {
                // Drained every frame: the export runs on a thread macOS never drains (#1693).
                // SAFETY: a local guard dropped at the end of this scope, so pools pop in LIFO order.
                let _pool = unsafe { crate::autorelease::FramePool::new() };
                let target_source_time = segment.source_time(segment_frame, out_fps as f64);
                let mut webcam_caught_up = false;
                if let Some(only) = only {
                    if only.last().is_none_or(|&last| *frames > last) {
                        return Ok(FrameWalk::StopTimeline);
                    }
                    if only.binary_search(frames).is_err() {
                        return Ok(FrameWalk::Continue);
                    }
                    catch_up(sdec, target_source_time, clip.source_start_sec)?;
                    if let Some(wdec) = wdec.as_deref_mut() {
                        catch_up(
                            wdec,
                            target_source_time - clip.webcam_offset_sec,
                            (clip.source_start_sec - clip.webcam_offset_sec).max(0.0),
                        )?;
                        webcam_caught_up = true;
                    }
                }
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::DecodeScreen);
                    if !advance_decoder_to(sdec, target_source_time, 0.0)? {
                        return Ok(FrameWalk::EndClip);
                    }
                }
                let sf = sdec.cur_frame();
                if sf.is_null() {
                    return Ok(FrameWalk::EndClip);
                }
                let mut webcam_has_frame = false;
                let mut webcam_pts_sec = 0.0f64;
                let wf = if let Some(wdec) = wdec.as_deref_mut() {
                    let advanced = {
                        let _p =
                            crate::export_probe::scope(crate::export_probe::Stage::DecodeWebcam);
                        let (ok, adv) = advance_decoder_to_tracking(
                            wdec,
                            target_source_time,
                            clip.webcam_offset_sec,
                        )?;
                        if !ok {
                            return Ok(FrameWalk::EndClip);
                        }
                        adv
                    };
                    if webcam_caught_up || advanced {
                        webcam_frame_seq = webcam_frame_seq.wrapping_add(1);
                    }
                    webcam_has_frame = true;
                    webcam_pts_sec = wdec.cur_time_sec();
                    let wf = wdec.cur_frame();
                    if wf.is_null() {
                        return Ok(FrameWalk::EndClip);
                    }
                    wf
                } else {
                    sf
                };

                if webcam_has_frame {
                    if let Some(prefetch) = seg_prefetch.as_mut() {
                        if last_supplied_seg_seq != Some(webcam_frame_seq) {
                            if let Some(mask) =
                                prefetch.take_mask_for(webcam_frame_seq, webcam_pts_sec)
                            {
                                comp.set_webcam_mask_rgba16f(
                                    &mask.gf_rgba16f,
                                    mask.width,
                                    mask.height,
                                )?;
                                comp.mark_segmentation_mask_supplied(webcam_frame_seq);
                                last_supplied_seg_seq = Some(webcam_frame_seq);
                            } else {
                                prefetch.stop_clip();
                            }
                        }
                    }
                }
                comp.set_segmentation_webcam_frame_id(if webcam_has_frame {
                    Some(webcam_frame_seq)
                } else {
                    None
                });
                comp.set_timeline_time(Some(target_source_time as f32));
                // Le temps de SORTIE, lui, ne saute ni aux coupes ni aux clips. Même
                // arithmétique (f64 puis f32) que `ProgrammeClock::at` côté preview.
                comp.set_programme_time(Some((*frames as f64 / out_fps as f64) as f32));
                if cursor_enabled && cursor_active_path.is_some() {
                    comp.set_cursor_time(Some(target_source_time as f32));
                }
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::Compose);
                    comp.compose_frame(sf, wf, *frames as f32, cfg)?;
                }

                on_frame(*frames)?;
                Ok(FrameWalk::Continue)
            },
            on_clip_end,
        )?;
        if !keep_walking {
            break 'clips;
        }

        let planned: u64 = speed_segments.iter().map(|s| s.frame_count).sum();
        // Un clip coupé court (décodeur vide) laisse la grille en avance sur le compteur : le
        // clip suivant repart du compteur réel.
        programme_sec = match speed_segments.last() {
            Some(last) if frames - frames_before_clip == planned => last.output_end_sec(),
            Some(_) => frames as f64 / out_fps as f64,
            None => programme_sec,
        };
    }

    comp.set_cursor_time(None);
    comp.set_timeline_time(None);
    comp.set_programme_time(None);
    comp.set_segmentation_webcam_frame_id(None);
    // Le compositeur est réutilisé par la preview après un export : lui rendre sa cadence.
    comp.set_segmentation_deterministic(false);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::{
        accepts_clip_start, cover_container_duration, frame_step, next_look_behind, FrameStep,
        NextFrameTime, RenderedFrame, CLIP_START_TAIL_TOLERANCE_SEC,
    };

    /// A screen still for ten minutes before a cut at 20 min: the look-behind widens until it
    /// reaches the last update, in a handful of seeks, and stops at the stream start.
    #[test]
    fn an_unbounded_look_behind_widens_to_the_stream_start() {
        let target = 1_200.0;
        let mut back = CLIP_START_TAIL_TOLERANCE_SEC;
        let mut seeks = 1;
        while target - back > 600.0 {
            back = next_look_behind(back, target - back, f64::INFINITY).expect("keeps widening");
            seeks += 1;
        }
        assert!(seeks <= 12, "{seeks} seeks");
        assert_eq!(next_look_behind(2_048.0, 0.0, f64::INFINITY), None);
    }

    /// A screen whose container stops short of the clip keeps the single tail-margin look-behind.
    #[test]
    fn a_bounded_look_behind_stops_at_the_tail_margin() {
        assert_eq!(
            next_look_behind(CLIP_START_TAIL_TOLERANCE_SEC, 9.5, CLIP_START_TAIL_TOLERANCE_SEC),
            None
        );
        assert_eq!(next_look_behind(0.5, 9.5, 1.5), Some(1.0));
        assert_eq!(next_look_behind(1.0, 9.0, 1.5), Some(1.5));
        assert_eq!(next_look_behind(1.5, 8.5, 1.5), None);
    }

    /// Le fichier signalé, clip 5–15 s : la seule frame est à 0 s, le conteneur couvre le clip.
    /// Elle doit être tenue, pas refusée comme une queue de flux tronquée.
    #[test]
    fn a_clip_after_the_only_frame_holds_it_when_the_container_covers_it() {
        assert_eq!(accepts_clip_start(0.0, 5.0, f64::INFINITY), Some(true));
    }

    /// Sans conteneur pour la couvrir (webcam, durée inconnue), la queue reste bornée.
    #[test]
    fn a_bounded_hold_still_refuses_a_distant_last_frame() {
        assert_eq!(accepts_clip_start(0.0, 5.0, CLIP_START_TAIL_TOLERANCE_SEC), Some(false));
        assert_eq!(accepts_clip_start(9.8, 10.2, CLIP_START_TAIL_TOLERANCE_SEC), Some(true));
    }

    /// Une frame FUTURE lointaine (trou intérieur ou origine tardive) ne profite pas du hold
    /// illimité : c'est la première frame qui tranche.
    #[test]
    fn an_unbounded_hold_does_not_accept_a_distant_future_frame() {
        assert_eq!(accepts_clip_start(20.0, 15.0, f64::INFINITY), None);
    }

    /// Le fichier signalé : une frame (0,067 s) de vidéo, 87,38 s de conteneur. Le clip ne doit
    /// être ni raccourci à une frame ni écarté.
    #[test]
    fn a_one_frame_video_stream_is_covered_by_the_container() {
        assert_eq!(cover_container_duration(Some(40.0 / 600.0), 87_380_000), Some(87.38));
    }

    #[test]
    fn a_normal_file_keeps_its_stream_duration() {
        assert_eq!(cover_container_duration(Some(10.0), 10_000_000), Some(10.0));
        assert_eq!(cover_container_duration(Some(10.0), 9_990_000), Some(10.0));
    }

    #[test]
    fn an_unknown_side_falls_back_to_the_other() {
        assert_eq!(cover_container_duration(None, 5_000_000), Some(5.0));
        assert_eq!(cover_container_duration(Some(5.0), i64::MIN), Some(5.0));
        assert_eq!(cover_container_duration(None, i64::MIN), None);
    }

    /// La cadence de lecture, en une phrase : à 24 fps, une seconde réelle doit adopter 24
    /// frames et pas une de plus. Le bug d'origine (un pas fixe de 1/60 s, une frame par
    /// pas) en consommait 60, soit 2,5× trop vite — c'est ce que ce test verrouille.
    fn frames_committed_over(fps: f64, window_sec: f64) -> usize {
        let mut committed = 0usize;
        // La frame 0 est déjà la frame courante : on compte ce qui est ADOPTÉ ensuite.
        // Le pts est recalculé depuis un index entier plutôt qu'accumulé, sinon la dérive
        // flottante fausse le compte au bout de quelques dizaines de frames.
        let mut index = 1u64;
        // Une cible qui avance au temps réel, échantillonnée à 60 Hz comme le thread de rendu.
        let ticks = (window_sec * 60.0).round() as usize;
        for tick in 1..=ticks {
            let target = tick as f64 / 60.0;
            loop {
                let pts = index as f64 / fps;
                match frame_step(NextFrameTime::At(pts), 0.0, target) {
                    FrameStep::Commit => {
                        committed += 1;
                        index += 1;
                    }
                    _ => break,
                }
            }
        }
        committed
    }

    #[test]
    fn plays_a_24fps_source_at_24_frames_per_second() {
        assert_eq!(frames_committed_over(24.0, 1.0), 24);
        assert_eq!(frames_committed_over(24.0, 2.0), 48);
    }

    #[test]
    fn plays_a_60fps_source_at_60_frames_per_second() {
        // Le cas qui tombait juste par hasard avant le correctif.
        assert_eq!(frames_committed_over(60.0, 1.0), 60);
    }

    #[test]
    fn plays_a_30fps_source_at_30_frames_per_second() {
        assert_eq!(frames_committed_over(30.0, 1.0), 30);
    }

    #[test]
    fn holds_a_frame_that_is_not_due_yet() {
        assert_eq!(frame_step(NextFrameTime::At(0.5), 0.0, 0.4), FrameStep::Hold);
    }

    #[test]
    fn adopts_a_frame_whose_pts_is_exactly_the_target() {
        // « la DERNIÈRE frame dont le pts est ≤ t » : l'égalité est due.
        assert_eq!(frame_step(NextFrameTime::At(0.4), 0.0, 0.4), FrameStep::Commit);
    }

    #[test]
    fn a_sparse_source_holds_across_its_gap() {
        // ScreenCaptureKit ne livre rien tant que l'écran ne bouge pas : la frame suivante
        // peut être 10 s plus loin. Elle ne doit surtout pas être adoptée à la seconde 1.
        assert_eq!(frame_step(NextFrameTime::At(10.0), 0.0, 1.0), FrameStep::Hold);
        assert_eq!(frame_step(NextFrameTime::At(10.0), 0.0, 10.0), FrameStep::Commit);
    }

    #[test]
    fn aligns_fractional_frame_boundaries_after_a_clip_change() {
        // At 30 fps, frame 42 is 0.4 s into a clip starting at 1 s.
        // Frame 10 of its 25 fps camera is due at the same instant.
        let target = 42.0 / 30.0 - 1.0;
        assert_eq!(
            frame_step(NextFrameTime::At(10.0 / 25.0), 0.0, target),
            FrameStep::Commit
        );
        assert_eq!(
            frame_step(NextFrameTime::At(0.3), 0.1, target),
            FrameStep::Commit
        );
        assert_eq!(
            frame_step(NextFrameTime::At(0.400001), 0.0, target),
            FrameStep::Hold
        );
    }

    #[test]
    fn offset_moves_the_webcam_into_the_screen_clock() {
        // webcam + offset = écran : à offset 2 s, une frame webcam à 0.5 s vaut 2.5 s écran.
        assert_eq!(frame_step(NextFrameTime::At(0.5), 2.0, 2.4), FrameStep::Hold);
        assert_eq!(frame_step(NextFrameTime::At(0.5), 2.0, 2.5), FrameStep::Commit);
    }

    #[test]
    fn eof_holds_the_last_frame_instead_of_ending_the_clip() {
        // Le changement de comportement à l'export, verrouillé : un clip dont la fenêtre
        // déclarée dépasse le dernier pts réel occupe toute sa fenêtre en tenant sa
        // dernière image, au lieu de s'arrêter net et de décaler l'audio du clip suivant.
        assert_eq!(frame_step(NextFrameTime::Eof, 0.0, 1_000.0), FrameStep::Hold);
    }

    #[test]
    fn an_unusable_pts_advances_exactly_one_frame() {
        // Régression : `peek_next_time_sec` renvoyait `0.0` pour un pts inexploitable, et
        // `0.0` est toujours ≤ à la cible — le flux se vidait jusqu'à l'EOF d'un seul coup.
        assert_eq!(frame_step(NextFrameTime::Unknown, 0.0, 0.0), FrameStep::CommitAndStop);
        assert_eq!(
            frame_step(NextFrameTime::Unknown, 0.0, 1_000.0),
            FrameStep::CommitAndStop
        );
    }

    /// La frame rendue devient l'image de getFrames : un JPEG réduit à la largeur demandée, au
    /// ratio de la sortie, et seulement réduit.
    #[test]
    fn a_rendered_frame_becomes_a_jpeg_no_wider_than_asked() {
        let frame = |w: u32, h: u32| RenderedFrame { index: 3, width: w, height: h, rgba: vec![200; (w * h * 4) as usize] };
        let (w, h, jpeg) = frame(64, 32).to_jpeg(16).expect("jpeg");
        assert_eq!((w, h), (16, 8));
        let decoded = image::load_from_memory(&jpeg).expect("decode");
        assert_eq!((decoded.width(), decoded.height()), (16, 8));
        assert_eq!(frame(8, 4).to_jpeg(16).expect("jpeg").0, 8, "jamais agrandie");
        let short = RenderedFrame { index: 0, width: 8, height: 4, rgba: vec![0; 10] };
        assert!(short.to_jpeg(16).is_err(), "une relecture incomplète est une erreur");
    }

    #[test]
    fn on_clip_start_fires_before_frame_zero_and_on_clip_end_reports_produced_frames() {
        use super::{walk_clip_segments, FrameWalk};
        use crate::regions::speed_segments_for_window;
        use std::cell::RefCell;

        let events: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let mut frames = 0u64;
        let segs0 = speed_segments_for_window(&[], 0.0, 0.1, 0.0, 30.0);
        let segs1 = speed_segments_for_window(&[], 0.0, 0.1, 0.1, 30.0);
        assert_eq!(segs0.iter().map(|s| s.frame_count).sum::<u64>(), 3);

        // Clip 0 renders all 3 frames; clip 1 truncates early after 1 frame.
        walk_clip_segments(
            0,
            0.1,
            &segs0,
            &mut frames,
            &mut |clip_idx, source_end, segs| {
                events.borrow_mut().push(format!("start:{clip_idx}:{source_end:.1}:{}", segs.len()));
                Ok(())
            },
            |f, _, _| {
                events.borrow_mut().push(format!("frame:{}", *f));
                Ok(FrameWalk::Continue)
            },
            &mut |clip_idx, _, count, _| {
                events.borrow_mut().push(format!("end:{clip_idx}:{count}"));
                Ok(())
            },
        )
        .unwrap();

        walk_clip_segments(
            1,
            0.1,
            &segs1,
            &mut frames,
            &mut |clip_idx, source_end, segs| {
                events.borrow_mut().push(format!("start:{clip_idx}:{source_end:.1}:{}", segs.len()));
                Ok(())
            },
            |f, _, seg_frame| {
                if seg_frame == 1 {
                    return Ok(FrameWalk::EndClip);
                }
                events.borrow_mut().push(format!("frame:{}", *f));
                Ok(FrameWalk::Continue)
            },
            &mut |clip_idx, _, count, _| {
                events.borrow_mut().push(format!("end:{clip_idx}:{count}"));
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(
            *events.borrow(),
            vec![
                "start:0:0.1:1",
                "frame:0",
                "frame:1",
                "frame:2",
                "end:0:3",
                "start:1:0.1:1",
                "frame:3",
                "end:1:1",
            ]
        );
        assert_eq!(frames, 4);
    }

    #[test]
    fn screen_only_clips_skip_webcam_decoder_and_multi_clip_transitions_stay_isolated() {
        use super::clip_webcam_path;
        use crate::pipeline::ClipSource;
        use std::collections::HashSet;

        let clip = |screen: &str, webcam: &str| ClipSource {
            screen: screen.to_string(),
            webcam: webcam.to_string(),
            source_start_sec: 0.0,
            source_end_sec: 5.0,
            webcam_offset_sec: 0.0,
            has_audio: false,
        };

        // Screen-only variants: empty, whitespace, or identical to screen path.
        assert_eq!(clip_webcam_path(&clip("/rec/a.mp4", "")), None);
        assert_eq!(clip_webcam_path(&clip("/rec/a.mp4", "   ")), None);
        assert_eq!(clip_webcam_path(&clip("/rec/a.mp4", "/rec/a.mp4")), None);
        assert_eq!(clip_webcam_path(&clip("/rec/a.mp4", "/rec/A.MP4")), None);

        // Real webcam clip returns its distinct camera path.
        assert_eq!(
            clip_webcam_path(&clip("/rec/a.mp4", "/rec/a-cam.mp4")),
            Some("/rec/a-cam.mp4")
        );

        // Multi-clip timeline transitioning: screen-only -> webcam -> screen-only (same file) -> webcam.
        // Screen-only clips must NEVER populate `webcam_decs` with `clip.screen`!
        let timeline = [
            clip("/rec/take1.mp4", ""),
            clip("/rec/take2.mp4", "/rec/take2-cam.mp4"),
            clip("/rec/take2.mp4", ""),
            clip("/rec/take1.mp4", "/rec/take1-cam.mp4"),
        ];
        let mut opened_screen: HashSet<String> = HashSet::new();
        let mut opened_webcam: HashSet<String> = HashSet::new();
        let mut has_cam_flags = Vec::new();
        for c in &timeline {
            opened_screen.insert(c.screen.clone());
            let wpath = clip_webcam_path(c);
            has_cam_flags.push(wpath.is_some());
            if let Some(w) = wpath {
                opened_webcam.insert(w.to_string());
            }
        }
        assert_eq!(has_cam_flags, vec![false, true, false, true]);
        assert_eq!(opened_screen.len(), 2);
        assert_eq!(opened_webcam.len(), 2);
        assert!(!opened_webcam.contains("/rec/take1.mp4"));
        assert!(!opened_webcam.contains("/rec/take2.mp4"));
        assert!(opened_webcam.contains("/rec/take1-cam.mp4"));
        assert!(opened_webcam.contains("/rec/take2-cam.mp4"));
    }

    #[test]
    fn decode_seek_forward_defers_present_until_final_target_frame() {
        use super::{decode_seek_forward_with, SeekForwardDecoder};

        struct MockSeekDecoder {
            frames: Vec<NextFrameTime>,
            next_idx: usize,
            cur_pts: f64,
            cur_pts_fast_path: Option<f64>,
            cur_presented: Option<f64>,
            peeked: Option<NextFrameTime>,
            adopt_calls: usize,
            present_calls: usize,
            fail_on_peek_idx: Option<usize>,
            fail_present: bool,
        }

        impl MockSeekDecoder {
            fn new(initial_pts: f64, upcoming: Vec<NextFrameTime>) -> Self {
                Self {
                    frames: upcoming,
                    next_idx: 0,
                    cur_pts: initial_pts,
                    cur_pts_fast_path: Some(initial_pts),
                    cur_presented: Some(initial_pts),
                    peeked: None,
                    adopt_calls: 0,
                    present_calls: 0,
                    fail_on_peek_idx: None,
                    fail_present: false,
                }
            }

            /// Simulates `Decoder::seek_to`'s same-frame fast path (`cur_pts_fast_path`).
            fn same_frame_fast_path(&self, target: f64) -> Option<f64> {
                let pts = self.cur_pts_fast_path?;
                ((pts - target).abs() < 1e-6).then_some(self.cur_presented?)
            }
        }

        impl SeekForwardDecoder for MockSeekDecoder {
            type Frame = Option<f64>;

            unsafe fn peek_next_time_sec(&mut self) -> anyhow::Result<NextFrameTime> {
                if self.peeked.is_none() {
                    if self.fail_on_peek_idx == Some(self.next_idx) {
                        anyhow::bail!("simulated peek decode error at idx {}", self.next_idx);
                    }
                    let next = self
                        .frames
                        .get(self.next_idx)
                        .copied()
                        .unwrap_or(NextFrameTime::Eof);
                    if self.next_idx < self.frames.len() {
                        self.next_idx += 1;
                    }
                    self.peeked = Some(next);
                }
                Ok(self.peeked.unwrap())
            }

            unsafe fn cur_time_sec(&self) -> f64 {
                self.cur_pts
            }

            unsafe fn cur_frame(&self) -> Self::Frame {
                self.cur_presented
            }

            unsafe fn adopt_peek_without_present(&mut self) -> anyhow::Result<()> {
                let p = self
                    .peeked
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("adopt without peek"))?;
                if let NextFrameTime::At(t) = p {
                    self.cur_pts = t;
                    self.cur_pts_fast_path = Some(t);
                }
                self.adopt_calls += 1;
                Ok(())
            }

            unsafe fn present_committed(&mut self) -> anyhow::Result<Self::Frame> {
                self.present_calls += 1;
                if self.fail_present {
                    self.cur_pts_fast_path = None;
                    anyhow::bail!("simulated CPU presentation failure");
                }
                self.cur_presented = Some(self.cur_pts);
                self.cur_pts_fast_path = Some(self.cur_pts);
                Ok(self.cur_presented)
            }

            fn null_frame() -> Self::Frame {
                None
            }
        }

        let tb = 1.0 / 90_000.0;

        // 1. Skipping 9 intermediate frames to reach frame 10 adopts 10 times but presents ONCE.
        let upcoming: Vec<NextFrameTime> = (1..=12)
            .map(|i| NextFrameTime::At(i as f64 / 30.0))
            .collect();
        let mut dec = MockSeekDecoder::new(0.0, upcoming);
        let out = unsafe { decode_seek_forward_with(&mut dec, 10.0 / 30.0, tb) }.unwrap();
        assert!((out.unwrap() - 10.0 / 30.0).abs() < 1e-9);
        assert_eq!(dec.adopt_calls, 10);
        assert_eq!(dec.present_calls, 1, "skipped frames must not trigger present");

        // 2. Sparse gap immediately after current frame holds without extra present.
        let mut sparse0 = MockSeekDecoder::new(0.0, vec![NextFrameTime::At(5.0)]);
        let out0 = unsafe { decode_seek_forward_with(&mut sparse0, 1.0, tb) }.unwrap();
        assert_eq!(out0, Some(0.0));
        assert_eq!(sparse0.adopt_calls, 0);
        assert_eq!(sparse0.present_calls, 0);

        // 3. Sparse gap after skipping 2 frames presents the newly adopted held frame ONCE.
        let mut sparse2 = MockSeekDecoder::new(
            0.0,
            vec![
                NextFrameTime::At(0.1),
                NextFrameTime::At(0.2),
                NextFrameTime::At(5.0),
            ],
        );
        let out2 = unsafe { decode_seek_forward_with(&mut sparse2, 1.0, tb) }.unwrap();
        assert_eq!(out2, Some(0.2));
        assert_eq!(sparse2.adopt_calls, 2);
        assert_eq!(sparse2.present_calls, 1);

        // 4. EOF before target returns null while synchronizing presentation to the last adopted
        // frame once (keeping last PTS intact and preventing stale pixels on plain `seek_to`).
        let mut eof_dec = MockSeekDecoder::new(
            0.0,
            vec![NextFrameTime::At(0.1), NextFrameTime::At(0.2)],
        );
        let out_eof = unsafe { decode_seek_forward_with(&mut eof_dec, 1.0, tb) }.unwrap();
        assert_eq!(out_eof, None);
        assert_eq!(eof_dec.adopt_calls, 2);
        assert_eq!(eof_dec.present_calls, 1);
        assert!((eof_dec.cur_pts - 0.2).abs() < 1e-9);
        assert_eq!(eof_dec.same_frame_fast_path(0.2), Some(0.2));

        // 5. Unknown PTS adopts and presents once, then stops immediately.
        let mut unk_dec = MockSeekDecoder::new(0.0, vec![NextFrameTime::Unknown]);
        let out_unk = unsafe { decode_seek_forward_with(&mut unk_dec, 1.0, tb) }.unwrap();
        assert_eq!(out_unk, Some(0.0));
        assert_eq!(unk_dec.adopt_calls, 1);
        assert_eq!(unk_dec.present_calls, 1);

        // 6. Peek error after adopting intermediate frames synchronizes presentation before
        // propagating Err so a subsequent same-frame fast-path seek never returns stale pixels.
        let mut err_after_adopt = MockSeekDecoder::new(
            0.0,
            vec![
                NextFrameTime::At(0.1),
                NextFrameTime::At(0.2),
                NextFrameTime::At(0.3),
            ],
        );
        err_after_adopt.fail_on_peek_idx = Some(2);
        assert!(unsafe { decode_seek_forward_with(&mut err_after_adopt, 0.3, tb) }.is_err());
        assert_eq!(err_after_adopt.adopt_calls, 2);
        assert_eq!(err_after_adopt.present_calls, 1);
        assert_eq!(err_after_adopt.same_frame_fast_path(0.2), Some(0.2));

        // 7. When BOTH peek fails AND recovery `present_committed()` fails, fast-path state is
        // invalidated so a retry seek to 0.2 cannot return stale frame 0.0.
        let mut double_err = MockSeekDecoder::new(
            0.0,
            vec![
                NextFrameTime::At(0.1),
                NextFrameTime::At(0.2),
                NextFrameTime::At(0.3),
            ],
        );
        double_err.fail_on_peek_idx = Some(2);
        double_err.fail_present = true;
        assert!(unsafe { decode_seek_forward_with(&mut double_err, 0.3, tb) }.is_err());
        assert_eq!(double_err.adopt_calls, 2);
        assert_eq!(double_err.present_calls, 1);
        assert_eq!(double_err.same_frame_fast_path(0.2), None);

        // 8. Peek error on first iteration (before any adoption) does not redundantly present.
        let mut err_first = MockSeekDecoder::new(0.0, vec![NextFrameTime::At(0.1)]);
        err_first.fail_on_peek_idx = Some(0);
        assert!(unsafe { decode_seek_forward_with(&mut err_first, 0.3, tb) }.is_err());
        assert_eq!(err_first.adopt_calls, 0);
        assert_eq!(err_first.present_calls, 0);
        assert_eq!(err_first.same_frame_fast_path(0.0), Some(0.0));
    }
}
