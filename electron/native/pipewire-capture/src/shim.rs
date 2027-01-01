//! Rust half of the C ABI declared in `csrc/pw_shim.h`.
//!
//! Every struct below mirrors its C counterpart field for field. They are a
//! matched pair; the compiler cannot check that for you, so if you touch one,
//! touch the other.
//!
//! Nothing here interprets PipeWire semantics — the shim already validated the
//! metadata offsets. This module's only jobs are (1) owning the raw handle
//! safely and (2) turning callback pointers into channel messages without ever
//! letting a Rust panic unwind into C.

use std::ffi::{c_char, c_void, CStr};
use std::os::fd::{AsRawFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::panic::{catch_unwind, AssertUnwindSafe};

#[repr(C)]
#[derive(Debug)]
pub struct RawCursor {
    pub x: i32,
    pub y: i32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    pub id: u32,
    pub flags: u32,
    pub has_bitmap: i32,
    pub bitmap_format: u32,
    pub bitmap_width: i32,
    pub bitmap_height: i32,
    pub bitmap_stride: i32,
    pub bitmap_data: *const u8,
    pub bitmap_len: usize,
}

#[repr(C)]
#[derive(Debug)]
pub struct RawFrame {
    pub data: *const u8,
    pub size: usize,
    pub stride: i32,
    pub width: i32,
    pub height: i32,
    pub video_format: u32,
    pub pts_ns: i64,
    pub crop_x: i32,
    pub crop_y: i32,
    pub crop_width: i32,
    pub crop_height: i32,
    pub has_crop: i32,
    /// Zero-copy dmabuf hand-off (issue #507). When non-zero, `data` is null and
    /// the frame is a tiled GPU buffer described by the fields below — imported
    /// as a VAAPI surface rather than read from `data`. Layout mirrors
    /// `struct osc_pw_frame` in pw_shim.h exactly.
    pub is_dmabuf: i32,
    pub modifier: u64,
    pub drm_fourcc: u32,
    pub n_planes: i32,
    pub plane_fd: [i32; 4],
    pub plane_offset: [i32; 4],
    pub plane_stride: [i32; 4],
    /// The `struct pw_buffer *` this frame came from (opaque). Returned to
    /// `osc_pw_requeue_buffer` once the dmabuf import has copied the pixels, if
    /// `on_frame` took ownership of it. Null/unused on the CPU path.
    pub buffer_handle: *mut c_void,
    /// Registration generation of `buffer_handle`, handed back with it so the
    /// re-queue can reject a stale pointer a renegotiation reused (see the C side).
    pub buffer_generation: u64,
}

/// A `struct pw_buffer *` we are holding out of PipeWire's queue until its dmabuf
/// content has been imported, tagged with its registration `generation` so the
/// re-queue can tell it from a newer buffer reusing the same slot. Send so it can
/// travel through the mailbox; the pointer is only ever handed back to
/// `osc_pw_requeue_buffer`, never dereferenced on the Rust side.
#[derive(Debug, Clone, Copy)]
pub struct BufferHandle {
    pub ptr: *mut c_void,
    pub generation: u64,
}
// SAFETY: the pointer is an opaque token owned by libpipewire; Rust neither reads
// nor writes through it, only returns it to the shim's locked requeue.
unsafe impl Send for BufferHandle {}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RawFormat {
    pub width: i32,
    pub height: i32,
    pub video_format: u32,
    pub framerate_num: i32,
    pub framerate_denom: i32,
}

#[repr(C)]
struct RawCallbacks {
    user: *mut c_void,
    on_format: extern "C" fn(*mut c_void, *const RawFormat),
    on_cursor: extern "C" fn(*mut c_void, *const RawCursor),
    on_frame: extern "C" fn(*mut c_void, *const RawFrame) -> i32,
    on_buffer_info: extern "C" fn(*mut c_void, u32, u32, i32, u32, *const c_char),
    on_capture_issue: extern "C" fn(*mut c_void, *const c_char, *const c_char),
    on_state: extern "C" fn(*mut c_void, *const c_char, *const c_char),
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Constants {
    pub video_format_rgbx: u32,
    pub video_format_bgrx: u32,
    pub video_format_xrgb: u32,
    pub video_format_xbgr: u32,
    pub video_format_rgba: u32,
    pub video_format_bgra: u32,
    pub video_format_argb: u32,
    pub video_format_abgr: u32,
    pub data_mem_ptr: u32,
    pub data_mem_fd: u32,
    pub data_dma_buf: u32,
}

#[repr(C)]
struct RawSession {
    _private: [u8; 0],
}

extern "C" {
    fn osc_pw_load(err: *mut c_char, err_len: usize) -> i32;
    fn osc_pw_library_version() -> *const c_char;
    fn osc_pw_constants(out: *mut Constants);
    /// Test-only: the shipped binary never negotiates against a synthetic
    /// producer, but the unit tests do. The C side is always compiled.
    #[cfg(test)]
    fn osc_pw_cursor_meta_accepts_producer_size(width: u32, height: u32) -> i32;
    #[cfg(test)]
    fn osc_pw_enum_format_accepts_dmabuf_producer(
        with_modifier: i32,
        producer_modifier: i64,
    ) -> i32;
    #[cfg(test)]
    fn osc_pw_frame_bounds_reason(
        data_type: u32,
        maxsize: u32,
        mapped_len: usize,
        chunk_offset: u32,
        chunk_size: u32,
        chunk_flags: i32,
        stride: i32,
        width: i32,
        height: i32,
    ) -> *const c_char;
    #[cfg(test)]
    fn osc_pw_dmabuf_mapped_len(
        allocation_len: usize,
        mapoffset: u32,
        mapped_len: *mut usize,
    ) -> i32;
    #[cfg(test)]
    fn osc_pw_dmabuf_map_lifecycle_valid() -> i32;
    #[cfg(test)]
    fn osc_pw_dmabuf_add_buffer_route(
        fd: i32,
        prefer_dmabuf: i32,
        modifier: u64,
        width: u32,
        stride: i32,
        previous_width: u32,
    ) -> i32;
    #[cfg(test)]
    fn osc_pw_keep_common_modifiers(out: *mut u64, n: i32, mods: *const u64, m: i32) -> i32;
    #[cfg(test)]
    fn osc_egl_dmabuf_attribs(
        width: i32,
        height: i32,
        fourcc: u32,
        modifier: u64,
        n_planes: i32,
        fds: *const i32,
        offsets: *const i32,
        strides: *const i32,
        out: *mut i32,
        out_len: i32,
    ) -> i32;
    fn osc_pw_start(
        fd: i32,
        node_id: u32,
        want_video: i32,
        prefer_dmabuf: i32,
        shm_only: i32,
        want_alpha: i32,
        callbacks: *const RawCallbacks,
        err: *mut c_char,
        err_len: usize,
    ) -> *mut RawSession;
    fn osc_pw_stop(session: *mut RawSession);
    fn osc_egl_import_available() -> i32;
    fn osc_egl_readback(
        width: i32,
        height: i32,
        fourcc: u32,
        modifier: u64,
        n_planes: i32,
        fds: *const i32,
        offsets: *const i32,
        strides: *const i32,
        dst: *mut u8,
        err: *mut c_char,
        err_len: usize,
    ) -> i32;
    fn osc_pw_requeue_buffer(
        session: *mut RawSession,
        buffer_handle: *mut c_void,
        buffer_generation: u64,
    );
}

/// Where stream events go. Called on the PipeWire thread, so it must not block:
/// the helper only forwards onto an unbounded channel.
pub type Sink = Box<dyn Fn(StreamEvent) + Send>;

/// What the PipeWire thread reports back. Owned data only: the bitmap pointer
/// handed to the callback dies when the callback returns, so it is copied.
#[derive(Debug)]
pub enum StreamEvent {
    Format(RawFormat),
    BufferInfo {
        data_type: u32,
        n_datas: u32,
        has_cursor_meta: bool,
        cursor_meta_size: u32,
        /// "Header:12,Cursor:589872" — every metadata block that survived
        /// negotiation. Empty when the buffers carry none at all.
        metas: String,
    },
    /// Something cost the user frames and nothing downstream could work out
    /// what. Raised by the shim for conditions that are terminal and otherwise
    /// silent — a DMA-BUF import that failed, a buffer that fails validation —
    /// where the recording comes out empty and every counter still reads zero.
    CaptureIssue {
        /// Stable kebab-case identifier, surfaced as the warning's `code`.
        code: String,
        detail: String,
    },
    Cursor(CursorEvent),
    /// A frame is waiting in the [`FrameMailbox`]. Carries no payload on
    /// purpose: an 8 MB frame per channel message would allocate and copy far
    /// more than the mailbox does, and a notification that arrives after its
    /// frame was superseded is harmless — `take()` simply returns `None`.
    FrameReady,
    State {
        state: String,
        error: Option<String>,
    },
}

#[derive(Debug)]
pub struct CursorEvent {
    pub x: i32,
    pub y: i32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    pub id: u32,
    pub bitmap: Option<CursorBitmap>,
}

#[derive(Debug)]
pub struct CursorBitmap {
    pub format: u32,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixels: Vec<u8>,
}

/// One captured frame, copied out of the PipeWire buffer.
#[derive(Debug)]
pub struct Frame {
    pub pixels: Vec<u8>,
    pub stride: usize,
    pub width: i32,
    pub height: i32,
    pub video_format: u32,
    /// When the PipeWire thread handed this frame up, before any conversion. The
    /// encoder places the frame on the timeline by this instant rather than by
    /// when the main loop got round to it (see `Capture::advance`).
    pub arrived: std::time::Instant,
    /// The sub-rectangle of `pixels` holding content, from SPA_META_VideoCrop.
    /// Defaults to the whole frame, so it is always safe to read.
    pub crop: CropRect,
    /// The crop is real and narrower than the frame. False covers "no meta",
    /// "invalid meta" and "meta covering everything" alike — none of which is a
    /// reason to crop, and none of which may be guessed apart.
    pub has_crop: bool,
    /// Set for a dmabuf frame queued for GPU import (issue #507): `pixels` is
    /// empty and the content is on the GPU, described here for a VAAPI import
    /// instead. The owned fds close when the frame is dropped or superseded.
    pub dmabuf: Option<DmabufDesc>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            pixels: Vec::new(),
            stride: 0,
            width: 0,
            height: 0,
            video_format: 0,
            arrived: std::time::Instant::now(),
            crop: CropRect::default(),
            has_crop: false,
            dmabuf: None,
        }
    }
}

