//! Pipeline ffmpeg côté macOS — VideoToolbox (HW) + libopenh264 (software).
//!
//! Équivalent macOS de `pipeline_windows.rs` (D3D11VA + h264_amf zero-copy).
//! Exporte la même surface publique : `Stats`, `FrameGuard`, `Decoder`, `VideoEncoder`,
//! `ExportCodec`, `ExportParams`, `ClipSource`, et les points d'entrée `decode_frame_n`,
//! `run_c0`, `run_preview_bench`, `run_composited`, `run_composited_multi`,
//! `probe_frame_count`.
//!
//! # Frame seam — adaptation macOS
//!
//! VideoToolbox pose `AV_PIX_FMT_VIDEOTOOLBOX` sur les frames qu'il rend — le pointeur
//! `CVPixelBufferRef` est dans `data[3]`, pas `data[0]` comme D3D11VA. Notre convention
//! de pose du seam est donc :
//!
//!   - **VideoToolbox hwaccel** (matériel, le chemin normal) : `format = AV_PIX_FMT_VIDEOTOOLBOX`,
//!     `data[3]` porte le `CVPixelBufferRef`. `compositor_macos::nv12_srvs` détecte ce format
//!     et lit `data[3]` au lieu de `data[0]`.
//!   - **Software decode** (rare — codecs hors-session VideoToolbox, par ex. VP9/AV1)
//!     via `mac_frames::CpuFrames::present` : `format = AV_PIX_FMT_D3D11` (sentinel),
//!     `data[0]` porte le `CVPixelBufferRef`. Symétrique avec `cpu_frames_windows.rs`.
//!
//! Les deux aboutissent au même `CVPixelBufferRef` (IOSurface-backed) consommé par
//! `CVMetalTextureCacheCreateTextureFromImage` côté Metal.
//!
//! # Encodeur
//!
//! `ExportCodec::candidates()` côté macOS met `h264_videotoolbox` / `hevc_videotoolbox`
//! en tête de liste (équivalent de `h264_amf` zero-copy côté Windows). VideoToolbox
//! produit du H.264/H.265 avec accélération matérielle — c'est la même chose que les
//! décodeurs, symétrique.

use crate::audio::{assemble_export_audio, build_audio_concat_plan, AacEncoder, PlanarPcm};
use crate::audio_jobs::{decode_and_stretch_clip_audio, ClipAudioJobs};
use crate::compositor::Compositor;
use crate::d3d::Gpu;
use crate::export_control::{with_validated_mp4_output, ExportControl};
use crate::timeline_walk::NextFrameTime;
use anyhow::{anyhow, bail, Result};
use std::ffi::{c_void, CString};
use std::path::Path;
use std::ptr;

/// Identique à `pipeline_windows::Stats`. Voir la doc là-bas pour la sémantique.
pub struct Stats {
    pub frames: u64,
    pub wall_s: f64,
    pub fps: f64,
    pub video_duration_s: f64,
}

/// Garde RAII sur une AVFrame (la libère au Drop). Identique à
/// `pipeline_windows::FrameGuard`.
pub struct FrameGuard(pub *mut crate::ffi::AVFrame);

impl Drop for FrameGuard {
    fn drop(&mut self) {
        unsafe { crate::ffi::av_frame_free(&mut self.0) };
    }
}

/// Garde RAII sur le conteneur de sortie : ferme son fichier puis le libère au Drop, `?` compris.
/// Une annulation est une sortie ordinaire de l'export : sans elle, chaque export annulé
/// laisserait derrière lui un descripteur ouvert et le contexte du muxer.
struct OutputGuard(*mut crate::ffi::AVFormatContext);

impl Drop for OutputGuard {
    fn drop(&mut self) {
        unsafe {
            let mut pb = crate::ffi::sn_fmt_get_pb(self.0);
            if !pb.is_null() {
                crate::ffi::avio_closep(&mut pb);
                crate::ffi::sn_fmt_set_pb(self.0, ptr::null_mut());
            }
            crate::ffi::avformat_free_context(self.0);
        }
    }
}

/// Garde RAII sur un AVPacket (le libère au Drop). Identique à `pipeline_windows::PacketGuard`.
struct PacketGuard(*mut crate::ffi::AVPacket);

impl Drop for PacketGuard {
    fn drop(&mut self) {
        unsafe { crate::ffi::av_packet_free(&mut self.0) };
    }
}

/// Au-delà de cette distance vers l'avant, `Decoder::seek_to` repart d'une image clé
/// plutôt que de dérouler. Identique à `pipeline_windows::SEEK_FORWARD_MAX_SEC` — le
/// seuil dépend du GOP des captures, pas du backend de décodage.
const SEEK_FORWARD_MAX_SEC: f64 = 0.5;

/// Pourquoi ce décodeur est ouvert. La preview et l'export ne demandent pas la même chose
/// au décodeur. Sur macOS ils prennent aujourd'hui le même backend (logiciel pour le H.264
/// 8 bits, cf. `open_with`), mais l'intention reste journalisée pour les rapports de bug.
///
/// La preview lit au temps réel : il lui suffit de tenir la cadence, et elle scrube, donc la
/// latence d'un seek pèse plus que le débit. Une marche d'export déroule aussi vite que la
/// machine le permet — c'est du débit pur, et l'arbitrage n'est pas le même.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DecodeIntent {
    /// Lecture temps réel (`live.rs`).
    Preview,
    /// Marche d'export (`timeline_walk`, `gif_export`).
    Export,
}

/// Décodeur ffmpeg — câblage VideoToolbox (et repli logiciel pour les codecs hors-session).
/// Cf. `pipeline_windows::Decoder` pour la version D3D11VA. Mêmes champs publics pour
/// que `live.rs::Player` reste portable ; les détails internes (hw_device_ctx, format
/// hw, etc.) sont spécifiques à VideoToolbox.
pub struct Decoder {
    fmt: *mut crate::ffi::AVFormatContext,
    dctx: *mut crate::ffi::AVCodecContext,
    /// `AVBufferRef` pour le `AVHWDeviceContext` VideoToolbox. Null en backend CPU.
    hwdev: *mut crate::ffi::AVBufferRef,
    vidx: i32,
    pkt: *mut crate::ffi::AVPacket,
    frame: *mut crate::ffi::AVFrame,
    sent_eof: bool,
    /// PTS de la frame actuellement décodée dans `frame`, ou `None` si l'état du décodeur
    /// vient d'être jeté (ouverture, seek). Sert au chemin rapide de `seek_to` — symétrique
    /// de `pipeline_windows::Decoder::cur_pts`.
    cur_pts: Option<i64>,
    /// FFmpeg can reject a VideoToolbox session at first packet even when the
    /// codec advertises hardware support. Only the actual decoded surface
    /// determines whether Metal needs the NV12 conversion. Pixel buffers and
    /// swscale are allocated lazily on the first software frame.
    cpu: crate::mac_frames::CpuFrames,
    presenting_videotoolbox: bool,
    /// Buffer de lookahead pour `peek_next_time_sec` : une frame décodée à l'avance, pas
    /// encore promue en frame courante. Sépare "voir le pts de la frame suivante" de
    /// "l'adopter" — condition de la sémantique "hold" (cf. `timeline_walk::advance_decoder_to`
    /// et `live::Player::step`) : sans ce second buffer, `avcodec_receive_frame` écraserait
    /// `frame` avant qu'on ait pu décider si son pts est déjà dû.
    peek_frame: *mut crate::ffi::AVFrame,
    /// `true` si `peek_frame` porte une frame décodée en attente de `commit_peek`.
    has_peek: bool,
}

impl Decoder {
    /// Ouvre pour la PREVIEW. Signature conservée pour tous les appelants existants.
    pub fn open(path: &str, gpu: &Gpu) -> Result<Decoder> {
        Self::open_with(path, gpu, DecodeIntent::Preview)
    }

    /// Ouvre pour une marche d'EXPORT, où seul le débit compte. Windows et Linux exposent le
    /// même point d'entrée sans rien en faire de particulier ; c'est ici qu'il change quelque
    /// chose.
    pub fn open_for_export(path: &str, gpu: &Gpu) -> Result<Decoder> {
        Self::open_with(path, gpu, DecodeIntent::Export)
    }

