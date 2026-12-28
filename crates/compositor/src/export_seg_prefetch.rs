//! Asynchronous lookahead deterministic webcam segmentation prefetcher for offline exports.
//!
//! Decodes each clip's webcam stream on a background thread via lightweight software FFmpeg
//! (`libavformat` + `libavcodec` + `libswscale` directly to `mw × mh` RGB24) following the exact
//! same `seek_clip_start` + `advance_decoder_to` PTS schedule and frame-deduplication rules as
//! `timeline_walk.rs`. Frames are fed into [`crate::segmentation::ParallelSegmenter`] so stateless
//! ONNX inference overlaps completely with GPU composition and hardware video encode, while
//! Motion-Adaptive Temporal EMA and RGB Color Guided Filter run in strict frame order (`0, 1, ...`)
//! for 100% deterministic `Preview == Export` parity.

use crate::ffi::*;
use crate::regions::SpeedSegment;
use crate::segmentation::{ParallelSegInput, ParallelSegOutput, ParallelSegmenter};
use crate::timeline_walk::{
    accepts_clip_start, frame_is_due, frame_step, next_look_behind, FrameStep, NextFrameTime,
    CLIP_START_TAIL_TOLERANCE_SEC,
};
use anyhow::{bail, Result};
use std::ffi::CString;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Bilinear resampling (`SWS_BILINEAR` in `libswscale/swscale.h`) — matches GPU linear capture.
const SWS_BILINEAR: i32 = 0x2;
const SWS_CS_ITU709: i32 = 1;
const SWS_CS_ITU601: i32 = 5;
const SWS_CS_BT2020: i32 = 9;

/// Lightweight cross-platform software FFmpeg webcam decoder scaling frames directly to RGB24 at
/// segmentation model dimensions (`320x192`). Zero GPU resources, zero readback stalls.
struct WebcamRgbDecoder {
    fmt: *mut AVFormatContext,
    dctx: *mut AVCodecContext,
    vidx: i32,
    pkt: *mut AVPacket,
    frame: *mut AVFrame,
    peek_frame: *mut AVFrame,
    has_peek: bool,
    sent_eof: bool,
    cur_pts: Option<i64>,
    sws: *mut SwsContext,
    sws_key: (i32, i32, i32, i32, i32, i32, i32),
}

// SAFETY: Every FFmpeg pointer is owned exclusively by this decoder and used from one feeder thread.
unsafe impl Send for WebcamRgbDecoder {}

impl Drop for WebcamRgbDecoder {
    fn drop(&mut self) {
        unsafe {
            if !self.sws.is_null() {
                sws_freeContext(self.sws);
            }
            av_frame_free(&mut self.frame);
            av_frame_free(&mut self.peek_frame);
            av_packet_free(&mut self.pkt);
            avcodec_free_context(&mut self.dctx);
            avformat_close_input(&mut self.fmt);
        }
    }
}