/// A tiled dmabuf handed up for GPU import. Holds the PipeWire buffer OUT of the
/// queue (via `buffer_handle`) so the plane fds AND their content stay valid until
/// the import copies the surface — dup'ing the fds alone would preserve the object
/// but not a content snapshot, letting the compositor overwrite a re-queued buffer
/// (CodeRabbit / issue #507). On drop the handle is pushed to `requeue`, which the
/// main loop drains and hands back to the shim's locked re-queue.
pub struct DmabufDesc {
    pub width: i32,
    pub height: i32,
    pub drm_fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<DmabufPlane>,
    buffer_handle: BufferHandle,
    requeue: std::sync::Arc<std::sync::Mutex<Vec<BufferHandle>>>,
}

impl std::fmt::Debug for DmabufDesc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DmabufDesc")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("drm_fourcc", &self.drm_fourcc)
            .field("modifier", &self.modifier)
            .field("planes", &self.planes)
            .finish_non_exhaustive()
    }
}

impl Drop for DmabufDesc {
    fn drop(&mut self) {
        // Return the held PipeWire buffer once the import that read it is done
        // (which is why this runs at drop, after `Capture::stage`). Pushed to the
        // queue rather than re-queued here because re-queue must run on the main
        // loop, not the PipeWire thread that supersedes a frame — see
        // FrameMailbox and osc_pw_requeue_buffer.
        if !self.buffer_handle.ptr.is_null() {
            if let Ok(mut queue) = self.requeue.lock() {
                queue.push(self.buffer_handle);
            }
        }
    }
}

impl DmabufDesc {
    /// Reads the whole buffer back to tightly packed R,G,B,A bytes through EGL,
    /// or `None` where EGL cannot import it. Costs a GPU round trip: only for
    /// the one frame a window's shadow crop is measured on (issue #1665).
    pub fn read_back(&self) -> Option<Vec<u8>> {
        // SAFETY: no arguments; opens the process-wide EGL display once.
        if unsafe { osc_egl_import_available() } == 0 {
            return None;
        }
        let fds: Vec<i32> = self.planes.iter().map(|p| p.fd.as_raw_fd()).collect();
        let offsets: Vec<i32> = self.planes.iter().map(|p| p.offset).collect();
        let strides: Vec<i32> = self.planes.iter().map(|p| p.stride).collect();
        let mut pixels = vec![0u8; self.width.max(0) as usize * self.height.max(0) as usize * 4];
        let mut err = [0 as c_char; ERR_LEN];
        // SAFETY: the plane fds are owned by `self` and live for the call; the
        // three arrays hold `planes.len()` entries and `pixels` width*height*4
        // bytes, which is what osc_egl_readback writes.
        let ok = unsafe {
            osc_egl_readback(
                self.width,
                self.height,
                self.drm_fourcc,
                self.modifier,
                fds.len() as i32,
                fds.as_ptr(),
                offsets.as_ptr(),
                strides.as_ptr(),
                pixels.as_mut_ptr(),
                err.as_mut_ptr(),
                ERR_LEN,
            )
        };
        (ok != 0).then_some(pixels)
    }
}

/// One dmabuf plane: an OWNED (dup'd) fd plus its layout. The dup is taken when the
/// frame is claimed and closed when the owning `DmabufDesc` drops. Owning it — not
/// borrowing the PipeWire buffer's fd — is what keeps the plane valid if a
/// renegotiation destroys the buffer set (which closes the original fds and reuses
/// the numbers) while this plane is still queued for import.
#[derive(Debug)]
pub struct DmabufPlane {
    pub fd: OwnedFd,
    pub offset: i32,
    pub stride: i32,
}

/// A rectangle inside a captured frame, in stream pixels.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// A one-slot mailbox between the PipeWire thread and the encoder.
///
/// NEWEST WINS. When the encoder falls behind, an unconsumed frame is
/// overwritten rather than queued. A queue would be the wrong shape twice over:
/// it would grow without bound at 8 MB per 1080p frame, and every frame it held
/// would add latency to a recording that is supposed to track the screen. A
/// dropped frame costs one duplicated frame in the output; a queued one costs
/// memory and drift forever.
///
/// The buffer of an overwritten or consumed frame is recycled, so after the
/// first few frames this allocates nothing.
#[derive(Debug, Default)]
pub struct FrameMailbox {
    inner: std::sync::Mutex<Mailbox>,
    dropped: std::sync::atomic::AtomicU64,
    /// PipeWire buffers held for a dmabuf import, to be re-queued once their
    /// `DmabufDesc` drops (import done, or frame superseded). Drained by the main
    /// loop, which re-queues each through the shim's locked path. Shared into each
    /// `DmabufDesc` so its Drop can push here from either thread.
    requeue: std::sync::Arc<std::sync::Mutex<Vec<BufferHandle>>>,
}

#[derive(Debug, Default)]
struct Mailbox {
    pending: Option<Frame>,
    /// Returned by the consumer, reused by the next copy.
    spare: Option<Vec<u8>>,
}

/// Scalar fallback copy for CPUs without SSE4.1 and non-x86_64 architectures.
fn copy_from_mapping_scalar(dest: &mut Vec<u8>, source: &[u8]) {
    dest.extend_from_slice(source);
}

/// Appends `source` to `dest`, reading it with streaming loads where the CPU
/// has them.
///
/// `source` is often a CPU mapping of a LINEAR dmabuf, which the driver maps
/// write-combined: writes are fast, ordinary reads are uncached and crawl.
/// Measured on an Intel Arc B390 (xdg-desktop-portal-hyprland hands out exactly
/// these buffers), a 3840x2160 frame took ~100 ms through `extend_from_slice`
/// (0.33 GB/s) and ~3.3 ms through MOVNTDQA (10 GB/s). This copy runs on the
/// PipeWire thread, so at 100 ms the compositor ran out of buffers, rebuilt the
/// stream several times a second and the recording stuttered at 15-35 fps.
///
/// On ordinary write-back memory (shm, memfd) a streaming load is a plain load,
/// so the same path serves every buffer type.
fn copy_from_mapping(dest: &mut Vec<u8>, source: &[u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        dest.reserve(source.len());
        let start = dest.len();
        // SAFETY: `reserve` made room for `source.len()` bytes past `start`, the
        // copy initialises all of them, and the two regions cannot overlap
        // (`dest` is our own heap allocation, `source` the compositor's mapping).
        unsafe {
            stream_copy_sse41(dest.as_mut_ptr().add(start), source);
            dest.set_len(start + source.len());
        }
        return;
    }
    copy_from_mapping_scalar(dest, source);
}

/// MOVNTDQA needs a 16-byte-aligned source, so the head up to the first
/// boundary and the tail past the last 64-byte block go through a plain copy.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn stream_copy_sse41(dest: *mut u8, source: &[u8]) {
    use std::arch::x86_64::{__m128i, _mm_storeu_si128, _mm_stream_load_si128};

    let len = source.len();
    let base = source.as_ptr();
    let head = base.align_offset(16).min(len);
    std::ptr::copy_nonoverlapping(base, dest, head);
    let mut offset = head;
    while offset + 64 <= len {
        let from = base.add(offset) as *const __m128i;
        let a = _mm_stream_load_si128(from);
        let b = _mm_stream_load_si128(from.add(1));
        let c = _mm_stream_load_si128(from.add(2));
        let d = _mm_stream_load_si128(from.add(3));
        let to = dest.add(offset) as *mut __m128i;
        _mm_storeu_si128(to, a);
        _mm_storeu_si128(to.add(1), b);
        _mm_storeu_si128(to.add(2), c);
        _mm_storeu_si128(to.add(3), d);
        offset += 64;
    }
    std::ptr::copy_nonoverlapping(base.add(offset), dest.add(offset), len - offset);
}

impl FrameMailbox {
    /// Copies `pixels` into the slot, replacing whatever was there.
    ///
    /// Runs on the PipeWire thread and must stay short: the buffer it reads from
    /// is re-queued to the compositor the moment the callback returns.
    fn put(&self, source: &[u8], meta: &RawFrame) {
        use std::sync::atomic::Ordering;

        let Ok(mut inner) = self.inner.lock() else {
            // A poisoned lock means a previous holder panicked. Dropping the
            // frame is the only safe option, and it is already counted below.
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };

        // Recycle, in order of preference: the buffer of the frame we are about
        // to discard, then the one the consumer handed back, then a new one.
        let mut pixels = match inner.pending.take() {
            Some(stale) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                stale.pixels
            }
            None => inner.spare.take().unwrap_or_default(),
        };
        pixels.clear();
        copy_from_mapping(&mut pixels, source);