    pub fn open_with(path: &str, gpu: &Gpu, intent: DecodeIntent) -> Result<Decoder> {
        unsafe {
            let mut fmt: *mut crate::ffi::AVFormatContext = ptr::null_mut();
            let cpath = CString::new(path)?;
            crate::ffi::averr(
                crate::ffi::avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
                "open_input",
            )?;
            crate::ffi::averr(
                crate::ffi::avformat_find_stream_info(fmt, ptr::null_mut()),
                "find_stream_info",
            )?;
            let vidx = crate::ffi::av_find_best_stream(
                fmt,
                crate::ffi::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            );
            if vidx < 0 {
                bail!("no video stream in {path}");
            }
            let stream = crate::ffi::sn_fmt_stream(fmt, vidx);
            let codecpar = (*stream).codecpar;
            let dec = crate::ffi::avcodec_find_decoder((*codecpar).codec_id);
            let dctx = crate::ffi::avcodec_alloc_context3(dec);
            crate::ffi::averr(
                crate::ffi::avcodec_parameters_to_context(dctx, codecpar),
                "params_to_ctx",
            )?;

            // On tente VideoToolbox en priorité. Si libavcodec refuse (codec non supporté,
            // profil hors-spec), `get_hw_format` retourne system-memory et on bascule sur le
            // chemin logiciel `mac_frames::CpuFrames` (codecs comme VP9/AV1 non-session).
            //
            // `av_hwdevice_ctx_create` avec `AV_HWDEVICE_TYPE_VIDEOTOOLBOX` n'a pas besoin
            // de device_context (cf. ffmpeg hwcontext_videotoolbox.h : la session est gérée
            // en interne). On passe `device = NULL`, juste un nom d'optionnel.
            let mut hwdev: *mut crate::ffi::AVBufferRef = ptr::null_mut();
            // VideoToolbox n'est PAS toujours le chemin rapide, et sur les enregistrements
            // d'openscreen il est le LENT. Mesuré sur une capture 1920x1080@60 Constrained
            // Baseline, décodage seul : VT 215 fps, libavcodec logiciel 3000 fps — 13x. Bout
            // en bout sur l'export (décode + composite + encode), 76 fps contre 182, soit
            // 2,4x, alors même que le chemin logiciel paie en plus swscale et un memcpy
            // complet vers l'IOSurface.
            //
            // La raison est structurelle : le décodeur matériel a une latence fixe par frame
            // et alloue un CVPixelBuffer/IOSurface à chacune, là où un profil trivial se
            // décode en quelques centaines de microsecondes sur des cœurs qui, eux, sont
            // multiples. Baseline est précisément ce que produit la capture d'openscreen
            // (cf. `crates/fixture/fixture.json`, profile_idc 66) et ce que Chrome émet via
            // MediaRecorder — donc le cas courant, pas un cas limite.
            //
            // Au-delà de Baseline (High, 10 bits, HEVC, 4K) l'arbitrage s'inverse : le
            // décodeur logiciel devient le goulot et VT reprend l'avantage. D'où un choix
            // sur le profil plutôt qu'un défaut unique.
            let profile = (*dctx).profile;
            // 66 = baseline, 578 = 66 | 0x200 (le flag « constrained »). Écrits en clair :
            // bindgen ne génère pas les `FF_PROFILE_*` (des macros), et leurs valeurs sont
            // figées par l'ABI de libavcodec.
            const FF_PROFILE_H264_BASELINE: i32 = 66;
            const FF_PROFILE_H264_CONSTRAINED_BASELINE: i32 = 578;
            let is_baseline =
                profile == FF_PROFILE_H264_BASELINE || profile == FF_PROFILE_H264_CONSTRAINED_BASELINE;
            // H.264 8 bits 4:2:0 : ce que produit toute capture d'écran, et le SEUL cas sur
            // lequel l'arbitrage ci-dessous a été mesuré. `format` vient de `codecpar`, donc
            // rempli par `avformat_find_stream_info` ; un flux dont le format reste inconnu
            // n'est pas éligible et garde le comportement d'avant.
            let is_h264_8bit = (*codecpar).codec_id == crate::ffi::AVCodecID::AV_CODEC_ID_H264
                && (*codecpar).format == crate::ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
            let forced = std::env::var("OPENSCREEN_MAC_DECODE").ok();
            let want_hw = match forced.as_deref() {
                Some("software") => false,
                Some("videotoolbox") => true,
                // Baseline : arbitrage historique, inchangé (cf. la note ci-dessus).
                _ if is_baseline => false,
                // MESURÉ, et contraire à ce que la note ci-dessus annonçait. Sur une marche
                // d'export, un flux H.264 8 bits se décode plus vite en logiciel que par
                // VideoToolbox — y compris en profil High, que cette note donnait à VT.
                //
                // Mac mini M1 8 Go / macOS 26.5. Source 1920x1080@60, 60 s, profil High.
                // Scénario S4 du benchmark, sortie 1080p60 H.264. Trois cycles, un floor
                // ffmpeg intercalé par cycle, dérive de fermeture 1,0002, machine à 86 % idle :
                //
                //     VideoToolbox   32 079 ms   1,819x floor   (MAD 34 ms)
                //     logiciel       22 863 ms   1,296x floor   (MAD 16 ms)   -28,7 %
                //
                // Par étage : décodage écran 13,13 s -> 1,02 s, webcam 4,20 s -> 0,29 s.
                // L'image ne bouge pas — bitstream H.264 (NAL SEI retirés), pixels décodés et
                // audio ont le même md5 sur les six sorties des deux variantes.
                //
                // La raison est celle que la note Baseline donne déjà, et elle ne dépend pas
                // du profil : VideoToolbox a une latence FIXE par frame et alloue un
                // CVPixelBuffer à chacune, là où le décodeur logiciel étale le travail sur des
                // cœurs qui sont multiples. Ce qui compte est que la frame soit assez bon
                // marché à décoder — ce que du 1080p 8 bits est.
                //
                // LA 4K AUSSI, mesurée depuis. Décodage seul, 1200 frames, meilleur de trois
                // passes, même machine — avec le cas 1080p en témoin pour valider la méthode
                // contre le résultat bout-en-bout ci-dessus :
                //
                //     1080p   logiciel 2586 fps   VideoToolbox 212 fps   x12,2
                //     4K      logiciel  849 fps   VideoToolbox  71 fps   x11,9
                //
                // Le rapport ne bouge quasiment pas avec la résolution : la latence fixe par
                // frame de VideoToolbox domine des deux côtés. Il n'y a donc pas de seuil de
                // résolution à poser, et en poser un « par prudence » écarterait le chemin
                // rapide du cas qui en profite le plus — 71 fps, c'est en dessous du temps
                // réel pour une timeline 4K60.
                //
                // HEVC 8 bits : MESURÉ DEPUIS, et le logiciel ne gagne plus nettement. Même
                // protocole via le Decoder de production (present NV12/CVPixelBuffer compris),
                // 1200 frames, meilleur de trois passes, Mac mini M1 8 Go / macOS 26.5, Parsec
                // déconnecté. Sources hevc_videotoolbox Main yuv420p encodées depuis la capture
                // réelle la plus dense (11,5 Mbps) ; le 4K est un upscale lanczos à 24 Mbps :
                //
                //     HEVC 1080p60   logiciel 452 fps   VideoToolbox 303 fps   x1,5
                //     HEVC 4K60      logiciel 179 fps   VideoToolbox 102 fps   x1,8
                //
                // Le décodeur logiciel HEVC coûte ~3x le H.264 (452 contre 1862 fps en 1080p,
                // même session), et VideoToolbox tient le temps réel dans les deux cas (303
                // fps en 1080p60, 102 fps en 4K60) : la marche d'export, bornée par l'encodeur
                // (cf. technical-documentation/engineering/rendering-performance.md), n'y
                // gagnerait presque rien. HEVC garde VideoToolbox. Témoin de méthode : le
                // côté logiciel du cas 1080p ci-dessus reproduit les 2586 fps d'alors (2721
                // fps en décodage pur) ; le 212 fps VideoToolbox ne se reproduit sous aucune
                // variante du harnais (294-330), le x12,2 est donc une borne haute. Outil :
                // `examples/decode_bench_macos.rs` et `examples/decode_pure_macos.rs`.
                //
                // RESTE NON MESURÉ : 10 bits. Il garde VideoToolbox, la condition l'écarte
                // par construction (`format == YUV420P`), et le chemin logiciel le tronquerait
                // en 8 bits (`CpuFrames` ne rend que du NV12).
                //
                // LA PREVIEW AUSSI, mesurée depuis (#585). Mac mini M1, aperçu 4K60 H.264 :
                //
                //     VideoToolbox   50 frames manquées / 1200   seek 254 ms
                //     logiciel        1 frame  manquée  / 1200   seek 152 ms
                //
                // À 120 fps en 4K, VideoToolbox décroche. Le prix : 0,3 à 0,65 cœur et 3 à 5x
                // plus de mémoire. Batterie non mesurée. Le H.264 8 bits passe donc en
                // logiciel quelle que soit l'intention ; HEVC et 10 bits restent sur VT.
                _ if is_h264_8bit => false,
                _ => true,
            };
            // A VideoToolbox device can be created even when this codec has no
            // VideoToolbox decoder (notably VP8). Do not try to negotiate
            // an unsupported hardware decoder in that case.
            let r = if want_hw && codec_supports_videotoolbox(dec) {
                crate::ffi::av_hwdevice_ctx_create(
                    &mut hwdev,
                    crate::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                )
            } else {
                -1 // repli logiciel délibéré, pas un échec
            };
            // Dire lequel a été pris. Sans cette ligne, « l'export est lent » et « l'export a
            // pris VideoToolbox » ne se distinguent pas dans un rapport de bug, et un
            // changement d'arbitrage ne se vérifie qu'au chronomètre.
            eprintln!(
                "[pipeline] decoding {}: {} (codec={} profile={} format={} intent={:?})",
                path.rsplit('/').next().unwrap_or(path),
                if r == 0 { "videotoolbox" } else { "software" },
                (*codecpar).codec_id,
                profile,
                (*codecpar).format,
                intent,
            );
            let cpu = crate::mac_frames::CpuFrames::new(gpu)?;
            if r != 0 {
                (*dctx).thread_count = 0;
            } else {
                (*dctx).hw_device_ctx = crate::ffi::av_buffer_ref(hwdev);
                (*dctx).get_format = Some(get_hw_format_macos);
            }

            crate::ffi::averr(
                crate::ffi::avcodec_open2(dctx, dec, ptr::null_mut()),
                "avcodec_open2",
            )?;

            Ok(Decoder {
                fmt,
                dctx,
                hwdev,
                vidx,
                pkt: crate::ffi::av_packet_alloc(),
                frame: crate::ffi::av_frame_alloc(),
                sent_eof: false,
                cur_pts: None,
                cpu,
                presenting_videotoolbox: r == 0,
                peek_frame: crate::ffi::av_frame_alloc(),
                has_peek: false,
            })
        }
    }