impl WebcamRgbDecoder {
    unsafe fn open(path: &str) -> Result<Self> {
        let mut fmt: *mut AVFormatContext = ptr::null_mut();
        let cpath = CString::new(path)?;
        averr(
            avformat_open_input(&mut fmt, cpath.as_ptr(), ptr::null_mut(), ptr::null_mut()),
            "prefetch open_input",
        )?;

        let mut dctx: *mut AVCodecContext = ptr::null_mut();
        let init = (|| -> Result<i32> {
            averr(avformat_find_stream_info(fmt, ptr::null_mut()), "prefetch find_stream_info")?;
            let vidx = av_find_best_stream(
                fmt,
                AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            );
            if vidx < 0 {
                bail!("no video stream in {path}");
            }
            let stream = sn_fmt_stream(fmt, vidx);
            let codecpar = (*stream).codecpar;
            let dec = avcodec_find_decoder((*codecpar).codec_id);
            if dec.is_null() {
                bail!("no software decoder for codec_id {}", (*codecpar).codec_id as i32);
            }
            dctx = avcodec_alloc_context3(dec);
            if dctx.is_null() {
                bail!("avcodec_alloc_context3");
            }
            averr(avcodec_parameters_to_context(dctx, codecpar), "prefetch params_to_ctx")?;
            // Scale software H.264/HEVC frame-threading to half the logical cores (clamped 2..=8):
            // 2 threads alone took 1.20s for 240x 1080p30 webcam frames (bottlenecking parallel ORT),
            // whereas 4..8 threads drops decode to ~0.49s while leaving headroom for ORT + HW encode.
            let decode_threads = std::env::var("OPENSCREEN_SEG_DECODE_THREADS")
                .ok()
                .and_then(|v| v.parse::<i32>().ok())
                .map(|n| n.clamp(0, 16))
                .unwrap_or_else(|| {
                    let logical = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(4);
                    (logical / 2).clamp(2, 8) as i32
                });
            (*dctx).thread_count = decode_threads;
            averr(avcodec_open2(dctx, dec, ptr::null_mut()), "prefetch avcodec_open2")?;
            Ok(vidx)
        })();

        let vidx = match init {
            Ok(v) => v,
            Err(e) => {
                if !dctx.is_null() {
                    avcodec_free_context(&mut dctx);
                }
                avformat_close_input(&mut fmt);
                return Err(e);
            }
        };

        let pkt = av_packet_alloc();
        let frame = av_frame_alloc();
        let peek_frame = av_frame_alloc();
        if pkt.is_null() || frame.is_null() || peek_frame.is_null() {
            let mut p = pkt;
            let mut f = frame;
            let mut pf = peek_frame;
            av_packet_free(&mut p);
            av_frame_free(&mut f);
            av_frame_free(&mut pf);
            avcodec_free_context(&mut dctx);
            avformat_close_input(&mut fmt);
            bail!("prefetch frame/packet allocation failed");
        }

        Ok(Self {
            fmt,
            dctx,
            vidx,
            pkt,
            frame,
            peek_frame,
            has_peek: false,
            sent_eof: false,
            cur_pts: None,
            sws: ptr::null_mut(),
            sws_key: (0, 0, -1, 0, 0, 0, 0),
        })
    }

    unsafe fn tb_sec(&self) -> f64 {
        let tb = (*sn_fmt_stream(self.fmt, self.vidx)).time_base;
        if tb.den != 0 {
            tb.num as f64 / tb.den as f64
        } else {
            0.0
        }
    }

    unsafe fn cur_time_sec(&self) -> f64 {
        let pts = (*self.frame).best_effort_timestamp;
        if pts == i64::MIN {
            0.0
        } else {
            pts as f64 * self.tb_sec()
        }
    }