        inner.pending = Some(Frame {
            pixels,
            stride: meta.stride as usize,
            width: meta.width,
            height: meta.height,
            video_format: meta.video_format,
            arrived: std::time::Instant::now(),
            crop: CropRect {
                x: meta.crop_x,
                y: meta.crop_y,
                width: meta.crop_width,
                height: meta.crop_height,
            },
            has_crop: meta.has_crop != 0,
            dmabuf: None,
        });
    }

    /// Stores a dmabuf frame — the descriptor only, no pixel copy. Same
    /// newest-wins discipline as [`Self::put`]; a superseded frame's owned fds
    /// close when its `Frame` drops here.
    fn put_dmabuf(&self, desc: DmabufDesc, meta: &RawFrame) {
        use std::sync::atomic::Ordering;

        let Ok(mut inner) = self.inner.lock() else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let pixels = match inner.pending.take() {
            Some(stale) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                stale.pixels
            }
            None => inner.spare.take().unwrap_or_default(),
        };
        inner.pending = Some(Frame {
            pixels,
            stride: meta.stride as usize,
            width: meta.width,
            height: meta.height,
            video_format: meta.video_format,
            arrived: std::time::Instant::now(),
            crop: CropRect {
                x: meta.crop_x,
                y: meta.crop_y,
                width: meta.crop_width,
                height: meta.crop_height,
            },
            has_crop: meta.has_crop != 0,
            dmabuf: Some(desc),
        });
    }

    /// Takes the pending frame, if any. Returns `None` when the consumer was
    /// woken by a notification whose frame has already been superseded.
    pub fn take(&self) -> Option<Frame> {
        self.inner.lock().ok()?.pending.take()
    }

    /// Hands a consumed frame's allocation back for reuse.
    pub fn recycle(&self, mut pixels: Vec<u8>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        pixels.clear();
        inner.spare = Some(pixels);
    }

    /// A clone of the held-buffer re-queue queue, for a `DmabufDesc` to push its
    /// PipeWire buffer to when it drops.
    fn requeue_queue(&self) -> std::sync::Arc<std::sync::Mutex<Vec<BufferHandle>>> {
        self.requeue.clone()
    }

    /// Takes the PipeWire buffers whose dmabuf imports have completed (or were
    /// superseded), for the main loop to re-queue through the shim.
    pub fn drain_requeue(&self) -> Vec<BufferHandle> {
        match self.requeue.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => Vec::new(),
        }
    }

    /// Frames overwritten before the encoder could take them.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// How much silence the ring will stand in for before it stops trying.
///
/// This bounds the allocation after a long stall; drop accounting remains exact.
const MAX_SILENCE_SECONDS: usize = 30;

/// Interleaved samples waiting to be encoded.
///
/// UNLIKE THE VIDEO MAILBOX, THIS IS A QUEUE. A dropped video frame costs one
/// duplicated picture that nobody notices; a dropped audio buffer is an audible
/// click. So samples accumulate rather than being replaced, and the cap exists
/// only as a backstop against a consumer that has stopped consuming entirely —
/// 48 kHz stereo f32 is 384 KB/s, so two seconds is under a megabyte.
///
/// Overflow drops the OLDEST samples and OWES THE SAME NUMBER BACK AS SILENCE.
/// Dropping the oldest is the easy half: if the encoder is that far behind, the
/// recent audio is the part still worth keeping, and refusing new samples
/// instead would freeze the track at the moment of the stall.
///
/// The silence is the half that matters, because a drop here leaves no hole.
/// The encoder's presentation time is a running count of the samples handed to
/// it (`AudioEncoder::next_pts`, encoder.rs), so removing samples does not shift
/// the ones after them late — it pulls them EARLY, by the dropped duration, for
/// the rest of the take. Every later sound would then sit before the picture it
/// belongs to, permanently and by an amount nothing records. Standing in
/// silence of exactly the dropped length keeps that count right, so an overflow
/// costs a gap where it happened and nothing after it. The debt is a counter
/// until someone drains, which is also the only thing that can stop it growing —
/// and it stops being exact at [`MAX_SILENCE_SECONDS`], which is where a bounded
/// allocation starts to matter more than sync nobody can still use.
#[derive(Debug)]
pub struct AudioRing {
    inner: std::sync::Mutex<RingInner>,
    capacity: usize,
    /// Ceiling on `RingInner::silence_owed`. See [`MAX_SILENCE_SECONDS`].
    max_silence_owed: usize,
    dropped: std::sync::atomic::AtomicU64,
}

/// Everything the ring's correctness rests on, under one lock: the queue, the
/// silence owed in front of it, and whether samples are being taken at all.
///
/// `accepting` LIVES HERE rather than in an atomic beside the mutex, and that is
/// not a matter of taste. Read before the lock, a producer could pass the check,
/// wait for a whole `pause` to run, and only then append — putting audio from
/// the far side of a pause into the take, where a pause-then-stop would flush it
/// into the file. Under the lock, "pause has returned" and "no further sample
/// can enter" are the same instant.
#[derive(Debug)]
struct RingInner {
    queue: std::collections::VecDeque<f32>,
    /// Samples dropped on overflow and not yet stood in for.
    silence_owed: usize,
    accepting: bool,
}

impl AudioRing {
    pub fn new(seconds: usize, sample_rate: usize, channels: usize) -> Self {
        Self {
            inner: std::sync::Mutex::new(RingInner {
                queue: std::collections::VecDeque::new(),
                silence_owed: 0,
                accepting: true,
            }),
            capacity: seconds * sample_rate * channels,
            max_silence_owed: MAX_SILENCE_SECONDS * sample_rate * channels,
            dropped: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn push(&self, samples: &[f32]) {
        use std::sync::atomic::Ordering;

        let Ok(mut inner) = self.inner.lock() else {
            self.dropped.fetch_add(samples.len() as u64, Ordering::Relaxed);
            return;
        };
        // Paused: refused at the door rather than queued and discarded later.
        // See `pause` for why the discard had to go.
        if !inner.accepting {
            return;
        }
        inner.queue.extend(samples.iter().copied());
        if inner.queue.len() > self.capacity {
            let excess = inner.queue.len() - self.capacity;
            inner.queue.drain(..excess);
            // Capped, so one drain can never be asked for more than the ring's
            // own capacity plus this. The tally below is NOT capped: what the
            // warning reports is the loss, not the part of it that was paid for.
            inner.silence_owed = (inner.silence_owed + excess).min(self.max_silence_owed);
            self.dropped.fetch_add(excess as u64, Ordering::Relaxed);
        }
    }

    /// Moves everything queued into `out`, appending — behind any silence the
    /// ring owes for samples it had to drop.
    pub fn drain_into(&self, out: &mut Vec<f32>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        let owed = std::mem::take(&mut inner.silence_owed);
        out.reserve(owed + inner.queue.len());
        out.resize(out.len() + owed, 0.0);
        out.extend(inner.queue.drain(..));
    }

    /// Discards everything queued, and forgets any overflow so far.
    ///
    /// Called when the video epoch is set: audio captured before the first frame
    /// belongs to no part of the recording, and keeping it would offset the
    /// whole track.
    ///
    /// Resetting `dropped` is the point, not an afterthought. The stream is
    /// opened before the portal picker is raised, so it records for however long
    /// the user takes to click — easily past the ring's two-second cap. Counting
    /// that overflow would report "the encoder could not keep up" on every
    /// single recording, for audio that was always going to be thrown away. The
    /// reset happens under the lock with the rest: outside it, a producer could
    /// slip an overflow between the queue being emptied and the tally being
    /// forgiven, and have a real loss forgiven along with the pre-roll.
    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.queue.clear();
            inner.silence_owed = 0;
            self.dropped.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Stops taking samples. WHAT IS ALREADY QUEUED STAYS.
    ///
    /// Audio arriving while the recording is paused belongs to no part of it —
    /// the video timeline does not advance across a pause, so keeping it would
    /// push every later sample out of sync by the pause's length. Refusing it at
    /// the door is what makes a discard at resume unnecessary, and the discard
    /// is what did the damage. It threw away three things at once, all of them
    /// from BEFORE the pause and all of them part of the take:
    ///
    ///   * the overflow tally, so a real mid-take drop never reached the
    ///     `audio-dropped` warning (main.rs) — the only place a user is ever
    ///     told a recording lost audio;
    ///   * the silence owed for that drop, so the gap went unfilled and every
    ///     later sample moved early anyway, which is the desync this ring
    ///     exists to prevent;
    ///   * and the queued samples themselves, up to a drain's worth of real
    ///     recorded sound.
    ///
    /// With nothing able to enter while paused, what the ring holds at resume is
    /// exactly what it held at pause, and the first drain after resume places it
    /// where it belongs: the pause is spliced out of the video timeline too, so
    /// the two sides join with no gap on either.
    pub fn pause(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.accepting = false;
        }
    }

    /// Takes samples again, from now.
    pub fn resume(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.accepting = true;
        }
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Feeds samples as the PipeWire callback would. Test-only: in the shipped
    /// binary the only writer is `on_audio_samples`.
    #[cfg(test)]
    pub fn push_for_test(&self, samples: &[f32]) {
        self.push(samples);
    }
}

#[repr(C)]
struct RawAudioCallbacks {
    user: *mut c_void,
    on_samples: extern "C" fn(*mut c_void, *const f32, u32),
    on_state: extern "C" fn(*mut c_void, *const c_char, *const c_char),
}

#[repr(C)]
struct RawAudioSession {
    _private: [u8; 0],
}

extern "C" {
    fn osc_pw_audio_start(
        target_object: *const c_char,
        capture_sink: i32,
        rate: u32,
        channels: u32,
        callbacks: *const RawAudioCallbacks,
        err: *mut c_char,
        err_len: usize,
    ) -> *mut RawAudioSession;
    fn osc_pw_audio_stop(session: *mut RawAudioSession);
    fn osc_pw_list_audio_sources(
        out: *mut c_char,
        out_len: usize,
        err: *mut c_char,
        err_len: usize,
    ) -> i32;
}

/// One capture node in the PipeWire graph.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSourceInfo {
    /// `node.name` — the only thing PW_KEY_TARGET_OBJECT accepts.
    pub name: String,
    /// `node.description` — the human string, and the one Chromium surfaces as
    /// a device label on a PipeWire system. This is what makes matching the
    /// app's microphone picker to a graph node possible at all.
    pub description: String,
}

/// Lists the graph's audio capture nodes.
///
/// Synchronous and self-contained: it opens its own connection, runs a main loop
/// until the registry has replayed every global, and tears down. Called once per
/// recording, before the streams start.
pub fn list_audio_sources() -> Result<Vec<AudioSourceInfo>, String> {
    // 16 KiB holds ~200 nodes; a graph that large is already pathological, and
    // the C side stops at a record boundary rather than truncating one.
    let mut buffer = vec![0 as c_char; 16 * 1024];
    let mut err = [0 as c_char; ERR_LEN];
    // SAFETY: both buffers are live and correctly sized for the duration.
    let result = unsafe {
        osc_pw_list_audio_sources(buffer.as_mut_ptr(), buffer.len(), err.as_mut_ptr(), ERR_LEN)
    };
    if result != 0 {
        return Err(take_error(&err));
    }
    // SAFETY: the C side always NUL-terminates within the buffer it was given.
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned();
    Ok(text
        .split('\u{1e}')
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let (name, description) = record.split_once('\u{1f}')?;
            Some(AudioSourceInfo {
                name: name.to_owned(),
                description: description.to_owned(),
            })
        })
        .collect())
}