    pub unsafe fn rewind(&mut self) -> Result<()> {
        // Même règle que `seek_to` : tout repositionnement invalide le peek en attente.
        // Il portait sur « la frame d'après l'ancienne position », qui n'a plus de sens
        // ici — sans ça le `next()` suivant promouvait une frame décodée avant le rewind,
        // avec son ancien `cur_pts`.
        self.has_peek = false;
        crate::ffi::averr(
            crate::ffi::av_seek_frame(
                self.fmt,
                self.vidx,
                0,
                crate::ffi::AVSEEK_FLAG_BACKWARD,
            ),
            "rewind_seek",
        )?;
        crate::ffi::avcodec_flush_buffers(self.dctx);
        self.sent_eof = false;
        Ok(())
    }

    /// `time_base` du flux vidéo (secondes par unité de pts).
    unsafe fn tb_sec(&self) -> f64 {
        let tb = (*crate::ffi::sn_fmt_stream(self.fmt, self.vidx)).time_base;
        if tb.den != 0 {
            tb.num as f64 / tb.den as f64
        } else {
            0.0
        }
    }

    /// Seek keyframe vers `seconds` puis décode-avant jusqu'à la 1re frame dont le
    /// temps ≥ `seconds`. Symétrique de `pipeline_windows::Decoder::seek_to`, chemin
    /// rapide compris : mêmes seuils, même critère d'arrêt (`decode_forward_to`), pour
    /// que les deux moteurs rendent la même frame au même coût relatif.
    pub unsafe fn seek_to(&mut self, seconds: f64) -> Result<*mut crate::ffi::AVFrame> {
        let tb_sec = self.tb_sec();

        if tb_sec > 0.0 {
            if let Some(pts) = self.cur_pts {
                let cur = pts as f64 * tb_sec;
                let frame_dur = 1.0 / self.fps().max(1.0);
                // 1) La frame courante EST celle demandée : rien à décoder du tout.
                //    `cur_frame()`, pas `self.frame` : en backend CPU la frame exploitable
                //    est la texture NV12 déjà présentée, pas la frame système du décodeur.
                if cur <= seconds && seconds - cur < frame_dur * 0.5 {
                    return Ok(self.cur_frame());
                }
                // 2) La cible est DEVANT et à portée : dérouler depuis ici plutôt que de
                //    repartir d'une image clé (cf. `pipeline_windows::SEEK_FORWARD_MAX_SEC`).
                if cur < seconds && seconds - cur <= SEEK_FORWARD_MAX_SEC {
                    let f = crate::timeline_walk::decode_seek_forward(self, seconds, tb_sec)?;
                    if !f.is_null() {
                        return Ok(f);
                    }
                    // EOF atteint avant la cible (décodeur réactivé depuis le pool, laissé en fin
                    // de flux) : on retombe sur le seek keyframe complet au lieu de rendre `null`
                    // — qui forçait une réouverture complète. Voir `pipeline_windows::seek_to`.
                }
            }
        }

        crate::timeline_walk::seek_indexed(self, seconds, tb_sec)
    }

    pub(crate) unsafe fn seek_keyframe(&mut self, seconds: f64, tb_sec: f64) -> Result<*mut crate::ffi::AVFrame> {
        let target = if tb_sec > 0.0 { (seconds / tb_sec) as i64 } else { 0 };
        crate::ffi::averr(
            crate::ffi::av_seek_frame(self.fmt, self.vidx, target, crate::ffi::AVSEEK_FLAG_BACKWARD),
            "seek_to",
        )?;
        crate::ffi::avcodec_flush_buffers(self.dctx);
        // L'état vient d'être jeté : plus aucune frame courante exploitable.
        self.has_peek = false;
        self.cur_pts = None;
        self.sent_eof = false;
        self.next()
    }

    /// `seek_to`, mais une cible au-delà de la dernière image se pose sur cette dernière image au
    /// lieu de ne rien rendre. L'audio d'un enregistrement dure souvent un peu plus que sa vidéo
    /// (de 12 ms à près d'une demi-seconde mesurés) : son clip finit alors après la dernière
    /// image, et y entrer par la fin, en scrubant de droite à gauche, demandait une image qui
    /// n'existe pas. Le changement de clip échouait sans bruit, et la vue gardait la scène du
    /// clip qu'on quittait.
    pub unsafe fn seek_to_or_last(&mut self, seconds: f64) -> Result<*mut crate::ffi::AVFrame> {
        let frame = self.seek_to(seconds)?;
        if !frame.is_null() {
            return Ok(frame);
        }
        // Le seek a décodé jusqu'à l'EOF : `cur_pts` est celui de la dernière image. L'EOF a vidé
        // la frame courante, donc il faut le seek complet : `take` écarte le chemin rapide.
        match self.cur_pts.take() {
            Some(last) => self.seek_to(last as f64 * self.tb_sec()),
            None => Ok(frame),
        }
    }

    /// Rend la prochaine frame (valide jusqu'au prochain appel), ou null à EOF.
    /// Symétrique de `pipeline_windows::Decoder::next`. Boucle `avcodec_receive_frame`
    /// / `av_read_frame` avec gestion d'EOF et AVERROR_EAGAIN — identique au chemin
    /// Windows, juste sans le dispatch D3D11VA (le GPU hand-off est déjà fait par
    /// `av_hwdevice_ctx_create`).
    pub unsafe fn next(&mut self) -> Result<*mut crate::ffi::AVFrame> {
        // Un peek déjà décodé en attente : l'appelant n'est pas passé par `commit_peek`
        // (chemins qui ne raisonnent pas en hold, ex. `seek_to`/`decode_forward_to` après
        // qu'aucun peek n'ait été posé) — le promouvoir reste correct dans tous les cas :
        // c'est bien la prochaine frame du flux.
        if self.has_peek {
            return self.commit_peek();
        }
        if !self.receive_into(self.frame)? {
            return Ok(ptr::null_mut());
        }
        self.present_current()
    }

    /// Décode dans `into` (buffer courant ou de lookahead) jusqu'à obtenir une frame ou
    /// l'EOF — pompage `avcodec_receive_frame`/`av_read_frame` brut, indépendant du buffer
    /// cible. Factorisé pour que `next()` et `peek_next_time_sec()` partagent exactement la
    /// même mécanique de décodage, seul le buffer destinataire changeant.
    unsafe fn receive_into(&mut self, into: *mut crate::ffi::AVFrame) -> Result<bool> {
        loop {
            let r = crate::ffi::avcodec_receive_frame(self.dctx, into);
            if r == 0 {
                return Ok(true);
            }
            if r == crate::ffi::AVERROR_EOF {
                return Ok(false);
            }
            if r != crate::ffi::AVERROR_EAGAIN {
                crate::ffi::averr(r, "receive_frame")?;
            }
            if self.sent_eof {
                return Ok(false);
            }
            let rr = crate::ffi::av_read_frame(self.fmt, self.pkt);
            if rr == crate::ffi::AVERROR_EOF {
                crate::ffi::avcodec_send_packet(self.dctx, ptr::null_mut());
                self.sent_eof = true;
            } else {
                crate::ffi::averr(rr, "read_frame")?;
                if (*self.pkt).stream_index == self.vidx {
                    crate::ffi::averr(
                        crate::ffi::avcodec_send_packet(self.dctx, self.pkt),
                        "send_packet",
                    )?;
                }
                crate::ffi::av_packet_unref(self.pkt);
            }
        }
    }

    /// Décode la PROCHAINE frame dans le buffer de lookahead (si aucun peek n'est déjà en
    /// attente) et renvoie son temps. Ne touche pas au buffer courant : l'appelant peut
    /// ainsi comparer ce pts à une cible avant de décider d'adopter la frame
    /// (`commit_peek`) ou de continuer à tenir la frame courante (hold).
    ///
    /// `NextFrameTime::Unknown` — et non `0.0` — quand le pts est inexploitable : `0.0`
    /// satisfait toujours la condition d'adoption, ce qui vidait le flux jusqu'à l'EOF.
    pub(crate) unsafe fn peek_next_time_sec(&mut self) -> Result<NextFrameTime> {
        if !self.has_peek {
            if !self.receive_into(self.peek_frame)? {
                return Ok(NextFrameTime::Eof);
            }
            self.has_peek = true;
        }
        let pts = (*self.peek_frame).best_effort_timestamp;
        let tb_sec = self.tb_sec();
        Ok(if pts == i64::MIN || tb_sec <= 0.0 {
            NextFrameTime::Unknown
        } else {
            NextFrameTime::At(pts as f64 * tb_sec)
        })
    }