    unsafe fn has_current_frame(&self) -> bool {
        (*self.frame).width > 0 && (*self.frame).height > 0 && !(*self.frame).data[0].is_null()
    }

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
                averr(r, "prefetch receive_frame")?;
            }
            if self.sent_eof {
                return Ok(false);
            }
            let rr = av_read_frame(self.fmt, self.pkt);
            if rr == AVERROR_EOF {
                avcodec_send_packet(self.dctx, ptr::null());
                self.sent_eof = true;
            } else {
                averr(rr, "prefetch read_frame")?;
                if (*self.pkt).stream_index == self.vidx {
                    averr(avcodec_send_packet(self.dctx, self.pkt), "prefetch send_packet")?;
                }
                av_packet_unref(self.pkt);
            }
        }
    }

    unsafe fn next(&mut self) -> Result<bool> {
        if self.has_peek {
            self.adopt_peek()?;
            return Ok(true);
        }
        if !self.receive_into(self.frame)? {
            return Ok(false);
        }
        let pts = (*self.frame).best_effort_timestamp;
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        Ok(true)
    }

    unsafe fn peek_next_time_sec(&mut self) -> Result<NextFrameTime> {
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

    unsafe fn adopt_peek(&mut self) -> Result<()> {
        if !self.has_peek {
            bail!("prefetch adopt_peek without peek");
        }
        std::mem::swap(&mut self.frame, &mut self.peek_frame);
        self.has_peek = false;
        let pts = (*self.frame).best_effort_timestamp;
        self.cur_pts = if pts == i64::MIN { None } else { Some(pts) };
        Ok(())
    }

    unsafe fn seek_keyframe(&mut self, seconds: f64, tb_sec: f64) -> Result<bool> {
        let target = if tb_sec > 0.0 { (seconds / tb_sec) as i64 } else { 0 };
        averr(
            av_seek_frame(self.fmt, self.vidx, target, AVSEEK_FLAG_BACKWARD),
            "prefetch seek_to",
        )?;
        avcodec_flush_buffers(self.dctx);
        self.has_peek = false;
        self.cur_pts = None;
        self.sent_eof = false;
        self.next()
    }

    unsafe fn decode_seek_forward(&mut self, target: f64, tb_sec: f64) -> Result<bool> {
        loop {
            let next = self.peek_next_time_sec()?;
            let current = self.cur_time_sec();
            match next {
                NextFrameTime::At(next)
                    if frame_is_due(current, target)
                        && !frame_is_due(next, target)
                        && next - current > CLIP_START_TAIL_TOLERANCE_SEC =>
                {
                    return Ok(self.has_current_frame());
                }
                NextFrameTime::Eof => return Ok(false),
                _ => {}
            }
            self.adopt_peek()?;
            if !matches!(next, NextFrameTime::At(pts) if pts < target - tb_sec * 0.5) {
                return Ok(self.has_current_frame());
            }
        }
    }

    unsafe fn seek_to(&mut self, seconds: f64) -> Result<bool> {
        let tb_sec = self.tb_sec();
        let mut back: f64 = 0.0;
        loop {
            let from = (seconds - back).max(0.0);
            let ok = self.seek_keyframe(from, tb_sec)?;
            if !ok || tb_sec <= 0.0 || (*self.frame).best_effort_timestamp == i64::MIN {
                return Ok(ok);
            }
            let current = self.cur_time_sec();
            if current < seconds - tb_sec * 0.5 {
                return self.decode_seek_forward(seconds, tb_sec);
            }
            if frame_is_due(current, seconds) || from == 0.0 {
                return Ok(true);
            }
            back = (back * 2.0).max(CLIP_START_TAIL_TOLERANCE_SEC);
        }
    }

    unsafe fn seek_to_or_last(&mut self, seconds: f64) -> Result<bool> {
        if self.seek_to(seconds)? {
            return Ok(true);
        }
        match self.cur_pts.take() {
            Some(last) => self.seek_to(last as f64 * self.tb_sec()),
            None => Ok(false),
        }
    }

    unsafe fn lands_by(&mut self, from: f64, target: f64) -> Result<bool> {
        Ok(self.seek_to(from)? && self.cur_time_sec() <= target)
    }

    /// Mirror of `timeline_walk::seek_clip_start` for webcam clips
    /// (`hold_tail_sec = CLIP_START_TAIL_TOLERANCE_SEC`, `hole_reach_sec = f64::INFINITY`).
    unsafe fn seek_clip_start(&mut self, target: f64) -> Result<bool> {
        if !self.seek_to_or_last(target)? {
            return Ok(false);
        }
        let current = self.cur_time_sec();
        if let Some(accepted) = accepts_clip_start(current, target, CLIP_START_TAIL_TOLERANCE_SEC) {
            if !accepted {
                return Ok(matches!(
                    self.peek_next_time_sec()?,
                    NextFrameTime::At(next) if !frame_is_due(next, target)
                ));
            }
            return Ok(true);
        }
        let mut hi = target;
        let mut back = CLIP_START_TAIL_TOLERANCE_SEC;
        loop {
            let from = (target - back).max(0.0);
            if self.lands_by(from, target)? {
                let mut lo = from;
                while hi - lo > CLIP_START_TAIL_TOLERANCE_SEC {
                    let mid = (lo + hi) / 2.0;
                    if self.lands_by(mid, target)? {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                self.seek_to(lo)?;
                return Ok(self.advance_to_tracking(target, 0.0)?.0);
            }
            hi = from;
            match next_look_behind(back, from, f64::INFINITY) {
                Some(wider) => back = wider,
                None => break,
            }
        }
        Ok(self.seek_to(0.0)? && self.cur_time_sec() > target)
    }

    /// Mirror of `timeline_walk::advance_decoder_to_tracking`.
    unsafe fn advance_to_tracking(
        &mut self,
        target_source_time: f64,
        timeline_offset_sec: f64,
    ) -> Result<(bool, bool)> {
        if !self.has_current_frame() {
            return Ok((false, false));
        }
        let mut advanced = false;
        loop {
            let next = self.peek_next_time_sec()?;
            match frame_step(next, timeline_offset_sec, target_source_time) {
                FrameStep::Hold => return Ok((self.has_current_frame(), advanced)),
                FrameStep::Commit => {
                    self.adopt_peek()?;
                    advanced = true;
                }
                FrameStep::CommitAndStop => {
                    self.adopt_peek()?;
                    return Ok((self.has_current_frame(), true));
                }
            }
        }
    }

    /// Convert the current decoded software `AVFrame` directly to tightly-packed `dst_w × dst_h`
    /// RGB24 using `libswscale` with colorspace/range details matching the compositor shaders.
    unsafe fn current_frame_to_rgb24(&mut self, dst_w: u32, dst_h: u32) -> Result<Vec<u8>> {
        let src_w = (*self.frame).width;
        let src_h = (*self.frame).height;
        if src_w <= 0 || src_h <= 0 {
            bail!("prefetch frame has invalid dimensions {src_w}x{src_h}");
        }
        let raw_fmt = (*self.frame).format;
        #[allow(clippy::unnecessary_cast)]
        let (src_fmt, fmt_is_jpeg) = match raw_fmt {
            x if x == AVPixelFormat::AV_PIX_FMT_YUVJ420P as i32 => {
                (AVPixelFormat::AV_PIX_FMT_YUV420P as i32, true)
            }
            x if x == AVPixelFormat::AV_PIX_FMT_YUVJ422P as i32 => {
                (AVPixelFormat::AV_PIX_FMT_YUV422P as i32, true)
            }
            x if x == AVPixelFormat::AV_PIX_FMT_YUVJ444P as i32 => {
                (AVPixelFormat::AV_PIX_FMT_YUV444P as i32, true)
            }
            other => (other, false),
        };
        let src_range =
            if fmt_is_jpeg || (*self.frame).color_range == AVColorRange::AVCOL_RANGE_JPEG {
                1
            } else {
                0
            };
        let cs = match (*self.frame).colorspace {
            AVColorSpace::AVCOL_SPC_BT470BG | AVColorSpace::AVCOL_SPC_SMPTE170M => SWS_CS_ITU601,
            AVColorSpace::AVCOL_SPC_BT2020_NCL | AVColorSpace::AVCOL_SPC_BT2020_CL => SWS_CS_BT2020,
            _ => SWS_CS_ITU709,
        };
        let key = (src_w, src_h, src_fmt, dst_w as i32, dst_h as i32, src_range, cs);
        if self.sws_key != key || self.sws.is_null() {
            if !self.sws.is_null() {
                sws_freeContext(self.sws);
                self.sws = ptr::null_mut();
            }
            self.sws = sws_getContext(
                src_w,
                src_h,
                src_fmt as AVPixelFormat::Type,
                dst_w as i32,
                dst_h as i32,
                AVPixelFormat::AV_PIX_FMT_RGB24,
                SWS_BILINEAR,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if self.sws.is_null() {
                bail!("prefetch sws_getContext {src_w}x{src_h} fmt {src_fmt} -> {dst_w}x{dst_h} RGB24");
            }
            let coeffs = sws_getCoefficients(cs);
            let _ = sws_setColorspaceDetails(
                self.sws,
                coeffs,
                src_range,
                coeffs,
                1,
                0,
                1 << 16,
                1 << 16,
            );
            self.sws_key = key;
        }

        let stride = (dst_w as usize) * 3;
        let mut rgb = vec![0u8; stride * (dst_h as usize)];
        let dst_ptrs = [rgb.as_mut_ptr(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
        let dst_lines = [stride as i32, 0, 0, 0];
        let converted = sws_scale(
            self.sws,
            (*self.frame).data.as_ptr() as *const *const u8,
            (*self.frame).linesize.as_ptr(),
            0,
            src_h,
            dst_ptrs.as_ptr(),
            dst_lines.as_ptr(),
        );
        if converted <= 0 {
            bail!("prefetch sws_scale converted {converted} lines");
        }
        Ok(rgb)
    }
}

/// Parameters describing one clip's webcam frame schedule for [`ExportSegmentationPrefetch`].
pub(crate) struct ClipPrefetchSpec {
    pub webcam_path: String,
    pub webcam_start: f64,
    pub initial_pts_sec: f64,
    pub webcam_offset_sec: f64,
    pub speed_segments: Vec<SpeedSegment>,
    pub out_fps: i32,
    pub base_seq: u64,
}

#[derive(Default)]
struct FeederProgress {
    submitted: u64,
    done: bool,
}

struct ActiveClipFeeder {
    clip_gen: u64,
    cancel: Arc<AtomicBool>,
    progress: Arc<(Mutex<FeederProgress>, Condvar)>,
    consumed: u64,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Export-scoped lookahead webcam segmentation coordinator.
///
/// Created lazily once per `walk_timeline` ONLY when AI webcam segmentation is active (`!off` and
/// `!chroma_key`), reused across clips, and torn down cleanly on `Drop`.
pub(crate) struct ExportSegmentationPrefetch {
    pool: Arc<ParallelSegmenter>,
    next_clip_gen: u64,
    active: Option<ActiveClipFeeder>,
}

impl ExportSegmentationPrefetch {
    pub(crate) fn spawn(model_path: &Path) -> Result<Self> {
        let pool = Arc::new(ParallelSegmenter::spawn_auto(model_path)?);
        Ok(Self {
            pool,
            next_clip_gen: 0,
            active: None,
        })
    }

    /// Start prefetching webcam frames for a new clip (cancelling and draining any prior clip).
    pub(crate) fn start_clip(&mut self, spec: ClipPrefetchSpec) {
        self.stop_clip();
        self.next_clip_gen += 1;
        let clip_gen = self.next_clip_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new((Mutex::new(FeederProgress::default()), Condvar::new()));

        let pool = Arc::clone(&self.pool);
        let cancel_bg = Arc::clone(&cancel);
        let progress_bg = Arc::clone(&progress);

        let handle = std::thread::Builder::new()
            .name("openscreen-seg-feeder".into())
            .spawn(move || {
                struct DoneGuard(Arc<(Mutex<FeederProgress>, Condvar)>);
                impl Drop for DoneGuard {
                    fn drop(&mut self) {
                        let (lock, cv) = &*self.0;
                        let mut p = lock.lock().unwrap();
                        p.done = true;
                        cv.notify_all();
                    }
                }
                let _done = DoneGuard(Arc::clone(&progress_bg));
                if let Err(e) =
                    Self::run_clip_feeder(&pool, clip_gen, &spec, &cancel_bg, &progress_bg)
                {
                    eprintln!("[segmentation] prefetch fallback for {}: {e}", spec.webcam_path);
                }
            })
            .ok();

        if handle.is_some() {
            self.active = Some(ActiveClipFeeder {
                clip_gen,
                cancel,
                progress,
                consumed: 0,
                handle,
            });
        }
    }

    fn run_clip_feeder(
        pool: &ParallelSegmenter,
        clip_gen: u64,
        spec: &ClipPrefetchSpec,
        cancel: &AtomicBool,
        progress: &(Mutex<FeederProgress>, Condvar),
    ) -> Result<()> {
        let mut dec = unsafe { WebcamRgbDecoder::open(&spec.webcam_path)? };
        if !unsafe { dec.seek_clip_start(spec.webcam_start)? } {
            bail!("could not seek webcam start {:.3}s", spec.webcam_start);
        }
        // Align initial frame if the platform's main decoder (e.g. Linux index-rounded seek)
        // started slightly ahead of `seek_clip_start`.
        let cur_pts = unsafe { dec.cur_time_sec() };
        if cur_pts + 1e-4 < spec.initial_pts_sec {
            let _ = unsafe { dec.advance_to_tracking(spec.initial_pts_sec, 0.0)? };
        }

        let mw = pool.input_width();
        let mh = pool.input_height();
        let mut seq = spec.base_seq;
        let mut last_emitted_seq: Option<u64> = None;
        let mut first_in_clip = true;

        'segments: for segment in &spec.speed_segments {
            for segment_frame in 0..segment.frame_count {
                if cancel.load(Ordering::Acquire) || pool.is_cancelled() {
                    break 'segments;
                }
                let target_source_time = segment.source_time(segment_frame, spec.out_fps as f64);
                let (ok, adv) = unsafe {
                    dec.advance_to_tracking(target_source_time, spec.webcam_offset_sec)?
                };
                if !ok {
                    break 'segments;
                }
                if adv {
                    seq = seq.wrapping_add(1);
                }
                if last_emitted_seq != Some(seq) {
                    let rgb = unsafe { dec.current_frame_to_rgb24(mw, mh)? };
                    let pts_sec = unsafe { dec.cur_time_sec() };
                    if !pool.submit(
                        ParallelSegInput {
                            clip_gen,
                            frame_seq: seq,
                            pts_sec,
                            reset_temporal: first_in_clip,
                            rgb,
                        },
                        Some(cancel),
                    ) {
                        break 'segments;
                    }
                    {
                        let (lock, cv) = progress;
                        let mut p = lock.lock().unwrap();
                        p.submitted += 1;
                        cv.notify_one();
                    }
                    first_in_clip = false;
                    last_emitted_seq = Some(seq);
                }
            }
        }
        Ok(())
    }

    /// Pop the prefetched `RGBA16Float` mask for `(expected_seq, expected_pts_sec)`.
    ///
    /// Returns `None` if prefetch is inactive, hit an error, or drifted in sequence/PTS (the
    /// caller then calls `stop_clip()` and falls back seamlessly to the sync GPU path).
    pub(crate) fn take_mask_for(
        &mut self,
        expected_seq: u64,
        expected_pts_sec: f64,
    ) -> Option<ParallelSegOutput> {
        let active = self.active.as_mut()?;
        loop {
            {
                let (lock, cv) = &*active.progress;
                let mut p = lock.lock().unwrap();
                while active.consumed >= p.submitted && !p.done {
                    p = cv.wait(p).unwrap();
                }
                if active.consumed >= p.submitted && p.done {
                    return None;
                }
            }
            let out = match self.pool.recv()? {
                Ok(out) => {
                    active.consumed += 1;
                    out
                }
                Err(e) => {
                    active.consumed += 1;
                    eprintln!("[segmentation] prefetch inference error: {e}");
                    return None;
                }
            };
            if out.clip_gen != active.clip_gen {
                continue;
            }
            // Verify exact frame sequence AND PTS alignment (tolerance 5 ms for rational roundoff).
            if out.frame_seq == expected_seq && (out.pts_sec - expected_pts_sec).abs() <= 0.005 {
                return Some(out);
            }
            eprintln!(
                "[segmentation] prefetch sync mismatch (got seq={} pts={:.4}, want seq={} pts={:.4}); falling back to sync",
                out.frame_seq, out.pts_sec, expected_seq, expected_pts_sec
            );
            return None;
        }
    }

    /// Cancel and drain the active clip feeder so the next clip starts with a clean queue.
    pub(crate) fn stop_clip(&mut self) {
        if let Some(mut active) = self.active.take() {
            active.cancel.store(true, Ordering::Release);
            self.pool.wake_submitters();
            if let Some(h) = active.handle.take() {
                let _ = h.join();
            }
            let total_submitted = active.progress.0.lock().unwrap().submitted;
            while active.consumed < total_submitted {
                if self.pool.recv().is_none() {
                    break;
                }
                active.consumed += 1;
            }
        }
    }
}

impl Drop for ExportSegmentationPrefetch {
    fn drop(&mut self) {
        // Cancel the entire pool FIRST so neither the feeder nor any worker/collector can block.
        self.pool.cancel();
        if let Some(mut active) = self.active.take() {
            active.cancel.store(true, Ordering::Release);
            if let Some(h) = active.handle.take() {
                let _ = h.join();
            }
        }
    }
}
