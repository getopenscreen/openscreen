//! C0 (§9) : décode D3D11VA (screen) → encode h264_amf → mux MP4, sur NOTRE device.
//! Aucun composite. Mesuré au plus extérieur (§10) : Instant (mappe QPC) autour de
//! tout le run, deux lectures seulement. Rien dans la boucle ne peut fausser le fps.

use crate::audio::{assemble_export_audio, build_audio_concat_plan, AacEncoder, PlanarPcm};
use crate::audio_jobs::{decode_and_stretch_clip_audio, ClipAudioJobs};
use crate::compositor::{Compositor, OUT_H, OUT_W};
use crate::config::Cfg;
use crate::cpu_frames::CpuFrames;
use crate::cursor::CursorTrack;
use crate::d3d::{Backend, Gpu};
use crate::export_control::{with_validated_mp4_output, ExportControl};
use crate::ffi::*;
use crate::regions::{speed_segments_for_window, SpeedSegment};
use crate::scene::Scene;
// `walk_composited_timeline` / `advance_decoder_to` vivaient ici ; ils sont
// portables et servent aussi au pipeline macOS et à `gif_export` — voir
// `timeline_walk.rs` pour le pourquoi du déplacement.
use crate::timeline_walk::{walk_composited_timeline, NextFrameTime};
use anyhow::{anyhow, bail, Result};
use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::path::Path;
use std::ptr;
use std::time::Instant;
use windows::core::Interface;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DecodeFrameTestFault {
    AfterAllocations,
    PacketAllocNull,
    FrameAllocNull,
    CloneNull,
    EofSendError,
    AttachBufferRefNull,
}

#[cfg(test)]
thread_local! {
    static DECODE_FRAME_TEST_FAULT: std::cell::Cell<Option<DecodeFrameTestFault>> =
        const { std::cell::Cell::new(None) };
    static DECODE_FRAME_TEST_PACKET_RELEASED: std::cell::RefCell<
        Option<std::sync::Arc<std::sync::atomic::AtomicBool>>
    > = const { std::cell::RefCell::new(None) };
    static DECODE_FRAME_TEST_FRAME_RELEASED: std::cell::RefCell<
        Option<std::sync::Arc<std::sync::atomic::AtomicBool>>
    > = const { std::cell::RefCell::new(None) };
    static DECODE_FRAME_TEST_HWDEV_OBSERVER: std::cell::Cell<*mut AVBufferRef> =
        const { std::cell::Cell::new(ptr::null_mut()) };
}

#[cfg(test)]
unsafe extern "C" fn observe_test_buffer_release(opaque: *mut c_void, data: *mut u8) {
    let released = Box::from_raw(opaque as *mut std::sync::Arc<std::sync::atomic::AtomicBool>);
    released.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(Box::from_raw(data));
}

#[cfg(test)]
unsafe fn install_decode_frame_lifetime_probes(
    hwdev: *mut AVBufferRef,
    pkt: *mut AVPacket,
    frame: *mut AVFrame,
) -> Result<()> {
    let should_fail = DECODE_FRAME_TEST_FAULT
        .with(|fault| fault.get() == Some(DecodeFrameTestFault::AfterAllocations));
    if !should_fail {
        return Ok(());
    }

    let packet_released = DECODE_FRAME_TEST_PACKET_RELEASED.with(|signal| {
        signal
            .borrow()
            .as_ref()
            .expect("packet release signal")
            .clone()
    });
    let frame_released = DECODE_FRAME_TEST_FRAME_RELEASED.with(|signal| {
        signal
            .borrow()
            .as_ref()
            .expect("frame release signal")
            .clone()
    });
    let packet_data = Box::into_raw(Box::new(0u8));
    let packet_opaque = Box::into_raw(Box::new(packet_released));
    let packet_buf = av_buffer_create(
        packet_data,
        1,
        Some(observe_test_buffer_release),
        packet_opaque as *mut c_void,
        0,
    );
    if packet_buf.is_null() {
        drop(Box::from_raw(packet_data));
        drop(Box::from_raw(packet_opaque));
        bail!("test av_buffer_create(packet)");
    }
    (*pkt).buf = packet_buf;
    (*pkt).data = packet_data;
    (*pkt).size = 1;

    let frame_data = Box::into_raw(Box::new(0u8));
    let frame_opaque = Box::into_raw(Box::new(frame_released));
    let frame_buf = av_buffer_create(
        frame_data,
        1,
        Some(observe_test_buffer_release),
        frame_opaque as *mut c_void,
        0,
    );
    if frame_buf.is_null() {
        drop(Box::from_raw(frame_data));
        drop(Box::from_raw(frame_opaque));
        bail!("test av_buffer_create(frame)");
    }
    (*frame).buf[0] = frame_buf;
    (*frame).data[0] = frame_data;

    let observer = av_buffer_ref(hwdev);
    if observer.is_null() {
        bail!("test av_buffer_ref(hwdev)");
    }
    DECODE_FRAME_TEST_HWDEV_OBSERVER.with(|slot| slot.set(observer));
    bail!("injected failure after decode allocations")
}

#[cfg(test)]
fn decode_frame_test_fault_is(expected: DecodeFrameTestFault) -> bool {
    DECODE_FRAME_TEST_FAULT.with(|fault| fault.get() == Some(expected))
}

unsafe fn decode_packet_alloc() -> *mut AVPacket {
    #[cfg(test)]
    if decode_frame_test_fault_is(DecodeFrameTestFault::PacketAllocNull) {
        return ptr::null_mut();
    }
    av_packet_alloc()
}

unsafe fn decode_frame_alloc() -> *mut AVFrame {
    #[cfg(test)]
    if decode_frame_test_fault_is(DecodeFrameTestFault::FrameAllocNull) {
        return ptr::null_mut();
    }
    av_frame_alloc()
}

unsafe fn clone_decoded_frame(frame: *const AVFrame) -> *mut AVFrame {
    #[cfg(test)]
    if decode_frame_test_fault_is(DecodeFrameTestFault::CloneNull) {
        return ptr::null_mut();
    }
    av_frame_clone(frame)
}

unsafe fn send_decode_eof(dctx: *mut AVCodecContext) -> i32 {
    #[cfg(test)]
    if decode_frame_test_fault_is(DecodeFrameTestFault::EofSendError) {
        return AVERROR_INVALIDDATA;
    }
    avcodec_send_packet(dctx, ptr::null())
}

unsafe fn ref_decode_hw_device(hwdev: *const AVBufferRef) -> *mut AVBufferRef {
    #[cfg(test)]
    if decode_frame_test_fault_is(DecodeFrameTestFault::AttachBufferRefNull) {
        let observer = av_buffer_ref(hwdev);
        DECODE_FRAME_TEST_HWDEV_OBSERVER.with(|slot| slot.set(observer));
        return ptr::null_mut();
    }
    av_buffer_ref(hwdev)
}

// Macros libav non générées par bindgen (function-like). Valeurs Windows/MSVC.
// `AVERROR(EAGAIN)` dépend de la plateforme (cf. `crate::ffi`) ; ce fichier est
// Windows-only, mais garder une troisième copie de la valeur est ce qui a laissé
// le port macOS naître avec la mauvaise.
use crate::ffi::{AVERROR_EAGAIN, AVERROR_EOF};
const AVSEEK_FLAG_BACKWARD: i32 = 1; // seek vers la keyframe <= ts (macro non générée)

// Accesseurs shim.c (AVFormatContext opaque côté bindgen).
extern "C" {
    fn sn_fmt_stream(s: *mut AVFormatContext, i: i32) -> *mut AVStream;
    fn sn_fmt_nb_streams(s: *mut AVFormatContext) -> u32;
    fn sn_fmt_duration(s: *mut AVFormatContext) -> i64;
    fn sn_fmt_get_pb(s: *mut AVFormatContext) -> *mut AVIOContext;
    fn sn_fmt_set_pb(s: *mut AVFormatContext, p: *mut AVIOContext);
}

pub struct Stats {
    pub frames: u64,
    pub wall_s: f64,
    pub fps: f64,
    /// Durée de la vidéo exportée (secondes) = frames / cadence de sortie. Distincte de
    /// `wall_s` (temps de rendu réel) — sert au message de succès ("vidéo de Xs exportée en Ys").
    pub video_duration_s: f64,
}

/// Garde RAII sur une AVFrame (la libère au Drop).
pub struct FrameGuard(pub *mut AVFrame);
impl Drop for FrameGuard {
    fn drop(&mut self) {
        unsafe { av_frame_free(&mut self.0) };
    }
}

struct PacketGuard(*mut AVPacket);
impl Drop for PacketGuard {
    fn drop(&mut self) {
        unsafe { av_packet_free(&mut self.0) };
    }
}

/// Garde RAII sur le conteneur de sortie : ferme son fichier puis le libère au Drop, `?` compris.
/// Une annulation est une sortie ordinaire, et Windows refuse de supprimer le MP4 partiel tant
/// que ffmpeg le tient ouvert.
struct OutputGuard(*mut AVFormatContext);
impl Drop for OutputGuard {
    fn drop(&mut self) {
        unsafe {
            let mut pb = sn_fmt_get_pb(self.0);
            if !pb.is_null() {
                avio_closep(&mut pb);
                sn_fmt_set_pb(self.0, ptr::null_mut());
            }
            avformat_free_context(self.0);
        }
    }
}

/// Garde RAII sur un `AVBufferRef` (le désréférence au Drop ; nul accepté).
struct BufferGuard(*mut AVBufferRef);
impl Drop for BufferGuard {
    fn drop(&mut self) {
        unsafe { av_buffer_unref(&mut self.0) };
    }
}

/// Décode la n-ième frame d'une source sur NOTRE device (textures échantillonnables).
/// Sert le harnais de composition (S3+), hors mesure. Retourne une frame indépendante.
pub fn decode_frame_n(path: &str, gpu: &Gpu, n: u32) -> Result<FrameGuard> {
    unsafe { decode_frame_n_inner(path, gpu, n) }
}

unsafe fn decode_frame_n_inner(path: &str, gpu: &Gpu, n: u32) -> Result<FrameGuard> {
    let mut fmt: *mut AVFormatContext = ptr::null_mut();
    let cpath = CString::new(path)?;
    averr(
        avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
        "open_input",
    )?;
    let mut resources = DecoderOpenResources {
        fmt,
        dctx: ptr::null_mut(),
        hwdev: ptr::null_mut(),
    };
    averr(
        avformat_find_stream_info(resources.fmt, ptr::null_mut()),
        "find_stream_info",
    )?;
    let vidx = av_find_best_stream(
        resources.fmt,
        AVMediaType::AVMEDIA_TYPE_VIDEO,
        -1,
        -1,
        ptr::null_mut(),
        0,
    );
    if vidx < 0 {
        bail!("no video stream");
    }
    let stream = sn_fmt_stream(resources.fmt, vidx);
    let codecpar = (*stream).codecpar;
    let codec_id = (*codecpar).codec_id;
    if !d3d11va_for_codec(codec_id) {
        bail!(
            "decode_frame_n only supports H.264 D3D11VA (codec_id {})",
            codec_id as i32
        );
    }
    let (dec, dctx) = require_decoder(codecpar)?;
    resources.dctx = dctx;
    averr(
        avcodec_parameters_to_context(resources.dctx, codecpar),
        "params_to_ctx",
    )?;
    allow_d3d11va_h264_baseline(resources.dctx);

    resources.hwdev = attach_d3d11va(resources.dctx, gpu)?;
    averr(
        avcodec_open2(resources.dctx, dec, ptr::null_mut()),
        "avcodec_open2",
    )?;

    let pkt = PacketGuard(decode_packet_alloc());
    if pkt.0.is_null() {
        bail!("av_packet_alloc");
    }
    let frame = FrameGuard(decode_frame_alloc());
    if frame.0.is_null() {
        bail!("av_frame_alloc");
    }
    #[cfg(test)]
    install_decode_frame_lifetime_probes(resources.hwdev, pkt.0, frame.0)?;
    let mut got: u32 = 0;
    let mut result: *mut AVFrame = ptr::null_mut();

    'outer: loop {
        let r = av_read_frame(resources.fmt, pkt.0);
        if r == AVERROR_EOF {
            averr(send_decode_eof(resources.dctx), "send_eof")?;
        } else {
            averr(r, "read_frame")?;
            if (*pkt.0).stream_index != vidx {
                av_packet_unref(pkt.0);
                continue;
            }
            averr(avcodec_send_packet(resources.dctx, pkt.0), "send_packet")?;
            av_packet_unref(pkt.0);
        }
        loop {
            let r = avcodec_receive_frame(resources.dctx, frame.0);
            if r == AVERROR_EAGAIN || r == AVERROR_EOF {
                if r == AVERROR_EOF {
                    break 'outer;
                }
                break;
            }
            averr(r, "receive_frame")?;
            if got == n {
                // Callers hand this frame to `Compositor::nv12_srvs`, which reads a D3D11
                // texture. `get_hw_format`'s software fallback (#1532) has none.
                if (*frame.0).format != AVPixelFormat::AV_PIX_FMT_D3D11 as i32 {
                    bail!(
                        "decode_frame_n: no D3D11 surface for this stream (format {})",
                        (*frame.0).format
                    );
                }
                result = clone_decoded_frame(frame.0);
                if result.is_null() {
                    bail!("av_frame_clone");
                }
                break 'outer;
            }
            got += 1;
        }
    }

    if result.is_null() {
        bail!("frame {n} not found");
    }
    Ok(FrameGuard(result))
}

fn averr(ret: i32, ctx: &str) -> Result<()> {
    if ret < 0 {
        let mut buf = [0i8; 256];
        unsafe { av_strerror(ret, buf.as_mut_ptr(), buf.len()) };
        let msg = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy();
        bail!("{ctx}: {ret} ({msg})");
    }
    Ok(())
}

/// FFmpeg's DXVA/D3D11VA profile table accepts Constrained Baseline, Main and High,
/// but not plain H.264 Baseline. Chrome MediaRecorder emits plain Baseline even when
/// the bitstream uses the same hardware-decodable subset (no FMO/ASO); without this
/// opt-in FFmpeg rejects the profile before asking the D3D11 driver for a decoder.
/// Keep the mismatch allowance restricted to that exact profile rather than weakening
/// validation for every codec/profile handled by this shared decoder path.
unsafe fn allow_d3d11va_h264_baseline(dctx: *mut AVCodecContext) {
    if (*dctx).profile == AV_PROFILE_H264_BASELINE as i32 {
        (*dctx).hwaccel_flags |= AV_HWACCEL_FLAG_ALLOW_PROFILE_MISMATCH as i32;
    }
}

/// D3D11VA in this crate accelerates H.264 and HEVC (H.265) recordings/imports (`EXP-P0-3`).
/// AV1/VP9 (legacy WebMs, imports) must not attach a D3D11 device — that has aborted the
/// Electron process at clip boundaries (#554). macOS already software-falls back when
/// VideoToolbox refuses those codecs.
fn d3d11va_for_codec(codec_id: AVCodecID::Type) -> bool {
    matches!(
        codec_id,
        AVCodecID::AV_CODEC_ID_H264 | AVCodecID::AV_CODEC_ID_HEVC
    )
}

/// Per-stream refinement of `d3d11va_for_codec`:
/// - H.264: FFmpeg only offers a D3D11 NV12 surface for 8-bit 4:2:0 (`YUV420P`/`YUVJ420P`);
///   High 10 (`yuv420p10le`) and 4:2:2 / 4:4:4 take the software `CpuFrames` path (#1532).
/// - HEVC: supports both 8-bit Main (`NV12`) and 10-bit Main10 (`P010` via `YUV420P10LE`).
///
/// An unknown pixel format (`AV_PIX_FMT_NONE`) keeps the hardware path; if the driver then
/// offers no D3D11 surface, `get_hw_format` falls back cleanly to software.
fn d3d11va_for_stream(codec_id: AVCodecID::Type, format: AVPixelFormat::Type) -> bool {
    match codec_id {
        AVCodecID::AV_CODEC_ID_H264 => matches!(
            format,
            AVPixelFormat::AV_PIX_FMT_NONE
                | AVPixelFormat::AV_PIX_FMT_YUV420P
                | AVPixelFormat::AV_PIX_FMT_YUVJ420P
        ),
        AVCodecID::AV_CODEC_ID_HEVC => matches!(
            format,
            AVPixelFormat::AV_PIX_FMT_NONE
                | AVPixelFormat::AV_PIX_FMT_YUV420P
                | AVPixelFormat::AV_PIX_FMT_YUVJ420P
                | AVPixelFormat::AV_PIX_FMT_YUV420P10LE
        ),
        _ => false,
    }
}

/// Choose the D3D11VA surface `sw_format` (`NV12` for 8-bit, `P010LE` for 10-bit HEVC Main10).
fn d3d11va_sw_format(
    codec_id: AVCodecID::Type,
    sw_pix_fmt: AVPixelFormat::Type,
    profile: i32,
) -> AVPixelFormat::Type {
    if codec_id == AVCodecID::AV_CODEC_ID_HEVC
        && (sw_pix_fmt == AVPixelFormat::AV_PIX_FMT_YUV420P10LE
            || profile == AV_PROFILE_HEVC_MAIN_10 as i32)
    {
        AVPixelFormat::AV_PIX_FMT_P010LE
    } else {
        AVPixelFormat::AV_PIX_FMT_NV12
    }
}

unsafe fn require_decoder_id(
    codec_id: AVCodecID::Type,
) -> Result<(*const AVCodec, *mut AVCodecContext)> {
    let dec = avcodec_find_decoder(codec_id);
    if dec.is_null() {
        bail!("no decoder for codec_id {}", codec_id as i32);
    }
    let dctx = avcodec_alloc_context3(dec);
    if dctx.is_null() {
        bail!("avcodec_alloc_context3");
    }
    Ok((dec, dctx))
}

unsafe fn require_decoder(
    codecpar: *mut AVCodecParameters,
) -> Result<(*const AVCodec, *mut AVCodecContext)> {
    if codecpar.is_null() {
        bail!("codecpar null");
    }
    require_decoder_id((*codecpar).codec_id)
}

unsafe fn attach_d3d11va(dctx: *mut AVCodecContext, gpu: &Gpu) -> Result<*mut AVBufferRef> {
    let mut hwdev = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
    if hwdev.is_null() {
        bail!("av_hwdevice_ctx_alloc");
    }
    let hwdc = (*hwdev).data as *mut AVHWDeviceContext;
    let d3dctx = (*hwdc).hwctx as *mut AVD3D11VADeviceContext;
    let dev_clone = gpu.device.clone();
    (*d3dctx).device = dev_clone.as_raw() as *mut ID3D11Device;
    std::mem::forget(dev_clone);
    if let Err(error) = averr(av_hwdevice_ctx_init(hwdev), "hwdevice_ctx_init") {
        av_buffer_unref(&mut hwdev);
        return Err(error);
    }
    let dctx_hwdev = ref_decode_hw_device(hwdev);
    if dctx_hwdev.is_null() {
        av_buffer_unref(&mut hwdev);
        bail!("av_buffer_ref(hw_device_ctx)");
    }
    (*dctx).hw_device_ctx = dctx_hwdev;
    (*dctx).get_format = Some(get_hw_format);
    Ok(hwdev)
}