    /// Promotes the lookahead frame without uploading into `CpuFrames`, so multi-frame skips
    /// (`advance_decoder_to` on 2x-16x speed regions) only convert/upload once per output frame
    /// and never wrap the 3-slot `CVPixelBuffer` ring under an in-flight Metal frame.
    pub(crate) unsafe fn adopt_peek_without_present(&mut self) -> Result<()> {
        // `bail!` et non `debug_assert!` : compilée en release, l'assertion disparaissait
        // et l'échange promouvait un `AVFrame` jamais rempli, avec un
        // `best_effort_timestamp` indéterminé, jusque dans le chemin de présentation.
        if !self.has_peek {
            anyhow::bail!("commit_peek without a prior peek_next_time_sec");
        }
        std::mem::swap(&mut self.frame, &mut self.peek_frame);
        self.has_peek = false;
        let pts = (*self.frame).best_effort_timestamp;
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        Ok(())
    }

    /// Presents the frame last promoted by `adopt_peek_without_present`.
    /// Clears `cur_pts` if presentation fails so the same-frame fast path in `seek_to`
    /// can never return a stale software surface on retry.
    pub(crate) unsafe fn present_committed(&mut self) -> Result<*mut crate::ffi::AVFrame> {
        match self.present_current() {
            Ok(frame) => Ok(frame),
            Err(err) => {
                self.cur_pts = None;
                Err(err)
            }
        }
    }

    /// Promeut la frame de lookahead (décodée par un `peek_next_time_sec` précédent) au
    /// rang de frame courante — échange de pointeurs, aucune E/S. Ne doit être appelé
    /// qu'après un `peek_next_time_sec` ayant renvoyé une frame.
    pub(crate) unsafe fn commit_peek(&mut self) -> Result<*mut crate::ffi::AVFrame> {
        self.adopt_peek_without_present()?;
        self.present_committed()
    }

    /// Called only after a frame is committed. A peek must not change the
    /// currently displayed surface or overwrite the held frame.
    unsafe fn present_current(&mut self) -> Result<*mut crate::ffi::AVFrame> {
        let pts = (*self.frame).best_effort_timestamp;
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        self.presenting_videotoolbox =
            (*self.frame).format == crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX as i32;
        if self.presenting_videotoolbox {
            Ok(self.frame)
        } else {
            self.cpu.present(self.frame)
        }
    }

    pub unsafe fn cur_frame(&self) -> *mut crate::ffi::AVFrame {
        if self.presenting_videotoolbox {
            self.frame
        } else {
            self.cpu.current()
        }
    }

    /// Le décodeur rend-il ses frames par VideoToolbox (`false` = chemin logiciel
    /// `CpuFrames`). Exposé pour que le harnais de mesure
    /// (`examples/decode_bench_macos.rs`) puisse vérifier que le mode demandé via
    /// `OPENSCREEN_MAC_DECODE` a bien été pris : `open_with` retombe silencieusement sur
    /// logiciel si `av_hwdevice_ctx_create` échoue, et un bench qui mesure l'autre chemin
    /// que celui qu'il croit mesurer est pire qu'un bench qui échoue.
    pub fn uses_videotoolbox(&self) -> bool {
        self.presenting_videotoolbox
    }

    /// Temps (s) de la frame courante, via son pts. 0 si pas de pts fiable.
    /// Symétrique de `pipeline_windows::Decoder::cur_time_sec`.
    pub unsafe fn cur_time_sec(&self) -> f64 {
        let pts = (*self.frame).best_effort_timestamp;
        if pts == i64::MIN {
            0.0
        } else {
            pts as f64 * self.tb_sec()
        }
    }

    /// Cadence moyenne du flux (fps). 30 par défaut si indéterminée.
    pub unsafe fn fps(&self) -> f64 {
        let r = (*crate::ffi::sn_fmt_stream(self.fmt, self.vidx)).avg_frame_rate;
        if r.den != 0 && r.num != 0 {
            r.num as f64 / r.den as f64
        } else {
            30.0
        }
    }

    /// Durée disponible de la source : le plus long du flux vidéo et du conteneur (cf.
    /// `cover_container_duration`). Symétrique de
    /// `pipeline_windows::Decoder::available_duration_sec`.
    pub unsafe fn available_duration_sec(&self) -> Option<f64> {
        crate::timeline_walk::cover_container_duration(
            self.video_stream_duration_sec(),
            crate::ffi::sn_fmt_duration(self.fmt),
        )
    }

    /// Durée annoncée par le seul flux vidéo, `nb_frames / fps` en repli.
    unsafe fn video_stream_duration_sec(&self) -> Option<f64> {
        let stream = crate::ffi::sn_fmt_stream(self.fmt, self.vidx);
        let duration = (*stream).duration;
        let tb_sec = self.tb_sec();
        if duration > 0 && tb_sec > 0.0 {
            let seconds = duration as f64 * tb_sec;
            if seconds.is_finite() && seconds > 0.0 {
                return Some(seconds);
            }
        }
        let nb_frames = (*stream).nb_frames;
        let fps = self.fps();
        if nb_frames > 0 && fps.is_finite() && fps > 0.0 {
            Some(nb_frames as f64 / fps)
        } else {
            None
        }
    }
}

/// Même contrat que `pipeline_windows`: le `Decoder` est déplacé vers le thread de
/// rendu de `live.rs` (et vers le thread de préchargement du clip suivant). Tous ses
/// pointeurs ffmpeg sont possédés exclusivement par lui, et rien n'y accède depuis
/// deux threads à la fois — d'où `Send` mais pas `Sync`.
unsafe impl Send for Decoder {}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            crate::ffi::av_frame_free(&mut self.frame);
            crate::ffi::av_frame_free(&mut self.peek_frame);
            crate::ffi::av_packet_free(&mut self.pkt);
            crate::ffi::avcodec_free_context(&mut self.dctx);
            if !self.hwdev.is_null() {
                crate::ffi::av_buffer_unref(&mut self.hwdev);
            }
            crate::ffi::avformat_close_input(&mut self.fmt);
        }
    }
}

/// Callback `get_format` pour VideoToolbox — quand libavcodec offre une liste de pix_fmts
/// (le hwaccel y ajoute `AV_PIX_FMT_VIDEOTOOLBOX` à la liste retournée par le décodeur),
/// on choisit VT s'il est dans la liste, sinon on prend le premier format software pour
/// laisser `mac_frames::CpuFrames::present` faire la conversion.
///
/// Symétrique à `get_hw_format` dans `pipeline_windows.rs` — qui lui cherche `AV_PIX_FMT_D3D11`.
unsafe extern "C" fn get_hw_format_macos(
    _ctx: *mut crate::ffi::AVCodecContext,
    pix_fmts: *const crate::ffi::AVPixelFormat::Type,
) -> crate::ffi::AVPixelFormat::Type {
    if pix_fmts.is_null() {
        return crate::ffi::AVPixelFormat::AV_PIX_FMT_NONE;
    }
    let mut p = pix_fmts;
    while (*p) != crate::ffi::AVPixelFormat::AV_PIX_FMT_NONE {
        if (*p) == crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
            return crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX;
        }
        p = p.add(1);
    }
    // Pas de VideoToolbox offert : prendre le premier format de la liste (système).
    *pix_fmts
}

unsafe fn codec_supports_videotoolbox(codec: *const crate::ffi::AVCodec) -> bool {
    // MPEG-4 Part 2 is advertised by FFmpeg even on Macs where the VT
    // session cannot be created. Prefer its software decoder from the start.
    if codec.is_null() || (*codec).id == crate::ffi::AVCodecID::AV_CODEC_ID_MPEG4 {
        return false;
    }
    let mut index = 0;
    loop {
        let config = crate::ffi::avcodec_get_hw_config(codec, index);
        if config.is_null() {
            return false;
        }
        if (*config).device_type == crate::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX
            && (*config).pix_fmt == crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX
        {
            return true;
        }
        index += 1;
    }
}

#[cfg(test)]
mod webcam_decode_tests {
    use super::codec_supports_videotoolbox;
    use crate::ffi::{avcodec_find_decoder, AVCodecID};

    #[test]
    fn vp8_and_mpeg4_use_cpu_but_h264_and_hevc_can_use_videotoolbox() {
        unsafe {
            let vp8 = avcodec_find_decoder(AVCodecID::AV_CODEC_ID_VP8);
            let h264 = avcodec_find_decoder(AVCodecID::AV_CODEC_ID_H264);
            let mpeg4 = avcodec_find_decoder(AVCodecID::AV_CODEC_ID_MPEG4);
            let hevc = avcodec_find_decoder(AVCodecID::AV_CODEC_ID_HEVC);
            assert!(!vp8.is_null());
            assert!(!mpeg4.is_null());
            assert!(!codec_supports_videotoolbox(vp8));
            assert!(!codec_supports_videotoolbox(mpeg4));
            assert!(codec_supports_videotoolbox(h264));
            assert!(codec_supports_videotoolbox(hevc));
        }
    }
}

/// Source clip pour `run_composited_multi`. Mêmes champs que `pipeline_windows::ClipSource`.
pub struct ClipSource {
    pub screen: String,
    pub webcam: String,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    pub webcam_offset_sec: f64,
    pub has_audio: bool,
}

/// Codec cible pour l'export. Identique à `pipeline_windows::ExportCodec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportCodec {
    H264,
    H265,
}