/// What an audio stream reports besides samples.
pub type AudioStateSink = Box<dyn Fn(String, Option<String>) + Send>;

struct AudioCallbackState {
    ring: std::sync::Arc<AudioRing>,
    on_state: AudioStateSink,
}

/// One running audio capture stream. Dropping it joins its PipeWire thread.
pub struct AudioSession {
    raw: *mut RawAudioSession,
    _state: Box<AudioCallbackState>,
}

impl AudioSession {
    /// `target` names a specific PipeWire node, or `None` for the session
    /// default. `capture_sink` selects a sink's monitor (the system mix) rather
    /// than a source (a microphone).
    pub fn start(
        target: Option<&str>,
        capture_sink: bool,
        rate: u32,
        channels: u32,
        ring: std::sync::Arc<AudioRing>,
        on_state: AudioStateSink,
    ) -> Result<Self, String> {
        let target_c = match target.filter(|name| !name.is_empty()) {
            Some(name) => Some(
                std::ffi::CString::new(name)
                    .map_err(|_| "the audio target name contains a NUL byte".to_owned())?,
            ),
            None => None,
        };
        let state = Box::new(AudioCallbackState { ring, on_state });
        let callbacks = RawAudioCallbacks {
            user: &*state as *const AudioCallbackState as *mut c_void,
            on_samples: on_audio_samples,
            on_state: on_audio_state,
        };

        let mut err = [0 as c_char; ERR_LEN];
        // SAFETY: `callbacks`, `target_c` and `err` all outlive the call, and
        // `state` outlives the returned session, which keeps `user` valid for
        // every callback.
        let raw = unsafe {
            osc_pw_audio_start(
                target_c.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
                i32::from(capture_sink),
                rate,
                channels,
                &callbacks,
                err.as_mut_ptr(),
                ERR_LEN,
            )
        };
        if raw.is_null() {
            return Err(take_error(&err));
        }
        Ok(Self { raw, _state: state })
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        // SAFETY: `raw` came from osc_pw_audio_start and is stopped exactly once.
        unsafe { osc_pw_audio_stop(self.raw) };
    }
}

fn with_audio_state<F>(user: *mut c_void, body: F)
where
    F: FnOnce(&AudioCallbackState),
{
    if user.is_null() {
        return;
    }
    // SAFETY: `user` points at state owned by a live AudioSession;
    // osc_pw_audio_stop joins the loop thread before the box is dropped.
    let state = unsafe { &*(user as *const AudioCallbackState) };
    let _ = catch_unwind(AssertUnwindSafe(|| body(state)));
}

extern "C" fn on_audio_samples(user: *mut c_void, samples: *const f32, count: u32) {
    with_audio_state(user, |state| {
        if samples.is_null() || count == 0 {
            return;
        }
        // SAFETY: the shim clamped `count` against the buffer's mapped size
        // before the call, and the mapping outlives it.
        let slice = unsafe { std::slice::from_raw_parts(samples, count as usize) };
        state.ring.push(slice);
    });
}

extern "C" fn on_audio_state(user: *mut c_void, state_name: *const c_char, error: *const c_char) {
    with_audio_state(user, |state| {
        let name = if state_name.is_null() {
            String::new()
        } else {
            // SAFETY: libpipewire's pw_stream_state_as_string returns a static
            // NUL-terminated string.
            unsafe { CStr::from_ptr(state_name) }.to_string_lossy().into_owned()
        };
        let error = if error.is_null() {
            None
        } else {
            // SAFETY: non-NULL implies a NUL-terminated string that outlives the call.
            Some(unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned())
        };
        (state.on_state)(name, error);
    });
}

const ERR_LEN: usize = 256;

fn take_error(buffer: &[c_char; ERR_LEN]) -> String {
    // SAFETY: the shim always NUL-terminates within ERR_LEN, and the buffer is
    // zero-initialised, so a missing write still yields an empty C string.
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
    text.to_string_lossy().into_owned()
}

/// dlopen libpipewire and resolve its symbols. Idempotent.
pub fn load() -> Result<(), String> {
    let mut err = [0 as c_char; ERR_LEN];
    // SAFETY: `err` is a live, correctly sized buffer for the duration of the call.
    let result = unsafe { osc_pw_load(err.as_mut_ptr(), ERR_LEN) };
    if result != 0 {
        return Err(take_error(&err));
    }
    Ok(())
}

/// Runtime libpipewire version, or `None` before a successful [`load`].
pub fn library_version() -> Option<String> {
    // SAFETY: returns a static string owned by libpipewire, or NULL.
    let raw = unsafe { osc_pw_library_version() };
    if raw.is_null() {
        return None;
    }
    // SAFETY: non-NULL implies a NUL-terminated string from pw_get_library_version.
    Some(unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned())
}

/// Would our SPA_META_Cursor declaration survive negotiation against a producer
/// declaring a fixed `width` x `height` cursor plane?
#[cfg(test)]
pub fn cursor_meta_accepts_producer_size(width: u32, height: u32) -> i32 {
    // SAFETY: no arguments to validate; the shim builds and frees its own PODs.
    unsafe { osc_pw_cursor_meta_accepts_producer_size(width, height) }
}

/// DRM format modifiers, as spelled in `pw_shim.c`.
#[cfg(test)]
pub const DRM_FORMAT_MOD_LINEAR: i64 = 0;
#[cfg(test)]
pub const DRM_FORMAT_MOD_INVALID: i64 = 0x00ff_ffff_ffff_ffff;

/// Would our EnumFormat survive negotiation against a DMA-BUF-only producer
/// declaring `producer_modifier` as MANDATORY? `with_modifier` selects which of
/// our two objects to test: `false` for the shared-memory one, `true` for the
/// DMA-BUF fallback.
#[cfg(test)]
pub fn enum_format_accepts_dmabuf_producer(with_modifier: bool, producer_modifier: i64) -> i32 {
    // SAFETY: no arguments to validate; the shim builds and frees its own PODs.
    unsafe { osc_pw_enum_format_accepts_dmabuf_producer(i32::from(with_modifier), producer_modifier) }
}

/// The inputs `osc_resolve_frame_bounds` weighs, as named fields.
///
/// The C entry point takes nine bare integers, four of which are plausible
/// neighbours (`maxsize`/`mapped_len`, `chunk_offset`/`chunk_size`) that a
/// transposition would not disturb. Building from a healthy baseline and
/// changing one field means each test says which input it is about.
#[cfg(test)]
#[derive(Clone, Copy)]
struct Bounds {
    data_type: u32,
    maxsize: u32,
    mapped_len: usize,
    chunk_offset: u32,
    chunk_size: u32,
    chunk_flags: i32,
    stride: i32,
    width: i32,
    height: i32,
}

#[cfg(test)]
impl Bounds {
    /// A healthy 1920x1080 BGRx frame in the 8 MiB allocation a GPU hands back
    /// for it — the shape a working DMA-BUF session delivers, with an honest
    /// `chunk_size`.
    fn dmabuf_1080p() -> Self {
        let stride = 1920 * 4;
        Self {
            data_type: constants().data_dma_buf,
            maxsize: 0,
            mapped_len: 8 * 1024 * 1024,
            chunk_offset: 0,
            chunk_size: stride * 1080,
            chunk_flags: 0,
            stride: stride as i32,
            width: 1920,
            height: 1080,
        }
    }

    /// The same frame over shared memory, where `maxsize` really is the mapping
    /// length because pw_stream mapped it.
    fn memfd_1080p() -> Self {
        let stride = 1920u32 * 4;
        Self {
            data_type: constants().data_mem_fd,
            maxsize: stride * 1080,
            mapped_len: (stride * 1080) as usize,
            ..Self::dmabuf_1080p()
        }
    }

    /// Which bound rejects this frame, or `"none"` when it is accepted.
    fn reason(self) -> String {
        // SAFETY: the C helper performs arithmetic only and returns a pointer to
        // one of its own string literals, which outlives this call.
        let raw = unsafe {
            osc_pw_frame_bounds_reason(
                self.data_type,
                self.maxsize,
                self.mapped_len,
                self.chunk_offset,
                self.chunk_size,
                self.chunk_flags,
                self.stride,
                self.width,
                self.height,
            )
        };
        assert!(!raw.is_null(), "the shim always names a reason");
        unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
    }

    fn is_accepted(self) -> bool {
        self.reason() == "none"
    }
}

#[cfg(test)]
fn dmabuf_mapped_len(allocation_len: usize, mapoffset: u32) -> Option<usize> {
    let mut mapped_len = 0;
    // SAFETY: `mapped_len` is a live `usize` destination. The helper only
    // performs checked arithmetic and writes through this pointer on success.
    let valid = unsafe { osc_pw_dmabuf_mapped_len(allocation_len, mapoffset, &mut mapped_len) };
    (valid != 0).then_some(mapped_len)
}

/// SPA enum values as compiled from the vendored headers.
pub fn constants() -> Constants {
    let mut out = Constants::default();
    // SAFETY: `out` is a live, correctly typed destination.
    unsafe { osc_pw_constants(&mut out) };
    out
}

/// What the C side carries as its opaque `user` pointer.
struct CallbackState {
    sink: Sink,
    /// `None` in cursor-only mode, in which case the C side is not asked for
    /// frames either and `on_frame` can never fire.
    frames: Option<std::sync::Arc<FrameMailbox>>,
}

/// A running PipeWire stream. Dropping it stops and joins the PipeWire thread.
pub struct Session {
    raw: *mut RawSession,
    // Kept alive for exactly as long as `raw`: the C side holds a pointer to it
    // and hands it back to every callback. Dropped after osc_pw_stop has joined
    // the loop thread, so no callback can be in flight at that point.
    _state: Box<CallbackState>,
}