// D3D11_TEXTURE2D_DESC.BindFlags (valeurs SDK)
const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
const D3D11_BIND_DECODER: u32 = 0x200;

/// get_format du décodeur : impose la surface D3D11 (§5), sinon ffmpeg retombe en NV12 CPU.
/// Et surtout (§5) : crée un frames-context AVEC BIND_SHADER_RESOURCE, pour que le
/// compositeur HLSL de S3+ échantillonne directement les textures décodeur.
unsafe extern "C" fn get_hw_format(
    ctx: *mut AVCodecContext,
    mut fmts: *const AVPixelFormat::Type,
) -> AVPixelFormat::Type {
    let mut software = None;
    while *fmts != AVPixelFormat::AV_PIX_FMT_NONE {
        if *fmts == AVPixelFormat::AV_PIX_FMT_D3D11 {
            // frames-context manuel : impose BindFlags (sinon ffmpeg met BIND_DECODER seul,
            // et les surfaces ne sont pas échantillonnables → §5).
            let mut frames = av_hwframe_ctx_alloc((*ctx).hw_device_ctx);
            if !frames.is_null() {
                let fc = (*frames).data as *mut AVHWFramesContext;
                (*fc).format = AVPixelFormat::AV_PIX_FMT_D3D11;
                (*fc).sw_format =
                    d3d11va_sw_format((*ctx).codec_id, (*ctx).sw_pix_fmt, (*ctx).profile);
                (*fc).width = (*ctx).coded_width;
                (*fc).height = (*ctx).coded_height;
                (*fc).initial_pool_size = 32; // DPB H.264/HEVC (refs) + frames en vol
                let d3dfc = (*fc).hwctx as *mut AVD3D11VAFramesContext;
                (*d3dfc).BindFlags = D3D11_BIND_DECODER | D3D11_BIND_SHADER_RESOURCE;
                if av_hwframe_ctx_init(frames) >= 0 {
                    (*ctx).hw_frames_ctx = frames;
                    return AVPixelFormat::AV_PIX_FMT_D3D11;
                }
                // Driver rejected the D3D11 surface format (e.g. GPU lacks HEVC/P010 decode):
                // free the frames context and continue scanning for a software pixel format.
                av_buffer_unref(&mut frames);
            }
            fmts = fmts.add(1);
            continue;
        }
        let desc = av_pix_fmt_desc_get(*fmts);
        if software.is_none()
            && !desc.is_null()
            && (*desc).flags & AV_PIX_FMT_FLAG_HWACCEL as u64 == 0
        {
            software = Some(*fmts);
        }
        fmts = fmts.add(1);
    }
    // No D3D11 surface for this stream (High 10, 4:2:2, 4:4:4 whose format was unknown at
    // open, #1532): decode in software. `Decoder::present` routes the frame to CpuFrames.
    software.unwrap_or(AVPixelFormat::AV_PIX_FMT_NONE)
}

pub fn run_c0(screen: &str, out: &str, gpu: &Gpu) -> Result<Stats> {
    discard_partial_output(out, unsafe { run_c0_inner(screen, out, gpu) })
}