impl ExportCodec {
    /// Liste ordonnée des encodeurs candidats pour ce codec, **spécifique à macOS**.
    /// Symétrique de `ExportCodec::candidates()` côté Windows — la première candidate
    /// qui ouvre gagne, sauf si `OPENSCREEN_EXPORT_ENCODER=<name>` force un autre choix
    /// (cf. `VideoEncoder::open`).
    ///
    /// Ordre côté macOS :
    ///   1. `h264_videotoolbox` / `hevc_videotoolbox` — encodeur accéléré Apple, zéro-copie
    ///      sur frames `AV_PIX_FMT_VIDEOTOOLBOX` (le hardware décodeur ↔ encodeur partage
    ///      les IOSurfaces sous le capot). Équivalent direct de `h264_amf` côté Windows.
    ///   2. `libopenh264` / `libkvazaar` — dernier recours 100% logiciel, ISO H.264/H.265.
    ///      C'est le SEUL encodeur qui marche sur un hôte sans accélération matérielle
    ///      (rare sur macOS, possible sur certaines VM non-Silicon).
    ///
    /// `*_qsv` et `*_nvenc` n'existent pas sur macOS (pas de GPU Intel/NVIDIA avec ces
    /// stacks côté macOS — Quick Sync n'est pas exposé par VideoToolbox, et NVENC n'est
    /// pas dans les Mac Apple Silicon). La couverture « hardware zéro-copie » est donc
    /// uniquement VideoToolbox, ce qui simplifie considérablement le câblage encode.
    pub fn candidates(&self) -> &'static [EncoderCandidate] {
        match self {
            ExportCodec::H264 => &[
                // `h264_videotoolbox` annonce `videotoolbox_vld nv12 yuv420p` : il accepte
                // donc des frames LOGICIELLES NV12 et fait l'upload lui-même. C'est
                // exactement le format que le compositeur produit, donc pas de
                // `hw_frames_ctx` à construire ni de pool à partager entre décodeur et
                // encodeur — un étage de complexité que le port avait écrit et qui n'a
                // jamais tourné.
                // Zero-copy d'abord : la frame composée est rendue DIRECTEMENT dans le
                // `CVPixelBuffer` de l'encodeur, elle ne redescend jamais au CPU. Si le
                // pool VideoToolbox refuse de s'ouvrir, la marche des candidats retombe
                // sur la variante NV12 logicielle juste en dessous — même encodeur, un
                // aller-retour CPU en plus.
                EncoderCandidate {
                    name: "h264_videotoolbox",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
                },
                EncoderCandidate {
                    name: "h264_videotoolbox",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_NV12,
                },
                EncoderCandidate {
                    name: "libopenh264",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_YUV420P,
                },
            ],
            ExportCodec::H265 => &[
                EncoderCandidate {
                    name: "hevc_videotoolbox",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
                },
                EncoderCandidate {
                    name: "hevc_videotoolbox",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_NV12,
                },
                EncoderCandidate {
                    name: "libkvazaar",
                    pix_fmt: crate::ffi::AVPixelFormat::AV_PIX_FMT_YUV420P,
                },
            ],
        }
    }
}

/// Une candidate d'encodeur : nom (passé à `avcodec_find_encoder_by_name`) et format de
/// pixel natif qu'elle accepte. Le pix_fmt sert à choisir si on a besoin d'un hw_frames_ctx
/// (VIDEOTOOLBOX → oui, zéro-copie ; YUV420P → non, on copie depuis le NV12 de sortie).
#[derive(Clone, Copy)]
pub struct EncoderCandidate {
    pub name: &'static str,
    pub pix_fmt: crate::ffi::AVPixelFormat::Type,
}

/// Paramètres d'export. Identiques à `pipeline_windows::ExportParams`, `bit_rate` compris.
pub struct ExportParams {
    pub width: u32,
    pub height: u32,
    pub fps: Option<u32>,
    pub codec: ExportCodec,
    pub bit_rate: Option<i64>,
}

impl Default for ExportParams {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: None,
            codec: ExportCodec::H264,
            bit_rate: None,
        }
    }
}

/// In-flight zero-copy VideoToolbox frame whose Metal `rgb_to_nv12_async` command buffer
/// is executing while the CPU decodes and composes the next frame (`EXP-P1-1`).
struct PendingVtFrame {
    frame: *mut crate::ffi::AVFrame,
    cmd: Option<metal::CommandBuffer>,
}

impl Drop for PendingVtFrame {
    fn drop(&mut self) {
        // On early error/cancel exit, wait for Metal before returning the CVPixelBuffer
        // to VideoToolbox's pool so the GPU never writes into freed memory.
        if let Some(cmd) = self.cmd.take() {
            cmd.wait_until_completed();
        }
        if !self.frame.is_null() {
            unsafe { crate::ffi::av_frame_free(&mut self.frame) };
        }
    }
}

/// Encodeur ffmpeg — câblage `h264_videotoolbox` / `hevc_videotoolbox` (zero-copy
/// sur `AV_PIX_FMT_VIDEOTOOLBOX`) + repli `libopenh264` / `libkvazaar` (software).
/// Symétrique de `pipeline_windows::VideoEncoder` côté surface publique, à la
/// différence `pix_fmt` près :
///   - `AV_PIX_FMT_VIDEOTOOLBOX` (zéro-copie sur frames VT issues du décodeur
///     VideoToolbox, partage IOSurface sous le capot),
///   - `AV_PIX_FMT_YUV420P` (software, le décodeur a déjà fait swscale via
///     `mac_frames::CpuFrames::present` côté macOS).
pub struct VideoEncoder {
    ctx: *mut crate::ffi::AVCodecContext,
    /// Tampon système (YUV420P) quand l'encodeur ne supporte pas zero-copy VT.
    /// Null quand l'encodeur choisi est VT (il consomme directement les frames VT).
    sw: *mut crate::ffi::AVFrame,
    /// Tampon NV12 transitoire (libopenh264 n'accepte pas YUV420P en input — il
    /// faut passer par NV12 puis dé-interleave). Null quand l'encodeur est VT ou
    /// quand `pix_fmt == AV_PIX_FMT_YUV420P` directement (libkvazaar).
    nv12: *mut crate::ffi::AVFrame,
    /// One-frame pipelined zero-copy VT slot overlapping Metal GPU work with next-frame CPU decode.
    pending_vt: Option<PendingVtFrame>,
}

impl VideoEncoder {
    /// Ouvre l'encodeur pour `codec` sur la cible `w`x`h` à `fps` fps et `bit_rate` bits/s.
    /// Essaie chaque candidate retournée par `ExportCodec::candidates()` (honorant
    /// `OPENSCREEN_EXPORT_ENCODER=<name>`) ; la première qui ouvre gagne.
    ///
    /// Côté VideoToolbox (`h264_videotoolbox` / `hevc_videotoolbox`) : `pix_fmt` est
    /// `AV_PIX_FMT_VIDEOTOOLBOX`. On alloue un `hw_frames_ctx` (`AVHWFramesContext`)
    /// via `av_hwframe_ctx_alloc` + `av_hwframe_ctx_init`, qui crée le pool IOSurface-backed
    /// partagé avec le décodeur VT. Zero-copie GPU→encodeur.
    ///
    /// Côté software (`libopenh264` / `libkvazaar`) : `pix_fmt` est `AV_PIX_FMT_YUV420P`.
    /// On alloue deux tampons AVFrame (un pour le format logiciel, un pour le transitoire
    /// NV12 si l'encodeur ne supporte pas YUV420P directement — `libopenh264`).
    pub fn open(
        codec: &ExportCodec,
        _gpu: &Gpu,
        w: i32,
        h: i32,
        fps: i32,
        bit_rate: i64,
    ) -> Result<VideoEncoder> {
        let forced = std::env::var("OPENSCREEN_EXPORT_ENCODER").ok();
        let mut refused: Vec<String> = Vec::new();
        for &candidate in codec.candidates() {
            if forced.as_deref().is_some_and(|f| f != candidate.name) {
                continue;
            }
            match unsafe { Self::try_open(candidate, w, h, fps, bit_rate) } {
                Ok(encoder) => {
                    eprintln!(
                        "[pipeline] video encoder: {} ({}{})",
                        candidate.name,
                        if encoder.sw.is_null() {
                            "zero-copy VT"
                        } else {
                            "system frames"
                        },
                        if refused.is_empty() {
                            String::new()
                        } else {
                            format!(" — skipped: {}", refused.join(" ; "))
                        },
                    );
                    return Ok(encoder);
                }
                Err(e) => {
                    refused.push(format!("{}: {}", candidate.name, e));
                }
            }
        }
        match forced {
            Some(name) if refused.is_empty() => {
                bail!("OPENSCREEN_EXPORT_ENCODER={name} names no candidate for this codec")
            }
            Some(name) => bail!("OPENSCREEN_EXPORT_ENCODER={name} unusable here: {}", refused[0]),
            None => bail!(
                "no usable video encoder on this machine: {}",
                refused.join(" ; ")
            ),
        }
    }