impl Session {
    /// Consumes `fd` — libpipewire closes it, on the success and failure paths alike.
    ///
    /// `frames` decides the mode. `Some` maps the buffers and copies each frame
    /// into the mailbox, announcing it with [`StreamEvent::FrameReady`]; `None`
    /// never maps a pixel, which is what keeps a cursor-only session cheap.
    pub fn start(
        fd: OwnedFd,
        node_id: u32,
        sink: Sink,
        frames: Option<std::sync::Arc<FrameMailbox>>,
        // Offer dmabuf before shm for a whole-monitor GPU import (issue #507).
        // Only honoured for a video session; ignored for cursor-only.
        prefer_dmabuf: bool,
        // Offer the shm format alone: the retry after a failed buffer
        // allocation (issue #1445). Overrides `prefer_dmabuf`.
        shared_memory_only: bool,
        // Ask for an alpha format first: a window stream, whose transparent
        // shadow is cropped off by alpha (issue #1665).
        want_alpha: bool,
    ) -> Result<Self, String> {
        let want_video = i32::from(frames.is_some());
        let prefer_dmabuf = i32::from(want_video != 0 && prefer_dmabuf);
        let state = Box::new(CallbackState { sink, frames });
        let user = &*state as *const CallbackState as *mut c_void;
        let callbacks = RawCallbacks {
            user,
            on_format,
            on_cursor,
            on_frame,
            on_buffer_info,
            on_capture_issue,
            on_state,
        };

        let mut err = [0 as c_char; ERR_LEN];
        // SAFETY: `callbacks` and `err` outlive the call; `state` outlives the
        // returned session, which is what keeps `user` valid for the callbacks.
        let raw = unsafe {
            osc_pw_start(
                fd.into_raw_fd(),
                node_id,
                want_video,
                prefer_dmabuf,
                i32::from(shared_memory_only),
                i32::from(want_alpha),
                &callbacks,
                err.as_mut_ptr(),
                ERR_LEN,
            )
        };
        if raw.is_null() {
            return Err(take_error(&err));
        }

        Ok(Self { raw, _state: state })
    }

    /// Re-queues a PipeWire buffer a dmabuf frame took ownership of, once its
    /// import has copied the pixels. Call from the main loop (NOT the PipeWire
    /// thread) — the shim takes the thread-loop lock. Drain the mailbox's
    /// `drain_requeue` for the handles.
    pub fn requeue(&self, handle: BufferHandle) {
        // SAFETY: `raw` is a live session for the lifetime of `self`; the handle
        // is an opaque pw_buffer token the shim validates and only re-queues.
        unsafe { osc_pw_requeue_buffer(self.raw, handle.ptr, handle.generation) };
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: `raw` came from osc_pw_start and is stopped exactly once.
        unsafe { osc_pw_stop(self.raw) };
    }
}

/// Recovers the sink the C side is carrying and runs `body` with it.
///
/// `catch_unwind` is not defensive programming here: unwinding across an
/// `extern "C"` boundary is undefined behaviour, and these functions run on
/// PipeWire's thread where a panic would otherwise abort mid-callback.
fn with_state<F>(user: *mut c_void, body: F)
where
    F: FnOnce(&CallbackState),
{
    if user.is_null() {
        return;
    }
    // SAFETY: `user` is the pointer we handed to osc_pw_start, pointing at state
    // owned by the live Session. Callbacks cannot outlive it: osc_pw_stop joins
    // the loop thread before the Session drops the box.
    let state = unsafe { &*(user as *const CallbackState) };
    let _ = catch_unwind(AssertUnwindSafe(|| body(state)));
}

fn with_sink<F>(user: *mut c_void, body: F)
where
    F: FnOnce(&Sink),
{
    with_state(user, |state| body(&state.sink));
}

extern "C" fn on_format(user: *mut c_void, format: *const RawFormat) {
    with_sink(user, |sink| {
        if format.is_null() {
            return;
        }
        // SAFETY: non-NULL for the duration of the callback, by contract.
        let format = unsafe { &*format };
        sink(StreamEvent::Format(*format));
    });
}

/// Returns 1 when we TAKE OWNERSHIP of the PipeWire buffer — a tiled dmabuf held
/// out of the queue until the main loop imports it — so the shim must not re-queue
/// it. 0 otherwise (the CPU path, or any frame we decline), which re-queues as
/// before.
extern "C" fn on_frame(user: *mut c_void, frame: *const RawFrame) -> i32 {
    if user.is_null() || frame.is_null() {
        return 0;
    }
    // SAFETY: `user` is the CallbackState pointer given to osc_pw_start, valid for
    // the session's lifetime; `frame` is valid for the callback's duration.
    let state = unsafe { &*(user as *const CallbackState) };
    // Same guard `with_state` gives every other callback, which this one cannot use
    // because it returns a value: a panic (an allocation failure in
    // `Vec::with_capacity`, a capacity overflow in `put`) must not unwind across the
    // `extern "C"` boundary and abort the helper. Decline the frame on panic (0) so
    // the shim re-queues it rather than leaking the buffer.
    catch_unwind(AssertUnwindSafe(|| on_frame_inner(state, frame))).unwrap_or(0)
}

/// The body of [`on_frame`], split out so the callback can wrap it in
/// `catch_unwind`. `frame` is non-null (checked by the caller) and valid for the
/// callback's duration.
fn on_frame_inner(state: &CallbackState, frame: *const RawFrame) -> i32 {
    let Some(mailbox) = state.frames.as_ref() else {
        return 0;
    };
    // SAFETY: non-null (checked in `on_frame`) and valid for the callback duration.
    let frame = unsafe { &*frame };

    // Tiled dmabuf: no pixels to copy. Take the PipeWire buffer (hold it out of
    // the queue) so the plane fds AND their content stay valid until the main-loop
    // import copies the surface; the buffer is re-queued when the DmabufDesc drops.
    if frame.is_dmabuf != 0 {
        // Decline a buffer the C side could not register (its live-buffer table was
        // full — two overlapping sets across a renegotiation). Its generation is 0,
        // which `osc_pw_requeue_buffer` refuses to re-queue, so holding it would
        // leak it out of the pool for good. Returning 0 lets the shim re-queue it
        // now; the frame is dropped instead (the previous one is held forward).
        if frame.buffer_generation == 0 {
            return 0;
        }
        let n = frame.n_planes.clamp(0, 4) as usize;
        if n == 0 {
            return 0;
        }
        let mut planes = Vec::with_capacity(n);
        for i in 0..n {
            let fd = frame.plane_fd[i];
            if fd < 0 {
                return 0;
            }
            // Dup the plane fd so the descriptor owns a handle independent of the
            // PipeWire buffer's lifetime: if a renegotiation destroys the buffer set
            // while this desc is still queued for import, the original fds are closed
            // and their numbers reused, and a borrowed fd would then import an
            // unrelated buffer. The dup keeps the dmabuf alive until the OwnedFd drops
            // with the desc, after `Capture::stage`; VAAPI dups again during surface
            // creation, so it costs nothing past import.
            // SAFETY: `fd` is valid for this callback; `try_clone_to_owned` dups it.
            let Ok(owned) = (unsafe { BorrowedFd::borrow_raw(fd) }).try_clone_to_owned() else {
                // fd exhaustion: decline. `planes` drops here, closing the dups taken
                // so far, and the shim re-queues the buffer.
                return 0;
            };
            planes.push(DmabufPlane {
                fd: owned,
                offset: frame.plane_offset[i],
                stride: frame.plane_stride[i],
            });
        }
        mailbox.put_dmabuf(
            DmabufDesc {
                width: frame.width,
                height: frame.height,
                drm_fourcc: frame.drm_fourcc,
                modifier: frame.modifier,
                planes,
                buffer_handle: BufferHandle {
                    ptr: frame.buffer_handle,
                    generation: frame.buffer_generation,
                },
                requeue: mailbox.requeue_queue(),
            },
            frame,
        );
        (state.sink)(StreamEvent::FrameReady);
        return 1;
    }

    if frame.data.is_null() || frame.stride <= 0 || frame.height <= 0 {
        return 0;
    }
    // Copy only the rows, not the whole mapping. `size` can include trailing
    // slack the compositor allocated, and re-checking the product here means
    // the slice below cannot outrun the region the C side validated.
    let Some(rows) = (frame.stride as usize).checked_mul(frame.height as usize) else {
        return 0;
    };
    if rows > frame.size {
        return 0;
    }
    // SAFETY: the shim clamped `size` against the mapping length before the
    // callback, `rows <= size` was just checked, and the mapping stays live
    // until this returns.
    let pixels = unsafe { std::slice::from_raw_parts(frame.data, rows) };
    mailbox.put(pixels, frame);
    (state.sink)(StreamEvent::FrameReady);
    0
}

extern "C" fn on_buffer_info(
    user: *mut c_void,
    data_type: u32,
    n_datas: u32,
    has_cursor_meta: i32,
    cursor_meta_size: u32,
    metas: *const c_char,
) {
    with_sink(user, |sink| {
        let metas = if metas.is_null() {
            String::new()
        } else {
            // SAFETY: the shim always passes a NUL-terminated stack buffer that
            // outlives the callback.
            unsafe { CStr::from_ptr(metas) }.to_string_lossy().into_owned()
        };
        sink(StreamEvent::BufferInfo {
            data_type,
            n_datas,
            has_cursor_meta: has_cursor_meta != 0,
            cursor_meta_size,
            metas,
        });
    });
}

extern "C" fn on_cursor(user: *mut c_void, cursor: *const RawCursor) {
    with_sink(user, |sink| {
        if cursor.is_null() {
            return;
        }
        // SAFETY: non-NULL for the duration of the callback, by contract.
        let cursor = unsafe { &*cursor };

        let bitmap = if cursor.has_bitmap != 0
            && !cursor.bitmap_data.is_null()
            && cursor.bitmap_len > 0
        {
            // SAFETY: the shim validated that `bitmap_len` bytes starting at
            // `bitmap_data` lie inside the metadata block before setting
            // has_bitmap; the region stays mapped until the callback returns.
            let pixels =
                unsafe { std::slice::from_raw_parts(cursor.bitmap_data, cursor.bitmap_len) };
            Some(CursorBitmap {
                format: cursor.bitmap_format,
                width: cursor.bitmap_width,
                height: cursor.bitmap_height,
                stride: cursor.bitmap_stride,
                pixels: pixels.to_vec(),
            })
        } else {
            None
        };

        sink(StreamEvent::Cursor(CursorEvent {
            x: cursor.x,
            y: cursor.y,
            hotspot_x: cursor.hotspot_x,
            hotspot_y: cursor.hotspot_y,
            id: cursor.id,
            bitmap,
        }));
    });
}