/// Un run interrompu laisse le MP4 sans son `moov` : illisible, et portant exactement le nom du
/// fichier que l'utilisateur croit avoir exporté. Le retirer plutôt que le laisser traîner.
///
/// Posé sur les façades plutôt que sur chaque `?` : les `*_inner` sortent par une trentaine de
/// points, tous concernés de la même façon.
///
/// ponytail: seul le fichier est nettoyé ; les contextes ffmpeg alloués dans les `*_inner` fuient
/// toujours sur ces sorties-là (il faudrait une garde RAII par pointeur, comme `FrameGuard`).
/// Un export raté est rare et ne boucle pas — à reprendre si ça devient un mode de marche.
fn discard_partial_output(out: &str, result: Result<Stats>) -> Result<Stats> {
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

unsafe fn run_c0_inner(screen: &str, out: &str, gpu: &Gpu) -> Result<Stats> {
    // ---- entrée : demux ----
    let mut fmt: *mut AVFormatContext = ptr::null_mut();
    let cpath = CString::new(screen)?;
    averr(
        avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
        "avformat_open_input",
    )?;
    let mut resources = DecoderOpenResources {
        fmt,
        dctx: ptr::null_mut(),
        hwdev: ptr::null_mut(),
    };
    averr(
        avformat_find_stream_info(resources.fmt, ptr::null_mut()),
        "find_stream_info",
    )?;

    let vidx = av_find_best_stream(
        resources.fmt,
        AVMediaType::AVMEDIA_TYPE_VIDEO,
        -1,
        -1,
        ptr::null_mut(),
        0,
    );
    if vidx < 0 {
        bail!("no video stream");
    }
    let stream = sn_fmt_stream(resources.fmt, vidx);
    let codecpar = (*stream).codecpar;

    // ---- décodeur D3D11VA sur NOTRE device (H.264/HEVC; see d3d11va_for_codec) ----
    if !d3d11va_for_codec((*codecpar).codec_id) {
        bail!(
            "C0 D3D11VA only supports H.264/HEVC (codec_id {})",
            (*codecpar).codec_id as i32
        );
    }
    let (dec, dctx) = require_decoder(codecpar)?;
    resources.dctx = dctx;
    averr(
        avcodec_parameters_to_context(resources.dctx, codecpar),
        "params_to_ctx",
    )?;
    allow_d3d11va_h264_baseline(resources.dctx);

    resources.hwdev = attach_d3d11va(resources.dctx, gpu)?;
    averr(
        avcodec_open2(resources.dctx, dec, ptr::null_mut()),
        "avcodec_open2(dec)",
    )?;
    let (mut fmt, dctx, hwdev) = resources.into_raw();

    // ---- encodeur (ouvert paresseusement à la 1re frame : il lui faut ses dims + hw_frames_ctx) ----
    let mut enc: Option<VideoEncoder> = None;
    let mut ectx: *mut AVCodecContext = ptr::null_mut();

    // ---- sortie : mux MP4 ----
    let mut octx: *mut AVFormatContext = ptr::null_mut();
    let outc = CString::new(out)?;
    averr(
        avformat_alloc_output_context2(&mut octx, ptr::null(), ptr::null(), outc.as_ptr()),
        "alloc_output_context2",
    )?;
    let mut ostream: *mut AVStream = ptr::null_mut();

    let pkt = av_packet_alloc();
    let opkt = av_packet_alloc();
    let frame = av_frame_alloc();

    let mut frames: u64 = 0;

    // =========== MESURE : plus extérieure possible (§10) ===========
    crate::export_probe::reset();
    let t0 = Instant::now();

    // pompe : read → decode → (open enc) → encode → mux
    loop {
        let r = av_read_frame(fmt, pkt);
        if r == AVERROR_EOF {
            break;
        }
        averr(r, "av_read_frame")?;
        if (*pkt).stream_index != vidx {
            av_packet_unref(pkt);
            continue;
        }
        averr(avcodec_send_packet(dctx, pkt), "send_packet")?;
        av_packet_unref(pkt);

        loop {
            let r = avcodec_receive_frame(dctx, frame);
            if r == AVERROR_EAGAIN || r == AVERROR_EOF {
                break;
            }
            averr(r, "receive_frame")?;

            if enc.is_none() {
                // config depuis la 1re frame décodée : dims réelles + frames_ctx D3D11
                let opened = VideoEncoder::open(
                    &ExportCodec::H264,
                    (*frame).width,
                    (*frame).height,
                    60,
                    8_000_000,
                    (*frame).hw_frames_ctx,
                )?;
                ectx = opened.ctx;
                enc = Some(opened);

                ostream = avformat_new_stream(octx, ptr::null());
                if ostream.is_null() {
                    bail!("avformat_new_stream");
                }
                averr(
                    avcodec_parameters_from_context((*ostream).codecpar, ectx),
                    "params_from_ctx",
                )?;
                (*ostream).time_base = (*ectx).time_base;
                let mut pb: *mut AVIOContext = ptr::null_mut();
                averr(
                    avio_open(&mut pb, outc.as_ptr(), AVIO_FLAG_WRITE as i32),
                    "avio_open",
                )?;
                sn_fmt_set_pb(octx, pb);
                averr(avformat_write_header(octx, ptr::null_mut()), "write_header")?;
            }

            (*frame).pts = frames as i64;
            enc.as_mut().unwrap().send(frame)?;
            drain_encoder(ectx, octx, ostream, opkt)?;
            frames += 1;
        }
    }

    // flush décodeur → encodeur
    avcodec_send_packet(dctx, ptr::null_mut());
    loop {
        let r = avcodec_receive_frame(dctx, frame);
        if r == AVERROR_EAGAIN || r == AVERROR_EOF {
            break;
        }
        averr(r, "flush receive_frame")?;
        let Some(encoder) = enc.as_mut() else {
            bail!("flush: first frame received at flush, encoder never opened");
        };
        (*frame).pts = frames as i64;
        encoder.send(frame)?;
        drain_encoder(ectx, octx, ostream, opkt)?;
        frames += 1;
    }
    // flush encodeur
    if let Some(encoder) = enc.as_mut() {
        encoder.send(ptr::null_mut())?;
        drain_encoder(ectx, octx, ostream, opkt)?;
        averr(av_write_trailer(octx), "write_trailer")?;
    }

    let wall_s = t0.elapsed().as_secs_f64();
    // =========== fin mesure ===========

    // teardown
    av_frame_free(&mut (frame as *mut _));
    av_packet_free(&mut (pkt as *mut _));
    av_packet_free(&mut (opkt as *mut _));
    let mut pb = sn_fmt_get_pb(octx);
    if !pb.is_null() {
        avio_closep(&mut pb);
        sn_fmt_set_pb(octx, ptr::null_mut());
    }
    avformat_free_context(octx);
    // `enc` est libéré par son Drop en fin de portée (voir run_multi_inner).
    avcodec_free_context(&mut (dctx as *mut _));
    av_buffer_unref(&mut (hwdev as *mut _));
    avformat_close_input(&mut fmt);

    let fps = frames as f64 / wall_s;
    Ok(Stats { frames, wall_s, fps, video_duration_s: frames as f64 / 60.0 })
}

/// Boucle de PREVIEW mesurée : décode → compose → readback, sans encodeur.
///
/// Pourquoi pas `run_composited` : celui-ci encode en h264_amf, qui exige le vrai GPU.
/// Le backend CPU ne peut donc pas le traverser, et les deux backends ne seraient pas
/// comparables. L'encodage est de toute façon un TROISIÈME axe (comme le rendu et le
/// décodage) et il n'a pas de repli logiciel ici — ce qui fait de la preview la seule
/// surface que le backend CPU vise réellement. C'est exactement ce que cette boucle mesure,
/// et c'est la même séquence que le thread de rendu de `live.rs`.
///
/// `frames` = nombre de frames composées ; la source boucle (`seek_to(0)`) si elle est
/// plus courte, pour que les deux backends voient exactement la même charge.
///
/// Rend aussi le DERNIER readback (`w`, `h`, RGBA8) : un backend qui compose du noir
/// serait rapide et parfaitement inutile, donc le chiffre ne veut rien dire sans l'image
/// qui va avec. C'est ce qui permet de comparer pixel à pixel les deux backends.
pub fn run_preview_bench(
    screen: &str,
    webcam: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    frames: u64,
) -> Result<(Stats, (u32, u32, Vec<u8>))> {
    unsafe {
        let mut sdec = Decoder::open(screen, gpu)?;
        let mut wdec = Decoder::open(webcam, gpu)?;

        // Hors mesure : première frame de chaque source. Le premier décodage porte
        // l'allocation du pool (matériel) ou de la texture NV12 + du contexte swscale
        // (CPU) ; le compter fausserait surtout les runs courts.
        let mut sf = sdec.next()?;
        let mut wf = wdec.next()?;
        if sf.is_null() || wf.is_null() {
            bail!("empty source (screen or webcam yields no frame)");
        }
        comp.compose_frame(sf, wf, 0.0, cfg)?;
        let _ = comp.readback_direct()?;

        let mut last = (0u32, 0u32, Vec::new());
        crate::export_probe::reset();
    let t0 = Instant::now();
        for i in 0..frames {
            sf = sdec.next()?;
            if sf.is_null() {
                sf = sdec.seek_to(0.0)?;
            }
            wf = wdec.next()?;
            if wf.is_null() {
                wf = wdec.seek_to(0.0)?;
            }
            if sf.is_null() || wf.is_null() {
                bail!("source exhausted after rewind at frame {i}");
            }
            comp.compose_frame(sf, wf, i as f32, cfg)?;
            // Le readback fait partie de la mesure : c'est ce que la preview paie
            // réellement pour afficher une frame (GPU→CPU puis canvas).
            last = comp.readback_direct()?;
        }
        let wall_s = t0.elapsed().as_secs_f64();

        Ok((
            Stats {
                frames,
                wall_s,
                fps: frames as f64 / wall_s,
                video_duration_s: frames as f64 / 60.0,
            },
            last,
        ))
    }
}

/// Décodeur qui rend une frame à la fois (pour composer 2 sources en lockstep).
/// `pub(crate)` : réutilisé par la preview/playback (voir `app.rs`).
pub struct Decoder {
    fmt: *mut AVFormatContext,
    dctx: *mut AVCodecContext,
    hwdev: *mut AVBufferRef,
    vidx: i32,
    pkt: *mut AVPacket,
    frame: *mut AVFrame,
    sent_eof: bool,
    /// PTS de la frame actuellement décodée dans `frame`, ou `None` si l'état du décodeur
    /// vient d'être jeté (ouverture, seek). Sert au chemin rapide de `seek_to` : sans lui,
    /// impossible de savoir si `frame` contient quoi que ce soit d'exploitable — un
    /// `AVFrame` fraîchement alloué a un `best_effort_timestamp` indéterminé.
    cur_pts: Option<i64>,
    /// Previous decoded frame PTS (for exact `(prev_sec, cur_sec]` bucket hits in `seek_to`).
    prev_pts: Option<i64>,
    /// Highest valid video PTS observed when hitting stream EOF (clamps audio-tail seeks cleanly).
    known_eof_pts: Option<i64>,
    /// Number of full `av_seek_frame` keyframe flushes performed (diagnostics & unit tests).
    keyframe_seek_count: u64,
    /// Backend CPU uniquement : convertit la frame système en texture NV12 et la présente
    /// sous le même contrat que D3D11VA (voir `cpu_frames`). `None` en matériel — le
    /// décodeur rend alors directement la texture du pool D3D11VA, sans copie.
    cpu: Option<CpuFrames>,
    /// Buffer de lookahead pour `peek_next_time_sec` : symétrique de
    /// `pipeline_macos::Decoder::peek_frame`. Cf. là-bas pour la justification.
    peek_frame: *mut AVFrame,
    /// `true` si `peek_frame` porte une frame décodée en attente de `commit_peek`.
    has_peek: bool,
}

/// Owns the FFmpeg resources allocated while `Decoder::open` is still fallible.
/// Once a complete `Decoder` exists, `into_raw` transfers the same three pointers
/// to it and disarms this guard so exactly one Drop path remains responsible.
struct DecoderOpenResources {
    fmt: *mut AVFormatContext,
    dctx: *mut AVCodecContext,
    hwdev: *mut AVBufferRef,
}

impl DecoderOpenResources {
    unsafe fn cleanup(&mut self) {
        avcodec_free_context(&mut self.dctx);
        av_buffer_unref(&mut self.hwdev);
        avformat_close_input(&mut self.fmt);
    }

    unsafe fn into_raw(mut self) -> (*mut AVFormatContext, *mut AVCodecContext, *mut AVBufferRef) {
        let resources = (self.fmt, self.dctx, self.hwdev);
        self.fmt = ptr::null_mut();
        self.dctx = ptr::null_mut();
        self.hwdev = ptr::null_mut();
        resources
    }
}

impl Drop for DecoderOpenResources {
    fn drop(&mut self) {
        unsafe { self.cleanup() };
    }
}

// SAFETY: `Decoder` only owns FFI pointers into FFmpeg's own heap-allocated state, which
// has no OS thread affinity — safe to create on one thread and hand off to another as long
// as it's touched from a single thread at a time (never concurrently), which is exactly the
// live-preview prefetch pattern in `live.rs`: a background thread opens+seeks a `Decoder`,
// then sends it across a channel to the render thread, which alone uses it from then on.
unsafe impl Send for Decoder {}

impl Decoder {
    /// Même point d'entrée que sur macOS, pour que `timeline_walk` reste portable. Ici le
    /// choix D3D11VA/logiciel dépend du feature level du device, pas de l'usage : l'intention
    /// n'a rien à trancher.
    pub(crate) unsafe fn open_for_export(path: &str, gpu: &Gpu) -> Result<Decoder> {
        Self::open(path, gpu)
    }

    pub unsafe fn open(path: &str, gpu: &Gpu) -> Result<Decoder> {
        let mut fmt: *mut AVFormatContext = ptr::null_mut();
        let cpath = CString::new(path)?;
        averr(
            avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
            "open_input",
        )?;
        let mut resources = DecoderOpenResources {
            fmt,
            dctx: ptr::null_mut(),
            hwdev: ptr::null_mut(),
        };
        averr(
            avformat_find_stream_info(resources.fmt, ptr::null_mut()),
            "find_stream_info",
        )?;
        let vidx = av_find_best_stream(
            resources.fmt,
            AVMediaType::AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            ptr::null_mut(),
            0,
        );
        if vidx < 0 {
            bail!("no video stream in {path}");
        }
        let stream = sn_fmt_stream(resources.fmt, vidx);
        let codecpar = (*stream).codecpar;
        let codec_id = (*codecpar).codec_id;
        let (dec, dctx) = require_decoder(codecpar)?;
        resources.dctx = dctx;
        averr(
            avcodec_parameters_to_context(resources.dctx, codecpar),
            "params_to_ctx",
        )?;
        allow_d3d11va_h264_baseline(resources.dctx);

        // Hardware D3D11VA is the H.264 8-bit 4:2:0 capture path. WARP has no video
        // decoder (`tests/warp_device_cannot_decode.rs`). AV1/VP9 (legacy WebMs, #554)
        // and H.264 High 10 / 4:2:2 / 4:4:4 (no D3D11 surface exists for them) take
        // the same software CpuFrames axis as Backend::Cpu.
        let format = (*codecpar).format as AVPixelFormat::Type;
        let want_hw = gpu.backend != Backend::Cpu && d3d11va_for_stream(codec_id, format);
        let cpu = if !want_hw {
            (*resources.dctx).thread_count = 0;
            Some(CpuFrames::new(gpu)?)
        } else if format == AVPixelFormat::AV_PIX_FMT_NONE {
            // An unknown format may still turn out to have no D3D11 surface (#1532):
            // `get_hw_format` then falls back to software, and its frames need CpuFrames.
            // ponytail: that fallback decodes on one thread (the hardware default, fixed at
            // avcodec_open2); reopen in software if a large High 10 file ever plays slowly.
            Some(CpuFrames::new(gpu)?)
        } else {
            None
        };

        if want_hw {
            resources.hwdev = attach_d3d11va(resources.dctx, gpu)?;
        }
        averr(
            avcodec_open2(resources.dctx, dec, ptr::null_mut()),
            "avcodec_open2",
        )?;
        let (fmt, dctx, hwdev) = resources.into_raw();

        Ok(Decoder {
            fmt,
            dctx,
            hwdev,
            vidx,
            pkt: av_packet_alloc(),
            frame: av_frame_alloc(),
            sent_eof: false,
            cur_pts: None,
            prev_pts: None,
            known_eof_pts: None,
            keyframe_seek_count: 0,
            cpu,
            peek_frame: av_frame_alloc(),
            has_peek: false,
        })
    }

    /// Dernière frame décodée (valide jusqu'au prochain `next`) — pour recomposer
    /// la frame courante après un changement de config, sans réavancer (preview).
    ///
    /// En backend CPU c'est la frame de PRÉSENTATION (la texture NV12 uploadée), pas la
    /// frame système du décodeur : `cur_frame` alimente `compose_frame` au même titre que
    /// `next`, donc les deux doivent rendre la même chose. Le temps (`cur_time_sec`), lui,
    /// continue de se lire sur la vraie frame décodée.
    pub fn cur_frame(&self) -> *mut AVFrame {
        // The CPU upload texture outlives the source frame. Its pixels stop
        // being current as soon as the decoded frame is released.
        if self.frame.is_null() || unsafe { (*self.frame).data[0].is_null() } {
            return ptr::null_mut();
        }
        let hw = unsafe { (*self.frame).format } == AVPixelFormat::AV_PIX_FMT_D3D11 as i32;
        let frame = match &self.cpu {
            Some(cpu) if !hw => cpu.current(),
            _ => self.frame,
        };
        // `AVFrame*` identifies the reusable container, not whether it currently contains a
        // presentable frame. It stays allocated before the first decode and can be unreffed by
        // a seek that runs to EOF. Returning that non-null shell let Player's webcam hold path
        // feed a null D3D11 texture to the compositor on replay after #554's AV1 clip.
        if frame.is_null() || unsafe { (*frame).data[0].is_null() } {
            ptr::null_mut()
        } else {
            frame
        }
    }

    /// Repositionne le flux à la première keyframe (t=0) et vide le codec — pour boucler
    /// la playback sans réallouer les décodeurs. La fixture démarre sur un IDR (§11).
    pub(crate) unsafe fn rewind(&mut self) -> Result<()> {
        // Même règle que `seek_to` : tout repositionnement invalide le peek en attente.
        // Il portait sur « la frame d'après l'ancienne position », qui n'a plus de sens
        // ici — sans ça le `next()` suivant promouvait une frame décodée avant le rewind,
        // avec son ancien `cur_pts`.
        self.has_peek = false;
        self.cur_pts = None;
        self.prev_pts = None;
        averr(av_seek_frame(self.fmt, self.vidx, 0, AVSEEK_FLAG_BACKWARD), "seek")?;
        avcodec_flush_buffers(self.dctx);
        self.sent_eof = false;
        Ok(())
    }

    pub fn keyframe_seek_count(&self) -> u64 {
        self.keyframe_seek_count
    }

    pub fn is_hardware_d3d11va(&self) -> bool {
        self.cpu.is_none()
    }

    /// Time_base du flux vidéo (secondes par unité de pts).
    unsafe fn tb_sec(&self) -> f64 {
        let tb = (*sn_fmt_stream(self.fmt, self.vidx)).time_base;
        if tb.den != 0 { tb.num as f64 / tb.den as f64 } else { 0.0 }
    }

    /// Seek keyframe vers `seconds` puis décode-avant jusqu'à la 1re frame dont le temps
    /// ≥ `seconds`. Réutilise le décodeur ouvert (pas de réouverture) : c'est LE point de
    /// perf multiclip — un seul seek par frontière de clip, décodage séquentiel ensuite,
    /// donc le débit par frame ne change pas. Renvoie la frame (ou null à EOF).
    pub unsafe fn seek_to(&mut self, seconds: f64) -> Result<*mut AVFrame> {
        let tb_sec = self.tb_sec();

        // Chemin rapide. Le seek complet ci-dessous jette TOUT l'état du décodeur et repart
        // de l'image clé précédente — jusqu'à `gop_size` frames à redécoder (60 sur nos
        // captures), et deux fois puisque écran et webcam ont chacun leur décodeur, soit
        // ~50 ms par pas de scrub mesurés. Or le cas dominant en édition n'est pas un saut :
        // c'est « la frame suivante » (scrub, pas-à-pas) ou « la même frame » (un paramètre
        // a changé, la scène est recomposée au même instant). Aucun des deux ne justifie de
        // repartir d'une image clé.
        //
        // Le critère d'arrêt du déroulement est la MÊME expression que celui du seek complet
        // (cf. `decode_seek_forward`), donc les deux chemins rendent la même frame : c'est une
        // optimisation, pas un changement de comportement.
        if tb_sec > 0.0 {
            if let Some(pts) = self.cur_pts {
                let cur = pts as f64 * tb_sec;
                let frame_dur = 1.0 / self.fps().max(1.0);
                let prev_sec = self
                    .prev_pts
                    .map(|p| p as f64 * tb_sec)
                    .unwrap_or_else(|| (cur - frame_dur).max(0.0));
                // 1) Same-frame bucket hit: `decode_seek_forward` rounds UP (`cur >= target`), so
                //    any slow forward scrub inside `(prev_sec, cur]` is ALREADY on the exact frame!
                //    Only seek_to_or_last and sequential playback may hold across EOF.
                let in_prev_bucket = seconds <= cur
                    && seconds > prev_sec + tb_sec * 0.25
                    && (cur - seconds) <= frame_dur * 1.5;
                let in_fwd_half = cur <= seconds && (seconds - cur) < frame_dur * 0.5;
                if (in_prev_bucket || in_fwd_half) && !self.cur_frame().is_null() {
                    return Ok(self.cur_frame());
                }
                // 2) La cible est DEVANT et à portée : dérouler depuis ici. Au-delà du seuil,
                //    repartir d'une image clé redevient moins cher — un seek coûte en moyenne
                //    un demi-GOP, soit ~0,5 s sur nos captures.
                if cur < seconds && seconds - cur <= SEEK_FORWARD_MAX_SEC {
                    let f = crate::timeline_walk::decode_seek_forward(self, seconds, tb_sec)?;
                    if !f.is_null() {
                        return Ok(f);
                    }
                }
            }
        }

        let frame = crate::timeline_walk::seek_indexed(self, seconds, tb_sec)?;
        if frame.is_null() {
            // Lookahead drains peek_frame, leaving the previous picture in frame.
            // A failed plain seek must invalidate it. Keep cur_pts so the explicit
            // hold path can recover the last frame at its actual timestamp.
            av_frame_unref(self.frame);
        }
        Ok(frame)
    }

    /// Sequential forward playback advancement with hold semantics (`cur <= seconds < next`):
    /// zero `av_seek_frame` calls across normal playback, clamping cleanly at video EOF.
    pub unsafe fn advance_playback_to(&mut self, seconds: f64) -> Result<*mut AVFrame> {
        let tb_sec = self.tb_sec();
        let clamped = if let (Some(eof_pts), true) = (self.known_eof_pts, tb_sec > 0.0) {
            seconds.min(eof_pts as f64 * tb_sec)
        } else {
            seconds
        };
        if tb_sec > 0.0 {
            if let Some(pts) = self.cur_pts {
                let cur = pts as f64 * tb_sec;
                let frame_dur = 1.0 / self.fps().max(1.0);
                if clamped >= cur - frame_dur * 0.5 && clamped - cur <= SEEK_FORWARD_MAX_SEC {
                    if !self.cur_frame().is_null() && clamped < cur + tb_sec * 0.5 {
                        return Ok(self.cur_frame());
                    }
                    loop {
                        match self.peek_next_time_sec()? {
                            NextFrameTime::At(next_sec) if next_sec <= clamped + tb_sec * 0.5 => {
                                let _ = self.commit_peek()?;
                            }
                            NextFrameTime::Eof => {
                                self.known_eof_pts = self.cur_pts;
                                break;
                            }
                            _ => break,
                        }
                    }
                    if !self.cur_frame().is_null() {
                        return Ok(self.cur_frame());
                    }
                }
            }
        }
        self.seek_to_or_last(clamped)
    }

    /// Ultra-fast keyframe-only preview seek (~1-4ms) for high-velocity timeline scrubbing.
    /// Snaps directly to the nearest preceding IDR without decoding up to 60 intermediate P-frames.
    pub unsafe fn seek_keyframe_fast(&mut self, seconds: f64) -> Result<*mut AVFrame> {
        let tb_sec = self.tb_sec();
        let clamped = if let (Some(eof_pts), true) = (self.known_eof_pts, tb_sec > 0.0) {
            seconds.min(eof_pts as f64 * tb_sec)
        } else {
            seconds
        };
        if tb_sec > 0.0 {
            if let Some(pts) = self.cur_pts {
                let cur = pts as f64 * tb_sec;
                let frame_dur = 1.0 / self.fps().max(1.0);
                if (clamped - cur).abs() <= frame_dur * 2.0 && !self.cur_frame().is_null() {
                    return Ok(self.cur_frame());
                }
            }
        }
        let f = self.seek_keyframe(clamped.max(0.0), tb_sec)?;
        if !f.is_null() {
            Ok(f)
        } else {
            self.seek_to_or_last(clamped)
        }
    }

    pub(crate) unsafe fn seek_keyframe(&mut self, seconds: f64, tb_sec: f64) -> Result<*mut AVFrame> {
        let target = if tb_sec > 0.0 { (seconds / tb_sec) as i64 } else { 0 };
        averr(av_seek_frame(self.fmt, self.vidx, target, AVSEEK_FLAG_BACKWARD), "seek_to")?;
        avcodec_flush_buffers(self.dctx);
        self.keyframe_seek_count = self.keyframe_seek_count.saturating_add(1);
        // L'état vient d'être jeté : plus aucune frame courante exploitable.
        self.has_peek = false;
        self.cur_pts = None;
        self.prev_pts = None;
        self.sent_eof = false;
        self.next()
    }

    /// `seek_to`, mais une cible au-delà de la dernière image se pose sur cette dernière image au
    /// lieu de ne rien rendre. L'audio d'un enregistrement dure souvent un peu plus que sa vidéo
    /// (de 12 ms à près d'une demi-seconde mesurés) : son clip finit alors après la dernière
    /// image, et y entrer par la fin, en scrubant de droite à gauche, demandait une image qui
    /// n'existe pas. Le changement de clip échouait sans bruit, et la vue gardait la scène du
    /// clip qu'on quittait.
    pub unsafe fn seek_to_or_last(&mut self, seconds: f64) -> Result<*mut AVFrame> {
        let tb_sec = self.tb_sec();
        let clamped = if let (Some(eof_pts), true) = (self.known_eof_pts, tb_sec > 0.0) {
            seconds.min(eof_pts as f64 * tb_sec)
        } else {
            seconds
        };
        let frame = self.seek_to(clamped)?;
        if !frame.is_null() {
            return Ok(frame);
        }
        // Le seek a décodé jusqu'à l'EOF : `cur_pts` est celui de la dernière image. L'EOF a vidé
        // la frame courante, donc il faut le seek complet : `take` écarte le chemin rapide.
        match self.cur_pts.take() {
            Some(last) => {
                self.known_eof_pts = Some(last);
                self.prev_pts = None;
                self.seek_to(last as f64 * tb_sec)
            }
            None => Ok(frame),
        }
    }

    /// Temps (s) de la frame courante, via son pts. 0 si pas de pts fiable.
    pub unsafe fn cur_time_sec(&self) -> f64 {
        let pts = (*self.frame).best_effort_timestamp;
        if pts == i64::MIN { 0.0 } else { pts as f64 * self.tb_sec() }
    }

    /// Cadence moyenne du flux (fps). 30 par défaut si indéterminée.
    pub unsafe fn fps(&self) -> f64 {
        let r = (*sn_fmt_stream(self.fmt, self.vidx)).avg_frame_rate;
        if r.den != 0 && r.num != 0 { r.num as f64 / r.den as f64 } else { 30.0 }
    }

    /// Durée disponible de la source : le plus long du flux vidéo et du conteneur (cf.
    /// `cover_container_duration`).
    pub(crate) unsafe fn available_duration_sec(&self) -> Option<f64> {
        crate::timeline_walk::cover_container_duration(
            self.video_stream_duration_sec(),
            sn_fmt_duration(self.fmt),
        )
    }

    /// Durée annoncée par le seul flux vidéo. La durée du stream est prioritaire ;
    /// `nb_frames / fps` sert de repli pour les conteneurs qui omettent `duration`.
    unsafe fn video_stream_duration_sec(&self) -> Option<f64> {
        let stream = sn_fmt_stream(self.fmt, self.vidx);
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

    /// Rend la prochaine frame (valide jusqu'au prochain appel), ou null à EOF.
    pub(crate) unsafe fn next(&mut self) -> Result<*mut AVFrame> {
        if self.has_peek {
            return self.commit_peek();
        }
        if !self.receive_into(self.frame)? {
            return Ok(ptr::null_mut());
        }
        let pts = (*self.frame).best_effort_timestamp;
        if let Some(old) = self.cur_pts {
            self.prev_pts = Some(old);
        }
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        self.present()
    }

    /// D3D11VA surfaces go to the compositor as they are; software frames go through
    /// CpuFrames. A D3D11VA decoder only yields software frames after `get_hw_format`'s
    /// fallback, which `open` prepares CpuFrames for.
    unsafe fn present(&mut self) -> Result<*mut AVFrame> {
        if (*self.frame).format == AVPixelFormat::AV_PIX_FMT_D3D11 as i32 {
            return Ok(self.frame);
        }
        match &mut self.cpu {
            Some(cpu) => cpu.present(self.frame),
            None => bail!("D3D11VA decoder returned a software frame without CpuFrames"),
        }
    }

    /// Décode dans `into` (buffer courant ou de lookahead) jusqu'à obtenir une frame ou
    /// l'EOF — cf. `pipeline_macos::Decoder::receive_into` pour la justification.
    unsafe fn receive_into(&mut self, into: *mut AVFrame) -> Result<bool> {
        loop {
            let r = avcodec_receive_frame(self.dctx, into);
            if r == 0 {
                return Ok(true);
            }
            if r == AVERROR_EOF {
                return Ok(false);
            }
            if r != AVERROR_EAGAIN {
                averr(r, "receive_frame")?;
            }
            if self.sent_eof {
                return Ok(false);
            }
            let rr = av_read_frame(self.fmt, self.pkt);
            if rr == AVERROR_EOF {
                avcodec_send_packet(self.dctx, ptr::null_mut());
                self.sent_eof = true;
            } else {
                averr(rr, "read_frame")?;
                if (*self.pkt).stream_index == self.vidx {
                    averr(avcodec_send_packet(self.dctx, self.pkt), "send_packet")?;
                }
                av_packet_unref(self.pkt);
            }
        }
    }

    /// Décode la prochaine frame dans le buffer de lookahead et renvoie son temps.
    /// Cf. `pipeline_macos::Decoder::peek_next_time_sec`.
    pub(crate) unsafe fn peek_next_time_sec(&mut self) -> Result<NextFrameTime> {
        if !self.has_peek {
            if !self.receive_into(self.peek_frame)? {
                return Ok(NextFrameTime::Eof);
            }
            self.has_peek = true;
        }
        let pts = (*self.peek_frame).best_effort_timestamp;
        let tb_sec = self.tb_sec();
        // Sans pts ni time_base exploitables on ne PEUT pas dire si la frame est due :
        // `Unknown`, et non `0.0` — qui passait pour « due » à tous les coups.
        Ok(if pts == i64::MIN || tb_sec <= 0.0 {
            NextFrameTime::Unknown
        } else {
            NextFrameTime::At(pts as f64 * tb_sec)
        })
    }

    /// Promotes the lookahead frame without running `CpuFrames::present()`, so multi-frame
    /// skips (`advance_decoder_to` during 2x-16x speed regions) only upload the final kept frame.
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
        if let Some(old) = self.cur_pts {
            self.prev_pts = Some(old);
        }
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        Ok(())
    }

    /// Presents the frame last promoted by `adopt_peek_without_present`.
    /// Clears `cur_pts`/`prev_pts` if presentation fails so the same-frame fast path
    /// in `seek_to` can never return a stale software surface on retry.
    pub(crate) unsafe fn present_committed(&mut self) -> Result<*mut AVFrame> {
        match self.present() {
            Ok(frame) => Ok(frame),
            Err(err) => {
                self.cur_pts = None;
                self.prev_pts = None;
                Err(err)
            }
        }
    }

    /// Promeut la frame de lookahead au rang de frame courante. Cf.
    /// `pipeline_macos::Decoder::commit_peek`.
    pub(crate) unsafe fn commit_peek(&mut self) -> Result<*mut AVFrame> {
        self.adopt_peek_without_present()?;
        self.present_committed()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            av_frame_free(&mut self.frame);
            av_frame_free(&mut self.peek_frame);
            av_packet_free(&mut self.pkt);
            avcodec_free_context(&mut self.dctx);
            av_buffer_unref(&mut self.hwdev);
            avformat_close_input(&mut self.fmt);
        }
    }
}

/// Frames-context de l'encodeur : NV12 sur notre device, bind RENDER_TARGET (§5) pour
/// que le compositeur rende directement dans les surfaces de l'encodeur.
/// Au-delà de cette distance vers l'avant, `seek_to` repart d'une image clé plutôt que de
/// dérouler. Calé sur le demi-GOP de nos captures (GOP=60 à 60 fps) : en deçà, dérouler
/// coûte moins cher que de jeter l'état du décodeur et redécoder depuis la clé précédente.
const SEEK_FORWARD_MAX_SEC: f64 = 1.05;

unsafe fn make_enc_frames(gpu: &Gpu, w: i32, h: i32) -> Result<(*mut AVBufferRef, *mut AVBufferRef)> {
    let hwdev = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
    let hwdc = (*hwdev).data as *mut AVHWDeviceContext;
    let d3dctx = (*hwdc).hwctx as *mut AVD3D11VADeviceContext;
    let dev_clone = gpu.device.clone();
    (*d3dctx).device = dev_clone.as_raw() as *mut ID3D11Device;
    std::mem::forget(dev_clone);
    averr(av_hwdevice_ctx_init(hwdev), "enc hwdevice init")?;

    let frames = av_hwframe_ctx_alloc(hwdev);
    let fc = (*frames).data as *mut AVHWFramesContext;
    (*fc).format = AVPixelFormat::AV_PIX_FMT_D3D11;
    (*fc).sw_format = AVPixelFormat::AV_PIX_FMT_NV12;
    (*fc).width = w;
    (*fc).height = h;
    (*fc).initial_pool_size = 32; // l'encodeur AMF garde plusieurs frames en vol
    // NV12 array + RENDER_TARGET refusé par ce driver ; NV12 array sans bind aussi.
    // Le combo array qui marche (prouvé par C0) = DECODER|SHADER_RESOURCE. On rend dans
    // notre propre NV12 simple (RT) puis CopySubresourceRegion vers ce pool. GPU->GPU.
    let d3dfc = (*fc).hwctx as *mut AVD3D11VAFramesContext;
    (*d3dfc).BindFlags = D3D11_BIND_DECODER | D3D11_BIND_SHADER_RESOURCE;
    averr(av_hwframe_ctx_init(frames), "enc frames init")?;
    Ok((hwdev, frames))
}