    unsafe fn try_open(
        candidate: EncoderCandidate,
        w: i32,
        h: i32,
        fps: i32,
        bit_rate: i64,
    ) -> Result<VideoEncoder> {
        let cname = std::ffi::CString::new(candidate.name)?;
        let enc = crate::ffi::avcodec_find_encoder_by_name(cname.as_ptr());
        if enc.is_null() {
            bail!("missing from this ffmpeg build");
        }
        let mut ctx = crate::ffi::avcodec_alloc_context3(enc);
        if ctx.is_null() {
            bail!("avcodec_alloc_context3");
        }
        (*ctx).width = w;
        (*ctx).height = h;
        (*ctx).pix_fmt = candidate.pix_fmt;
        (*ctx).time_base = crate::ffi::AVRational { num: 1, den: fps };
        (*ctx).framerate = crate::ffi::AVRational { num: fps, den: 1 };
        (*ctx).bit_rate = bit_rate;
        (*ctx).flags |= crate::ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        // `rgb2y` / `rgb2uv` de `shaders.metal` : BT.709 limité.
        crate::ffi::tag_export_color(ctx, crate::ffi::AVColorSpace::AVCOL_SPC_BT709);

        // VT : on attache le hw_frames_ctx. En pratique le call-site (run_composited_multi)
        // nous passera un `hw_frames_ctx` pré-construit lié au même device VideoToolbox
        // que le décodeur. Pour l'instant, on crée un hw_frames_ctx frais à partir du
        // device VT par défaut (un seul device VideoToolbox par process — OK pour un
        // export mono-clip).

        // Pool de frames VideoToolbox pour le chemin zero-copy : c'est lui qui fournit les
        // `CVPixelBuffer` dans lesquels le compositeur rend directement. Sans lui,
        // `avcodec_open2` réussit quand même et `av_hwframe_get_buffer` déréférence un
        // `hw_frames_ctx` nul à la première frame.
        if candidate.pix_fmt == crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
            // `av_hwframe_ctx_alloc(device_ref)` prend UN argument et REND l'AVBufferRef ;
            // et il lui faut un device VideoToolbox, qu'il faut donc créer d'abord.
            let mut hw_device: *mut crate::ffi::AVBufferRef = ptr::null_mut();
            let r = crate::ffi::av_hwdevice_ctx_create(
                &mut hw_device,
                crate::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                ptr::null(),
                ptr::null_mut(),
                0,
            );
            if r < 0 || hw_device.is_null() {
                crate::ffi::avcodec_free_context(&mut ctx);
                bail!("av_hwdevice_ctx_create (VT, encoder): {r}");
            }
            let hw_frames = crate::ffi::av_hwframe_ctx_alloc(hw_device);
            if hw_frames.is_null() {
                crate::ffi::av_buffer_unref(&mut hw_device);
                crate::ffi::avcodec_free_context(&mut ctx);
                bail!("av_hwframe_ctx_alloc (VT)");
            }
            let fc = (*hw_frames).data as *mut crate::ffi::AVHWFramesContext;
            (*fc).format = crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX;
            (*fc).sw_format = crate::ffi::AVPixelFormat::AV_PIX_FMT_NV12;
            (*fc).width = w;
            (*fc).height = h;
            let mut hw_frames = hw_frames;
            if crate::ffi::av_hwframe_ctx_init(hw_frames) < 0 {
                crate::ffi::av_buffer_unref(&mut hw_frames);
                crate::ffi::av_buffer_unref(&mut hw_device);
                crate::ffi::avcodec_free_context(&mut ctx);
                bail!("av_hwframe_ctx_init (VT)");
            }
            (*ctx).hw_frames_ctx = crate::ffi::av_buffer_ref(hw_frames);
            crate::ffi::av_buffer_unref(&mut hw_frames);
            crate::ffi::av_buffer_unref(&mut hw_device);
        }

        if let Err(e) = crate::ffi::averr(
            crate::ffi::avcodec_open2(ctx, enc, ptr::null_mut()),
            "avcodec_open2(enc)",
        ) {
            crate::ffi::avcodec_free_context(&mut ctx);
            return Err(e);
        }

        let mut encoder = VideoEncoder {
            ctx,
            sw: ptr::null_mut(),
            nv12: ptr::null_mut(),
            pending_vt: None,
        };
        if candidate.pix_fmt != crate::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
            encoder.sw = alloc_sw_frame(candidate.pix_fmt, w, h)?;
            if candidate.pix_fmt != crate::ffi::AVPixelFormat::AV_PIX_FMT_NV12 {
                // `read_nv12_scaled` and VideoToolbox transfer produce NV12; when the software
                // encoder expects YUV420P (`libopenh264` / `libkvazaar`), stage NV12 into
                // `encoder.nv12` and de-interleave into `encoder.sw` via `nv12_to_yuv420p`.
                encoder.nv12 = alloc_sw_frame(crate::ffi::AVPixelFormat::AV_PIX_FMT_NV12, w, h)?;
            }
        }
        Ok(encoder)
    }

    /// Envoie une frame à l'encodeur. `frame` null = flush.
    ///
    /// Côté VT (`sw.is_null()`) : la frame est passée directement à `avcodec_send_frame`
    /// (zero-copy, le format est `AV_PIX_FMT_VIDEOTOOLBOX`).
    ///
    /// Côté software : la frame est copiée dans `self.sw` (le format attendu par
    /// l'encodeur — `AV_PIX_FMT_YUV420P` pour `libopenh264` / `libkvazaar`). Si
    /// `libopenh264` (NV12 input) attend du NV12 plutôt que YUV420P, le passage
    /// par `self.nv12` + de-interleave dans `nv12_to_yuv420p` est appliqué ici.
    pub fn send(&mut self, frame: *mut crate::ffi::AVFrame) -> Result<()> {
        unsafe {
            if self.sw.is_null() || frame.is_null() {
                return crate::ffi::averr(
                    crate::ffi::avcodec_send_frame(self.ctx, frame),
                    "send_frame",
                );
            }
            crate::ffi::averr(crate::ffi::av_frame_make_writable(self.sw), "make_writable_sw")?;
            let landing = if self.nv12.is_null() { self.sw } else { self.nv12 };
            // Côté macOS, le décodeur VT rend du VIDEOTOOLBOX ; on doit le transférer vers
            // le format attendu par l'encodeur logiciel. Le `av_hwframe_transfer_data`
            // fait ça si l'encodeur attend du NV12 ; sinon, `nv12_to_yuv420p` est notre
            // dernier recours (cf. `pipeline_windows::send` pour la version D3D11VA).
            crate::ffi::averr(
                crate::ffi::av_hwframe_transfer_data(landing, frame, 0),
                "hwframe_transfer_data",
            )?;
            if !self.nv12.is_null() {
                nv12_to_yuv420p(self.nv12, self.sw);
            }
            crate::ffi::averr(
                crate::ffi::avcodec_send_frame(self.ctx, self.sw),
                "send_frame",
            )
        }
    }

    /// Waits for a previously submitted zero-copy VT frame's Metal command buffer and sends it
    /// to VideoToolbox before releasing the frame wrapper.
    unsafe fn submit_pending_vt(
        &mut self,
        compositor: &crate::compositor::Compositor,
        mut pending: PendingVtFrame,
    ) -> Result<()> {
        if let Some(cmd) = pending.cmd.take() {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::GpuWait);
            compositor.wait_cmd(&cmd);
        }
        let sent = {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::SendFrame);
            crate::ffi::averr(
                crate::ffi::avcodec_send_frame(self.ctx, pending.frame),
                "send_frame_composited_vt",
            )
        };
        crate::ffi::av_frame_free(&mut pending.frame);
        sent
    }

    /// Flushes any 1-frame pipelined zero-copy VT frame before clip transitions or EOF flush.
    pub fn flush_pending(&mut self, compositor: &crate::compositor::Compositor) -> Result<()> {
        if let Some(pending) = self.pending_vt.take() {
            unsafe { self.submit_pending_vt(compositor, pending)? };
        }
        Ok(())
    }

    /// Envoie la frame suivante depuis le compositor. Sur le chemin zero-copy VideoToolbox,
    /// pipeline l'exécution Metal d'une frame d'avance (`rgb_to_nv12_async`) ; sur le chemin
    /// software, déclenche `render_nv12`, relit les plans NV12 dans `self.sw`, puis encode.
    pub fn send_composited(
        &mut self,
        compositor: &crate::compositor::Compositor,
        w: u32,
        h: u32,
        pts: i64,
    ) -> Result<()> {
        unsafe {
            if self.sw.is_null() {
                // Chemin zero-copy pipeliné (1 frame d'avance, `EXP-P1-1`) : soumet le rendu
                // Metal de la frame `n` SANS attendre, puis attend et encode la frame `n-1`
                // qui s'est exécutée en parallèle du décodage et de la composition de `n`.
                let mut frame;
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::VtGetBuffer);
                    let f = crate::ffi::av_frame_alloc();
                    if f.is_null() {
                        bail!("av_frame_alloc (frame VT)");
                    }
                    frame = f;
                    if crate::ffi::av_hwframe_get_buffer((*self.ctx).hw_frames_ctx, frame, 0) < 0 {
                        crate::ffi::av_frame_free(&mut frame);
                        bail!("av_hwframe_get_buffer (VT pool exhausted)");
                    }
                }
                let pb = (*frame).data[3] as *mut std::ffi::c_void;
                if pb.is_null() {
                    crate::ffi::av_frame_free(&mut frame);
                    bail!("VT frame without CVPixelBuffer in data[3]");
                }
                let cmd = match compositor.rgb_to_nv12_async(pb) {
                    Ok(cmd) => cmd,
                    Err(e) => {
                        crate::ffi::av_frame_free(&mut frame);
                        return Err(e);
                    }
                };
                (*frame).pts = pts;
                let prev = self.pending_vt.replace(PendingVtFrame {
                    frame,
                    cmd: Some(cmd),
                });
                return match prev {
                    Some(prev) => self.submit_pending_vt(compositor, prev),
                    None => Ok(()),
                };
            }
            // Rendre le RGBA composé en NV12 côté GPU, PUIS le relire dans les plans de la
            // frame. Le port appelait bien `render_nv12()` mais envoyait ensuite une frame
            // que rien n'avait remplie, sans pts : l'encodeur recevait du contenu
            // indéterminé et des timestamps absents.
            compositor.render_nv12()?;
            crate::ffi::averr(
                crate::ffi::av_frame_make_writable(self.sw),
                "make_writable_sw",
            )?;
            if !self.nv12.is_null() {
                crate::ffi::averr(
                    crate::ffi::av_frame_make_writable(self.nv12),
                    "make_writable_nv12",
                )?;
                compositor.read_nv12_scaled(
                    w,
                    h,
                    (*self.nv12).data[0],
                    (*self.nv12).linesize[0] as usize,
                    (*self.nv12).data[1],
                    (*self.nv12).linesize[1] as usize,
                )?;
                nv12_to_yuv420p(self.nv12, self.sw);
            } else {
                compositor.read_nv12_scaled(
                    w,
                    h,
                    (*self.sw).data[0],
                    (*self.sw).linesize[0] as usize,
                    (*self.sw).data[1],
                    (*self.sw).linesize[1] as usize,
                )?;
            }
            (*self.sw).pts = pts;
            let _p = crate::export_probe::scope(crate::export_probe::Stage::SendFrame);
            crate::ffi::averr(
                crate::ffi::avcodec_send_frame(self.ctx, self.sw),
                "send_frame_composited",
            )
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        // Wait for any pipelined GPU frame and return its CVPixelBuffer BEFORE freeing `self.ctx`.
        self.pending_vt = None;
        unsafe {
            crate::ffi::avcodec_free_context(&mut self.ctx);
            if !self.sw.is_null() {
                crate::ffi::av_frame_free(&mut self.sw);
            }
            if !self.nv12.is_null() {
                crate::ffi::av_frame_free(&mut self.nv12);
            }
        }
    }
}