extern "C" fn on_capture_issue(user: *mut c_void, code: *const c_char, detail: *const c_char) {
    with_sink(user, |sink| {
        let owned = |raw: *const c_char| {
            if raw.is_null() {
                String::new()
            } else {
                // SAFETY: the shim passes NUL-terminated buffers that outlive the
                // callback.
                unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
            }
        };
        sink(StreamEvent::CaptureIssue {
            code: owned(code),
            detail: owned(detail),
        });
    });
}

extern "C" fn on_state(user: *mut c_void, state: *const c_char, error: *const c_char) {
    with_sink(user, |sink| {
        let to_string = |raw: *const c_char| {
            if raw.is_null() {
                None
            } else {
                // SAFETY: libpipewire hands us NUL-terminated static/owned strings.
                Some(unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned())
            }
        };
        sink(StreamEvent::State {
            state: to_string(state).unwrap_or_else(|| "unknown".to_owned()),
            error: to_string(error),
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Every head misalignment and tail length the streaming copy splits on must
    /// come out byte-identical to the scalar fallback, appended after whatever
    /// `dest` already held.
    #[test]
    fn copy_from_mapping_is_byte_exact_at_any_alignment_and_length() {
        let source: Vec<u8> = (0..1024u32).map(|i| (i * 7 + 3) as u8).collect();
        for skew in 0..16 {
            for len in [0, 1, 15, 16, 63, 64, 65, 127, 128, 200, 1000 - skew] {
                let slice = &source[skew..skew + len];
                let mut dest = vec![0xAA, 0xBB];
                let mut scalar_dest = vec![0xAA, 0xBB];
                copy_from_mapping(&mut dest, slice);
                copy_from_mapping_scalar(&mut scalar_dest, slice);
                assert_eq!(&dest[..2], &[0xAA, 0xBB], "skew {skew} len {len}");
                assert_eq!(&dest[2..], slice, "skew {skew} len {len}");
                assert_eq!(dest, scalar_dest, "SSE4.1 vs scalar mismatch at skew {skew} len {len}");
            }
        }
    }

    /// The bound that made Stage 1 produce nothing on the first real run.
    ///
    /// Compositors declare SPA_PARAM_META_size for the cursor as a FIXED
    /// SPA_POD_Int; PipeWire then intersects it with the consumer's declaration
    /// via `spa_pod_filter`. If the consumer's accepted range does not contain
    /// that constant, the ENTIRE ParamMeta object is filtered out and the
    /// buffers arrive with no cursor metadata — no error, no warning, a stream
    /// that negotiates and runs perfectly while reporting nothing.
    ///
    /// mutter 46.2 declares CURSOR_META_SIZE(384, 384) = 589872 bytes
    /// (src/backends/meta-screen-cast-stream-src.c). The original ceiling of
    /// 256x256 = 262192 bytes sat below it, so every buffer came back with
    /// hasCursorMeta=false against real GNOME.
    ///
    /// This runs the same `spa_pod_filter` the link uses, against the same POD
    /// `param_changed` sends, so it fails here instead of on someone's desktop.
    #[test]
    fn cursor_meta_range_contains_what_real_compositors_declare() {
        // mutter 46.2. The regression case: this returned 0 before the fix.
        assert_eq!(
            cursor_meta_accepts_producer_size(384, 384),
            1,
            "mutter 46.2 declares a fixed CURSOR_META_SIZE(384, 384); our range must contain it"
        );
        // Headroom for compositors with larger or smaller cursor planes.
        for (width, height) in [(1, 1), (64, 64), (256, 256), (512, 512), (1024, 1024)] {
            assert_eq!(
                cursor_meta_accepts_producer_size(width, height),
                1,
                "a producer declaring {width}x{height} must still intersect"
            );
        }
        // And the bound is a real bound, not an accident of the filter always
        // succeeding: something past the ceiling must still be rejected.
        assert_eq!(
            cursor_meta_accepts_producer_size(2048, 2048),
            0,
            "beyond the declared ceiling the intersection must genuinely be empty"
        );
    }

    /// Issue #287, reproduced without niri, a portal or a screen.
    ///
    /// A DMA-BUF-only compositor publishes its EnumFormat with
    /// `SPA_FORMAT_VIDEO_modifier` carrying `SPA_POD_PROP_FLAG_MANDATORY`.
    /// `spa_pod_filter` (spa/pod/filter.h:352) turns a mandatory producer
    /// property the consumer never mentions into `-EINVAL` for the WHOLE object,
    /// so every format is filtered out and the link dies reporting "no more
    /// input formats" — the exact string from the report, on Arch + niri, on
    /// both 1.8.0 and 1.9.0-rc.3.
    ///
    /// The fix is a second EnumFormat object that does declare a modifier, sent
    /// after the shared-memory one so compositors that can do shm are unaffected.
    /// Both halves are asserted here, because "the new object is accepted" alone
    /// would still hold if the old one had been silently made to match too —
    /// and that would mean GNOME had quietly moved to the DMA-BUF path.
    #[test]
    fn enum_format_survives_a_dmabuf_only_producer() {
        for modifier in [DRM_FORMAT_MOD_LINEAR, DRM_FORMAT_MOD_INVALID] {
            assert_eq!(
                enum_format_accepts_dmabuf_producer(false, modifier),
                0,
                "the shm object must still be rejected by a mandatory-modifier producer \
                 (modifier {modifier:#x}) — that rejection is why the second object exists"
            );
            assert_eq!(
                enum_format_accepts_dmabuf_producer(true, modifier),
                1,
                "the dmabuf object must intersect a producer declaring modifier {modifier:#x}"
            );
        }

        // The advertised modifier set is a real set, not a wildcard: a tiled or
        // compressed buffer cannot be read through a plain mmap, so it must fail
        // negotiation rather than be accepted and decoded into garbage.
        // 0x0300000000000001 = a vendor (NVIDIA — modifier vendor byte 0x03) modifier,
        // neither LINEAR nor INVALID.
        assert_eq!(
            enum_format_accepts_dmabuf_producer(true, 0x0300_0000_0000_0001),
            0,
            "a modifier we cannot mmap must not intersect — accepting it would ship \
             a scrambled recording instead of an error"
        );
    }

    /// The EGL import (issue #1503) describes the dmabuf to eglCreateImageKHR as an
    /// attribute list of Khronos constants. A wrong constant fails only on the
    /// GPU, which CI does not have, so the list is pinned here against the values
    /// in the registry's eglext.h.
    #[test]
    fn egl_dmabuf_attribs_describe_each_plane_and_its_modifier() {
        let call = |modifier: u64, n_planes: i32| {
            let fds = [10, 11, 12, 13];
            let offsets = [0, 100, 200, 300];
            let strides = [7680, 64, 64, 64];
            let mut out = [0i32; 64];
            // SAFETY: every array outlives the call and `out_len` is its length.
            let n = unsafe {
                osc_egl_dmabuf_attribs(
                    1920,
                    1080,
                    0x3432_5258,
                    modifier,
                    n_planes,
                    fds.as_ptr(),
                    offsets.as_ptr(),
                    strides.as_ptr(),
                    out.as_mut_ptr(),
                    out.len() as i32,
                )
            };
            out[..n as usize].to_vec()
        };

        let modifier = 0x0300_0000_0060_6014u64;
        assert_eq!(
            call(modifier, 2),
            vec![
                0x3057, 1920, 0x3056, 1080, 0x3271, 0x3432_5258, // size, fourcc
                0x3272, 10, 0x3273, 0, 0x3274, 7680, 0x3443, 0x0060_6014, 0x3444, 0x0300_0000,
                0x3275, 11, 0x3276, 100, 0x3277, 64, 0x3445, 0x0060_6014, 0x3446, 0x0300_0000,
                0x3038,
            ]
        );
        // Plane 3 lives in the _modifiers extension's range, not after plane 2.
        assert_eq!(&call(modifier, 4)[36..42], &[0x3440, 13, 0x3441, 300, 0x3442, 64]);
        // INVALID is an implicit layout: no modifier attributes at all.
        assert_eq!(
            call(DRM_FORMAT_MOD_INVALID as u64, 1),
            vec![0x3057, 1920, 0x3056, 1080, 0x3271, 0x3432_5258, 0x3272, 10, 0x3273, 0, 0x3274, 7680, 0x3038]
        );
        assert!(call(modifier, 0).is_empty());
        assert!(call(modifier, 5).is_empty());
    }

    #[test]
    fn a_healthy_dmabuf_frame_is_accepted() {
        assert_eq!(Bounds::dmabuf_1080p().reason(), "none");
    }

    #[test]
    fn dmabuf_chunk_size_is_always_advisory() {
        let healthy = Bounds::dmabuf_1080p();
        let row_bytes = healthy.width as u32 * 4;
        for chunk_size in [
            0,
            1,
            9,
            row_bytes - 1,
            row_bytes,
            healthy.chunk_size / 2,
            healthy.chunk_size,
            u32::MAX,
        ] {
            let frame = Bounds {
                chunk_size,
                ..healthy
            };
            assert_eq!(
                frame.reason(),
                "none",
                "DMA-BUF chunk size {chunk_size} must not replace the fd allocation bound"
            );
        }
    }

    #[test]
    fn dmabuf_mapping_length_accounts_for_mapoffset() {
        let allocation_len = 8 * 1024 * 1024;
        assert_eq!(dmabuf_mapped_len(allocation_len, 0), Some(allocation_len));
        assert_eq!(
            dmabuf_mapped_len(allocation_len, 4096),
            Some(allocation_len - 4096)
        );
        assert_eq!(
            dmabuf_mapped_len(allocation_len, allocation_len as u32),
            None
        );
        assert_eq!(
            dmabuf_mapped_len(allocation_len, allocation_len as u32 + 4096),
            None
        );
    }

    /// The EGL offer keeps only the modifiers every format imports (#1503).
    #[test]
    fn common_modifiers_keep_the_first_lists_order() {
        let keep = |mut out: Vec<u64>, mods: &[u64]| {
            // SAFETY: both slices outlive the call and their lengths are passed.
            let n = unsafe {
                osc_pw_keep_common_modifiers(
                    out.as_mut_ptr(),
                    out.len() as i32,
                    mods.as_ptr(),
                    mods.len() as i32,
                )
            };
            out.truncate(n as usize);
            out
        };
        assert_eq!(keep(vec![5, 0, 9, 7], &[7, 0, 5]), vec![5, 0, 7]);
        assert_eq!(keep(vec![5, 0], &[]), Vec::<u64>::new());
    }

    #[test]
    fn shared_dmabuf_mapping_is_reference_counted_by_exact_plane() {
        // SAFETY: the helper owns its synthetic session and touches no external
        // resources; it only exercises lookup and reference-count transitions.
        assert_eq!(unsafe { osc_pw_dmabuf_map_lifecycle_valid() }, 1);
    }

    /// A LINEAR dmabuf maps, and used to be read on the CPU for that reason even
    /// with the VAAPI import available. It still is when its pitch is one the
    /// import would misread. A regular file stands in for one: it seeks to its
    /// size and maps, which is all `osc_on_add_buffer` asks of it.
    #[test]
    fn a_dmabuf_goes_to_the_gpu_import_unless_its_pitch_would_be_misread() {
        use std::os::fd::AsRawFd;

        const CPU: i32 = 1;
        const GPU: i32 = 2;
        const TILED: i64 = 0x0100_0000_0000_0009; // I915_FORMAT_MOD_4_TILED

        let path = std::env::temp_dir()
            .join(format!("osc-linear-dmabuf-{}", std::process::id()));
        std::fs::write(&path, vec![0u8; 4096]).expect("write the stand-in plane");
        let plane = std::fs::File::open(&path).expect("open the stand-in plane");
        let _ = std::fs::remove_file(&path);

        // (what, prefer_dmabuf, modifier, width, stride, previous_width, route)
        let cases = [
            ("no import available", 0, DRM_FORMAT_MOD_LINEAR, 2880, 11520, 0, CPU),
            ("aligned pitch", 1, DRM_FORMAT_MOD_LINEAR, 2880, 11520, 0, GPU),
            ("unaligned pitch", 1, DRM_FORMAT_MOD_LINEAR, 2578, 10312, 0, CPU),
            ("unaligned width, stride unknown", 1, DRM_FORMAT_MOD_LINEAR, 2578, 0, 0, CPU),
            ("unaligned width, padded rows", 1, DRM_FORMAT_MOD_LINEAR, 2578, 10496, 0, GPU),
            ("tiled, whatever its width", 1, TILED, 2578, 10312, 0, GPU),
            ("resized from an unaligned width", 1, DRM_FORMAT_MOD_LINEAR, 2560, 10240, 2578, CPU),
            ("resized to an unaligned width", 1, DRM_FORMAT_MOD_LINEAR, 2578, 10312, 2560, CPU),
        ];
        for (what, prefer, modifier, width, stride, previous, route) in cases {
            // SAFETY: `plane` stays open across the call; the helper builds its own
            // synthetic session and buffer, and unmaps whatever it mapped.
            let taken = unsafe {
                osc_pw_dmabuf_add_buffer_route(
                    plane.as_raw_fd(),
                    prefer,
                    modifier as u64,
                    width,
                    stride,
                    previous,
                )
            };
            assert_eq!(taken, route, "{what}");
        }
    }

    /// `maxsize` is advisory on the DMA-BUF path, so it can be arbitrarily
    /// large — and being large must not let a frame reach past what was mapped.
    #[test]
    fn advisory_sizes_cannot_stretch_a_frame_past_its_mapping() {
        let frame = Bounds {
            maxsize: u32::MAX,
            mapped_len: 4096,
            ..Bounds::dmabuf_1080p()
        };
        assert_eq!(frame.reason(), "frame-bytes-exceed-available-chunk");
    }

    /// Every rejection, each reached by perturbing exactly one field of a frame
    /// that is otherwise healthy, and each asserted by NAME. Asserting only
    /// "rejected" would pass when the wrong bound fires — which is exactly what
    /// a reordering of these checks would do.
    #[test]
    fn each_rejection_names_itself() {
        let healthy = Bounds::dmabuf_1080p();
        let cases = [
            (
                "metadata-only",
                Bounds {
                    stride: 0,
                    ..healthy
                },
            ),
            (
                "buffer-length-zero",
                Bounds {
                    mapped_len: 0,
                    ..healthy
                },
            ),
            (
                "chunk-offset-out-of-bounds",
                Bounds {
                    chunk_offset: healthy.mapped_len as u32 + 1,
                    ..healthy
                },
            ),
            (
                "producer-marked-frame-corrupted",
                Bounds {
                    chunk_flags: 1, // SPA_CHUNK_FLAG_CORRUPTED
                    ..healthy
                },
            ),
            (
                "stride-shorter-than-row",
                Bounds {
                    stride: healthy.width * 4 - 1,
                    ..healthy
                },
            ),
            (
                "frame-bytes-exceed-available-chunk",
                Bounds {
                    mapped_len: 1024 * 1024,
                    ..healthy
                },
            ),
        ];
        for (expected, frame) in cases {
            assert_eq!(frame.reason(), expected, "the {expected} case");
        }
    }

    /// The geometry gate moved during the bounds refactor and its `width` term
    /// is new, so every axis is pinned here. Nothing else in the suite reaches
    /// this branch: a healthy frame's stride, width and height are all positive.
    #[test]
    fn geometry_is_rejected_on_every_axis() {
        let healthy = Bounds::dmabuf_1080p();
        let broken = [
            (
                "negative stride",
                Bounds {
                    stride: -1,
                    ..healthy
                },
            ),
            (
                "zero width",
                Bounds {
                    width: 0,
                    ..healthy
                },
            ),
            (
                "negative width",
                Bounds {
                    width: -1,
                    ..healthy
                },
            ),
            (
                "zero height",
                Bounds {
                    height: 0,
                    ..healthy
                },
            ),
            (
                "negative height",
                Bounds {
                    height: -1,
                    ..healthy
                },
            ),
        ];
        for (axis, frame) in broken {
            assert_eq!(frame.reason(), "invalid-frame-geometry", "{axis}");
        }
    }

    #[test]
    fn a_zero_stride_buffer_is_metadata_only() {
        for base in [Bounds::dmabuf_1080p(), Bounds::memfd_1080p()] {
            for chunk_size in [0, 9, base.chunk_size] {
                let metadata = Bounds {
                    stride: 0,
                    chunk_size,
                    ..base
                };
                assert_eq!(metadata.reason(), "metadata-only");
            }
        }
    }

    /// The DMA-BUF leniency must not leak to shared memory, where `maxsize` is
    /// the real mapping length and `chunk->size` is a real byte count. MemPtr
    /// and MemFd are both advertised by the video path, so both are exercised.
    #[test]
    fn shared_memory_still_clamps_to_the_declared_chunk_size() {
        let constants = constants();
        for data_type in [constants.data_mem_fd, constants.data_mem_ptr] {
            let healthy = Bounds {
                data_type,
                ..Bounds::memfd_1080p()
            };
            assert!(healthy.is_accepted(), "a healthy shared-memory frame");
            for chunk_size in [0, 1, 9, healthy.chunk_size / 2] {
                let short = Bounds {
                    chunk_size,
                    ..healthy
                };
                assert_eq!(
                    short.reason(),
                    "frame-bytes-exceed-available-chunk",
                    "{chunk_size} bytes is a real bound on shared memory"
                );
            }
        }
    }

    #[test]
    fn corrupted_dmabuf_with_zero_chunk_size_is_rejected() {
        let frame = Bounds {
            chunk_size: 0,
            chunk_flags: 1, // SPA_CHUNK_FLAG_CORRUPTED
            ..Bounds::dmabuf_1080p()
        };
        assert_eq!(frame.reason(), "producer-marked-frame-corrupted");
    }

    /// stride * height is computed on widened operands because both come from
    /// another process; multiplied as int32 these wrap to a small positive
    /// number and the frame would be accepted.
    #[test]
    fn an_overflowing_frame_size_cannot_wrap_past_the_bound() {
        let frame = Bounds {
            stride: i32::MAX,
            height: i32::MAX,
            ..Bounds::dmabuf_1080p()
        };
        assert_eq!(frame.reason(), "frame-bytes-exceed-available-chunk");
    }

    /// End-to-end exercise of the PipeWire half with NO portal involved.
    ///
    /// `pw_context_connect_fd` accepts any socket already connected to a
    /// PipeWire daemon — the portal's `OpenPipeWireRemote` fd is exactly that,
    /// just pointed at a restricted instance. Connecting to the session daemon
    /// directly therefore drives the identical code path (POD negotiation,
    /// param_changed, on_process, buffer inspection) without raising a picker
    /// or capturing anyone's screen.
    ///
    /// Ignored by default: it needs a running PipeWire and a video node to read.
    /// The node has to offer one of the 32-bit packed formats the shim asks for
    /// (SPA's own `videotestsrc` plugin only offers RGB24 and UYVY, so it
    /// negotiates to "no more input formats" — that is the source's limitation,
    /// not a bug). GStreamer can publish a suitable one:
    ///
    /// ```sh
    /// gst-launch-1.0 videotestsrc is-live=true \
    ///   ! video/x-raw,format=BGRx,width=640,height=480,framerate=30/1 \
    ///   ! pipewiresink stream-properties="props,node.name=oscbgrxtest,media.class=Video/Source" &
    /// OPENSCREEN_PIPEWIRE_TEST_NODE=$(pw-dump | jq '.[]
    ///   | select(.info.props["node.name"] == "oscbgrxtest") | .id') \
    ///   cargo test -- --ignored --nocapture
    /// ```
    ///
    /// `cursorMeta` is expected to be false here: only a compositor's screencast
    /// source attaches SPA_META_Cursor. That part still needs the portal.
    #[test]
    #[ignore = "needs a live PipeWire daemon and OPENSCREEN_PIPEWIRE_TEST_NODE"]
    fn negotiates_a_stream_against_a_local_pipewire_node() {
        let node_id: u32 = std::env::var("OPENSCREEN_PIPEWIRE_TEST_NODE")
            .expect("set OPENSCREEN_PIPEWIRE_TEST_NODE to a video node id")
            .parse()
            .expect("node id must be an integer");

        load().expect("libpipewire must load");
        let runtime = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let socket = UnixStream::connect(format!("{runtime}/pipewire-0"))
            .expect("PipeWire daemon socket");

        let (sender, receiver) = mpsc::channel();
        let session = Session::start(
            socket.into(),
            node_id,
            Box::new(move |event| {
                let _ = sender.send(event);
            }),
            // Cursor-only: this test is about negotiation reaching `streaming`
            // and about which metadata survives, neither of which needs pixels.
            None,
            // Cursor-only, so dmabuf preference is irrelevant.
            false,
            false,
            false,
        )
        .expect("stream must connect");

        let started = std::time::Instant::now();
        let stamp = |at: std::time::Instant| at.duration_since(started).as_millis();

        let mut format = None;
        let mut buffer_info = None;
        let mut buffer_reports = 0;
        // Run well past the first buffer. A stream that dies after one buffer and
        // a stream that runs for seconds look identical if you stop watching at
        // the first one — that ambiguity is what sent the last debugging round
        // down the wrong path.
        let observe_until = started + Duration::from_secs(5);
        while std::time::Instant::now() < observe_until {
            match receiver.recv_timeout(Duration::from_millis(250)) {
                Ok(StreamEvent::Format(value)) => {
                    println!("[{:>5}ms] format {}x{}", stamp(std::time::Instant::now()), value.width, value.height);
                    format = Some(value);
                }
                Ok(StreamEvent::BufferInfo {
                    data_type,
                    n_datas,
                    has_cursor_meta,
                    cursor_meta_size,
                    metas,
                }) => {
                    buffer_reports += 1;
                    println!(
                        "[{:>5}ms] buffer #{buffer_reports} dataType={data_type} nDatas={n_datas} \
                         cursorMeta={has_cursor_meta} cursorMetaSize={cursor_meta_size} metas=[{metas}]",
                        stamp(std::time::Instant::now())
                    );
                    buffer_info =
                        Some((data_type, n_datas, has_cursor_meta, cursor_meta_size, metas));
                }
                Ok(StreamEvent::State { state, error }) => {
                    println!(
                        "[{:>5}ms] state {state}{}",
                        stamp(std::time::Instant::now()),
                        error.map(|e| format!(" error={e}")).unwrap_or_default()
                    );
                }
                Ok(StreamEvent::Cursor(cursor)) => {
                    println!("[{:>5}ms] cursor {cursor:?}", stamp(std::time::Instant::now()));
                }
                Ok(StreamEvent::CaptureIssue { code, detail }) => {
                    println!(
                        "[{:>5}ms] capture-issue {code}: {detail}",
                        stamp(std::time::Instant::now())
                    );
                }
                // Unreachable: this session was started with no mailbox, so the
                // C side was never asked for frames. Matched rather than
                // wildcarded so that adding a variant is a compile error here
                // too, which is how this test stays a full protocol trace.
                Ok(StreamEvent::FrameReady) => unreachable!("cursor-only session yielded a frame"),
                Err(_) => {}
            }
        }

        // Teardown, watched. Whatever the stream reports while being stopped is
        // what a maintainer's log will show at the end of every clean run, so it
        // must not be mistaken for a failure.
        println!("[{:>5}ms] -- dropping session --", stamp(std::time::Instant::now()));
        drop(session);
        println!("[{:>5}ms] -- session dropped --", stamp(std::time::Instant::now()));
        while let Ok(event) = receiver.recv_timeout(Duration::from_millis(250)) {
            println!("[{:>5}ms] after-drop {event:?}", stamp(std::time::Instant::now()));
        }

        let format = format.expect("param_changed must deliver a negotiated format");
        let (_, n_datas, _, _, _) = buffer_info.expect("on_process must run at least once");
        assert!(format.width > 0 && format.height > 0);
        assert!(n_datas > 0);
        assert!(
            buffer_reports > 1,
            "the stream delivered only {buffer_reports} buffer report(s); it is not staying alive"
        );
    }
}

#[cfg(test)]
mod source_tests {
    /// Prints the graph's capture nodes. Opt-in — it needs a live PipeWire
    /// session, so CI skips it; run it by hand when the microphone a user picked
    /// does not match what got recorded.
    #[test]
    fn lists_the_audio_sources_of_a_live_session() {
        if std::env::var("OPENSCREEN_PIPEWIRE_LIST").is_err() {
            eprintln!("skipped: set OPENSCREEN_PIPEWIRE_LIST=1 with a running PipeWire");
            return;
        }
        super::load().expect("libpipewire must load");
        let sources = super::list_audio_sources().expect("enumeration");
        for source in &sources {
            println!("  {}  <-  {}", source.name, source.description);
        }
        assert!(!sources.is_empty(), "a desktop session always has at least one capture node");
    }
}

#[cfg(test)]
mod audio_ring_tests {
    use super::AudioRing;

    /// Capacity 16 samples — small enough to overflow by hand, and the unit the
    /// ring counts in is interleaved samples, not frames.
    fn ring() -> AudioRing {
        AudioRing::new(1, 8, 2)
    }

    #[test]
    fn overflow_is_stood_in_for_by_silence_rather_than_pulling_the_take_earlier() {
        // THE regression. The encoder's timestamps are a running count of the
        // samples it was handed (`AudioEncoder::next_pts`), so samples removed
        // from the middle of the stream do not leave a hole — every later sound
        // arrives that much earlier than the picture it belongs to, for the rest
        // of the take, and nothing in the file records that it happened.
        let ring = ring();
        ring.push_for_test(&vec![1.0; 40]);
        assert_eq!(ring.dropped_samples(), 24, "40 samples into a 16-sample ring drops 24");

        let mut out = Vec::new();
        ring.drain_into(&mut out);

        assert_eq!(out.len(), 40, "the drain must cover as much time as was pushed");
        assert!(out[..24].iter().all(|sample| *sample == 0.0), "the drop reads as silence");
        assert!(out[24..].iter().all(|sample| *sample == 1.0), "the survivors are the newest");
    }

    #[test]
    fn the_silence_owed_stops_growing_before_the_allocation_does() {
        // A drain turns the debt into real samples, and nothing else bounds how
        // large it can get: the loop can stop for an unbounded stretch and then
        // come back. `ring()` is 8 Hz stereo, so the cap is 30 s = 480 samples.
        let ring = ring();
        ring.push_for_test(&vec![1.0; 5_000]);

        let mut out = Vec::new();
        ring.drain_into(&mut out);
        assert_eq!(
            out.len(),
            480 + 16,
            "a drain may never be asked for more than the cap plus the ring's own capacity"
        );
        assert_eq!(
            ring.dropped_samples(),
            4_984,
            "and the tally still reports the whole loss, not the part paid back"
        );
    }

    #[test]
    fn the_silence_owed_is_paid_once() {
        let ring = ring();
        ring.push_for_test(&vec![1.0; 40]);
        let mut first = Vec::new();
        ring.drain_into(&mut first);

        ring.push_for_test(&[0.5, 0.5]);
        let mut second = Vec::new();
        ring.drain_into(&mut second);
        assert_eq!(second, vec![0.5, 0.5], "a settled debt must not be paid again");
    }

    #[test]
    fn a_pause_refuses_what_arrives_and_keeps_what_was_already_there() {
        // Both halves matter. What arrives during a pause must not enter — the
        // video timeline does not advance across one, so encoding it would push
        // every later sample out by the pause's length. What was already queued
        // must not leave: it was captured BEFORE the pause and is take audio.
        let ring = ring();
        ring.push_for_test(&[1.0; 10]);

        ring.pause();
        ring.push_for_test(&[0.75; 400]);
        assert_eq!(ring.dropped_samples(), 0, "a pause discards, it does not drop");

        ring.resume();
        let mut out = Vec::new();
        ring.drain_into(&mut out);
        assert_eq!(out, vec![1.0; 10], "the pre-pause audio is still there, and only it");

        // `drain_into` appends, so this asks the question of a fresh buffer.
        let mut after = Vec::new();
        ring.push_for_test(&[0.25, 0.25]);
        ring.drain_into(&mut after);
        assert_eq!(after, vec![0.25, 0.25], "and the ring takes samples again after it");
    }

    #[test]
    fn a_drop_before_a_pause_is_still_stood_in_for_after_it() {
        // The pause used to clear the ring, which deleted the silence owed for
        // an overflow that had happened before it while LEAVING the tally that
        // reports it. Both halves were wrong at once: the recording lost the
        // compensation, so everything after the pause moved early, and the
        // `audio-dropped` warning claimed a silence that was never written.
        let ring = ring();
        ring.push_for_test(&vec![1.0; 40]);
        assert_eq!(ring.dropped_samples(), 24);

        ring.pause();
        ring.resume();

        let mut out = Vec::new();
        ring.drain_into(&mut out);
        assert_eq!(out.len(), 40, "the pause must not eat the time the drop stands for");
        assert!(out[..24].iter().all(|sample| *sample == 0.0));
        assert_eq!(
            ring.dropped_samples(),
            24,
            "and what the warning reports still matches what the track got"
        );
    }

    #[test]
    fn clearing_forgets_the_overflow_and_the_silence_it_owed() {
        // The pre-roll case: everything captured before the first video frame is
        // thrown away wholesale, so neither the drop nor the gap it left is part
        // of any recording.
        let ring = ring();
        ring.push_for_test(&vec![1.0; 40]);
        ring.clear();
        assert_eq!(ring.dropped_samples(), 0);

        let mut out = Vec::new();
        ring.drain_into(&mut out);
        assert!(out.is_empty(), "a cleared ring owes no silence");
    }
}