/// C1..C8 (§9) : composite 2 sources → encode, effets gatés par `cfg`. Mesuré au plus extérieur (§10).
/// `progress(frames_encodées)` est appelé à chaque frame — no-op côté bench (mesure inchangée),
/// alimente la barre de progression côté GUI. La mesure reste enveloppante (§10) : la sonde est
/// un simple `SendMessage` throttlé (µs), négligeable devant ~8 ms/frame GPU.
pub fn run_composited(
    screen: &str,
    webcam: &str,
    out: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    progress: &mut dyn FnMut(u64),
) -> Result<Stats> {
    discard_partial_output(out, unsafe {
        run_c1_inner(screen, webcam, out, gpu, comp, cfg, progress)
    })
}

unsafe fn run_c1_inner(
    screen: &str,
    webcam: &str,
    out: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    progress: &mut dyn FnMut(u64),
) -> Result<Stats> {
    let mut sdec = Decoder::open(screen, gpu)?;
    let mut wdec = Decoder::open(webcam, gpu)?;
    let (mut enc_hwdev, mut enc_frames) = make_enc_frames(gpu, OUT_W as i32, OUT_H as i32)?;

    let mut enc = VideoEncoder::open(
        &ExportCodec::H264,
        OUT_W as i32,
        OUT_H as i32,
        60,
        8_000_000,
        enc_frames,
    )?;
    let ectx = enc.ctx;

    let mut octx: *mut AVFormatContext = ptr::null_mut();
    let outc = CString::new(out)?;
    averr(
        avformat_alloc_output_context2(&mut octx, ptr::null(), ptr::null(), outc.as_ptr()),
        "alloc_output_context2",
    )?;
    let ostream = avformat_new_stream(octx, ptr::null());
    averr(avcodec_parameters_from_context((*ostream).codecpar, ectx), "params_from_ctx")?;
    (*ostream).time_base = (*ectx).time_base;
    let mut pb: *mut AVIOContext = ptr::null_mut();
    averr(avio_open(&mut pb, outc.as_ptr(), AVIO_FLAG_WRITE as i32), "avio_open")?;
    sn_fmt_set_pb(octx, pb);
    averr(avformat_write_header(octx, ptr::null_mut()), "write_header")?;

    let opkt = av_packet_alloc();
    let mut frames: u64 = 0;

    crate::export_probe::reset();
    let t0 = Instant::now();
    loop {
        let sf = sdec.next()?;
        if sf.is_null() {
            break;
        }
        let wf = wdec.next()?;
        if wf.is_null() {
            break;
        }
        comp.compose_frame(sf, wf, frames as f32, cfg)?;

        let outf = av_frame_alloc();
        averr(av_hwframe_get_buffer(enc_frames, outf, 0), "hwframe_get_buffer")?;
        let out_tex = (*outf).data[0] as *mut c_void;
        let out_slice = (*outf).data[1] as u32;
        comp.rgb_to_nv12(out_tex, out_slice)?;
        (*outf).pts = frames as i64;
        enc.send(outf)?;
        drain_encoder(ectx, octx, ostream, opkt)?;
        av_frame_free(&mut (outf as *mut _));
        frames += 1;
        progress(frames);
    }

    enc.send(ptr::null_mut())?;
    drain_encoder(ectx, octx, ostream, opkt)?;
    averr(av_write_trailer(octx), "write_trailer")?;

    let wall_s = t0.elapsed().as_secs_f64();

    av_packet_free(&mut (opkt as *mut _));
    let mut pb2 = sn_fmt_get_pb(octx);
    if !pb2.is_null() {
        avio_closep(&mut pb2);
        sn_fmt_set_pb(octx, ptr::null_mut());
    }
    avformat_free_context(octx);
    // `enc` est libéré par son Drop en fin de portée (voir run_multi_inner).
    av_buffer_unref(&mut enc_frames);
    av_buffer_unref(&mut enc_hwdev);

    let fps = frames as f64 / wall_s;
    Ok(Stats { frames, wall_s, fps, video_duration_s: frames as f64 / 60.0 })
}

/// Une source de clip pour l'export multiclip : fichiers screen+webcam + fenêtre source
/// (trim, en secondes). `webcam_offset_sec` : temps source webcam = temps source screen - offset.
pub struct ClipSource {
    pub screen: String,
    pub webcam: String,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    pub webcam_offset_sec: f64,
    pub has_audio: bool,
}

/// Export **multiclip** : rend la timeline (clips ordonnés, avec trims) en un seul MP4.
/// Perf (contrainte §multiclip) : décodeurs ouverts une fois par source (cache) et réutilisés
/// entre clips du même asset ; **un seul seek keyframe par frontière de clip** ; décodage
/// séquentiel dans le clip → coût/frame identique au mono-clip (~120fps préservés).
pub fn run_composited_multi(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
) -> Result<Stats> {
    run_composited_multi_cancellable(clips, out, gpu, comp, cfg, params, progress, &ExportControl::default())
}

/// `run_composited_multi`, arrêtable entre deux frames par `control` (erreur `ExportCancelled`).
/// Le MP4 s'écrit à côté de `out` et n'est renommé par-dessus qu'une fois complet : un export
/// annulé ou raté ne laisse aucun partiel, et un `out` existant reste intact.
pub fn run_composited_multi_cancellable(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
    control: &ExportControl,
) -> Result<Stats> {
    with_validated_mp4_output(Path::new(out), control, |file, staged| {
        drop(file); // ffmpeg le rouvre par son nom
        unsafe {
            run_multi_inner(clips, &staged.to_string_lossy(), gpu, comp, cfg, params, progress, control)
        }
    })
}

/// Codec vidéo de sortie. L'encodeur concret est choisi à l'exécution (voir `candidates`).
/// VP9 a été essayé via un chemin logiciel (libvpx-vp9) mais retiré : trop lent pour être
/// utile en pratique, pas la peine de maintenir ce chemin. Choisir VP9 échoue avec un message
/// clair plutôt que de silencieusement retomber sur H264.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportCodec {
    H264,
    H265,
}

/// Un candidat encodeur : son nom ffmpeg, et le format d'entrée qu'on lui présentera.
/// `AV_PIX_FMT_D3D11` = zéro-copie, la texture du compositeur part telle quelle ; tout autre
/// format impose une descente GPU→système par frame (voir `VideoEncoder::send`).
type EncoderCandidate = (&'static str, AVPixelFormat::Type);

impl ExportCodec {
    /// Ordre de préférence, du plus rapide au plus universel. Le premier dont `avcodec_open2`
    /// réussit **vraiment** gagne : figurer dans la liste `-encoders` du build ne prouve rien
    /// (les back-ends AMF/NVENC sont compilés en dur dans ffmpeg, sans le GPU correspondant
    /// derrière), seule l'ouverture négocie avec le driver.
    ///
    /// - `*_amf` / `*_nvenc` — AMD / NVIDIA, avalent nos textures D3D11 directement. AMF
    ///   d'abord : c'est le chemin mesuré (§9, C0..C8), le garder en tête laisse les chiffres
    ///   du banc comparables sur la machine de dev.
    /// - `*_mf` — MediaFoundation, c'est-à-dire *n'importe quel* MFT installé : le seul
    ///   candidat qui ne présuppose aucun vendeur, et celui qui rattrape le MFT logiciel de
    ///   Windows (VM, RDP, machine sans encodeur), son `hw_encoding` valant `false` par défaut.
    ///   **En NV12 seulement.** Il annonce `d3d11` et s'ouvre en d3d11, mais meurt ensuite au
    ///   premier envoi (« Failed to set D3D manager: 80004001 ») quand MediaFoundation lui a
    ///   résolu le MFT logiciel — mesuré ici. Comme le choix est acté à l'ouverture, ce
    ///   candidat-là ferait échouer l'export au lieu de glisser au suivant : ne pas le remettre.
    /// - `*_qsv` — Intel ; n'accepte pas `AV_PIX_FMT_D3D11`, seulement du NV12 système.
    ///   ponytail: donc descente GPU→CPU puis remontée CPU→GPU sur Intel, une frame à la fois.
    ///   Le zéro-copie y demanderait un device QSV dérivé du nôtre et `AV_PIX_FMT_QSV` ; à
    ///   faire quand on aura une machine Intel pour le mesurer, pas avant.
    /// - `libopenh264` / `libkvazaar` — les encodeurs logiciels du build LGPL, prioritaires
    ///   avec WARP et en dernier recours sur le chemin matériel.
    fn candidates(&self, software_frames: bool) -> [EncoderCandidate; 5] {
        const D3D11: AVPixelFormat::Type = AVPixelFormat::AV_PIX_FMT_D3D11;
        const NV12: AVPixelFormat::Type = AVPixelFormat::AV_PIX_FMT_NV12;
        const YUV420P: AVPixelFormat::Type = AVPixelFormat::AV_PIX_FMT_YUV420P;
        let mut candidates = match self {
            ExportCodec::H264 => [
                ("h264_amf", D3D11),
                ("h264_nvenc", D3D11),
                ("h264_qsv", NV12),
                ("h264_mf", NV12),
                ("libopenh264", YUV420P),
            ],
            ExportCodec::H265 => [
                ("hevc_amf", D3D11),
                ("hevc_nvenc", D3D11),
                ("hevc_qsv", NV12),
                ("hevc_mf", NV12),
                ("libkvazaar", YUV420P),
            ],
        };
        // Un encodeur qui reçoit ses images en RAM peut quand même ouvrir un pilote vidéo.
        // En VM, il peut s'initialiser puis perdre le périphérique. Sur WARP, choisir d'abord
        // l'encodeur dont le traitement se fait entièrement en logiciel.
        if software_frames {
            candidates.rotate_right(1);
        }
        candidates
    }
}

/// L'encodeur vidéo retenu pour ce run, plus ce qu'il faut pour le nourrir.
///
/// Le reste du pipeline continue de produire des frames GPU sans savoir qui encode : quand le
/// candidat retenu n'avale pas les textures D3D11, la descente vers la mémoire système se fait
/// ici et nulle part ailleurs.
struct VideoEncoder {
    ctx: *mut AVCodecContext,
    /// Frame système au format attendu par l'encodeur. Null si zéro-copie D3D11.
    sw: *mut AVFrame,
    /// Intermédiaire NV12 : `av_hwframe_transfer_data` ne convertit pas, il ne sait descendre
    /// que vers le `sw_format` du pool. Non-null seulement si l'encodeur veut du planaire.
    nv12: *mut AVFrame,
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            avcodec_free_context(&mut self.ctx);
            if !self.sw.is_null() {
                av_frame_free(&mut self.sw);
            }
            if !self.nv12.is_null() {
                av_frame_free(&mut self.nv12);
            }
        }
    }
}

impl VideoEncoder {
    /// Retient le premier candidat que cette machine accepte d'ouvrir, et dit lequel dans les
    /// logs. `hw_frames` : le pool D3D11 dans lequel le compositeur rend.
    ///
    /// `OPENSCREEN_EXPORT_ENCODER=<nom>` n'essaie que celui-là. C'est le seul moyen d'exercer
    /// les chemins non-AMD depuis une machine AMD, où `h264_amf` gagne toujours au premier tour
    /// et laisse la descente mémoire système de `send` jamais exécutée. Le forçage ne retombe
    /// délibérément sur rien : un repli silencieux sur AMF ferait croire au test d'être passé.
    unsafe fn open(
        codec: &ExportCodec,
        w: i32,
        h: i32,
        fps: i32,
        bit_rate: i64,
        hw_frames: *mut AVBufferRef,
    ) -> Result<VideoEncoder> {
        let forced = std::env::var("OPENSCREEN_EXPORT_ENCODER").ok();
        let mut refused: Vec<String> = Vec::new();
        for candidate in codec.candidates(hw_frames.is_null()) {
            let (name, pix_fmt) = candidate;
            if forced.as_deref().is_some_and(|forced| forced != name) {
                continue;
            }
            // Sans pool D3D11 (backend CPU), les candidats zéro-copie n'ont rien à consommer :
            // les écarter ici plutôt que de leur passer un `hw_frames_ctx` nul, dont l'échec
            // remonterait comme un refus de driver et masquerait la vraie raison.
            if hw_frames.is_null() && pix_fmt == AVPixelFormat::AV_PIX_FMT_D3D11 {
                refused.push(format!("{name}: no D3D11 pool (CPU backend)"));
                continue;
            }
            let encoder = match Self::try_open(candidate, w, h, fps, bit_rate, hw_frames) {
                Ok(encoder) => encoder,
                Err(error) => {
                    refused.push(format!("{name}: {error}"));
                    continue;
                }
            };
            // Journalisé sans condition : un rapport de support doit dire qui a encodé.
            eprintln!(
                "[pipeline] video encoder: {name} ({}){}",
                if encoder.sw.is_null() { "D3D11 textures, zero-copy" } else { "system frames" },
                if refused.is_empty() {
                    String::new()
                } else {
                    format!(" — skipped: {}", refused.join(" ; "))
                },
            );
            return Ok(encoder);
        }
        match forced {
            // Un nom forcé qui ne figure dans aucune liste ne produit aucun refus : sans ce cas
            // le message serait un « aucun encodeur : » suivi de rien, et on chercherait le
            // problème du côté du driver plutôt que du côté de la faute de frappe.
            Some(name) if refused.is_empty() => {
                bail!("OPENSCREEN_EXPORT_ENCODER={name} names no candidate for this codec")
            }
            Some(name) => bail!("OPENSCREEN_EXPORT_ENCODER={name} unusable here: {}", refused[0]),
            None => bail!(
                "no usable video encoder on this machine: {}",
                refused.join(" ; "),
            ),
        }
    }

    /// Ouvre un candidat. L'ouverture est la sonde : elle négocie pour de bon avec le driver
    /// (c'est elle qui échoue sur une machine sans AMF), et tous les candidats de la liste
    /// échouent proprement ici quand ils ne conviennent pas — mesuré sur cette machine :
    /// `h264_nvenc` « Operation not permitted », `h264_qsv` « Unknown error ».
    ///
    /// ponytail: encoder une frame d'essai serait la sonde forte, mais l'essai a été fait et
    /// retiré : tirer une frame quelconque du pool n'équivaut pas à une vraie frame composée,
    /// et AMF la refusait dans C0 (pool du décodeur) — faux négatif qui coûtait 179→60 fps sur
    /// un chemin qui marchait. Le vrai remède serait de sonder avec la 1re frame réelle, avant
    /// l'écriture de l'en-tête MP4 ; à faire si un candidat se met à passer l'ouverture pour
    /// mourir ensuite.
    unsafe fn try_open(
        (name, pix_fmt): EncoderCandidate,
        w: i32,
        h: i32,
        fps: i32,
        bit_rate: i64,
        hw_frames: *mut AVBufferRef,
    ) -> Result<VideoEncoder> {
        let cname = CString::new(name)?;
        let enc = avcodec_find_encoder_by_name(cname.as_ptr());
        if enc.is_null() {
            bail!("missing from this ffmpeg build");
        }
        let mut ctx = avcodec_alloc_context3(enc);
        if ctx.is_null() {
            bail!("avcodec_alloc_context3");
        }
        (*ctx).width = w;
        (*ctx).height = h;
        (*ctx).pix_fmt = pix_fmt;
        (*ctx).time_base = AVRational { num: 1, den: fps };
        (*ctx).framerate = AVRational { num: fps, den: 1 };
        (*ctx).bit_rate = bit_rate;
        // Toutes nos sorties sont du MP4, qui veut SPS/PPS (et VPS en HEVC) dans l'extradata
        // plutôt qu'en ligne dans le flux. Le muxer mov sait à défaut les repêcher dans le
        // premier paquet, mais c'est un rattrapage : les encodeurs logiciels qu'on vient
        // d'ajouter n'émettent pas d'extradata sans ce drapeau, et personne ici n'a de machine
        // pour constater le MP4 bancal qui en sortirait.
        (*ctx).flags |= AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        // `rgb2y` / `rgb2uv` de `shaders.hlsl` : BT.709 limité.
        crate::ffi::tag_export_color(ctx, AVColorSpace::AVCOL_SPC_BT709);
        if pix_fmt == AVPixelFormat::AV_PIX_FMT_D3D11 {
            (*ctx).hw_frames_ctx = av_buffer_ref(hw_frames);
        }
        if let Err(error) = averr(avcodec_open2(ctx, enc, ptr::null_mut()), "avcodec_open2(enc)") {
            avcodec_free_context(&mut ctx);
            return Err(error);
        }

        // À partir d'ici le contexte est à nous : le mettre dans la struct d'abord, pour que
        // le Drop le libère si l'allocation des tampons échoue.
        let mut encoder = VideoEncoder { ctx, sw: ptr::null_mut(), nv12: ptr::null_mut() };
        if pix_fmt != AVPixelFormat::AV_PIX_FMT_D3D11 {
            encoder.sw = alloc_sw_frame(pix_fmt, w, h)?;
            if pix_fmt != AVPixelFormat::AV_PIX_FMT_NV12 {
                encoder.nv12 = alloc_sw_frame(AVPixelFormat::AV_PIX_FMT_NV12, w, h)?;
            }
        }
        Ok(encoder)
    }

    /// Envoie une frame du compositeur (texture D3D11) à l'encodeur ; `frame` null = flush.
    unsafe fn send(&mut self, frame: *mut AVFrame) -> Result<()> {
        if self.sw.is_null() || frame.is_null() {
            return averr(avcodec_send_frame(self.ctx, frame), "send_frame");
        }
        // L'encodeur garde une référence sur les frames en vol : ne jamais réécrire par-dessus.
        averr(av_frame_make_writable(self.sw), "frame_make_writable")?;
        let landing = if self.nv12.is_null() { self.sw } else { self.nv12 };
        averr(av_hwframe_transfer_data(landing, frame, 0), "hwframe_transfer_data")?;
        if !self.nv12.is_null() {
            nv12_to_yuv420p(self.nv12, self.sw);
        }
        (*self.sw).pts = (*frame).pts;
        averr(avcodec_send_frame(self.ctx, self.sw), "send_frame")
    }