/// Alloue une AVFrame système (memory-backed) au format demandé. Conservé pour
/// l'encodeur software fallback (`libopenh264` / `libkvazaar`). Symétrique de
/// `pipeline_windows::alloc_sw_frame`.
unsafe fn alloc_sw_frame(
    pix_fmt: crate::ffi::AVPixelFormat::Type,
    w: i32,
    h: i32,
) -> Result<*mut crate::ffi::AVFrame> {
    let mut frame = crate::ffi::av_frame_alloc();
    if frame.is_null() {
        bail!("av_frame_alloc (encoder)");
    }
    (*frame).format = pix_fmt as i32;
    (*frame).width = w;
    (*frame).height = h;
    if crate::ffi::av_frame_get_buffer(frame, 32) < 0 {
        crate::ffi::av_frame_free(&mut frame);
        bail!("av_frame_get_buffer (encoder) {}x{} pix_fmt={}", w, h, pix_fmt);
    }
    Ok(frame)
}

/// De-interleave NV12 → YUV420P (exact mirror of `pipeline_windows::nv12_to_yuv420p`).
unsafe fn nv12_to_yuv420p(src: *mut crate::ffi::AVFrame, dst: *mut crate::ffi::AVFrame) {
    let (w, h) = ((*src).width as usize, (*src).height as usize);
    for y in 0..h {
        ptr::copy_nonoverlapping(
            (*src).data[0].add(y * (*src).linesize[0] as usize),
            (*dst).data[0].add(y * (*dst).linesize[0] as usize),
            w,
        );
    }
    for y in 0..h.div_ceil(2) {
        let uv = (*src).data[1].add(y * (*src).linesize[1] as usize);
        let u = (*dst).data[1].add(y * (*dst).linesize[1] as usize);
        let v = (*dst).data[2].add(y * (*dst).linesize[2] as usize);
        for x in 0..w.div_ceil(2) {
            *u.add(x) = *uv.add(2 * x);
            *v.add(x) = *uv.add(2 * x + 1);
        }
    }
}

/// C0 (§9) — stub symétrique à `pipeline_windows::run_c0`.
pub fn decode_frame_n(_path: &str, _gpu: &Gpu, _n: u32) -> Result<FrameGuard> {
    Err(anyhow!("pipeline_macos::decode_frame_n: not implemented"))
}

pub fn run_c0(_screen: &str, _out: &str, _gpu: &Gpu) -> Result<Stats> {
    Err(anyhow!("pipeline_macos::run_c0: not implemented"))
}

pub fn run_preview_bench(_gpu: &Gpu) -> Result<Stats> {
    Err(anyhow!("pipeline_macos::run_preview_bench: not implemented"))
}

pub fn run_composited(
    _screen: &str,
    _out: &str,
    _gpu: &Gpu,
    _scene_json: &str,
) -> Result<Stats> {
    Err(anyhow!("pipeline_macos::run_composited: not implemented"))
}

/// Multi-clip : orchestre `Decoder::open` → `Decoder::next` → `Compositor::compose_frame`
/// → `VideoEncoder::send_composited` → muxer MP4. C'est l'endpoint qu'utilise l'addon
/// napi pour l'export. Symétrique de `pipeline_windows::run_composited_multi`, à la
/// difference près :
///   - l'encodeur choisi via `ExportCodec::candidates()` est typiquement
///     `h264_videotoolbox` (zero-copy sur frames `AV_PIX_FMT_VIDEOTOOLBOX`),
///   - le compose_frame est le first-pass engine (full-canvas), pas la version
///     layer-by-layer (les layers câblés sont un commit ultérieur).
///
/// First-pass : l'audio AAC est ignoré (sera câblé par un commit dédié sur le module
/// `audio.rs` qui est pour l'instant toujours Windows-only via la même cfg-re-export).
/// Le mux MP4 est écrit, les paquets vidéo sont encodés.
pub fn run_composited_multi(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &crate::compositor::Compositor,
    cfg: &crate::config::Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
) -> Result<Stats> {
    run_composited_multi_cancellable(clips, out, gpu, comp, cfg, params, progress, &ExportControl::default())
}

/// `run_composited_multi`, arrêtable entre deux frames par `control` (erreur `ExportCancelled`).
/// Symétrique de `pipeline_windows::run_composited_multi_cancellable` : le MP4 s'écrit à côté de
/// `out` et n'est renommé par-dessus qu'une fois complet.
pub fn run_composited_multi_cancellable(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &crate::compositor::Compositor,
    cfg: &crate::config::Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
    control: &ExportControl,
) -> Result<Stats> {
    with_validated_mp4_output(Path::new(out), control, |file, staged| {
        drop(file); // ffmpeg le rouvre par son nom
        run_multi_inner(clips, &staged.to_string_lossy(), gpu, comp, cfg, params, progress, control)
    })
}