    /// Même chose depuis le backend CPU, où il n'y a PAS de frame D3D11 à descendre.
    ///
    /// `av_hwframe_transfer_data` suppose un pool `hw_frames_ctx`, et sur WARP il n'y en a
    /// pas : `av_hwdevice_ctx_init(D3D11VA)` échoue faute d'`ID3D11VideoDevice` — le même
    /// manque qui interdit le décodage matériel. Le compositeur lit donc son NV12
    /// directement en mémoire système, et le reste (conversion planaire, réutilisation des
    /// tampons, pts) suit exactement le chemin logiciel de `send`.
    unsafe fn send_composited(
        &mut self,
        comp: &Compositor,
        w: u32,
        h: u32,
        pts: i64,
    ) -> Result<()> {
        debug_assert!(!self.sw.is_null(), "CPU backend: no D3D11 candidate may win");
        averr(av_frame_make_writable(self.sw), "frame_make_writable")?;
        let landing = if self.nv12.is_null() { self.sw } else { self.nv12 };
        comp.read_nv12_scaled(
            w,
            h,
            (*landing).data[0],
            (*landing).linesize[0] as usize,
            (*landing).data[1],
            (*landing).linesize[1] as usize,
        )?;
        if !self.nv12.is_null() {
            nv12_to_yuv420p(self.nv12, self.sw);
        }
        (*self.sw).pts = pts;
        averr(avcodec_send_frame(self.ctx, self.sw), "send_frame")
    }
}

/// Frame système allouée une fois, réutilisée à chaque envoi.
unsafe fn alloc_sw_frame(pix_fmt: AVPixelFormat::Type, w: i32, h: i32) -> Result<*mut AVFrame> {
    let frame = av_frame_alloc();
    if frame.is_null() {
        bail!("av_frame_alloc (encoder buffer)");
    }
    (*frame).format = pix_fmt;
    (*frame).width = w;
    (*frame).height = h;
    if let Err(error) = averr(av_frame_get_buffer(frame, 0), "av_frame_get_buffer (encoder buffer)")
    {
        av_frame_free(&mut (frame as *mut _));
        return Err(error);
    }
    Ok(frame)
}

/// NV12 (Y puis UV entrelacé) → YUV420P (Y, U, V séparés), pour les encodeurs logiciels qui
/// ne prennent que du planaire. Les `linesize` des deux frames diffèrent : copier plan par
/// plan, ligne par ligne, jamais d'un bloc.
///
/// ponytail: désentrelacement scalaire, O(w·h) par frame. Négligeable devant l'encodeur
/// logiciel qui suit (des dizaines de ms/frame) — c'est le seul chemin qui l'emprunte.
/// Brancher swscale si ce chemin devient un jour chaud.
unsafe fn nv12_to_yuv420p(src: *mut AVFrame, dst: *mut AVFrame) {
    let (w, h) = ((*src).width as usize, (*src).height as usize);
    for y in 0..h {
        ptr::copy_nonoverlapping(
            (*src).data[0].add(y * (*src).linesize[0] as usize),
            (*dst).data[0].add(y * (*dst).linesize[0] as usize),
            w,
        );
    }
    // `div_ceil` et non `/ 2` : en largeur ou hauteur impaire le plan chroma compte une colonne
    // et une ligne de plus, que la division tronquée laisserait telles que `av_frame_get_buffer`
    // les a rendues — un bord vert. D3D11 refuse les textures NV12 impaires, donc le cas n'est
    // pas atteignable aujourd'hui ; au même coût, autant que la fonction soit juste seule.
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

/// Résolution/cadence/codec de sortie. `fps: None` = dérivé du 1er clip (comportement
/// historique) ; `width`/`height` doivent être pairs (NV12 4:2:0) — l'appelant napi arrondit.
/// `bit_rate` (bits/s) : celui que l'app calcule d'après la taille ET la cadence
/// (`calculateMp4ExportSettings`) ; `None` = le repli à la surface seule de `run_multi_inner`,
/// que seuls le banc et les tests empruntent encore.
pub struct ExportParams {
    pub width: u32,
    pub height: u32,
    pub fps: Option<u32>,
    pub codec: ExportCodec,
    pub bit_rate: Option<i64>,
}

impl Default for ExportParams {
    fn default() -> Self {
        Self { width: OUT_W, height: OUT_H, fps: None, codec: ExportCodec::H264, bit_rate: None }
    }
}


/// Encode and close the staged MP4. The caller must validate a displayable
/// decoded frame before publishing it; returned stats count composed frames.
unsafe fn run_multi_inner(
    clips: &[ClipSource],
    out: &str,
    gpu: &Gpu,
    comp: &Compositor,
    cfg: &Cfg,
    params: &ExportParams,
    progress: &mut dyn FnMut(u64),
    control: &ExportControl,
) -> Result<Stats> {
    if clips.is_empty() {
        bail!("no clip to export");
    }
    let (out_w, out_h) = (params.width, params.height);
    // décodeurs ouverts une fois par chemin, réutilisés entre clips (screen ≠ webcam → 2 maps
    // pour deux &mut indépendants).
    let mut screen_decs: HashMap<String, Decoder> = HashMap::new();
    let mut webcam_decs: HashMap<String, Decoder> = HashMap::new();

    // fps de sortie : choix explicite de l'app si fourni, sinon dérivé du 1er clip (recordings
    // uniformes) — comportement historique.
    screen_decs.insert(clips[0].screen.clone(), Decoder::open(&clips[0].screen, gpu)?);
    let out_fps = params
        .fps
        .unwrap_or_else(|| screen_decs[&clips[0].screen].fps().round().max(1.0) as u32)
        as i32;

    // La scène (déjà posée par l'appelant via comp.set_scene) pilote le curseur et le
    // fenêtrage par clip ; `walk_composited_timeline` s'en charge.
    let scene = comp.scene_snapshot();

    // ---- encodeur (choisi à l'exécution, cf. ExportCodec::candidates) + mux ----
    // Backend CPU : pas de pool D3D11 du tout. `av_hwdevice_ctx_init(D3D11VA)` échoue sur
    // WARP (pas d'`ID3D11VideoDevice`), donc on n'essaie même pas — `VideoEncoder::open`
    // écarte alors les candidats zéro-copie et le compositeur alimente l'encodeur en
    // mémoire système via `send_composited`.
    let software_frames = gpu.backend == Backend::Cpu;
    let (enc_hwdev, enc_frames) = if software_frames {
        (ptr::null_mut(), ptr::null_mut())
    } else {
        make_enc_frames(gpu, out_w as i32, out_h as i32)?
    };
    // Libérés en fin de portée sur toutes les sorties : une annulation qui les laisserait fuir
    // coûterait 32 surfaces NV12 à chaque fois. `enc` garde sa propre référence sur le pool.
    let _enc_pool = (BufferGuard(enc_frames), BufferGuard(enc_hwdev));
    // Le débit vient de l'app, qui le calcule d'après la taille ET la cadence. Le repli
    // (8Mbps @ 1920x1080 quelle que soit la cadence, plancher 2Mbps) ne sert plus qu'au banc et
    // aux tests : c'est lui qui affamait un export 1080p60, deux fois plus d'images au même débit.
    let bit_rate = params.bit_rate.unwrap_or_else(|| {
        ((out_w as i64 * out_h as i64 * 8_000_000) / (1920 * 1080)).max(2_000_000)
    });
    let mut enc = VideoEncoder::open(
        &params.codec,
        out_w as i32,
        out_h as i32,
        out_fps,
        bit_rate,
        enc_frames,
    )?;
    let ectx = enc.ctx;

    let mut octx: *mut AVFormatContext = ptr::null_mut();
    let outc = CString::new(out)?;
    averr(
        avformat_alloc_output_context2(&mut octx, ptr::null(), ptr::null(), outc.as_ptr()),
        "alloc_output_context2",
    )?;
    let _output = OutputGuard(octx);
    let ostream = avformat_new_stream(octx, ptr::null());
    if ostream.is_null() {
        bail!("video avformat_new_stream");
    }
    averr(avcodec_parameters_from_context((*ostream).codecpar, ectx), "params_from_ctx")?;
    (*ostream).time_base = (*ectx).time_base;
    // Les deux streams doivent exister avant le header MP4 ; l'AAC reste ouvert pendant le
    // rendu puis reçoit le PCM assemblé à partir des comptes de frames réellement produits.
    let mut audio_encoder = AacEncoder::open(octx)?;
    let mut pb: *mut AVIOContext = ptr::null_mut();
    averr(avio_open(&mut pb, outc.as_ptr(), AVIO_FLAG_WRITE as i32), "avio_open")?;
    sn_fmt_set_pb(octx, pb);
    averr(avformat_write_header(octx, ptr::null_mut()), "write_header")?;

    let opkt = av_packet_alloc();
    let _opkt = PacketGuard(opkt);
    let mut clip_frame_counts = vec![0u64; clips.len()];
    let mut audio_jobs: ClipAudioJobs<Option<PlanarPcm>> =
        ClipAudioJobs::with_control(clips.len(), control.clone());
    crate::export_probe::reset();
    let t0 = Instant::now();

    let frames = walk_composited_timeline(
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
        &mut |frame_index| {
            control.check()?;
            // Backend CPU (WARP) : la frame composée descend en mémoire système via
            // `send_composited` (le compositeur relit son NV12 interne vers un AVFrame
            // YUV420P / NV12 et l'encodeur le consomme directement). Pas de hw_frames_ctx,
            // pas de rgb_to_nv12 — c'est exactement le repli WARP que PR #162 a câblé.
            if software_frames {
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::SendFrame);
                    enc.send_composited(comp, out_w, out_h, frame_index as i64)?;
                }
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::DrainMux);
                    drain_encoder(ectx, octx, ostream, opkt)?;
                }
            } else {
                // Hardware path: the composed texture goes straight into an NV12
                // encoder frame, so nothing ever descends to system memory.
                let outf = av_frame_alloc();
                averr(av_hwframe_get_buffer(enc_frames, outf, 0), "hwframe_get_buffer")?;
                let out_tex = (*outf).data[0] as *mut c_void;
                let out_slice = (*outf).data[1] as u32;
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::Nv12Passes);
                    comp.rgb_to_nv12_scaled(out_w, out_h, out_tex, out_slice)?;
                }
                (*outf).pts = frame_index as i64;
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::SendFrame);
                    enc.send(outf)?;
                }
                {
                    let _p = crate::export_probe::scope(crate::export_probe::Stage::DrainMux);
                    drain_encoder(ectx, octx, ostream, opkt)?;
                }
                av_frame_free(&mut (outf as *mut _));
            }
            {
                let _p = crate::export_probe::scope(crate::export_probe::Stage::Progress);
                progress(frame_index + 1);
            }
            Ok(())
        },
        &mut |clip_index, _source_end_sec, frames_in_clip, _speed_segments| {
            clip_frame_counts[clip_index] = frames_in_clip;
            Ok(())
        },
    )?;

    comp.set_cursor_time(None);
    comp.set_timeline_time(None);
    // Audio mixing still reads the original programme after the video pass.
    comp.set_scene(scene.clone());

    {
        let _p = crate::export_probe::scope(crate::export_probe::Stage::Finalize);
        enc.send(ptr::null_mut())?;
        drain_encoder(ectx, octx, ostream, opkt)?;
    }

    // Récupération des jobs audio lancés pendant le parcours. `spawn` en admet quatre avant
    // d'en collecter un, donc il en reste au plus quatre à attendre ici — bornés par le plus
    // lent, pas par leur somme ; tous les autres se sont recouverts avec l'encodage.
    let clip_pcm: Vec<Option<PlanarPcm>> = {
        let _p = crate::export_probe::scope(crate::export_probe::Stage::AudioWait);
        audio_jobs
            .into_results()
            .into_iter()
            .map(|slot| slot.flatten())
            .collect()
    };

    let declared_audio: Vec<bool> = clips.iter().map(|clip| clip.has_audio).collect();
    let audio_plan = build_audio_concat_plan(
        &clip_frame_counts,
        &declared_audio,
        out_fps as f64,
    );
    {
        let _p = crate::export_probe::scope(crate::export_probe::Stage::AudioFinish);
        let assembled_audio = assemble_export_audio(clip_pcm, &audio_plan, scene.as_ref(), control)?;
        audio_encoder.encode(&assembled_audio, octx)?;
    }

    {
        let _p = crate::export_probe::scope(crate::export_probe::Stage::MuxTrailer);
        averr(av_write_trailer(octx), "write_trailer")?;
    }
    let wall_s = t0.elapsed().as_secs_f64();
    crate::export_probe::report(wall_s, frames);

    // teardown : les gardes et les Drop (décodeurs, encodeurs) en fin de portée — fichier fermé
    // avant que `with_validated_mp4_output` ne le renomme.
    let fps = frames as f64 / wall_s;
    Ok(Stats { frames, wall_s, fps, video_duration_s: frames as f64 / out_fps as f64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DecodeFrameFaultReset;

    impl Drop for DecodeFrameFaultReset {
        fn drop(&mut self) {
            DECODE_FRAME_TEST_FAULT.with(|fault| fault.set(None));
            DECODE_FRAME_TEST_PACKET_RELEASED.with(|signal| *signal.borrow_mut() = None);
            DECODE_FRAME_TEST_FRAME_RELEASED.with(|signal| *signal.borrow_mut() = None);
            DECODE_FRAME_TEST_HWDEV_OBSERVER.with(|slot| unsafe {
                let mut observer = slot.replace(ptr::null_mut());
                av_buffer_unref(&mut observer);
            });
        }
    }

    fn install_decode_frame_fault(
        fault: DecodeFrameTestFault,
        packet_released: std::sync::Arc<std::sync::atomic::AtomicBool>,
        frame_released: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> DecodeFrameFaultReset {
        DECODE_FRAME_TEST_FAULT.with(|slot| slot.set(Some(fault)));
        DECODE_FRAME_TEST_PACKET_RELEASED.with(|slot| *slot.borrow_mut() = Some(packet_released));
        DECODE_FRAME_TEST_FRAME_RELEASED.with(|slot| *slot.borrow_mut() = Some(frame_released));
        DecodeFrameFaultReset
    }

    fn install_simple_decode_frame_fault(fault: DecodeFrameTestFault) -> DecodeFrameFaultReset {
        install_decode_frame_fault(
            fault,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
    }

    #[derive(Debug, PartialEq, Eq)]
    enum HardwarePrerequisite {
        Available,
        Unsupported(windows::core::HRESULT),
    }

    const DXGI_ERROR_UNSUPPORTED: windows::core::HRESULT =
        windows::core::HRESULT(0x887A_0004u32 as i32);

    fn classify_hardware_prerequisite(
        result: windows::core::Result<()>,
        unsupported: windows::core::HRESULT,
    ) -> windows::core::Result<HardwarePrerequisite> {
        match result {
            Ok(()) => Ok(HardwarePrerequisite::Available),
            Err(error) if error.code() == unsupported => {
                Ok(HardwarePrerequisite::Unsupported(unsupported))
            }
            Err(error) => Err(error),
        }
    }

    fn raw_hardware_prerequisite() -> windows::core::Result<HardwarePrerequisite> {
        use windows::core::Interface;
        use windows::Win32::Foundation::{E_NOINTERFACE, E_UNEXPECTED, HMODULE};
        use windows::Win32::Graphics::Direct3D::{
            D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_11_1,
        };
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11VideoContext,
            ID3D11VideoDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            D3D11_SDK_VERSION,
        };

        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut got = D3D_FEATURE_LEVEL::default();
        let created = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut got),
                Some(&mut context),
            )
        };
        let prerequisite = classify_hardware_prerequisite(created, DXGI_ERROR_UNSUPPORTED)?;
        if prerequisite != HardwarePrerequisite::Available {
            return Ok(prerequisite);
        }
        let (Some(device), Some(context)) = (device, context) else {
            return Err(windows::core::Error::from(E_UNEXPECTED));
        };
        if got.0 < D3D_FEATURE_LEVEL_11_0.0 {
            return Err(windows::core::Error::from(E_UNEXPECTED));
        }
        let video_interfaces = device
            .cast::<ID3D11VideoDevice>()
            .and_then(|_| context.cast::<ID3D11VideoContext>())
            .map(|_| ());
        classify_hardware_prerequisite(video_interfaces, E_NOINTERFACE)
    }

    fn strict_hardware_gpu(test_name: &str) -> Option<Gpu> {
        match raw_hardware_prerequisite() {
            Ok(HardwarePrerequisite::Unsupported(code)) => {
                println!(
                    "NOT_EXECUTED:{test_name}:raw D3D11 preflight returned unsupported HRESULT {:#010X}",
                    code.0 as u32
                );
                None
            }
            Ok(HardwarePrerequisite::Available) => Some(
                Gpu::create(false)
                    .unwrap_or_else(|error| panic!("{test_name}: strict Gpu::create failed after successful raw hardware preflight: {error:#}")),
            ),
            Err(error) => panic!(
                "{test_name}: raw D3D11 hardware preflight failed with non-skippable HRESULT {:#010X}: {error}",
                error.code().0 as u32
            ),
        }
    }

    fn decode_frame_error(path: &std::path::Path, gpu: &Gpu, n: u32) -> anyhow::Error {
        match decode_frame_n(path.to_str().expect("utf8 path"), gpu, n) {
            Ok(_) => panic!("decode_frame_n unexpectedly succeeded"),
            Err(error) => error,
        }
    }

    /// Le MP4 dit sa matrice : BT.709, celle de `shaders.hlsl`. Sans étiquette ffmpeg
    /// suppose BT.601 et décale les couleurs saturées. Sans pool D3D11 c'est un candidat
    /// en mémoire système qui ouvre, par le même `try_open` que l'export.
    #[test]
    fn export_encoder_tags_its_colour() {
        let opened = unsafe {
            VideoEncoder::open(&ExportCodec::H264, 320, 180, 30, 1_000_000, ptr::null_mut())
        };
        let Ok(enc) = opened else {
            eprintln!("aucun encodeur H.264 en mémoire système ici, test sauté");
            return;
        };
        unsafe {
            let mut par = avcodec_parameters_alloc();
            avcodec_parameters_from_context(par, enc.ctx);
            let color = (
                (*par).color_primaries,
                (*par).color_trc,
                (*par).color_space,
                (*par).color_range,
            );
            avcodec_parameters_free(&mut par);
            assert_eq!(
                color,
                (
                    AVColorPrimaries::AVCOL_PRI_BT709,
                    AVColorTransferCharacteristic::AVCOL_TRC_BT709,
                    AVColorSpace::AVCOL_SPC_BT709,
                    AVColorRange::AVCOL_RANGE_MPEG,
                )
            );
        }
    }

    #[test]
    fn hardware_prerequisite_classification() {
        use windows::Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_UNEXPECTED};

        assert_eq!(
            classify_hardware_prerequisite(Ok(()), DXGI_ERROR_UNSUPPORTED)
                .expect("success classification"),
            HardwarePrerequisite::Available
        );
        for (unsupported, other) in [
            (DXGI_ERROR_UNSUPPORTED, E_NOINTERFACE),
            (E_NOINTERFACE, DXGI_ERROR_UNSUPPORTED),
        ] {
            assert_eq!(
                classify_hardware_prerequisite(Err(unsupported.into()), unsupported)
                    .expect("unsupported prerequisite classification"),
                HardwarePrerequisite::Unsupported(unsupported)
            );
            for hresult in [E_INVALIDARG, E_OUTOFMEMORY, E_UNEXPECTED, other] {
                let returned =
                    classify_hardware_prerequisite(Err(hresult.into()), unsupported)
                        .expect_err("unexpected failures must remain failures");
                assert_eq!(returned.code(), hresult);
            }
        }
    }

    /// L'ordre EST le contrat : tous les candidats zéro-copie d'abord, ceux qui exigent la
    /// mémoire système ensuite (`*_qsv` et `*_mf` sont matériels eux aussi — ce qui les
    /// distingue est le format d'entrée, pas le silicium). Un candidat système remonté
    /// au-dessus d'un D3D11 coûterait une descente GPU→CPU par frame sur une machine qui n'en
    /// a pas besoin, sans que rien n'échoue — donc sans que personne ne le voie.
    #[test]
    fn les_candidats_vont_du_zero_copie_a_la_memoire_systeme() {
        for codec in [ExportCodec::H264, ExportCodec::H265] {
            let candidates = codec.candidates(false);
            let last_d3d11 = candidates
                .iter()
                .rposition(|&(_, fmt)| fmt == AVPixelFormat::AV_PIX_FMT_D3D11)
                .expect("au moins un candidat zéro-copie");
            let first_sw = candidates
                .iter()
                .position(|&(_, fmt)| fmt != AVPixelFormat::AV_PIX_FMT_D3D11)
                .expect("au moins un candidat en mémoire système");
            assert!(last_d3d11 < first_sw, "candidats mal ordonnés : {candidates:?}");
        }
    }

    /// Le dernier recours doit être 100 % logiciel, sinon une machine sans encodeur matériel
    /// (VM, RDP) n'exporte pas du tout — la régression que cette sélection corrige.
    /// libx264/libx265 sont GPL et absents du build LGPL vendorisé : les nommer ferait un
    /// filet de sécurité qui n'existe pas.
    #[test]
    fn warp_priorise_les_encodeurs_logiciels_du_build_lgpl() {
        for (codec, fallback) in [
            (ExportCodec::H264, "libopenh264"),
            (ExportCodec::H265, "libkvazaar"),
        ] {
            let hardware = codec.candidates(false);
            let software = codec.candidates(true);
            let (last, earlier) = hardware.split_last().expect("liste non vide");
            assert_eq!(last.0, fallback);
            assert_eq!(&software[0], last);
            assert_eq!(&software[1..], earlier);
            for (name, _) in hardware {
                assert!(!matches!(name, "libx264" | "libx265"), "{name} absent du build LGPL");
            }
        }
    }

    /// Le désentrelacement chroma est la seule vraie logique du chemin logiciel, et la seule
    /// qui puisse se tromper en silence (image verte / couleurs inversées plutôt qu'une
    /// erreur). Les deux frames ont des `linesize` différents — c'est exactement ce qu'un
    /// `copy` d'un bloc raterait.
    ///
    /// 5x3 autant que 4x4 : en dimension impaire le plan chroma compte une colonne et une ligne
    /// de plus que la moitié, et une division tronquée les laisserait non initialisées.
    #[test]
    fn nv12_vers_yuv420p_desentrelace_le_chroma() {
        for (w, h) in [(4usize, 4usize), (5, 3)] {
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            unsafe {
                let src =
                    alloc_sw_frame(AVPixelFormat::AV_PIX_FMT_NV12, w as i32, h as i32).unwrap();
                let dst =
                    alloc_sw_frame(AVPixelFormat::AV_PIX_FMT_YUV420P, w as i32, h as i32).unwrap();

                // luma = 10, 11, 12... ligne par ligne ; chroma = U pair, V impair, distinguables.
                for y in 0..h {
                    let row = (*src).data[0].add(y * (*src).linesize[0] as usize);
                    for x in 0..w {
                        *row.add(x) = (10 + y * w + x) as u8;
                    }
                }
                for y in 0..ch {
                    let row = (*src).data[1].add(y * (*src).linesize[1] as usize);
                    for x in 0..cw {
                        *row.add(2 * x) = (100 + y * cw + x) as u8; // U
                        *row.add(2 * x + 1) = (200 + y * cw + x) as u8; // V
                    }
                }

                nv12_to_yuv420p(src, dst);

                for y in 0..h {
                    let row = (*dst).data[0].add(y * (*dst).linesize[0] as usize);
                    for x in 0..w {
                        assert_eq!(*row.add(x), (10 + y * w + x) as u8, "luma ({x},{y}) en {w}x{h}");
                    }
                }
                for y in 0..ch {
                    let u = (*dst).data[1].add(y * (*dst).linesize[1] as usize);
                    let v = (*dst).data[2].add(y * (*dst).linesize[2] as usize);
                    for x in 0..cw {
                        assert_eq!(*u.add(x), (100 + y * cw + x) as u8, "U ({x},{y}) en {w}x{h}");
                        assert_eq!(*v.add(x), (200 + y * cw + x) as u8, "V ({x},{y}) en {w}x{h}");
                    }
                }

                av_frame_free(&mut (src as *mut _));
                av_frame_free(&mut (dst as *mut _));
            }
        }
    }

    #[test]
    fn d3d11va_supports_h264_and_hevc_only() {
        assert!(d3d11va_for_codec(AVCodecID::AV_CODEC_ID_H264));
        assert!(d3d11va_for_codec(AVCodecID::AV_CODEC_ID_HEVC));
        assert!(!d3d11va_for_codec(AVCodecID::AV_CODEC_ID_AV1));
        assert!(!d3d11va_for_codec(AVCodecID::AV_CODEC_ID_VP9));
    }

    #[test]
    fn d3d11va_stream_and_surface_format_selection_for_h264_and_hevc() {
        use AVPixelFormat::*;
        let h264 = AVCodecID::AV_CODEC_ID_H264;
        let hevc = AVCodecID::AV_CODEC_ID_HEVC;

        // H.264: 8-bit 4:2:0 only (High 10 stays software per #1532).
        assert!(d3d11va_for_stream(h264, AV_PIX_FMT_YUV420P));
        assert!(d3d11va_for_stream(h264, AV_PIX_FMT_YUVJ420P));
        assert!(d3d11va_for_stream(h264, AV_PIX_FMT_NONE));
        assert!(!d3d11va_for_stream(h264, AV_PIX_FMT_YUV420P10LE));
        assert!(!d3d11va_for_stream(h264, AV_PIX_FMT_YUV422P));
        assert!(!d3d11va_for_stream(h264, AV_PIX_FMT_YUV444P));

        // HEVC: both 8-bit Main (NV12) and 10-bit Main10 (P010) use D3D11VA (`EXP-P0-3`).
        assert!(d3d11va_for_stream(hevc, AV_PIX_FMT_YUV420P));
        assert!(d3d11va_for_stream(hevc, AV_PIX_FMT_YUVJ420P));
        assert!(d3d11va_for_stream(hevc, AV_PIX_FMT_YUV420P10LE));
        assert!(d3d11va_for_stream(hevc, AV_PIX_FMT_NONE));
        assert!(!d3d11va_for_stream(hevc, AV_PIX_FMT_YUV422P));
        assert!(!d3d11va_for_stream(hevc, AV_PIX_FMT_YUV444P));
        assert!(!d3d11va_for_stream(AVCodecID::AV_CODEC_ID_AV1, AV_PIX_FMT_YUV420P));

        // Surface sw_format mapping: P010LE for 10-bit HEVC, NV12 for 8-bit H.264/HEVC.
        assert_eq!(d3d11va_sw_format(h264, AV_PIX_FMT_YUV420P, 0), AV_PIX_FMT_NV12);
        assert_eq!(d3d11va_sw_format(hevc, AV_PIX_FMT_YUV420P, AV_PROFILE_HEVC_MAIN as i32), AV_PIX_FMT_NV12);
        assert_eq!(d3d11va_sw_format(hevc, AV_PIX_FMT_YUV420P10LE, 0), AV_PIX_FMT_P010LE);
        assert_eq!(
            d3d11va_sw_format(hevc, AV_PIX_FMT_NONE, AV_PROFILE_HEVC_MAIN_10 as i32),
            AV_PIX_FMT_P010LE
        );
    }

    #[test]
    fn require_decoder_rejects_none() {
        let err = unsafe { require_decoder_id(AVCodecID::AV_CODEC_ID_NONE) }
            .expect_err("NONE must not allocate a context");
        let msg = format!("{err:#}");
        assert!(msg.contains("codec_id"), "{msg}");
    }

    fn select_ffmpeg_exe(
        crate_dir: &std::path::Path,
        configured_dir: Option<std::path::PathBuf>,
    ) -> Option<std::path::PathBuf> {
        let mut candidates = Vec::new();
        if let Some(dir) = configured_dir {
            candidates.push(dir.join("bin").join("ffmpeg.exe"));
        }
        candidates
            .push(crate_dir.join("../thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared/bin/ffmpeg.exe"));
        candidates.into_iter().find(|p| p.is_file())
    }

    fn ffmpeg_exe() -> std::path::PathBuf {
        let crate_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        select_ffmpeg_exe(
            &crate_dir,
            std::env::var_os("FFMPEG_DIR").map(std::path::PathBuf::from),
        )
        .unwrap_or_else(|| panic!("ffmpeg.exe not found next to FFMPEG_DIR / crates/thirdparty"))
    }

    fn ffprobe_exe() -> std::path::PathBuf {
        let ffprobe = ffmpeg_exe().with_file_name("ffprobe.exe");
        assert!(
            ffprobe.is_file(),
            "ffprobe.exe not found next to ffmpeg.exe: {ffprobe:?}"
        );
        ffprobe
    }

    fn encode_color(codec_args: &[&str], filename: &str) -> std::path::PathBuf {
        encode_color_for_duration(codec_args, filename, "0.4")
    }

    fn encode_color_for_duration(
        codec_args: &[&str],
        filename: &str,
        duration_sec: &str,
    ) -> std::path::PathBuf {
        encode_named_color(codec_args, filename, "red", duration_sec)
    }

    fn encode_named_color(
        codec_args: &[&str],
        filename: &str,
        color: &str,
        duration_sec: &str,
    ) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("openscreen-554-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let out = dir.join(filename);
        let ff = ffmpeg_exe();
        let mut cmd = std::process::Command::new(&ff);
        let input = format!("color=c={color}:s=64x64:d={duration_sec}");
        cmd.args(["-y", "-f", "lavfi", "-i", input.as_str()]);
        cmd.args(codec_args);
        cmd.arg(&out);
        let output = cmd.output().unwrap_or_else(|e| panic!("spawn {ff:?}: {e}"));
        assert!(
            output.status.success() && out.is_file(),
            "ffmpeg {cmd:?} failed status={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        out
    }

    /// A 64x64, 25 fps, 0.6 s clip whose frames around the two cut points get their own colour:
    /// blue before 0.36 s, magenta 0.36-0.399 s (the last frame a 0.4 s cut keeps), lime from
    /// 0.4 s, yellow from 0.56 s (the file's last frame).
    fn encode_end_frame_colours(codec_args: &[&str], filename: &str) -> std::path::PathBuf {
        let boxes = [
            ("magenta", "between(t,0.36,0.399)"),
            ("lime", "between(t,0.4,0.559)"),
            ("yellow", "gte(t,0.56)"),
        ];
        let filter = boxes
            .iter()
            .map(|(c, en)| format!("drawbox=x=0:y=0:w=iw:h=ih:color={c}:t=fill:enable='{en}'"))
            .collect::<Vec<_>>()
            .join(",");
        let mut args = vec!["-vf", filter.as_str()];
        args.extend_from_slice(codec_args);
        encode_named_color(&args, filename, "blue", "0.6")
    }

    unsafe fn allocated_decoder_open_resources(filename: &str) -> DecoderOpenResources {
        let path = encode_color(&["-c:v", "libopenh264", "-b:v", "200k"], filename);
        let cpath = CString::new(path.to_string_lossy().as_bytes()).expect("fixture path CString");
        let mut fmt = ptr::null_mut();
        averr(
            avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
            "test open_input",
        )
        .expect("open fixture");
        averr(
            avformat_find_stream_info(fmt, ptr::null_mut()),
            "test find_stream_info",
        )
        .expect("find fixture streams");
        let vidx = av_find_best_stream(
            fmt,
            AVMediaType::AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            ptr::null_mut(),
            0,
        );
        assert!(vidx >= 0, "fixture video stream");
        let codecpar = (*sn_fmt_stream(fmt, vidx)).codecpar;
        let (_, dctx) = require_decoder(codecpar).expect("fixture decoder context");
        let hwdev = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        assert!(!hwdev.is_null(), "test hardware-device context");
        DecoderOpenResources { fmt, dctx, hwdev }
    }

    #[test]
    fn decoder_open_resources_cleanup_nulls_every_owned_pointer() {
        unsafe {
            let mut resources =
                allocated_decoder_open_resources("decoder-open-resources-cleanup.mp4");
            resources.cleanup();
            assert!(resources.dctx.is_null());
            assert!(resources.hwdev.is_null());
            assert!(resources.fmt.is_null());
        }
    }

    #[test]
    fn decoder_open_resources_release_transfers_every_pointer_once() {
        unsafe {
            let resources = allocated_decoder_open_resources("decoder-open-resources-release.mp4");
            let (mut fmt, mut dctx, mut hwdev) = resources.into_raw();
            assert!(!dctx.is_null());
            assert!(!hwdev.is_null());
            assert!(!fmt.is_null());
            avcodec_free_context(&mut dctx);
            av_buffer_unref(&mut hwdev);
            avformat_close_input(&mut fmt);
        }
    }

    #[test]
    fn decode_frame_n_failure_paths_release_resources() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let Some(gpu) = strict_hardware_gpu("decode_frame_n_failure_paths_release_resources")
        else {
            return;
        };
        let path = encode_color(
            &["-c:v", "libopenh264", "-b:v", "200k"],
            "decode-frame-n-lifetime.mp4",
        );
        let packet_released = Arc::new(AtomicBool::new(false));
        let frame_released = Arc::new(AtomicBool::new(false));
        let _fault = install_decode_frame_fault(
            DecodeFrameTestFault::AfterAllocations,
            Arc::clone(&packet_released),
            Arc::clone(&frame_released),
        );

        let error = decode_frame_error(&path, &gpu, 0);
        assert!(
            format!("{error:#}").contains("injected failure after decode allocations"),
            "unexpected injected error: {error:#}"
        );
        let mut observer =
            DECODE_FRAME_TEST_HWDEV_OBSERVER.with(|slot| slot.replace(ptr::null_mut()));
        assert!(
            !observer.is_null(),
            "hardware-device observer was not installed"
        );
        let hwdev_ref_count = unsafe { av_buffer_get_ref_count(observer) };
        let input_handle_released = std::fs::remove_file(&path).is_ok();
        let packet_was_released = packet_released.load(Ordering::SeqCst);
        let frame_was_released = frame_released.load(Ordering::SeqCst);
        unsafe { av_buffer_unref(&mut observer) };

        println!(
            "RELEASE_OBSERVATION:fmt_handle={input_handle_released}:hwdev_refs={hwdev_ref_count}:packet_callback={packet_was_released}:frame_callback={frame_was_released}"
        );
        assert!(
            input_handle_released
                && hwdev_ref_count == 1
                && packet_was_released
                && frame_was_released,
            "UNRELEASED_RESOURCE fmt_handle={input_handle_released} hwdev_refs={hwdev_ref_count} packet_callback={packet_was_released} frame_callback={frame_was_released}"
        );

        let unsupported_path = encode_color(
            &["-c:v", "libaom-av1", "-cpu-used", "8"],
            "decode-frame-n-unsupported.webm",
        );
        let unsupported_error = decode_frame_error(&unsupported_path, &gpu, 0);
        let unsupported_message = format!("{unsupported_error:#}");
        assert!(
            unsupported_message
                .contains(&format!("codec_id {}", AVCodecID::AV_CODEC_ID_AV1 as i32)),
            "unsupported codec id was not preserved before format teardown: {unsupported_message}"
        );
        std::fs::remove_file(&unsupported_path).expect("unsupported input handle released");

        for (fault, filename, expected) in [
            (
                DecodeFrameTestFault::PacketAllocNull,
                "decode-frame-n-packet-null.mp4",
                "av_packet_alloc",
            ),
            (
                DecodeFrameTestFault::FrameAllocNull,
                "decode-frame-n-frame-null.mp4",
                "av_frame_alloc",
            ),
            (
                DecodeFrameTestFault::CloneNull,
                "decode-frame-n-clone-null.mp4",
                "av_frame_clone",
            ),
            (
                DecodeFrameTestFault::EofSendError,
                "decode-frame-n-eof-send.mp4",
                "send_eof",
            ),
        ] {
            let path = encode_color(&["-c:v", "libopenh264", "-b:v", "200k"], filename);
            let frame_number = if fault == DecodeFrameTestFault::EofSendError {
                u32::MAX
            } else {
                0
            };
            let error = {
                let _fault = install_simple_decode_frame_fault(fault);
                decode_frame_error(&path, &gpu, frame_number)
            };
            let message = format!("{error:#}");
            assert!(message.contains(expected), "{fault:?}: {message}");
            std::fs::remove_file(&path)
                .unwrap_or_else(|error| panic!("{fault:?}: input handle leaked: {error}"));
        }

        let attach_path = encode_color(
            &["-c:v", "libopenh264", "-b:v", "200k"],
            "decode-frame-n-attach-ref-null.mp4",
        );
        let attach_fault =
            install_simple_decode_frame_fault(DecodeFrameTestFault::AttachBufferRefNull);
        let attach_error = decode_frame_error(&attach_path, &gpu, 0);
        assert!(
            format!("{attach_error:#}").contains("av_buffer_ref(hw_device_ctx)"),
            "unexpected attach error: {attach_error:#}"
        );
        let mut attach_observer =
            DECODE_FRAME_TEST_HWDEV_OBSERVER.with(|slot| slot.replace(ptr::null_mut()));
        assert!(
            !attach_observer.is_null(),
            "attach observer was not installed"
        );
        let attach_refs = unsafe { av_buffer_get_ref_count(attach_observer) };
        unsafe { av_buffer_unref(&mut attach_observer) };
        drop(attach_fault);
        std::fs::remove_file(&attach_path).expect("attach-ref-null input handle released");
        assert_eq!(
            attach_refs, 1,
            "UNRELEASED_RESOURCE attach_d3d11va local hwdev refs={attach_refs}"
        );
        println!("FAILURE_PATH_ASSERTIONS_COMPLETED");
    }

    #[test]
    fn decode_frame_n_returned_frame_keeps_its_buffers() {
        let Some(gpu) = strict_hardware_gpu("decode_frame_n_returned_frame_keeps_its_buffers")
        else {
            return;
        };
        let path = encode_color(
            &["-c:v", "libopenh264", "-b:v", "200k"],
            "decode-frame-n-returned-frame.mp4",
        );
        let frame = decode_frame_n(path.to_str().expect("utf8 path"), &gpu, 0)
            .unwrap_or_else(|error| panic!("decode first H.264 frame: {error:#}"));
        assert!(!frame.0.is_null(), "returned frame pointer");
        let source_buffer = unsafe { (*frame.0).buf[0] };
        assert!(!source_buffer.is_null(), "returned frame buffer reference");
        let mut observer = unsafe { av_buffer_ref(source_buffer) };
        assert!(
            !observer.is_null(),
            "observer reference for returned frame buffer"
        );
        let refs_with_frame = unsafe { av_buffer_get_ref_count(observer) };
        drop(frame);
        let refs_after_frame_drop = unsafe { av_buffer_get_ref_count(observer) };
        println!(
            "RETURNED_FRAME_REFS:with_frame={refs_with_frame}:after_frame_drop={refs_after_frame_drop}"
        );
        assert_eq!(
            refs_after_frame_drop + 1,
            refs_with_frame,
            "FrameGuard must own one independent AVBuffer reference"
        );
        assert!(
            refs_after_frame_drop >= 1,
            "observer reference must remain valid"
        );
        unsafe { av_buffer_unref(&mut observer) };
        std::fs::remove_file(path).expect("returned-frame input handle released");
    }

    #[test]
    fn ffmpeg_dir_selects_the_configured_executable_over_the_builtin() {
        let crate_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let built_in =
            crate_dir.join("../thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared/bin/ffmpeg.exe");
        assert!(
            built_in.is_file(),
            "built-in control is missing: {built_in:?}"
        );

        let configured_dir = std::env::temp_dir().join(format!(
            "openscreen-554-ffmpeg-override-{}",
            std::process::id()
        ));
        let configured = configured_dir.join("bin").join("ffmpeg.exe");
        std::fs::create_dir_all(configured.parent().expect("configured ffmpeg parent"))
            .expect("create configured ffmpeg directory");
        std::fs::File::create(&configured).expect("create configured ffmpeg executable");

        let selected = select_ffmpeg_exe(&crate_dir, Some(configured_dir.clone()))
            .expect("select configured ffmpeg executable");
        assert_eq!(
            selected, configured,
            "an explicit FFMPEG_DIR must override the built-in test fixture executable"
        );
        std::fs::remove_dir_all(configured_dir).expect("remove configured ffmpeg directory");
    }

    #[derive(Clone, Copy, Debug)]
    struct EbmlElement {
        id: u64,
        start: usize,
        size_offset: usize,
        size_width: usize,
        data_start: usize,
        data_end: usize,
        unknown_size: bool,
    }

    fn vint_width(first: u8, at: usize) -> usize {
        let width = first.leading_zeros() as usize + 1;
        assert!(width <= 8, "invalid EBML vint at offset {at:#x}");
        width
    }

    fn read_ebml_id(bytes: &[u8], at: usize) -> (u64, usize) {
        let first = *bytes
            .get(at)
            .unwrap_or_else(|| panic!("missing EBML id at {at:#x}"));
        let width = vint_width(first, at);
        assert!(width <= 4, "EBML id is wider than four bytes at {at:#x}");
        let end = at.checked_add(width).expect("EBML id offset overflow");
        let encoded = bytes
            .get(at..end)
            .unwrap_or_else(|| panic!("truncated EBML id at {at:#x}"));
        let id = encoded
            .iter()
            .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
        (id, width)
    }

    fn read_ebml_size(bytes: &[u8], at: usize) -> (Option<usize>, usize) {
        let first = *bytes
            .get(at)
            .unwrap_or_else(|| panic!("missing EBML size at {at:#x}"));
        let width = vint_width(first, at);
        let end = at.checked_add(width).expect("EBML size offset overflow");
        let encoded = bytes
            .get(at..end)
            .unwrap_or_else(|| panic!("truncated EBML size at {at:#x}"));
        let value_mask = if width == 8 { 0 } else { 0xffu8 >> width };
        let value = encoded[1..]
            .iter()
            .fold(u64::from(first & value_mask), |value, byte| {
                (value << 8) | u64::from(*byte)
            });
        let unknown_value = (1u64 << (7 * width)) - 1;
        if value == unknown_value {
            (None, width)
        } else {
            let value = usize::try_from(value).expect("EBML size does not fit usize");
            (Some(value), width)
        }
    }

    fn ebml_element_at(bytes: &[u8], start: usize, parent_end: usize) -> EbmlElement {
        let (id, id_width) = read_ebml_id(bytes, start);
        let size_offset = start
            .checked_add(id_width)
            .expect("EBML size offset overflow");
        let (size, size_width) = read_ebml_size(bytes, size_offset);
        let data_start = size_offset
            .checked_add(size_width)
            .expect("EBML payload offset overflow");
        assert!(
            data_start <= parent_end,
            "EBML header exceeds parent at {start:#x}"
        );
        let data_end = match size {
            Some(size) => data_start
                .checked_add(size)
                .expect("EBML payload offset overflow"),
            None => parent_end,
        };
        assert!(
            data_end <= parent_end,
            "EBML element {id:#x} exceeds its parent"
        );
        EbmlElement {
            id,
            start,
            size_offset,
            size_width,
            data_start,
            data_end,
            unknown_size: size.is_none(),
        }
    }

    fn ebml_children(bytes: &[u8], start: usize, end: usize) -> Vec<EbmlElement> {
        let mut children = Vec::new();
        let mut at = start;
        while at < end {
            let child = ebml_element_at(bytes, at, end);
            assert!(
                child.data_end > at,
                "empty EBML element cannot advance at {at:#x}"
            );
            children.push(child);
            at = child.data_end;
            if child.unknown_size {
                assert_eq!(
                    at, end,
                    "unknown-sized child must consume the parent remainder"
                );
            }
        }
        assert_eq!(at, end, "EBML children did not exactly fill their parent");
        children
    }

    fn exactly_one(children: &[EbmlElement], id: u64, label: &str) -> EbmlElement {
        let found: Vec<_> = children
            .iter()
            .copied()
            .filter(|child| child.id == id)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "expected exactly one {label}, found {}",
            found.len()
        );
        found[0]
    }

    /// Turn the pinned ffmpeg's valid AV1 WebM into the three malformed-but-decodable
    /// characteristics from #554. This is deliberately a structural EBML edit: a raw byte
    /// search could hit an AV1 payload byte and produce a fixture that only looked relevant.
    fn make_legacy_av1_fixture(filename: &str) -> std::path::PathBuf {
        const SEGMENT_ID: u64 = 0x1853_8067;
        const TRACKS_ID: u64 = 0x1654_ae6b;
        const TRACK_ENTRY_ID: u64 = 0xae;
        const CODEC_ID_ID: u64 = 0x86;
        const DEFAULT_DURATION_ID: u64 = 0x23e383;
        const CODEC_PRIVATE_ID: u64 = 0x63a2;
        const CLUSTER_ID: u64 = 0x1f43_b675;

        // One frame is intentional: after DefaultDuration is removed, there is no second
        // timestamp from which avformat_find_stream_info can infer a replacement frame rate.
        let path = encode_color_for_duration(
            &[
                "-c:v",
                "libaom-av1",
                "-cpu-used",
                "8",
                "-usage",
                "realtime",
                "-b:v",
                "50k",
                "-output_ts_offset",
                "0.4",
            ],
            filename,
            "0.04",
        );
        let mut bytes = std::fs::read(&path).expect("read generated AV1 WebM");
        let original = bytes.clone();
        let top_level = ebml_children(&bytes, 0, bytes.len());
        let segment = exactly_one(&top_level, SEGMENT_ID, "Segment");
        assert!(
            !segment.unknown_size,
            "generated Segment must have a finite size"
        );
        let segment_children = ebml_children(&bytes, segment.data_start, segment.data_end);
        let tracks = exactly_one(&segment_children, TRACKS_ID, "Tracks");
        let cluster = exactly_one(&segment_children, CLUSTER_ID, "Cluster");
        assert!(
            !cluster.unknown_size,
            "generated Cluster must start with a finite size"
        );

        let track_entries: Vec<_> = ebml_children(&bytes, tracks.data_start, tracks.data_end)
            .into_iter()
            .filter(|child| child.id == TRACK_ENTRY_ID)
            .collect();
        let av1_tracks: Vec<_> = track_entries
            .iter()
            .copied()
            .filter(|entry| {
                let children = ebml_children(&bytes, entry.data_start, entry.data_end);
                children.iter().any(|child| {
                    child.id == CODEC_ID_ID && &bytes[child.data_start..child.data_end] == b"V_AV1"
                })
            })
            .collect();
        assert_eq!(av1_tracks.len(), 1, "expected exactly one V_AV1 TrackEntry");
        let track_children =
            ebml_children(&bytes, av1_tracks[0].data_start, av1_tracks[0].data_end);
        let codec_private = exactly_one(&track_children, CODEC_PRIVATE_ID, "AV1 CodecPrivate");
        let default_duration = exactly_one(&track_children, DEFAULT_DURATION_ID, "DefaultDuration");

        assert!(
            codec_private.data_start < codec_private.data_end,
            "empty AV1 CodecPrivate"
        );
        assert_eq!(
            bytes[codec_private.data_start], 0x81,
            "pinned encoder's AV1CodecConfigurationRecord layout changed"
        );
        bytes[codec_private.data_start] = 0xff;

        let default_duration_len = default_duration.data_end - default_duration.start;
        assert!(
            (3..=128).contains(&default_duration_len),
            "DefaultDuration cannot be replaced by a one-byte-size Void"
        );
        let void_payload_len = default_duration_len - 2;
        assert!(
            void_payload_len <= 126,
            "one-byte Void size would become unknown"
        );
        bytes[default_duration.start] = 0xec;
        bytes[default_duration.start + 1] = 0x80 | void_payload_len as u8;
        bytes[default_duration.start + 2..default_duration.data_end].fill(0);

        assert!(
            (1..=8).contains(&cluster.size_width),
            "invalid Cluster size width {}",
            cluster.size_width
        );
        bytes[cluster.size_offset] = 0xff >> (cluster.size_width - 1);
        bytes[cluster.size_offset + 1..cluster.data_start].fill(0xff);

        assert_eq!(
            bytes.len(),
            original.len(),
            "fixture patch must preserve file length"
        );
        let allowed = [
            codec_private.data_start..codec_private.data_start + 1,
            default_duration.start..default_duration.data_end,
            cluster.size_offset..cluster.data_start,
        ];
        let changed: Vec<_> = original
            .iter()
            .zip(&bytes)
            .enumerate()
            .filter_map(|(index, (before, after))| (before != after).then_some(index))
            .collect();
        assert!(!changed.is_empty(), "fixture patch changed no bytes");
        assert!(
            changed
                .iter()
                .all(|index| allowed.iter().any(|range| range.contains(index))),
            "fixture patch changed bytes outside the three intended EBML fields: {changed:?}"
        );
        for range in &allowed {
            assert!(
                changed.iter().any(|index| range.contains(index)),
                "fixture patch did not change intended range {range:?}"
            );
        }
        std::fs::write(&path, &bytes).expect("write structurally patched AV1 WebM");

        let ffprobe = ffprobe_exe();
        let output = std::process::Command::new(&ffprobe)
            .args([
                "-v",
                "warning",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,avg_frame_rate",
                "-of",
                "default=noprint_wrappers=1",
            ])
            .arg(&path)
            .output()
            .unwrap_or_else(|e| panic!("spawn {ffprobe:?}: {e}"));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "ffprobe failed status={} stdout={stdout} stderr={stderr}",
            output.status
        );
        assert!(
            stdout.contains("codec_name=av1"),
            "ffprobe stdout: {stdout}"
        );
        assert!(
            stdout.contains("avg_frame_rate=0/0"),
            "ffprobe stdout: {stdout}"
        );
        assert!(
            stderr.contains("Unknown version 127 of AV1CodecConfigurationRecord"),
            "ffprobe stderr: {stderr}"
        );
        assert!(
            stderr
                .to_ascii_lowercase()
                .contains("unknown-sized element"),
            "ffprobe stderr: {stderr}"
        );

        if let Some(out) = std::env::var_os("OPENSCREEN_554_FIXTURE_OUT") {
            let out = std::path::PathBuf::from(out);
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).expect("create fixture output directory");
            }
            std::fs::copy(&path, &out).expect("copy verified issue 554 fixture");
            println!("ISSUE554_FIXTURE={}", out.display());
        }
        path
    }

    unsafe fn first_decoded_frame(dec: &mut Decoder) -> *mut AVFrame {
        let frame = dec
            .next()
            .unwrap_or_else(|e| panic!("Decoder::next: {e:#}"));
        assert!(!frame.is_null(), "expected a decoded frame, got null (EOF)");
        assert!(
            (*frame).width > 0 && (*frame).height > 0,
            "decoded frame has no pixels ({}x{})",
            (*frame).width,
            (*frame).height
        );
        frame
    }

    #[test]
    fn av1_webm_opens_on_software_path() {
        let Some(gpu) = strict_hardware_gpu("av1_webm_opens_on_software_path") else {
            return;
        };
        assert_eq!(gpu.backend, Backend::Hardware);
        let path = make_legacy_av1_fixture("tiny-legacy.webm");
        let mut dec = unsafe { Decoder::open(path.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("AV1 Decoder::open: {e:#}"));
        assert!(
            dec.cpu.is_some(),
            "AV1 on Hardware must use CpuFrames, not D3D11VA"
        );
        let target_sec = 0.4;
        let frame = unsafe { dec.seek_to(target_sec) }
            .unwrap_or_else(|e| panic!("legacy AV1 nonzero seek: {e:#}"));
        assert!(!frame.is_null(), "legacy AV1 nonzero seek reached EOF");
        assert_eq!(unsafe { (*frame).width }, 64);
        assert_eq!(unsafe { (*frame).height }, 64);
        let pts = unsafe { (*frame).best_effort_timestamp };
        assert_ne!(pts, i64::MIN, "legacy AV1 presentation timestamp");
        let time_base = unsafe { dec.tb_sec() };
        let observed_sec = pts as f64 * time_base;
        assert!(
            observed_sec >= target_sec - time_base * 0.5,
            "legacy AV1 seek landed before its nonzero source target: target={target_sec:.3}s observed={observed_sec:.3}s"
        );
        println!("CORE_ASSERTIONS_COMPLETED:av1_webm_opens_on_software_path");
    }

    #[test]
    fn av1_software_seek_preserves_the_nonzero_target_timestamp() {
        let Some(gpu) =
            strict_hardware_gpu("av1_software_seek_preserves_the_nonzero_target_timestamp")
        else {
            return;
        };
        assert_eq!(gpu.backend, Backend::Hardware);
        let path = encode_color_for_duration(
            &[
                "-c:v",
                "libaom-av1",
                "-cpu-used",
                "8",
                "-usage",
                "realtime",
                "-g",
                "100",
            ],
            "nonzero-seek-av1.webm",
            "1.2",
        );
        let mut dec = unsafe { Decoder::open(path.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("AV1 Decoder::open: {e:#}"));
        assert!(
            dec.cpu.is_some(),
            "AV1 must use the software presentation path"
        );

        let target_sec = 0.72;
        let frame = unsafe { dec.seek_to(target_sec) }.expect("seek to nonzero AV1 source time");
        assert!(!frame.is_null(), "nonzero AV1 seek reached EOF");
        let pts = unsafe { (*frame).best_effort_timestamp };
        assert_ne!(
            pts,
            i64::MIN,
            "software presentation frame must retain the decoded timestamp"
        );
        let time_base = unsafe { dec.tb_sec() };
        let observed_sec = pts as f64 * time_base;
        assert!(
            observed_sec >= target_sec - time_base * 0.5,
            "seek accepted a pre-target frame: target={target_sec:.3}s observed={observed_sec:.3}s"
        );
        println!(
            "CORE_ASSERTIONS_COMPLETED:av1_software_seek_preserves_the_nonzero_target_timestamp"
        );
    }

    /// 64x64 H.264 High 10 (yuv420p10le), 10 frames, Annex B, from libx264, which the
    /// bundled LGPL ffmpeg lacks:
    /// `ffmpeg -f lavfi -i color=c=red:s=64x64:d=0.4 -c:v libx264 -pix_fmt yuv420p10le
    ///  -profile:v high10 -bsf:v filter_units=remove_types=6 high10.h264`
    const H264_HIGH10_64X64: &[u8] = &[
        0x00, 0x00, 0x00, 0x01, 0x67, 0x6e, 0x00, 0x0a, 0xa6, 0xcd, 0x94, 0x42, 0x6c, 0x04, 0x40,
        0x00, 0x00, 0x03, 0x00, 0x40, 0x00, 0x00, 0x0c, 0x83, 0xc4, 0x89, 0x65, 0x80, 0x00, 0x00,
        0x00, 0x01, 0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00,
        0x12, 0xff, 0xfe, 0xe8, 0xc9, 0xfc, 0xcb, 0x2b, 0x2f, 0xe3, 0xd4, 0x38, 0x5c, 0x46, 0x29,
        0xd3, 0xa1, 0xa7, 0x1c, 0xc2, 0x3d, 0x1d, 0x23, 0xfe, 0xb9, 0x07, 0x66, 0x4b, 0xc8, 0x21,
        0xc1, 0x59, 0x07, 0x8b, 0x89, 0xc1, 0x00, 0x00, 0x00, 0x01, 0x41, 0x9a, 0x24, 0x6c, 0x41,
        0x1f, 0xfe, 0xb5, 0x2b, 0xef, 0x00, 0x00, 0x00, 0x01, 0x41, 0x9e, 0x42, 0x78, 0x87, 0xff,
        0x04, 0xc5, 0x00, 0x00, 0x00, 0x01, 0x01, 0x9e, 0x61, 0x74, 0x43, 0xbf, 0x05, 0xbc, 0x00,
        0x00, 0x00, 0x01, 0x01, 0x9e, 0x63, 0x6a, 0x43, 0xbf, 0x05, 0xbd, 0x00, 0x00, 0x00, 0x01,
        0x41, 0x9a, 0x68, 0x34, 0xb4, 0x4c, 0x04, 0x3f, 0xff, 0xfe, 0xa9, 0x9d, 0x35, 0x00, 0x00,
        0x00, 0x01, 0x41, 0x9e, 0x86, 0x45, 0x11, 0x2c, 0x3f, 0xff, 0x04, 0xc5, 0x00, 0x00, 0x00,
        0x01, 0x01, 0x9e, 0xa5, 0x74, 0x43, 0xbf, 0x05, 0xbd, 0x00, 0x00, 0x00, 0x01, 0x01, 0x9e,
        0xa7, 0x6a, 0x43, 0xbf, 0x05, 0xbc, 0x00, 0x00, 0x00, 0x01, 0x41, 0x9a, 0xa9, 0x34, 0xb6,
        0x4c, 0x04, 0x3b, 0xff, 0xfe, 0xa9, 0x9d, 0x34,
    ];

    /// #1532: High 10 whose pixel format is still unknown after `find_stream_info` opens
    /// on D3D11VA, which has no surface for it. The video comes after ~7 MB of audio in an
    /// MPEG-TS, past the 5 MB probe limit, so the format stays `AV_PIX_FMT_NONE` at open.
    /// Decoding must fall back to software, not fail.
    #[test]
    fn h264_high10_with_unknown_format_at_open_decodes_in_software() {
        let Some(gpu) =
            strict_hardware_gpu("h264_high10_with_unknown_format_at_open_decodes_in_software")
        else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("openscreen-1532-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let es = dir.join("high10.h264");
        std::fs::write(&es, H264_HIGH10_64X64).expect("write High 10 stream");
        let out = dir.join("late-high10.ts");
        let ff = ffmpeg_exe();
        let output = std::process::Command::new(&ff)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=150",
            ])
            .args(["-f", "h264", "-i"])
            .arg(&es)
            .args(["-map", "0:a", "-map", "1:v", "-c:a", "mp2", "-b:a", "384k"])
            .args([
                "-c:v",
                "copy",
                "-bsf:v",
                "setts=ts=140*90000+N*3600:time_base=1/90000",
            ])
            .args(["-f", "mpegts"])
            .arg(&out)
            .output()
            .unwrap_or_else(|e| panic!("spawn {ff:?}: {e}"));
        assert!(
            output.status.success(),
            "ffmpeg mux failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut dec = unsafe { Decoder::open(out.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("High 10 Decoder::open: {e:#}"));
        assert_eq!(
            unsafe { (*(*sn_fmt_stream(dec.fmt, dec.vidx)).codecpar).format },
            AVPixelFormat::AV_PIX_FMT_NONE as i32,
            "fixture must leave the pixel format unknown at open"
        );
        assert!(
            !dec.hwdev.is_null(),
            "unknown format must keep D3D11VA at open"
        );
        let frame = unsafe { first_decoded_frame(&mut dec) };
        assert_eq!(unsafe { (*frame).width }, 64);
        assert_eq!(
            unsafe { (*dec.frame).format },
            AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32,
            "High 10 must be decoded in software"
        );
        assert_eq!(
            dec.cpu.as_ref().map(|cpu| cpu.current()),
            Some(frame),
            "the software frame must be presented through CpuFrames"
        );
        assert_eq!(
            dec.cur_frame(),
            frame,
            "cur_frame must be the presented frame"
        );
        println!(
            "CORE_ASSERTIONS_COMPLETED:h264_high10_with_unknown_format_at_open_decodes_in_software"
        );
    }

    /// #1532: High 10 has no D3D11 surface, so `get_hw_format` decodes it in software.
    /// `decode_frame_n` must refuse that frame rather than hand it to `nv12_srvs`.
    #[test]
    fn decode_frame_n_rejects_a_software_frame() {
        let Some(gpu) = strict_hardware_gpu("decode_frame_n_rejects_a_software_frame") else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "openscreen-1532-decode-frame-n-{}.h264",
            std::process::id()
        ));
        std::fs::write(&path, H264_HIGH10_64X64).expect("write High 10 stream");
        let error = decode_frame_error(&path, &gpu, 0);
        let _ = std::fs::remove_file(&path);
        assert!(
            format!("{error:#}").contains("no D3D11 surface"),
            "unexpected error: {error:#}"
        );
        println!("CORE_ASSERTIONS_COMPLETED:decode_frame_n_rejects_a_software_frame");
    }

    #[test]
    fn h264_opens_on_d3d11va() {
        let Some(gpu) = strict_hardware_gpu("h264_opens_on_d3d11va") else {
            return;
        };
        assert_eq!(gpu.backend, Backend::Hardware);
        let path = encode_color(&["-c:v", "libopenh264", "-b:v", "200k"], "tiny.mp4");
        let mut dec = unsafe { Decoder::open(path.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("H.264 Decoder::open: {e:#}"));
        assert!(
            dec.cpu.is_none(),
            "H.264 on Hardware must keep D3D11VA"
        );
        unsafe { first_decoded_frame(&mut dec) };
        println!("CORE_ASSERTIONS_COMPLETED:h264_opens_on_d3d11va");
    }

    #[test]
    fn current_frame_requires_pixels_and_recovers_after_eof_seek() {
        let Some(gpu) =
            strict_hardware_gpu("current_frame_requires_pixels_and_recovers_after_eof_seek")
        else {
            return;
        };
        assert_eq!(gpu.backend, Backend::Hardware);
        let path = encode_color(
            &["-c:v", "libopenh264", "-b:v", "200k"],
            "current-frame.mp4",
        );
        let mut dec = unsafe { Decoder::open(path.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("H.264 Decoder::open: {e:#}"));

        assert!(
            dec.cur_frame().is_null(),
            "allocated AVFrame without pixels is not current"
        );
        unsafe { first_decoded_frame(&mut dec) };
        assert!(
            !dec.cur_frame().is_null(),
            "decoded frame must be presentable"
        );

        let unavailable = unsafe { dec.seek_to(10.0) }.expect("seek beyond EOF must not error");
        assert!(
            unavailable.is_null(),
            "seek beyond EOF must report no target frame"
        );
        assert!(
            dec.cur_frame().is_null(),
            "unreffed AVFrame shell after EOF must not be exposed to the compositor"
        );

        let recovered = unsafe { dec.seek_to(0.0) }.expect("seek back to start");
        assert!(
            !recovered.is_null(),
            "seek back to start must decode a frame"
        );
        assert!(
            !dec.cur_frame().is_null(),
            "recovered frame must be presentable"
        );
        println!(
            "CORE_ASSERTIONS_COMPLETED:current_frame_requires_pixels_and_recovers_after_eof_seek"
        );
    }

    #[test]
    fn a_seek_past_the_last_frame_can_land_on_it() {
        let Some(gpu) = strict_hardware_gpu("a_seek_past_the_last_frame_can_land_on_it") else {
            return;
        };
        let path = encode_color(&["-c:v", "libopenh264", "-b:v", "200k"], "last-frame.mp4");
        let mut dec = unsafe { Decoder::open(path.to_str().expect("utf8 path"), &gpu) }
            .unwrap_or_else(|e| panic!("H.264 Decoder::open: {e:#}"));

        let frame = unsafe { dec.seek_to_or_last(10.0) }.expect("seek past the end");
        assert!(!frame.is_null(), "a target past the end must land on the last frame");
        assert!(!dec.cur_frame().is_null(), "the last frame must be presentable");
        assert!(
            unsafe { dec.next() }.expect("decode after the last frame").is_null(),
            "the frame it landed on must be the last one"
        );
        assert!(
            unsafe { dec.seek_to(10.0) }.expect("plain seek past the end").is_null(),
            "seek_to itself still reports no frame past the end"
        );
        let held = unsafe { dec.seek_to_or_last(10.0) }.expect("restore the held tail");
        assert!(!held.is_null());
        assert!(matches!(unsafe { dec.peek_next_time_sec() }.unwrap(), NextFrameTime::Eof));
        assert_eq!(dec.cur_frame(), held, "a playback peek keeps the held frame");
        assert!(unsafe { dec.seek_to(10.0) }.unwrap().is_null());
        assert!(dec.cur_frame().is_null(), "a plain seek invalidates the held frame");
        println!("CORE_ASSERTIONS_COMPLETED:a_seek_past_the_last_frame_can_land_on_it");
    }

    /// #990: a clip switch to a time past the webcam's last frame showed the webcam's FIRST
    /// frame. Lives here for this module's ffmpeg fixtures and strict hardware GPU.
    #[test]
    fn a_clip_switch_past_the_webcam_end_holds_its_last_frame() {
        let name = "a_clip_switch_past_the_webcam_end_holds_its_last_frame";
        let Some(gpu) = strict_hardware_gpu(name) else {
            return;
        };
        let h264 = ["-c:v", "libopenh264", "-b:v", "200k"];
        let screen = encode_color_for_duration(&h264, "990-screen.mp4", "1.0");
        let webcam = encode_color_for_duration(&h264, "990-webcam.mp4", "0.4");
        let (screen, webcam) = (screen.to_str().expect("utf8"), webcam.to_str().expect("utf8"));
        // Past the webcam's last frame (0.36 s), before the screen's (0.96 s).
        let target = 0.8;

        unsafe {
            let mut probe = Decoder::open(webcam, &gpu).expect("open the webcam");
            let mut last_webcam_sec = None;
            while !probe.next().expect("decode the webcam").is_null() {
                last_webcam_sec = Some(probe.cur_time_sec());
            }
            let last_webcam_sec = last_webcam_sec.expect("the webcam has frames");

            let mut player = crate::live::Player::open(screen, webcam, &gpu).expect("player");
            assert!(player.webcam_decoder_is_real());

            // Same files: `seek_active`, the path of the issue's repro.
            assert!(player.seek_active(target).expect("seek_active"));
            assert_eq!(
                player.webcam_time_sec(),
                last_webcam_sec,
                "seek_active must land the webcam on its last frame"
            );

            // Files reopened: `set_active_clip`.
            player.set_active_clip(screen, webcam, 0.0, target).expect("set_active_clip");
            assert_eq!(
                player.webcam_time_sec(),
                last_webcam_sec,
                "set_active_clip must land the webcam on its last frame"
            );
        }
        println!("CORE_ASSERTIONS_COMPLETED:{name}");
    }

    /// #997: playback that ran off the end of the programme left the view on the FIRST clip,
    /// while the app's playhead stayed on the last. The app's next seeks carry a source time and
    /// no clip, so they searched the first clip's file. Drives the real render loop, on clips laid
    /// out as in the report: a first clip from its own (red) file, the last two from one (blue).
    #[test]
    fn playback_off_the_end_of_the_programme_stays_on_the_last_clip() {
        let name = "playback_off_the_end_of_the_programme_stays_on_the_last_clip";
        if strict_hardware_gpu(name).is_none() {
            return;
        }
        let h264 = ["-c:v", "libopenh264", "-b:v", "200k"];
        // Long enough that a view which wrapped onto it is still there when the test looks.
        let first = encode_named_color(&h264, "997-first.mp4", "red", "3.0");
        // The last frame before each end has its own colour (magenta before the 0.4 s cut, yellow
        // for the file's last frame), so the held picture says which frame the view stopped on.
        let last = encode_end_frame_colours(&h264, "997-last.mp4");
        // The paths travel in JSON, and the view matches them against its requests as strings.
        let first = first.to_str().expect("utf8").replace('\\', "/");
        let last = last.to_str().expect("utf8").replace('\\', "/");
        let clip = |path: &str, end_sec: f64| {
            format!(r#"{{"screenPath":"{path}","webcamPath":"","sourceStartSec":0,"sourceEndSec":{end_sec},"webcamOffsetSec":0,"hasAudio":false}}"#)
        };

        // The last clip ends on its file's last frame (0.56 s, short of the declared 0.6 s) as in
        // the report, then on a cut.
        for last_end_sec in [0.6, 0.4] {
            let scene = format!(
                r##"{{"clips":[{},{},{}],
                "layout":{{"preset":"no-webcam","webcamSize":1,"webcamShape":"rectangle","webcamMirror":false,"webcamPosition":null,"webcamReactiveZoom":false}},
                "effects":{{"padding":0,"blur":false,"shadow":0,"roundnessFrac":0,"motionBlur":0}},
                "background":{{"kind":"color","color":"#000000"}},
                "zoomRegions":[],
                "cursor":{{"show":false,"size":1,"smoothing":0,"motionBlur":0,"clickBounce":0,"clipToBounds":false,"theme":"default"}},
                "cropByClip":[null,null,null],
                "output":{{"width":64,"height":64,"fps":25}}}}"##,
                clip(&first, 3.0),
                clip(&last, 0.6),
                clip(&last, last_end_sec),
            );
            let view = crate::live::LiveView::create(64, 64, &first, "", "").expect("view");
            view.set_playing(false);
            view.set_scene(&scene);
            view.set_active_clip(&last, "", 0.0, 2, 0.1);
            let first_frame = wait_for_frame(&view, 0, |p| p.clip_index == 2);
            let mut gen = first_frame.0;
            let mut held = first_frame.5;
            let mut held_rgba = first_frame.3;
            let (mut held_w, mut held_h) = (first_frame.1, first_frame.2);

            // Play to the end of the last clip, then about as long again.
            view.set_playing(true);
            std::thread::sleep(std::time::Duration::from_millis(1000));
            view.set_playing(false);
            std::thread::sleep(std::time::Duration::from_millis(150));
            while let Some(frame) = view.latest_frame_since(gen) {
                gen = frame.0;
                held = frame.5;
                held_rgba = frame.3;
                (held_w, held_h) = (frame.1, frame.2);
            }
            // The published time is the hold clock: it runs on to the clip's end even if decoding
            // stopped early. The bounds check the clock (reached the end, never past it); the
            // colour below checks which frame is held.
            assert!(
                held.source_time_sec <= last_end_sec + 1e-6,
                "end {last_end_sec}: the clock ran past the clip's end, at {:.3} s",
                held.source_time_sec
            );
            assert!(
                held.source_time_sec > last_end_sec - 0.1,
                "end {last_end_sec}: the clock did not reach the clip's end, held at {:.3} s",
                held.source_time_sec
            );
            // The colour proves which frame is held: the last one the cut keeps (magenta), or the
            // file's last frame (yellow). Stuck on an earlier frame shows blue or lime instead.
            let center = (((held_h / 2) * held_w + held_w / 2) * 4) as usize;
            let rgb = &held_rgba[center..center + 3];
            let (r, g, b) = (i32::from(rgb[0]), i32::from(rgb[1]), i32::from(rgb[2]));
            if last_end_sec < 0.5 {
                assert!(
                    r > 150 && b > 150 && g < 100,
                    "end {last_end_sec}: expected magenta, the last frame the cut keeps: {rgb:?}"
                );
            } else {
                assert!(
                    r > 150 && g > 150 && b < 100,
                    "end {last_end_sec}: expected yellow, the file's last frame: {rgb:?}"
                );
            }

            assert_eq!(
                held.clip_index, 2,
                "end {last_end_sec}: held a frame from clip {} instead of the last clip",
                held.clip_index
            );

            // A seek inside the last clip, as the app sends it while paused.
            view.set_time(0.2);
            let (_, w, h, rgba, _, position) =
                wait_for_frame(&view, gen, |p| (p.source_time_sec - 0.2).abs() < 0.03);
            let center = (((h / 2) * w + w / 2) * 4) as usize;
            let rgb = &rgba[center..center + 3];
            assert!(
                i32::from(rgb[2]) - i32::from(rgb[0]) > 100,
                "end {last_end_sec}: expected the last clip's blue, got rgb {rgb:?}"
            );
            assert_eq!(position.clip_index, 2, "end {last_end_sec}: the view left the last clip");
        }
        println!("CORE_ASSERTIONS_COMPLETED:{name}");
    }

    /// The first frame the view publishes after generation `since` whose position is `wanted`.
    fn wait_for_frame(
        view: &crate::live::LiveView,
        mut since: u64,
        wanted: impl Fn(&crate::live::FramePosition) -> bool,
    ) -> crate::live::LatestFrame {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(frame) = view.latest_frame_since(since) {
                if wanted(&frame.5) {
                    return frame;
                }
                since = frame.0;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no such frame within 5 s (last gen {since}, fatal: {:?})",
                view.fatal_error()
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Playhead crossing clips is `Decoder::open` of the next source on the
    /// same `Gpu` (#554). H.264 must stay on D3D11VA after an AV1 software
    /// decoder has been opened and dropped.
    #[test]
    fn switching_h264_then_av1_then_h264_stays_alive() {
        let Some(gpu) = strict_hardware_gpu("switching_h264_then_av1_then_h264_stays_alive") else {
            return;
        };
        assert_eq!(gpu.backend, Backend::Hardware);
        let h264_path = encode_color(&["-c:v", "libopenh264", "-b:v", "200k"], "switch-h264.mp4");
        let av1_path = make_legacy_av1_fixture("switch-legacy-av1.webm");
        let h264 = h264_path.to_str().expect("utf8");
        let av1 = av1_path.to_str().expect("utf8");

        unsafe {
            let mut a = Decoder::open(h264, &gpu).unwrap_or_else(|e| panic!("H.264 open: {e:#}"));
            assert!(a.cpu.is_none(), "first clip must stay D3D11VA");
            first_decoded_frame(&mut a);
            drop(a);

            let mut b = Decoder::open(av1, &gpu).unwrap_or_else(|e| panic!("AV1 open after H.264: {e:#}"));
            assert!(b.cpu.is_some(), "AV1 clip must use CpuFrames");
            first_decoded_frame(&mut b);
            drop(b);

            let mut c = Decoder::open(h264, &gpu).unwrap_or_else(|e| panic!("H.264 reopen: {e:#}"));
            assert!(c.cpu.is_none(), "H.264 after AV1 must keep D3D11VA");
            first_decoded_frame(&mut c);
        }
        println!("CORE_ASSERTIONS_COMPLETED:switching_h264_then_av1_then_h264_stays_alive");
    }
}

unsafe fn drain_encoder(
    ectx: *mut AVCodecContext,
    octx: *mut AVFormatContext,
    ostream: *mut AVStream,
    opkt: *mut AVPacket,
) -> Result<()> {
    loop {
        let r = avcodec_receive_packet(ectx, opkt);
        if r == AVERROR_EAGAIN || r == AVERROR_EOF {
            return Ok(());
        }
        averr(r, "receive_packet")?;
        (*opkt).stream_index = (*ostream).index;
        // A packet without a duration ends the MP4 edit list on its pts, which drops the last
        // frame (see `pipeline_macos::drain_encoder`). The time base is 1/fps: one tick, one frame.
        if (*opkt).duration <= 0 {
            (*opkt).duration = 1;
        }
        av_packet_rescale_ts(opkt, (*ectx).time_base, (*ostream).time_base);
        averr(
            av_interleaved_write_frame(octx, opkt),
            "interleaved_write_frame",
        )
        .map_err(|e| anyhow!("{e}"))?;
        av_packet_unref(opkt);
    }
}

/// Nombre de frames du flux vidéo (borne de la barre de progression export). `nb_frames`
/// si présent (le cas de la fixture MP4), sinon estimé par durée × cadence, sinon fallback.
pub fn probe_frame_count(path: &str) -> Result<u64> {
    unsafe {
        let mut fmt: *mut AVFormatContext = ptr::null_mut();
        let cpath = CString::new(path)?;
        averr(
            avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
            "open_input",
        )?;
        averr(avformat_find_stream_info(fmt, ptr::null_mut()), "find_stream_info")?;
        let vidx = av_find_best_stream(fmt, AVMediaType::AVMEDIA_TYPE_VIDEO, -1, -1, ptr::null_mut(), 0);
        let mut n: u64 = 0;
        if vidx >= 0 {
            let stream = sn_fmt_stream(fmt, vidx);
            let nb = (*stream).nb_frames;
            if nb > 0 {
                n = nb as u64;
            } else {
                let afr = (*stream).avg_frame_rate;
                let dur = (*stream).duration;
                let tb = (*stream).time_base;
                if afr.num != 0 && afr.den != 0 && dur > 0 && tb.den != 0 {
                    let secs = dur as f64 * tb.num as f64 / tb.den as f64;
                    n = (secs * afr.num as f64 / afr.den as f64).round() as u64;
                }
            }
        }
        avformat_close_input(&mut fmt);
        if n == 0 {
            n = crate::compositor::FIXTURE_FRAMES as u64;
        }
        Ok(n)
    }
}