/// Encode and close the staged MP4. The caller must validate a displayable
/// decoded frame before publishing it; returned stats count composed frames.
fn run_multi_inner(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &crate::compositor::Compositor,
    cfg: &crate::config::Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
    control: &ExportControl,
) -> Result<Stats> {
    if clips.is_empty() {
        bail!("run_composited_multi: no clip to export");
    }
    let (out_w, out_h) = (params.width, params.height);
    crate::export_probe::reset();
    let t0 = std::time::Instant::now();
    let mut frames: u64 = 0;

    // fps : explicite > dérivé du premier clip.
    let out_fps = params.fps.unwrap_or(30) as i32;
    // Débit fourni par l'app (taille ET cadence). Repli pour le banc et les tests seulement,
    // le même que `pipeline_windows` : 8Mbps @ 1920x1080 quelle que soit la cadence.
    let bit_rate = params.bit_rate.unwrap_or_else(|| {
        ((out_w as i64 * out_h as i64 * 8_000_000) / (1920 * 1080)).max(2_000_000)
    });

    // ---- decodeurs : un par chemin, réutilisés entre clips (screen ≠ webcam → 2 maps) ----
    let mut screen_decs: std::collections::HashMap<String, Decoder> =
        std::collections::HashMap::new();
    let mut webcam_decs: std::collections::HashMap<String, Decoder> =
        std::collections::HashMap::new();

    // ---- encodeur (candidat VT ou software) ----
    let enc =
        VideoEncoder::open(&params.codec, gpu, out_w as i32, out_h as i32, out_fps, bit_rate)?;
    let ectx = enc.ctx;
    let enc = std::cell::RefCell::new(enc);

    // ---- muxer MP4 ----
    let mut octx: *mut crate::ffi::AVFormatContext = ptr::null_mut();
    let outc = CString::new(out)?;
    unsafe {
        crate::ffi::averr(
            crate::ffi::avformat_alloc_output_context2(
                &mut octx,
                ptr::null(),
                ptr::null(),
                outc.as_ptr(),
            ),
            "alloc_output_context2",
        )?;
    }
    let _output = OutputGuard(octx);
    let ostream = unsafe { crate::ffi::avformat_new_stream(octx, ptr::null()) };
    if ostream.is_null() {
        bail!("avformat_new_stream");
    }
    unsafe {
        crate::ffi::averr(
            crate::ffi::avcodec_parameters_from_context((*ostream).codecpar, ectx),
            "params_from_ctx",
        )?;
        (*ostream).time_base = (*ectx).time_base;
    }

    let mut pb: *mut crate::ffi::AVIOContext = ptr::null_mut();
    unsafe {
        crate::ffi::averr(
            crate::ffi::avio_open(&mut pb, outc.as_ptr(), crate::ffi::AVIO_FLAG_WRITE as i32),
            "avio_open",
        )?;
        crate::ffi::sn_fmt_set_pb(octx, pb);
    }
    // L'encodeur AAC doit exister AVANT l'en-tête : le muxer y écrit la table des flux, et
    // un flux ajouté après coup n'y figure pas. Tout ce qu'il consomme (`audio.rs` :
    // décodage, WSOLA, mix, plan de concaténation) était déjà portable — c'est le muxing
    // qui manquait, pas la machinerie.
    let mut audio_encoder = unsafe { AacEncoder::open(octx)? };
    unsafe {
        crate::ffi::averr(
            crate::ffi::avformat_write_header(octx, ptr::null_mut()),
            "write_header",
        )?;
    }
    // Un PCM par clip, assemblé après la marche vidéo : c'est elle qui dit combien de
    // frames chaque clip a réellement produit, donc combien d'audio lui revient.
    let mut audio_jobs: ClipAudioJobs<Option<PlanarPcm>> =
        ClipAudioJobs::with_control(clips.len(), control.clone());
    let mut clip_frame_counts: Vec<u64> = vec![0; clips.len()];

    let opkt = unsafe { crate::ffi::av_packet_alloc() };
    let _opkt = PacketGuard(opkt);

    // La marche de timeline est PARTAGÉE (`timeline_walk`) : c'est elle qui décide quelle
    // frame source appartient à quelle frame de sortie, en tenant compte des régions de
    // vitesse, du fenêtrage de scène par clip et du curseur. La version maison qui vivait
    // ici décodait 1:1 en avançant `t` de `1/fps`, donc elle ignorait tout cela — et c'est
    // exactement le bug de troncature en slow-motion que la doc de `walk_composited_timeline`
    // raconte avoir déjà coûté une fois.
    let scene = comp.scene_snapshot();
    frames = unsafe {
        crate::timeline_walk::walk_composited_timeline(
            clips,
            gpu,
            comp,
            cfg,
            out_fps,
            &scene,
            &mut screen_decs,
            &mut webcam_decs,
            &mut |clip_index, source_end_sec, speed_segments| {
                control.check()?;
                let clip = &clips[clip_index];
                if clip.has_audio && !speed_segments.is_empty() {
                    // Décodage et étirement audio lancés dès le début du clip pour recouvrir
                    // tout son rendu vidéo, y compris sur un export mono-clip.
                    let path = clip.screen.clone();
                    let sounds = scene.as_ref().and_then(|s| s.clips.get(clip_index))
                        .map(|c| c.sounds.clone()).unwrap_or_default();
                    let voice_enhance_per_clip = scene.as_ref().is_some_and(|s| {
                        s.audio.voice_enhance
                            && s.clips.iter().any(|c| c.sounds.iter().any(|cs| cs.is_voice))
                    });
                    let mix_to_mono = scene.as_ref().is_some_and(|s| s.audio.mix_to_mono);
                    let normalization = scene
                        .as_ref()
                        .map_or(crate::scene::SceneAudioNormalization::Default, |s| {
                            s.audio.resolved_normalization()
                        });
                    let source_start_sec = clip.source_start_sec;
                    let segments = speed_segments.to_vec();
                    let audio_control = control.clone();
                    audio_jobs.spawn(clip_index, move || {
                        decode_and_stretch_clip_audio(
                            clip_index,
                            &path,
                            &sounds,
                            source_start_sec,
                            source_end_sec,
                            &segments,
                            out_fps as f64,
                            voice_enhance_per_clip,
                            mix_to_mono,
                            normalization,
                            &audio_control,
                        )
                    });
                }
                Ok(())
            },
            &mut |n| {
                control.check()?;
                enc.borrow_mut().send_composited(comp, out_w, out_h, n as i64)?;
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::DrainMux);
                    drain_encoder(ectx, octx, ostream, opkt)?;
                }
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::Progress);
                    progress(n + 1);
                }
                Ok(())
            },
            &mut |clip_index, _source_end_sec, frames_in_clip, _speed_segments| {
                clip_frame_counts[clip_index] = frames_in_clip;
                // Drain the pipelined GPU frame before the next clip seeks/rewrites `CpuFrames`.
                enc.borrow_mut().flush_pending(comp)?;
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::DrainMux);
                    drain_encoder(ectx, octx, ostream, opkt)?;
                }
                Ok(())
            },
        )?
    };
    comp.set_timeline_time(None);
    comp.set_scene(scene.clone());

    // Flush : vider l'éventuelle frame VT pipelinée puis envoyer un null frame à l'encodeur.
    unsafe {
        {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::Finalize);
            enc.borrow_mut().flush_pending(comp)?;
            drain_encoder(ectx, octx, ostream, opkt)?;
            crate::ffi::averr(
                crate::ffi::avcodec_send_frame(ectx, ptr::null_mut()),
                "send_frame_flush",
            )?;
            drain_encoder(ectx, octx, ostream, opkt)?;
        }

        // Le plan part des frames RÉELLEMENT produites par clip, pas des durées demandées :
        // un clip raccourci (source plus courte que sa borne) doit voir son audio raccourci
        // d'autant, sinon la piste dérive pour tous les suivants.
        // Récupération des jobs audio lancés pendant le parcours. `spawn` en admet quatre
        // avant d'en collecter un, donc il en reste au plus quatre à attendre ici — bornés
        // par le plus lent, pas par leur somme ; les autres se sont recouverts avec
        // l'encodage vidéo.
        let clip_pcm: Vec<Option<PlanarPcm>> = {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::AudioWait);
            audio_jobs
                .into_results()
                .into_iter()
                .map(|slot| slot.flatten())
                .collect()
        };

        let declared_audio: Vec<bool> = clips.iter().map(|clip| clip.has_audio).collect();
        let plan = build_audio_concat_plan(&clip_frame_counts, &declared_audio, out_fps as f64);
        {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::AudioFinish);
            audio_encoder.encode(
                &assemble_export_audio(clip_pcm, &plan, scene.as_ref(), control)?,
                octx,
            )?;
        }

        {
            let _p = crate::export_probe::scope(crate::export_probe::Stage::MuxTrailer);
            crate::ffi::averr(
                crate::ffi::av_write_trailer(octx),
                "write_trailer",
            )?;
        }
        // Fichier fermé et contexte libéré par `_output` en fin de portée, avant que
        // `with_validated_mp4_output` ne renomme le MP4.
    }

    let wall_s = t0.elapsed().as_secs_f64();
    crate::export_probe::report(wall_s, frames);
    Ok(Stats {
        frames,
        wall_s,
        fps: if wall_s > 0.0 { frames as f64 / wall_s } else { 0.0 },
        video_duration_s: frames as f64 / out_fps as f64,
    })
}

/// Draine les paquets de l'encodeur vers le muxer — symétrique de
/// `pipeline_windows::drain_encoder`.
unsafe fn drain_encoder(
    ectx: *mut crate::ffi::AVCodecContext,
    octx: *mut crate::ffi::AVFormatContext,
    ostream: *mut crate::ffi::AVStream,
    opkt: *mut crate::ffi::AVPacket,
) -> Result<()> {
    use crate::ffi::*;
    loop {
        let r = avcodec_receive_packet(ectx, opkt);
        if r == AVERROR_EOF {
            return Ok(());
        }
        if r == AVERROR_EAGAIN {
            return Ok(());
        }
        averr(r, "receive_packet")?;
        // VideoToolbox hands its packets back without a duration. The MP4 muxer then gives the
        // last sample none and ends the edit list on its pts, and a player drops that frame
        // whenever its pts falls on a whole millisecond (every third frame index): a 30 fps
        // export of 277 frames played 276. The time base is 1/fps, so one tick is one frame.
        if (*opkt).duration <= 0 {
            (*opkt).duration = 1;
        }
        av_packet_rescale_ts(opkt, (*ectx).time_base, (*ostream).time_base);
        averr(
            av_interleaved_write_frame(octx, opkt),
            "interleaved_write_frame",
        )?;
        av_packet_unref(opkt);
    }
}

/// Count displayable frames by software decoding, including delayed frames at
/// EOF. No container frame-count metadata or duration estimate is required.
pub fn probe_frame_count(path: &str) -> Result<u64> {
    crate::export_control::count_decoded_video_frames(Path::new(path))
}

// Marqueur pour préserver la signature `fn run_composited(_: &Compositor, ...)`
// quand on câblera l'implémentation ; actuellement `Compositor` est utilisé via la
// cfg-re-export `crate::compositor::Compositor`, et cette fonction helper garantit
// que le type reste référencé.
#[allow(dead_code)]
fn _typecheck_compositor(_c: &Compositor, _g: &Gpu) {}
