//! Zero-copy Vulkan/DMA-BUF GPU preview surface (`ZeroCopySurfaceHandle::VulkanDmabuf`),
//! `GdkDmabufTextureBuilder`, SSOT `StageGpuPaintable` (`GtkPicture` presenting composited
//! `openscreen_compositor::Compositor` frames via Path A DMA-BUF or Path B premultiplied RGBA8
//! `gdk::MemoryTexture`), `GtkGLArea` fallback, and a transparent gizmo-only `GtkOverlay` layer
//! aligned to `Compositor::footage_quad()`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use gtk4::glib::subclass::prelude::ObjectSubclassIsExt;
use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use openscreen_app::openscreen_compositor::frame_geometry::FootageQuad;
use openscreen_core::annotation_space;
use openscreen_core::captions::{
    active_caption_cue_at, raw_caption_cues, read_caption_settings, CaptionCue, CaptionSettings,
};
use openscreen_core::document::{
    AnnotationType, AxcutClipCropRegion, AxcutDocument, AxcutZoomRegion, LayoutPreset,
    ZoomFocusMode,
};
use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::scene::effective_zoom_scale;
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time,
    validate_zero_copy_surface, OverlayHitBox, OverlayKind, ViewportRect,
};

use crate::compositor_bridge::{CompositedFrame, CompositedFramePayload, SharedRgbaBytes};
use crate::theme::{mark_custom_cursor, RgbaColorGtkExt, ThemeTokens};
use crate::ui_state::{move_annotation_pct, move_zoom_focus, set_legacy_editor_field};
use crate::video_player::{CursorPreviewSample, DecodedFrame};

/// Create a read-only Cairo `ImageSurface` directly backed by an `Arc<Vec<u8>>` with ZERO
/// byte copies. The surface retains an `Arc` clone via `set_user_data` so the backing memory
/// remains alive for the lifetime of the surface.
///
/// Callers MUST use the returned surface strictly as a read-only source (`cr.set_source_surface`)
/// and never draw into it or call `data()`.
pub(crate) fn image_surface_from_shared_bgra(
    bgra: &Arc<Vec<u8>>,
    width: i32,
    height: i32,
) -> Option<gtk4::cairo::ImageSurface> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let stride = width.checked_mul(4)?;
    let required = (height as usize).checked_mul(stride as usize)?;
    if bgra.len() < required {
        return None;
    }
    let shared = Arc::clone(bgra);
    let ptr = shared.as_ptr() as *mut u8;
    // SAFETY: `ptr` points into `shared`'s heap buffer of at least `height * stride` bytes.
    // Attaching `Rc::new(shared)` via `set_user_data` keeps the `Arc` alive until Cairo drops
    // the surface, and all callers strictly sample this surface read-only.
    let surf = unsafe {
        gtk4::cairo::ImageSurface::create_for_data_unsafe(
            ptr,
            gtk4::cairo::Format::ARgb32,
            width,
            height,
            stride,
        )
    }
    .ok()?;
    static SHARED_BGRA_KEY: gtk4::cairo::UserDataKey<Arc<Vec<u8>>> =
        gtk4::cairo::UserDataKey::new();
    surf.set_user_data(&SHARED_BGRA_KEY, Rc::new(shared)).ok()?;
    Some(surf)
}

/// The raw clip decoder (used by Edit Clip & Avatar Studio dialogs) fits every source into a
/// padded preview texture. Unpad it before applying the clip's display-space crop so portrait
/// and wide clips agree.
pub(crate) fn paint_clip_frame(
    cr: &gtk4::cairo::Context,
    frame: &DecodedFrame,
    viewport: (f64, f64, f64, f64),
    source_aspect: f64,
    crop: AxcutClipCropRegion,
    turned: bool,
) {
    let (x, y, w, h) = viewport;
    let (tw, th) = (frame.width as f64, frame.height as f64);
    let src_w = tw.min(th * source_aspect);
    let src_h = th.min(tw / source_aspect);
    if src_w <= 0.0 || src_h <= 0.0 || crop.width <= 0.0 || crop.height <= 0.0 {
        return;
    }
    let Some(surf) =
        image_surface_from_shared_bgra(&frame.bgra, frame.width as i32, frame.height as i32)
    else {
        return;
    };
    let _ = cr.save();
    cr.rectangle(x, y, w, h);
    cr.clip();
    cr.translate(x, y);
    cr.scale(w / crop.width, h / crop.height);
    cr.translate(-crop.x, -crop.y);
    if turned {
        cr.translate(1.0, 1.0);
        cr.scale(-1.0, -1.0);
    }
    cr.scale(1.0 / src_w, 1.0 / src_h);
    cr.translate((src_w - tw) * 0.5, (src_h - th) * 0.5);
    let _ = cr.set_source_surface(&surf, 0.0, 0.0);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// Unpadded source rect and full padded texture draw rect in stage pixel coordinates.
mod stage_gpu_paintable {
    use std::cell::RefCell;

    use gtk4::gdk;
    use gtk4::gdk::subclass::prelude::*;
    use gtk4::glib;
    use gtk4::prelude::Cast;

    pub(super) type SnapshotRenderFn = Box<dyn Fn(&gtk4::Snapshot, f64, f64)>;

    #[derive(Default)]
    pub struct StageGpuPaintableInner {
        pub(super) render_fn: RefCell<Option<SnapshotRenderFn>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StageGpuPaintableInner {
        const NAME: &'static str = "OpenScreenStageGpuPaintable";
        type Type = super::StageGpuPaintable;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for StageGpuPaintableInner {}

    impl PaintableImpl for StageGpuPaintableInner {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(gtk_snap) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
                return;
            };
            if let Some(render) = self.render_fn.borrow().as_ref() {
                render(gtk_snap, width, height);
            }
        }
    }
}

glib::wrapper! {
    /// GPU `GdkPaintable` host mounted on `dmabuf_picture` (`GtkPicture`) presenting the single
    /// composited `gdk4::Texture` from `openscreen_compositor::Compositor` (DMA-BUF zero-copy or
    /// premultiplied RGBA8 `MemoryTexture`) inside the centered composition viewport.
    pub struct StageGpuPaintable(ObjectSubclass<stage_gpu_paintable::StageGpuPaintableInner>)
        @implements gdk::Paintable;
}

impl StageGpuPaintable {
    pub fn new(render_fn: impl Fn(&gtk4::Snapshot, f64, f64) + 'static) -> Self {
        let obj: Self = glib::Object::new();
        *obj.imp().render_fn.borrow_mut() = Some(Box::new(render_fn));
        obj
    }
}

/// GPU texture slots held by `StageGpuPaintable`.
///
/// In SSOT mode (`composited.is_some()`), ONLY `composited` is rendered — `openscreen_compositor`
/// owns 100% of wallpaper, blur, shadow, 3D zoom, motion blur, device frames, webcam PiP/cutout,
/// 2D/3D cursors, annotations, Off-Menu `shader_effects`, and captions.
/// `fallback_screen` is only consulted if a host lacks both hardware Vulkan and lavapipe.
#[derive(Default)]
struct GpuStageTextures {
    composited: Option<gdk::Texture>,
    fallback_screen: Option<gdk::Texture>,
}

/// Result of presenting a [`CompositedFrame`] onto [`InteractivePreviewStage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentCompositedOutcome {
    /// New texture presented on `StageGpuPaintable`.
    Updated,
    /// Frame sequence matched the already-presented frame (no-op).
    Unchanged,
    /// GTK4 rejected or lacks support for the frame's DMA-BUF `(fourcc, modifier)`; caller should
    /// downgrade [`crate::compositor_bridge::AsyncCompositorWorker`] to Path B (`MemoryTexture`).
    DmabufRejected,
}

/// Pure caption layout + markup memoization state keyed by `(settings_rev, root_w, root_h, cue_id)`
/// (retained for the no-Vulkan fallback path and unit tests; hidden whenever SSOT compositing runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CaptionLayoutKey {
    pub root_w: i32,
    pub root_h: i32,
    pub settings_rev: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaptionUpdateAction {
    Unchanged,
    Hide,
    Show {
        relayout: bool,
        inset_x: i32,
        inset_y: i32,
        top: bool,
        anchor_h: String,
        markup: Option<String>,
    },
}

#[derive(Debug, Default)]
pub(crate) struct CaptionMemoState {
    settings_rev: u64,
    settings: CaptionSettings,
    last_layout_key: Option<CaptionLayoutKey>,
    last_cue_id: Option<String>,
    last_cue_text: Option<String>,
    last_visible: bool,
}

impl CaptionMemoState {
    pub(crate) fn refresh_settings(&mut self, settings: CaptionSettings) {
        self.settings = settings;
        self.settings_rev = self.settings_rev.wrapping_add(1);
        self.last_layout_key = None;
        self.last_cue_id = None;
        self.last_cue_text = None;
        self.last_visible = false;
    }

    pub(crate) fn clear(&mut self) {
        self.last_layout_key = None;
        self.last_cue_id = None;
        self.last_cue_text = None;
        self.last_visible = false;
    }

    pub(crate) fn compute_update(
        &mut self,
        cues: &[CaptionCue],
        sec: f64,
        root_w: i32,
        root_h: i32,
    ) -> CaptionUpdateAction {
        let Some(cue) = active_caption_cue_at(cues, sec) else {
            if self.last_visible {
                self.last_visible = false;
                self.last_cue_id = None;
                self.last_cue_text = None;
                return CaptionUpdateAction::Hide;
            }
            return CaptionUpdateAction::Unchanged;
        };

        let clamped_w = root_w.max(200);
        let clamped_h = root_h.max(120);
        let layout_key = CaptionLayoutKey {
            root_w: clamped_w,
            root_h: clamped_h,
            settings_rev: self.settings_rev,
        };
        let relayout = self.last_layout_key != Some(layout_key);
        let cue_changed = self.last_cue_id.as_deref() != Some(cue.id.as_str())
            || self.last_cue_text.as_deref() != Some(cue.text.as_str())
            || relayout;
        let was_visible = self.last_visible;

        if !relayout && !cue_changed && was_visible {
            return CaptionUpdateAction::Unchanged;
        }

        self.last_layout_key = Some(layout_key);
        self.last_cue_id = Some(cue.id.clone());
        self.last_cue_text = Some(cue.text.clone());
        self.last_visible = true;

        let h = clamped_h as f32;
        let w = clamped_w as f32;
        let inset_y = ((h * self.settings.inset_y / 100.).round() as i32).max(18);
        let inset_x = ((w * self.settings.inset_x / 100.).round() as i32).max(16);
        let top = self.settings.anchor_v == "top";

        let markup = if cue_changed {
            let font = (self.settings.font_size * h / 1080.).clamp(10., 64.);
            let background = if self.settings.background_enabled {
                format!(
                    " background=\"{}\" background_alpha=\"{}%\"",
                    glib::markup_escape_text(&self.settings.background_color),
                    (self.settings.background_opacity * 100.).round() as i32
                )
            } else {
                String::new()
            };
            Some(format!(
                "<span font_family=\"{}\" size=\"{}\" weight=\"{}\" foreground=\"{}\"{}> {} </span>",
                glib::markup_escape_text(&self.settings.font_family),
                (font * 768.) as i32,
                if self.settings.font_weight == "bold" {
                    "bold"
                } else {
                    "normal"
                },
                glib::markup_escape_text(&self.settings.color),
                background,
                glib::markup_escape_text(&cue.text),
            ))
        } else {
            None
        };

        CaptionUpdateAction::Show {
            relayout,
            inset_x,
            inset_y,
            top,
            anchor_h: self.settings.anchor_h.clone(),
            markup,
        }
    }
}

/// Compute centered composition card `(vx, vy, vw, vh)` fitting `(scene_w, scene_h)` into the
/// stage container `(width, height)` with uniform breathing margin, and sync `model` bounds.
fn compute_centered_composition_rect(
    width: f64,
    height: f64,
    m: &mut InteractiveStageModel,
) -> (f64, f64, f64, f64) {
    m.container_w = width as f32;
    m.container_h = height as f32;
    let scene_w = (m.scene_w as f64).max(2.0);
    let scene_h = (m.scene_h as f64).max(2.0);
    let canvas_aspect = (scene_w / scene_h).clamp(0.2, 5.0);
    let max_w = (width - 28.0).max(64.0);
    let max_h = (height - 31.0).max(64.0);
    let (vw, vh) = if max_w / max_h > canvas_aspect {
        let h = max_h;
        (h * canvas_aspect, h)
    } else {
        let w = max_w;
        (w, w / canvas_aspect)
    };
    let vx = ((width - vw) * 0.5).round();
    let vy = ((height - vh) * 0.5).round();
    m.composition_viewport = Some(ViewportRect {
        x: vx as f32,
        y: vy as f32,
        width: vw as f32,
        height: vh as f32,
        scale: (vw as f32 / m.scene_w.max(1.0)).min(vh as f32 / m.scene_h.max(1.0)),
    });
    (vx, vy, vw, vh)
}

/// Sync normalized PiP hit-test rect onto `m.pip_rect_norm` (for interactive drag targeting in
/// SSOT mode without drawing any duplicated PiP pixels on the GTK side).
fn sync_pip_hit_rect_norm(
    doc: &AxcutDocument,
    m: &mut InteractiveStageModel,
    has_webcam: bool,
    vx: f64,
    vy: f64,
    vw: f64,
    vh: f64,
) -> Option<(f64, f64, f64, f64, f64)> {
    let active_layout_preset = resolve_active_camera_preset(doc, m.timeline_sec);
    if !has_webcam || active_layout_preset != "picture-in-picture" {
        if !m.pip_dragging {
            m.pip_rect_norm = None;
        }
        return None;
    }

    let le = doc.legacy_editor.as_ref();
    let webcam_shape = le
        .and_then(|v| v.get("webcamMaskShape"))
        .and_then(|v| v.as_str())
        .unwrap_or("square");
    let webcam_roundness = le
        .and_then(|v| v.get("webcamRoundness"))
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    let webcam_anchor = le
        .and_then(|v| v.get("webcamAnchor"))
        .and_then(|v| v.as_str())
        .unwrap_or("bottom-right");
    let webcam_size_preset = le
        .and_then(|v| v.get("webcamSizePreset"))
        .and_then(|v| v.as_f64())
        .unwrap_or(openscreen_app::catalogs::DEFAULT_STYLE_RANGES.cam_size_pct_default as f64)
        .clamp(
            openscreen_app::catalogs::DEFAULT_STYLE_RANGES.cam_size_pct_min as f64,
            openscreen_app::catalogs::DEFAULT_STYLE_RANGES.cam_size_pct_max as f64,
        );
    let webcam_reactive_zoom = le
        .and_then(|v| v.get("webcamReactiveZoom"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let t_ms = m.timeline_sec * 1000.0;
    let active_zoom = doc
        .zoom_ranges
        .iter()
        .any(|z| t_ms >= z.start_ms && t_ms <= z.end_ms);
    let reactive_mul = if webcam_reactive_zoom && active_zoom {
        0.76
    } else {
        1.0
    };
    let base_h = (vh * (webcam_size_preset / 100.0) * 0.62 * reactive_mul).clamp(42.0, vh * 0.48);
    let (pip_w, pip_h) = if matches!(webcam_shape, "rectangle" | "original") {
        ((base_h * (16.0 / 9.0)).min(vw * 0.48), base_h)
    } else {
        (base_h, base_h)
    };
    let margin = 10.0;
    let (rx, ry) = if m.pip_dragging {
        if let Some((nx, ny, _, _)) = m.pip_rect_norm {
            (
                (vx + (nx as f64) * vw)
                    .clamp(vx + margin, (vx + vw - margin - pip_w).max(vx + margin)),
                (vy + (ny as f64) * vh)
                    .clamp(vy + margin, (vy + vh - margin - pip_h).max(vy + margin)),
            )
        } else {
            anchor_rect_in_bounds(
                webcam_anchor,
                (
                    vx + margin,
                    vy + margin,
                    (vw - margin * 2.0).max(1.0),
                    (vh - margin * 2.0).max(1.0),
                ),
                (pip_w, pip_h),
            )
        }
    } else {
        let (ax, ay) = anchor_rect_in_bounds(
            webcam_anchor,
            (
                vx + margin,
                vy + margin,
                (vw - margin * 2.0).max(1.0),
                (vh - margin * 2.0).max(1.0),
            ),
            (pip_w, pip_h),
        );
        m.pip_rect_norm = Some((
            ((ax - vx) / vw.max(1.0)) as f32,
            ((ay - vy) / vh.max(1.0)) as f32,
            (pip_w / vw.max(1.0)) as f32,
            (pip_h / vh.max(1.0)) as f32,
        ));
        (ax, ay)
    };
    let pip_rad = pip_w.min(pip_h) * 0.5 * webcam_roundness;
    Some((rx, ry, pip_w, pip_h, pip_rad))
}

/// Map `Compositor::footage_quad()` (normalized `[0.0..1.0]` TL/TR/BR/BL output fractions)
/// into stage pixel bounds `(fx, fy, fw, fh)` for exact interactive gizmo alignment.
pub fn footage_rect_in_stage(vp: ViewportRect, quad: Option<FootageQuad>) -> (f64, f64, f64, f64) {
    let vx = vp.x as f64;
    let vy = vp.y as f64;
    let vw = (vp.width as f64).max(1.0);
    let vh = (vp.height as f64).max(1.0);
    let Some(fq) = quad else {
        return (vx, vy, vw, vh);
    };
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [cx, cy] in fq.corners {
        let sx = vx + (cx as f64) * vw;
        let sy = vy + (cy as f64) * vh;
        min_x = min_x.min(sx);
        min_y = min_y.min(sy);
        max_x = max_x.max(sx);
        max_y = max_y.max(sy);
    }
    if !min_x.is_finite() || !max_x.is_finite() || (max_x - min_x) < 4.0 || (max_y - min_y) < 4.0 {
        return (vx, vy, vw, vh);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Common DRM fourcc constants (`drm_fourcc.h`).
pub const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
pub const DRM_FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
pub const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
pub const DRM_FORMAT_NV12: u32 = u32::from_le_bytes(*b"NV12");
pub const DRM_FORMAT_MOD_LINEAR: u64 = 0;

/// Platform zero-copy surface handle matching `openscreen_core::ffi_abi::OsGpuBackend`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZeroCopySurfaceHandle {
    VulkanDmabuf {
        dmabuf_fd: RawFd,
        vk_device: usize,
        width: u32,
        height: u32,
        fourcc: u32,
        modifier: u64,
        scale_factor: f32,
    },
}

impl ZeroCopySurfaceHandle {
    /// Convert into `openscreen_core::ffi_abi::OsGpuSurfaceDesc` and validate via
    /// `openscreen_core::surface::validate_zero_copy_surface`.
    pub fn to_core_desc(&self) -> OsGpuSurfaceDesc {
        match *self {
            Self::VulkanDmabuf {
                dmabuf_fd,
                vk_device,
                width,
                height,
                scale_factor,
                ..
            } => OsGpuSurfaceDesc {
                backend: OsGpuBackend::VulkanDmabuf,
                width,
                height,
                scale_factor,
                // Pass non-null descriptor token for valid fd >= 0 (fd 0 is represented as 1-biased pointer).
                native_handle: if dmabuf_fd >= 0 {
                    (dmabuf_fd as usize + 1) as *mut c_void
                } else {
                    std::ptr::null_mut()
                },
                device_handle: vk_device as *mut c_void,
            },
        }
    }

    pub fn validate(&self) -> Result<()> {
        let desc = self.to_core_desc();
        validate_zero_copy_surface(&desc).map_err(|e| anyhow::anyhow!(e))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmabufPlane {
    pub fd: RawFd,
    pub offset: u32,
    pub stride: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DmabufFrameDesc {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub scale_factor: f32,
    pub planes: Vec<DmabufPlane>,
}

impl DmabufFrameDesc {
    pub fn validate(&self) -> Result<()> {
        if self.planes.is_empty() || self.planes.len() > 4 {
            bail!("DMA-BUF frame must have 1..=4 planes");
        }
        let primary = self.planes[0];
        let handle = ZeroCopySurfaceHandle::VulkanDmabuf {
            dmabuf_fd: primary.fd,
            vk_device: 0,
            width: self.width,
            height: self.height,
            fourcc: self.fourcc,
            modifier: self.modifier,
            scale_factor: self.scale_factor,
        };
        handle.validate()?;
        if primary.stride == 0 {
            bail!("DMA-BUF plane 0 stride must be non-zero");
        }
        Ok(())
    }

    /// Check if `display` supports importing `(fourcc, modifier)` via `GdkDmabufFormats`.
    pub fn is_supported_on_display(&self, display: &gdk::Display) -> bool {
        let formats = display.dmabuf_formats();
        formats.contains(self.fourcc, self.modifier)
    }

    /// Build a zero-copy `gdk4::Texture` via `gdk4::DmabufTextureBuilder` (`GTK 4.14`).
    ///
    /// # Safety
    /// Every `fd` in `self.planes` must remain valid until GTK releases the texture.
    pub unsafe fn build_gdk_texture(&self, display: &gdk::Display) -> Result<gdk::Texture> {
        self.validate()?;
        let builder = gdk::DmabufTextureBuilder::new();
        builder.set_display(display);
        builder.set_width(self.width);
        builder.set_height(self.height);
        builder.set_fourcc(self.fourcc);
        builder.set_modifier(self.modifier);
        builder.set_n_planes(self.planes.len() as u32);
        for (idx, plane) in self.planes.iter().enumerate() {
            let p = idx as u32;
            builder.set_fd(p, plane.fd);
            builder.set_offset(p, plane.offset);
            builder.set_stride(p, plane.stride);
        }
        let texture = builder
            .build()
            .map_err(|err| anyhow::anyhow!("DmabufTextureBuilder::build failed: {err}"))?;
        Ok(texture)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRenderMode {
    VulkanDmabufZeroCopy,
    GlAreaFallback,
}

/// Paused-only wallpaper animation cadence (`~30 fps`) so animated wallpapers (`drift`, `aurora`,
/// `waves`) stay alive smoothly while paused without burning full 60/120 Hz compose cycles.
pub const PAUSED_WALLPAPER_ANIM_INTERVAL: Duration = Duration::from_millis(33);

/// Smoothly anchored paused wallpaper animation clock:
/// - Anchors from the current `programme_sec` when pausing so there is zero jump at pause entry.
/// - Returns `None` and clears its anchor whenever `playing`, `scrubbing`, or `!animated_wallpaper`,
///   guaranteeing Export 1:1 `programme_t` tracking during play/scrub and 0 Hz idle on static/solid backgrounds.
#[derive(Debug, Default, Clone)]
pub struct PausedWallpaperAnimClock {
    anchor: Option<(f64, Instant)>,
    last_submit: Option<Instant>,
}

impl PausedWallpaperAnimClock {
    pub fn reset(&mut self) {
        self.anchor = None;
        self.last_submit = None;
    }

    pub fn step_paused(
        &mut self,
        now: Instant,
        programme_sec: f64,
        animated_wallpaper: bool,
        playing: bool,
        scrubbing: bool,
    ) -> Option<f64> {
        if playing || scrubbing || !animated_wallpaper {
            self.reset();
            return None;
        }
        let Some((base_prog, t0)) = self.anchor else {
            self.anchor = Some((programme_sec, now));
            self.last_submit = Some(now);
            return None;
        };
        if self
            .last_submit
            .is_some_and(|prev| now.saturating_duration_since(prev) < PAUSED_WALLPAPER_ANIM_INTERVAL)
        {
            return None;
        }
        self.last_submit = Some(now);
        Some(base_prog + now.saturating_duration_since(t0).as_secs_f64())
    }
}

/// Returns `true` when a zoom region is driven by automatic cursor-follow (`ZoomFocusMode::Auto`
/// or project-level `legacyEditor["autoFocusAll"] == true`), so the manual focus reticle / framing
/// gimbal must stay hidden and non-draggable.
pub fn is_zoom_focus_auto(doc: &AxcutDocument, zoom: &AxcutZoomRegion) -> bool {
    if zoom.focus_mode == Some(ZoomFocusMode::Auto) {
        return true;
    }
    doc.legacy_editor
        .as_ref()
        .and_then(|v| v.get("autoFocusAll"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Proportionally scale a text annotation's font size from its drag-start `(start_font, start_h)`
/// to `next_h`, matching v2.5 (`AnnotationOverlay.tsx`) & macOS/Windows parity (`12..=160`).
pub fn scale_annotation_font_size(start_font: f64, start_h: f64, next_h: f64) -> f64 {
    if !start_font.is_finite() || !start_h.is_finite() || !next_h.is_finite() || start_h <= 1e-6 {
        return start_font.clamp(12.0, 160.0);
    }
    (start_font * (next_h / start_h)).round().clamp(12.0, 160.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct InteractiveStageModel {
    pub container_w: f32,
    pub container_h: f32,
    pub scene_w: f32,
    pub scene_h: f32,
    pub timeline_sec: f64,
    pub active_zoom_focus: Option<(f32, f32, f32)>,
    pub pip_rect_norm: Option<(f32, f32, f32, f32)>,
    pub pip_dragging: bool,
    pub composition_viewport: Option<ViewportRect>,
    pub selected_overlay_id: Option<String>,
    pub mode: SurfaceRenderMode,
    ann_resize_anchor: Option<(String, f64, f64)>,
}

impl Default for InteractiveStageModel {
    fn default() -> Self {
        Self {
            container_w: 960.0,
            container_h: 540.0,
            scene_w: 1920.0,
            scene_h: 1080.0,
            timeline_sec: 0.0,
            active_zoom_focus: None,
            pip_rect_norm: Some((0.76, 0.72, 0.20, 0.22)),
            pip_dragging: false,
            composition_viewport: None,
            selected_overlay_id: None,
            mode: SurfaceRenderMode::GlAreaFallback,
            ann_resize_anchor: None,
        }
    }
}

/// Map a normalized PiP center `(cx, cy)` in `[0, 1]^2` onto the nearest 3x3 `webcamAnchor` preset.
pub fn nearest_webcam_anchor(cx_norm: f32, cy_norm: f32) -> &'static str {
    let col = if cx_norm < 1.0 / 3.0 {
        0
    } else if cx_norm > 2.0 / 3.0 {
        2
    } else {
        1
    };
    let row = if cy_norm < 1.0 / 3.0 {
        0
    } else if cy_norm > 2.0 / 3.0 {
        2
    } else {
        1
    };
    match (row, col) {
        (0, 0) => "top-left",
        (0, 1) => "top",
        (0, 2) => "top-right",
        (1, 0) => "left",
        (1, 1) => "center",
        (1, 2) => "right",
        (2, 0) => "bottom-left",
        (2, 1) => "bottom",
        _ => "bottom-right",
    }
}

impl InteractiveStageModel {
    const ANN_RESIZE_HANDLE_PX: f32 = 14.0;

    pub fn viewport(&self) -> ViewportRect {
        self.composition_viewport.unwrap_or_else(|| {
            compute_preview_viewport(
                self.container_w,
                self.container_h,
                self.scene_w,
                self.scene_h,
                16.0,
            )
        })
    }

    /// The box annotation `id` is measured against, on the stage: the whole frame, or the footage
    /// for a blur and for an annotation not touched since an older version.
    fn annotation_reference(&self, doc: &AxcutDocument, id: &str) -> ViewportRect {
        let vp = self.viewport();
        if doc.annotations.iter().any(|a| a.id == id && annotation_space::is_on_frame(a)) {
            return vp;
        }
        annotation_space::footage_rect_at(doc, self.timeline_sec).map_or(vp, |f| ViewportRect {
            x: vp.x + f.x * vp.width,
            y: vp.y + f.y * vp.height,
            width: f.width * vp.width,
            height: f.height * vp.height,
            ..vp
        })
    }

    pub fn overlays(&self, doc: &AxcutDocument) -> Vec<OverlayHitBox> {
        let vp = self.viewport();
        let mut boxes = project_overlays_at_time(doc, self.timeline_sec, vp);
        for b in &mut boxes {
            let r = self.annotation_reference(doc, &b.id);
            let (sx, sy) = (r.width / vp.width.max(1.0), r.height / vp.height.max(1.0));
            b.x = r.x + (b.x - vp.x) * sx;
            b.y = r.y + (b.y - vp.y) * sy;
            b.width *= sx;
            b.height *= sy;
        }
        let t_ms = self.timeline_sec * 1000.0;
        for z in &doc.zoom_ranges {
            if is_zoom_focus_auto(doc, z) {
                continue;
            }
            let is_selected = self.selected_overlay_id.as_deref() == Some(z.id.as_str());
            let is_active = t_ms >= z.start_ms && t_ms <= z.end_ms;
            if is_active || is_selected {
                let cx = vp.x + (z.focus.cx as f32).clamp(0.0, 1.0) * vp.width;
                let cy = vp.y + (z.focus.cy as f32).clamp(0.0, 1.0) * vp.height;
                let zs = effective_zoom_scale(z.depth, z.custom_scale) as f32;
                let (bx, by, bw, bh) = if is_selected {
                    let rw = (vp.width / zs).clamp(48.0, vp.width.max(48.0));
                    let rh = (vp.height / zs).clamp(48.0, vp.height.max(48.0));
                    let rx = (cx - rw * 0.5).clamp(vp.x, (vp.x + vp.width - rw).max(vp.x));
                    let ry = (cy - rh * 0.5).clamp(vp.y, (vp.y + vp.height - rh).max(vp.y));
                    (rx, ry, rw, rh)
                } else {
                    (cx - 20.0, cy - 20.0, 40.0, 40.0)
                };
                boxes.push(OverlayHitBox {
                    id: z.id.clone(),
                    kind: OverlayKind::ZoomFocusBadge,
                    x: bx,
                    y: by,
                    width: bw,
                    height: bh,
                    z_index: if is_selected { 910 } else { 900 },
                    text: Some(format!("{zs:.1}×")),
                });
            }
        }
        boxes.sort_by_key(|b| b.z_index);
        boxes
    }

    pub fn hit_test(&self, doc: &AxcutDocument, px: f32, py: f32) -> Option<OverlayHitBox> {
        let boxes = self.overlays(doc);
        hit_test_overlays(&boxes, px, py).cloned()
    }

    fn annotation_resize_handle_hit(
        &self,
        doc: &AxcutDocument,
        px: f32,
        py: f32,
    ) -> Option<(String, ResizeCorner)> {
        let boxes = self.overlays(doc);
        let hit_corner = |ob: &OverlayHitBox| -> Option<ResizeCorner> {
            if matches!(ob.kind, OverlayKind::ZoomFocusBadge) {
                return None;
            }
            let corners = [
                (ob.x + ob.width, ob.y + ob.height, ResizeCorner::Se),
                (ob.x, ob.y, ResizeCorner::Nw),
                (ob.x + ob.width, ob.y, ResizeCorner::Ne),
                (ob.x, ob.y + ob.height, ResizeCorner::Sw),
            ];
            for (cx, cy, corner) in corners {
                if (px - cx).abs() <= Self::ANN_RESIZE_HANDLE_PX
                    && (py - cy).abs() <= Self::ANN_RESIZE_HANDLE_PX
                {
                    return Some(corner);
                }
            }
            None
        };
        if let Some(sel_id) = self.selected_overlay_id.as_deref() {
            if let Some(ob) = boxes.iter().find(|b| b.id == sel_id) {
                if let Some(corner) = hit_corner(ob) {
                    return Some((ob.id.clone(), corner));
                }
            }
        }
        for ob in boxes.iter().rev() {
            if let Some(corner) = hit_corner(ob) {
                return Some((ob.id.clone(), corner));
            }
        }
        None
    }

    pub fn pick_drag_target(
        &self,
        doc: &AxcutDocument,
        px: f32,
        py: f32,
    ) -> Option<StageDragTarget> {
        if let Some((id, corner)) = self.annotation_resize_handle_hit(doc, px, py) {
            return Some(match corner {
                ResizeCorner::Se => StageDragTarget::AnnotationResize(id),
                other => StageDragTarget::AnnotationResizeCorner(id, other),
            });
        }
        if let Some(hit) = self.hit_test(doc, px, py) {
            return Some(match hit.kind {
                OverlayKind::ZoomFocusBadge => StageDragTarget::ZoomFocus(hit.id),
                _ => StageDragTarget::Annotation(hit.id),
            });
        }
        if let Some((nx, ny, nw, nh)) = self.pip_rect_norm {
            let vp = self.viewport();
            let rx = vp.x + nx * vp.width;
            let ry = vp.y + ny * vp.height;
            let rw = nw * vp.width;
            let rh = nh * vp.height;
            if px >= rx && px <= rx + rw && py >= ry && py <= ry + rh {
                return Some(StageDragTarget::Pip);
            }
        }
        None
    }

    pub fn apply_drag(
        &mut self,
        doc: &mut AxcutDocument,
        target: &StageDragTarget,
        dx_px: f32,
        dy_px: f32,
    ) -> bool {
        let reference = match target {
            StageDragTarget::Pip | StageDragTarget::ZoomFocus(_) => self.viewport(),
            StageDragTarget::Annotation(id)
            | StageDragTarget::AnnotationResize(id)
            | StageDragTarget::AnnotationResizeCorner(id, _) => {
                if dx_px == 0.0 && dy_px == 0.0 {
                    return false;
                }
                annotation_space::reanchor(doc, id, self.timeline_sec);
                self.annotation_reference(doc, id)
            }
        };
        let dx_norm = dx_px / reference.width.max(1.0);
        let dy_norm = dy_px / reference.height.max(1.0);
        match target {
            StageDragTarget::Pip => {
                if let Some((x, y, w, h)) = self.pip_rect_norm {
                    let nx = (x + dx_norm).clamp(0.0, (1.0 - w).max(0.0));
                    let ny = (y + dy_norm).clamp(0.0, (1.0 - h).max(0.0));
                    self.pip_rect_norm = Some((nx, ny, w, h));
                    let anchor = nearest_webcam_anchor(nx + w * 0.5, ny + h * 0.5);
                    set_legacy_editor_field(doc, "webcamAnchor", serde_json::json!(anchor));
                    return true;
                }
                false
            }
            StageDragTarget::ZoomFocus(id) => {
                if let Some(z) = doc.zoom_ranges.iter().find(|z| z.id == *id) {
                    if is_zoom_focus_auto(doc, z) {
                        return false;
                    }
                    let cx = z.focus.cx + dx_norm as f64;
                    let cy = z.focus.cy + dy_norm as f64;
                    return move_zoom_focus(doc, id, cx, cy);
                }
                false
            }
            StageDragTarget::Annotation(id) => {
                if let Some(a) = doc.annotations.iter().find(|a| a.id == *id) {
                    let nx = a.position.x + (dx_norm as f64) * 100.0;
                    let ny = a.position.y + (dy_norm as f64) * 100.0;
                    let aspect = f64::from(reference.width / reference.height.max(1.0));
                    return move_annotation_pct(doc, id, nx, ny, aspect);
                }
                false
            }
            StageDragTarget::AnnotationResize(id) => {
                self.apply_annotation_corner_resize(doc, id, ResizeCorner::Se, dx_norm, dy_norm)
            }
            StageDragTarget::AnnotationResizeCorner(id, corner) => {
                self.apply_annotation_corner_resize(doc, id, *corner, dx_norm, dy_norm)
            }
        }
    }

    fn apply_annotation_corner_resize(
        &mut self,
        doc: &mut AxcutDocument,
        id: &str,
        corner: ResizeCorner,
        dx_norm: f32,
        dy_norm: f32,
    ) -> bool {
        if let Some(a) = doc.annotations.iter_mut().find(|a| a.id == id) {
            let (start_font, start_h) = match self.ann_resize_anchor.as_ref() {
                Some((anchor_id, sf, sh)) if anchor_id == id => (*sf, *sh),
                _ => {
                    let sf = a.style.font_size;
                    let sh = a.size.height.max(1e-6);
                    self.ann_resize_anchor = Some((id.to_owned(), sf, sh));
                    (sf, sh)
                }
            };
            let dx_pct = (dx_norm as f64) * 100.0;
            let dy_pct = (dy_norm as f64) * 100.0;
            let min_s = 6.0;
            // An arrow's box may already pass the edges: a resize must not pull it back.
            let (min_x, min_y) = (a.position.x.min(0.0), a.position.y.min(0.0));
            let far_x = (a.position.x + a.size.width).max(100.0);
            let far_y = (a.position.y + a.size.height).max(100.0);
            match corner {
                ResizeCorner::Se => {
                    let max_w = (far_x - a.position.x).clamp(min_s, 100.0);
                    let max_h = (far_y - a.position.y).clamp(min_s, 100.0);
                    a.size.width = (a.size.width + dx_pct).clamp(min_s, max_w);
                    a.size.height = (a.size.height + dy_pct).clamp(min_s, max_h);
                }
                ResizeCorner::Ne => {
                    let bottom = (a.position.y + a.size.height).clamp(min_s, far_y);
                    let max_w = (far_x - a.position.x).clamp(min_s, 100.0);
                    a.size.width = (a.size.width + dx_pct).clamp(min_s, max_w);
                    let next_y = (a.position.y + dy_pct).clamp(min_y, bottom - min_s);
                    a.position.y = next_y;
                    a.size.height = (bottom - next_y).clamp(min_s, 100.0);
                }
                ResizeCorner::Sw => {
                    let right = (a.position.x + a.size.width).clamp(min_s, far_x);
                    let max_h = (far_y - a.position.y).clamp(min_s, 100.0);
                    let next_x = (a.position.x + dx_pct).clamp(min_x, right - min_s);
                    a.position.x = next_x;
                    a.size.width = (right - next_x).clamp(min_s, 100.0);
                    a.size.height = (a.size.height + dy_pct).clamp(min_s, max_h);
                }
                ResizeCorner::Nw => {
                    let right = (a.position.x + a.size.width).clamp(min_s, far_x);
                    let bottom = (a.position.y + a.size.height).clamp(min_s, far_y);
                    let next_x = (a.position.x + dx_pct).clamp(min_x, right - min_s);
                    let next_y = (a.position.y + dy_pct).clamp(min_y, bottom - min_s);
                    a.position.x = next_x;
                    a.position.y = next_y;
                    a.size.width = (right - next_x).clamp(min_s, 100.0);
                    a.size.height = (bottom - next_y).clamp(min_s, 100.0);
                }
            }
            if a.kind == AnnotationType::Text {
                a.style.font_size = scale_annotation_font_size(start_font, start_h, a.size.height);
            }
            return true;
        }
        false
    }

    pub fn clear_drag_anchors(&mut self) {
        self.ann_resize_anchor = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeCorner {
    Nw,
    Ne,
    Sw,
    Se,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageDragTarget {
    Pip,
    ZoomFocus(String),
    Annotation(String),
    AnnotationResize(String),
    AnnotationResizeCorner(String, ResizeCorner),
}

/// Resolve the hover cursor for the interactive stage overlay canvas.
pub fn stage_hover_cursor_name(
    model: &InteractiveStageModel,
    doc: &AxcutDocument,
    x: f32,
    y: f32,
) -> &'static str {
    match model.pick_drag_target(doc, x, y) {
        Some(StageDragTarget::AnnotationResize(_))
        | Some(StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Nw)) => "nwse-resize",
        Some(StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Ne))
        | Some(StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Sw)) => "nesw-resize",
        Some(StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Se)) => "nwse-resize",
        Some(_) => "grab",
        None => {
            if model.hit_test(doc, x, y).is_some() {
                "pointer"
            } else {
                "default"
            }
        }
    }
}

type StageDragLiveCallback = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

/// Interactive GTK4 preview host combining:
/// - `GtkPicture` (`StageGpuPaintable`) presenting a single SSOT composited `gdk4::Texture`
///   from `openscreen_compositor::Compositor` (Path A zero-copy DMA-BUF or Path B premultiplied
///   RGBA8 `gdk4::MemoryTexture`),
/// - `GtkGLArea` fallback, and
/// - A transparent gizmo-only `GtkOverlay` (`overlay_canvas`) drawing ONLY transient interactive
///   selection handles (selected zoom reticle, selected annotation box + resize knob, active PiP
///   drag ring) aligned to `Compositor::footage_quad()` -> 0 Cairo redraws/sec during playback.
pub struct InteractivePreviewStage {
    pub root: gtk4::Overlay,
    pub stack: gtk4::Stack,
    pub dmabuf_picture: gtk4::Picture,
    pub gl_area: gtk4::GLArea,
    pub overlay_canvas: gtk4::DrawingArea,
    pub model: Rc<RefCell<InteractiveStageModel>>,
    pub doc: Rc<RefCell<AxcutDocument>>,
    pub tokens: Rc<RefCell<ThemeTokens>>,
    pub latest_frame: Rc<RefCell<Option<DecodedFrame>>>,
    pub latest_webcam: Rc<RefCell<Option<DecodedFrame>>>,
    pub cursor_samples: Rc<RefCell<Arc<Vec<CursorPreviewSample>>>>,
    gpu_paintable: StageGpuPaintable,
    gpu_textures: Rc<RefCell<GpuStageTextures>>,
    latest_footage_quad: Rc<RefCell<Option<FootageQuad>>>,
    ssot_active: Rc<Cell<bool>>,
    has_composited_webcam: Rc<Cell<bool>>,
    last_composited_seq: Cell<u64>,
    last_uploaded_seq: Cell<u64>,
    last_uploaded_webcam_seq: Cell<u64>,
    on_stage_drag_live: StageDragLiveCallback,
    captions: gtk4::Label,
    cues: RefCell<Vec<CaptionCue>>,
    caption_memo: RefCell<CaptionMemoState>,
}

impl InteractivePreviewStage {
    pub fn new(
        doc: Rc<RefCell<AxcutDocument>>,
        tokens: Rc<RefCell<ThemeTokens>>,
        on_select: Rc<dyn Fn(Option<String>)>,
        on_stage_mutated: Rc<dyn Fn(bool)>,
    ) -> Self {
        let root = gtk4::Overlay::new();
        root.add_css_class("openscreen-stage");
        root.set_hexpand(true);
        root.set_vexpand(true);

        let stack = gtk4::Stack::new();
        stack.set_hexpand(true);
        stack.set_vexpand(true);

        let dmabuf_picture = gtk4::Picture::new();
        dmabuf_picture.set_can_shrink(true);
        dmabuf_picture.set_hexpand(true);
        dmabuf_picture.set_vexpand(true);
        dmabuf_picture.set_content_fit(gtk4::ContentFit::Fill);
        stack.add_named(&dmabuf_picture, Some("dmabuf"));

        let gl_area = gtk4::GLArea::new();
        gl_area.set_auto_render(true);
        gl_area.set_hexpand(true);
        gl_area.set_vexpand(true);
        gl_area.connect_render(|_area, _ctx| gtk4::glib::Propagation::Stop);
        stack.add_named(&gl_area, Some("gl"));
        stack.set_visible_child_name("dmabuf");

        root.set_child(Some(&stack));

        let overlay_canvas = gtk4::DrawingArea::new();
        overlay_canvas.set_hexpand(true);
        overlay_canvas.set_vexpand(true);
        mark_custom_cursor(&overlay_canvas);
        overlay_canvas.set_cursor_from_name(Some("default"));
        root.add_overlay(&overlay_canvas);

        let model = Rc::new(RefCell::new(InteractiveStageModel::default()));
        let latest_frame: Rc<RefCell<Option<DecodedFrame>>> = Rc::new(RefCell::new(None));
        let latest_webcam: Rc<RefCell<Option<DecodedFrame>>> = Rc::new(RefCell::new(None));
        let cursor_samples: Rc<RefCell<Arc<Vec<CursorPreviewSample>>>> =
            Rc::new(RefCell::new(Arc::new(Vec::new())));
        let gpu_textures: Rc<RefCell<GpuStageTextures>> =
            Rc::new(RefCell::new(GpuStageTextures::default()));
        let latest_footage_quad: Rc<RefCell<Option<FootageQuad>>> = Rc::new(RefCell::new(None));
        let ssot_active = Rc::new(Cell::new(false));
        let has_composited_webcam = Rc::new(Cell::new(false));
        let on_stage_drag_live: StageDragLiveCallback = Rc::new(RefCell::new(None));

        // SSOT GPU presentation layer on `dmabuf_picture`: draws ONLY the letterbox background,
        // subtle outer card shadow, rounded card clip, and the single composited `gdk4::Texture`
        // produced by `openscreen_compositor::Compositor` (ZERO duplicated GSK/Cairo effects).
        let gpu_paintable = {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let tex_ref = Rc::clone(&gpu_textures);
            let cam_flag = Rc::clone(&has_composited_webcam);
            let fallback_cam_ref = Rc::clone(&latest_webcam);
            StageGpuPaintable::new(move |snapshot, width, height| {
                if width <= 1.0 || height <= 1.0 {
                    return;
                }
                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();
                let textures = tex_ref.borrow();
                let has_cam = cam_flag.get() || fallback_cam_ref.borrow().is_some();

                let (vx, vy, vw, vh) = {
                    let mut m = model_ref.borrow_mut();
                    let (vx, vy, vw, vh) = compute_centered_composition_rect(width, height, &mut m);
                    let _ = sync_pip_hit_rect_norm(&doc_borrow, &mut m, has_cam, vx, vy, vw, vh);
                    (vx, vy, vw, vh)
                };

                // 1. Stage letterbox background on GPU.
                snapshot.append_color(
                    &rgba_from_tuple(tok.bg.to_cairo_tuple()),
                    &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );

                // 2. Soft outer drop shadow under composition card on GPU.
                let card_rect = graphene::Rect::new(vx as f32, vy as f32, vw as f32, vh as f32);
                let card_rrect = gsk::RoundedRect::from_rect(card_rect, 16.0);
                snapshot.append_outset_shadow(
                    &card_rrect,
                    &gdk::RGBA::new(0.0, 0.0, 0.0, 0.34),
                    0.0,
                    6.0,
                    0.0,
                    12.0,
                );

                // 3. Single composited SSOT `gdk4::Texture` inside rounded composition viewport.
                snapshot.push_rounded_clip(&card_rrect);
                if let Some(composited_tex) = textures.composited.as_ref() {
                    snapshot.append_scaled_texture(
                        composited_tex,
                        gsk::ScalingFilter::Linear,
                        &card_rect,
                    );
                } else if let Some(fallback_tex) = textures.fallback_screen.as_ref() {
                    // Emergency no-Vulkan / no-lavapipe fallback: show raw decoded frame cleanly.
                    snapshot
                        .append_color(&rgba_from_tuple(tok.surface_1.to_cairo_tuple()), &card_rect);
                    snapshot.append_scaled_texture(
                        fallback_tex,
                        gsk::ScalingFilter::Linear,
                        &card_rect,
                    );
                } else {
                    snapshot
                        .append_color(&rgba_from_tuple(tok.surface_1.to_cairo_tuple()), &card_rect);
                }
                snapshot.pop();
            })
        };
        dmabuf_picture.set_paintable(Some(&gpu_paintable));

        // Transparent gizmo-only Cairo overlay: NEVER renders video, wallpaper, cursors, device
        // frames, or annotation bodies (all owned 100% by `openscreen_compositor::Compositor`).
        // Draws ONLY transient interactive selection handles -> 0 Cairo redraws/sec during playback!
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let fq_ref = Rc::clone(&latest_footage_quad);
            let cam_flag = Rc::clone(&has_composited_webcam);
            let fallback_cam_ref = Rc::clone(&latest_webcam);
            overlay_canvas.set_draw_func(move |_area, cr, width, height| {
                let doc_is_empty = doc_ref.borrow().timeline.clips.is_empty();
                if doc_is_empty {
                    let wf = width as f64;
                    let hf = height as f64;
                    cr.select_font_face(
                        "Sans",
                        gtk4::cairo::FontSlant::Normal,
                        gtk4::cairo::FontWeight::Bold,
                    );
                    cr.set_font_size(15.0);
                    cr.set_source_rgba(0.82, 0.86, 0.92, 0.88);
                    let title = "No clips yet";
                    if let Ok(ext) = cr.text_extents(title) {
                        cr.move_to((wf - ext.width()) * 0.5, hf * 0.5 - 6.0);
                        let _ = cr.show_text(title);
                    }
                    cr.select_font_face(
                        "Sans",
                        gtk4::cairo::FontSlant::Normal,
                        gtk4::cairo::FontWeight::Normal,
                    );
                    cr.set_font_size(12.0);
                    cr.set_source_rgba(0.58, 0.64, 0.72, 0.78);
                    let sub = "Import media or start a recording to begin editing.";
                    if let Ok(ext) = cr.text_extents(sub) {
                        cr.move_to((wf - ext.width()) * 0.5, hf * 0.5 + 16.0);
                        let _ = cr.show_text(sub);
                    }
                    return;
                }
                let mut m = model_ref.borrow_mut();
                let (vx, vy, vw, vh) =
                    compute_centered_composition_rect(width as f64, height as f64, &mut m);
                let has_selected = m.selected_overlay_id.is_some();
                let is_pip_drag = m.pip_dragging;
                if !has_selected && !is_pip_drag {
                    return;
                }

                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();
                let has_cam = cam_flag.get() || fallback_cam_ref.borrow().is_some();
                let pip_rect = sync_pip_hit_rect_norm(&doc_borrow, &mut m, has_cam, vx, vy, vw, vh);
                let vp = m.viewport();
                let (fx, fy, fw, fh) = footage_rect_in_stage(vp, *fq_ref.borrow());
                let overlays = m.overlays(&doc_borrow);

                let _ = cr.save();
                rounded_rect(cr, vx, vy, vw, vh, 16.0);
                cr.clip();

                // 1. Selected Zoom Region reticle + focus crosshair aligned to `footage_quad()`
                //    (hidden when focus mode is `Auto` or project-level `autoFocusAll` is enabled).
                if let Some(sel_id) = m.selected_overlay_id.as_deref() {
                    if let Some(z) = doc_borrow
                        .zoom_ranges
                        .iter()
                        .find(|z| z.id == sel_id && !is_zoom_focus_auto(&doc_borrow, z))
                    {
                        let zs = effective_zoom_scale(z.depth, z.custom_scale);
                        let rw = (fw / zs).clamp(32.0, fw.max(32.0));
                        let rh = (fh / zs).clamp(32.0, fh.max(32.0));
                        let rx =
                            (fx + z.focus.cx * fw - rw * 0.5).clamp(fx, (fx + fw - rw).max(fx));
                        let ry =
                            (fy + z.focus.cy * fh - rh * 0.5).clamp(fy, (fy + fh - rh).max(fy));
                        cr.set_source_rgba(0.06, 0.72, 0.50, 0.78);
                        cr.set_line_width(1.6);
                        rounded_rect(cr, rx, ry, rw, rh, 6.0);
                        let _ = cr.stroke();
                        let fcx = rx + rw * 0.5;
                        let fcy = ry + rh * 0.5;
                        cr.set_source_rgba(0.06, 0.72, 0.50, 0.94);
                        cr.set_line_width(1.6);
                        cr.arc(fcx, fcy, 10.0, 0.0, std::f64::consts::TAU);
                        let _ = cr.stroke();
                        cr.move_to(fcx - 16.0, fcy);
                        cr.line_to(fcx - 5.0, fcy);
                        cr.move_to(fcx + 5.0, fcy);
                        cr.line_to(fcx + 16.0, fcy);
                        cr.move_to(fcx, fcy - 16.0);
                        cr.line_to(fcx, fcy - 5.0);
                        cr.move_to(fcx, fcy + 5.0);
                        cr.line_to(fcx, fcy + 16.0);
                        let _ = cr.stroke();
                        cr.arc(fcx, fcy, 2.8, 0.0, std::f64::consts::TAU);
                        let _ = cr.fill();
                        let badge = format!("{zs:.1}×");
                        cr.set_source_rgba(0.04, 0.07, 0.10, 0.84);
                        rounded_rect(cr, rx + 8.0, ry + 8.0, 44.0, 20.0, 6.0);
                        let _ = cr.fill();
                        cr.set_source_rgba(0.20, 0.88, 0.64, 0.98);
                        cr.set_font_size(11.0);
                        cr.move_to(rx + 15.0, ry + 22.0);
                        let _ = cr.show_text(&badge);
                    }
                }

                // 2. Active PiP drag brand outline.
                if is_pip_drag {
                    if let Some((rx, ry, pip_w, pip_h, pip_rad)) = pip_rect {
                        let (r, g, b, a) = tok.brand.to_cairo_tuple();
                        cr.set_source_rgba(r, g, b, a);
                        cr.set_line_width(2.0);
                        rounded_rect(cr, rx, ry, pip_w, pip_h, pip_rad);
                        let _ = cr.stroke();
                    }
                }

                let _ = cr.restore();

                // 3. Interactive selection outline + bottom-right resize knob for selected annotations.
                for ob in overlays {
                    let selected = m.selected_overlay_id.as_deref() == Some(ob.id.as_str());
                    if matches!(ob.kind, OverlayKind::ZoomFocusBadge) || !selected {
                        continue;
                    }
                    let color = match ob.kind {
                        OverlayKind::ZoomFocusBadge => tok.zoom,
                        OverlayKind::BlurAnnotation => tok.danger,
                        _ => tok.annotation,
                    };
                    let (r, g, b, a) = color.to_cairo_tuple();
                    cr.set_source_rgba(r, g, b, a);
                    cr.set_line_width(2.0);
                    rounded_rect(
                        cr,
                        ob.x as f64,
                        ob.y as f64,
                        ob.width as f64,
                        ob.height as f64,
                        6.0,
                    );
                    let _ = cr.stroke();
                    for (cx, cy) in [
                        (ob.x as f64, ob.y as f64),
                        ((ob.x + ob.width) as f64, ob.y as f64),
                        (ob.x as f64, (ob.y + ob.height) as f64),
                        ((ob.x + ob.width) as f64, (ob.y + ob.height) as f64),
                    ] {
                        let hx = cx - 5.0;
                        let hy = cy - 5.0;
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                        rounded_rect(cr, hx, hy, 10.0, 10.0, 2.5);
                        let _ = cr.fill_preserve();
                        cr.set_source_rgba(r, g, b, a);
                        cr.set_line_width(1.6);
                        let _ = cr.stroke();
                    }
                }
            });
        }

        // Interactive click + drag gestures for PiP webcam / zoom focus / annotations
        // grouped so click and drag never fight each other, with live hover/drag cursors.
        let last_stage_cur = Rc::new(Cell::new("default"));
        let apply_stage_cur: Rc<dyn Fn(&'static str)> = {
            let slot = Rc::clone(&last_stage_cur);
            let cv = overlay_canvas.clone();
            Rc::new(move |name: &'static str| {
                if slot.replace(name) != name {
                    cv.set_cursor_from_name(Some(name));
                }
            })
        };

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let canvas_ref = overlay_canvas.clone();
            let select_cb = Rc::clone(&on_select);
            click.connect_pressed(move |_gesture, _n, x, y| {
                let hit_id = {
                    let m = model_ref.borrow();
                    let d = doc_ref.borrow();
                    m.annotation_resize_handle_hit(&d, x as f32, y as f32)
                        .map(|(id, _)| id)
                        .or_else(|| m.hit_test(&d, x as f32, y as f32).map(|h| h.id))
                };
                model_ref.borrow_mut().selected_overlay_id = hit_id.clone();
                select_cb(hit_id);
                canvas_ref.queue_draw();
            });
        }

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let active_drag: Rc<RefCell<Option<(StageDragTarget, f64, f64)>>> =
            Rc::new(RefCell::new(None));
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let drag_ref = Rc::clone(&active_drag);
            let mut_cb = Rc::clone(&on_stage_mutated);
            let select_cb = Rc::clone(&on_select);
            let canvas_ref = overlay_canvas.clone();
            let set_cur = Rc::clone(&apply_stage_cur);
            drag.connect_drag_begin(move |g, start_x, start_y| {
                let target = {
                    let m = model_ref.borrow();
                    let d = doc_ref.borrow();
                    m.pick_drag_target(&d, start_x as f32, start_y as f32)
                };
                if let Some(t) = target {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    let selected_id = match &t {
                        StageDragTarget::Annotation(id)
                        | StageDragTarget::AnnotationResize(id)
                        | StageDragTarget::AnnotationResizeCorner(id, _)
                        | StageDragTarget::ZoomFocus(id) => Some(id.clone()),
                        StageDragTarget::Pip => None,
                    };
                    {
                        let mut m = model_ref.borrow_mut();
                        m.clear_drag_anchors();
                        if matches!(t, StageDragTarget::Pip) {
                            m.pip_dragging = true;
                        }
                        if let Some(ref sid) = selected_id {
                            m.selected_overlay_id = Some(sid.clone());
                        }
                    }
                    if let Some(sid) = selected_id {
                        select_cb(Some(sid));
                        canvas_ref.queue_draw();
                    }
                    mut_cb(false); // push undo snapshot before mutating document
                    let drag_cur = match t {
                        StageDragTarget::AnnotationResize(_)
                        | StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Nw)
                        | StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Se) => {
                            "nwse-resize"
                        }
                        StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Ne)
                        | StageDragTarget::AnnotationResizeCorner(_, ResizeCorner::Sw) => {
                            "nesw-resize"
                        }
                        _ => "grabbing",
                    };
                    *drag_ref.borrow_mut() = Some((t, 0.0, 0.0));
                    set_cur(drag_cur);
                }
            });
        }
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let drag_ref = Rc::clone(&active_drag);
            let canvas_ref = overlay_canvas.clone();
            let paint_ref = gpu_paintable.clone();
            let drag_live_ref = Rc::clone(&on_stage_drag_live);
            drag.connect_drag_update(move |_g, offset_x, offset_y| {
                let mut guard = drag_ref.borrow_mut();
                if let Some((target, last_x, last_y)) = guard.as_mut() {
                    let dx = (offset_x - *last_x) as f32;
                    let dy = (offset_y - *last_y) as f32;
                    *last_x = offset_x;
                    *last_y = offset_y;
                    let changed = {
                        let mut m = model_ref.borrow_mut();
                        let mut d = doc_ref.borrow_mut();
                        m.apply_drag(&mut d, target, dx, dy)
                    };
                    if changed {
                        if let Some(cb) = drag_live_ref.borrow().as_ref() {
                            cb();
                        }
                        if matches!(target, StageDragTarget::Pip | StageDragTarget::ZoomFocus(_)) {
                            paint_ref.invalidate_contents();
                        }
                        canvas_ref.queue_draw();
                    }
                }
            });
        }
        {
            let model_ref = Rc::clone(&model);
            let drag_ref = Rc::clone(&active_drag);
            let mut_cb = Rc::clone(&on_stage_mutated);
            let set_cur = Rc::clone(&apply_stage_cur);
            let canvas_ref = overlay_canvas.clone();
            let paint_ref = gpu_paintable.clone();
            drag.connect_drag_end(move |_g, _ox, _oy| {
                model_ref.borrow_mut().clear_drag_anchors();
                if let Some((target, _, _)) = drag_ref.borrow_mut().take() {
                    if matches!(target, StageDragTarget::Pip) {
                        model_ref.borrow_mut().pip_dragging = false;
                        paint_ref.invalidate_contents();
                        canvas_ref.queue_draw();
                    }
                    mut_cb(true); // mark document dirty & sync Inspector after drag completes
                }
                set_cur("default");
            });
        }
        {
            let model_ref = Rc::clone(&model);
            let drag_ref = Rc::clone(&active_drag);
            let set_cur = Rc::clone(&apply_stage_cur);
            let canvas_ref = overlay_canvas.clone();
            let paint_ref = gpu_paintable.clone();
            drag.connect_cancel(move |_g, _seq| {
                model_ref.borrow_mut().clear_drag_anchors();
                if let Some((StageDragTarget::Pip, _, _)) = drag_ref.borrow_mut().take() {
                    model_ref.borrow_mut().pip_dragging = false;
                    paint_ref.invalidate_contents();
                    canvas_ref.queue_draw();
                }
                set_cur("default");
            });
        }
        overlay_canvas.add_controller(click.clone());
        overlay_canvas.add_controller(drag.clone());
        drag.group_with(&click);

        {
            let motion = gtk4::EventControllerMotion::new();
            {
                let model_ref = Rc::clone(&model);
                let doc_ref = Rc::clone(&doc);
                let drag_ref = Rc::clone(&active_drag);
                let set_cur = Rc::clone(&apply_stage_cur);
                motion.connect_motion(move |_, x, y| {
                    if drag_ref.borrow().is_some() {
                        return;
                    }
                    let m = model_ref.borrow();
                    let d = doc_ref.borrow();
                    set_cur(stage_hover_cursor_name(&m, &d, x as f32, y as f32));
                });
            }
            {
                let drag_ref = Rc::clone(&active_drag);
                let set_cur = Rc::clone(&apply_stage_cur);
                motion.connect_leave(move |_| {
                    if drag_ref.borrow().is_none() {
                        set_cur("default");
                    }
                });
            }
            overlay_canvas.add_controller(motion);
        }

        let captions = gtk4::Label::new(None);
        captions.set_can_target(false);
        captions.set_wrap(true);
        captions.set_justify(gtk4::Justification::Center);
        captions.set_halign(gtk4::Align::Center);
        captions.set_visible(false);
        root.add_overlay(&captions);

        let stage = Self {
            captions,
            cues: RefCell::default(),
            caption_memo: RefCell::default(),
            root,
            stack,
            dmabuf_picture,
            gl_area,
            overlay_canvas,
            model,
            doc,
            tokens,
            latest_frame,
            latest_webcam,
            cursor_samples,
            gpu_paintable,
            gpu_textures,
            latest_footage_quad,
            ssot_active,
            has_composited_webcam,
            last_composited_seq: Cell::new(0),
            last_uploaded_seq: Cell::new(0),
            last_uploaded_webcam_seq: Cell::new(0),
            on_stage_drag_live,
        };
        stage.refresh_document(&stage.doc.borrow());
        stage
    }

    /// Register a live re-compose callback fired during interactive PiP/zoom/annotation drags.
    pub fn set_on_stage_drag_live(&self, cb: Rc<dyn Fn()>) {
        *self.on_stage_drag_live.borrow_mut() = Some(cb);
    }

    /// Returns `true` once SSOT `openscreen_compositor::Compositor` frames are driving the stage.
    pub fn is_ssot_active(&self) -> bool {
        self.ssot_active.get()
    }

    /// Invalidate both the GPU `StageGpuPaintable` presentation layer and the vector gizmo overlay.
    pub fn queue_redraw(&self) {
        self.gpu_paintable.invalidate_contents();
        self.overlay_canvas.queue_draw();
    }

    /// Only returns `true` while a transient interactive gizmo (selected zoom reticle, selected
    /// annotation handles, or active PiP drag ring) is visible — 0 Cairo redraws/sec during playback.
    fn has_dynamic_gizmo_overlay(&self) -> bool {
        let m = self.model.borrow();
        m.selected_overlay_id.is_some() || m.pip_dragging
    }

    pub fn refresh_document(&self, doc: &AxcutDocument) {
        let (w, h) = crate::exporter::dimensions_for(doc, crate::ui_state::UiExportQuality::Source);
        {
            let mut model = self.model.borrow_mut();
            model.scene_w = w as f32;
            model.scene_h = h as f32;
        }
        self.refresh_captions(doc);
        self.queue_redraw();
    }

    fn refresh_captions(&self, doc: &AxcutDocument) {
        let settings = read_caption_settings(doc);
        self.captions.set_visible(false);
        self.captions.set_text("");
        self.cues.borrow_mut().clear();
        let enabled = settings.enabled;
        let cues = if enabled {
            raw_caption_cues(doc, &settings)
        } else {
            Vec::new()
        };
        self.caption_memo.borrow_mut().refresh_settings(settings);
        if !enabled || self.ssot_active.get() {
            return;
        }
        self.cues.replace(cues);
        self.show_caption(self.model.borrow().timeline_sec);
    }

    fn show_caption(&self, sec: f64) {
        // In SSOT mode, `openscreen_compositor::Compositor` already renders captions pixel-for-pixel.
        if self.ssot_active.get() {
            if self.captions.get_visible() {
                self.captions.set_visible(false);
            }
            return;
        }
        let cues = self.cues.borrow();
        if cues.is_empty() {
            let mut memo = self.caption_memo.borrow_mut();
            if memo.last_visible {
                memo.last_visible = false;
                memo.last_cue_id = None;
                memo.last_cue_text = None;
                self.captions.set_visible(false);
            }
            return;
        }
        let action = self.caption_memo.borrow_mut().compute_update(
            &cues,
            sec,
            self.root.width(),
            self.root.height(),
        );
        match action {
            CaptionUpdateAction::Unchanged => {}
            CaptionUpdateAction::Hide => {
                self.captions.set_visible(false);
            }
            CaptionUpdateAction::Show {
                relayout,
                inset_x,
                inset_y,
                top,
                anchor_h,
                markup,
            } => {
                if relayout {
                    self.captions.set_margin_top(if top { inset_y } else { 0 });
                    self.captions
                        .set_margin_bottom(if top { 0 } else { inset_y });
                    self.captions.set_valign(if top {
                        gtk4::Align::Start
                    } else {
                        gtk4::Align::End
                    });
                    match anchor_h.as_str() {
                        "left" => {
                            self.captions.set_halign(gtk4::Align::Start);
                            self.captions.set_margin_start(inset_x);
                            self.captions.set_margin_end(16);
                        }
                        "right" => {
                            self.captions.set_halign(gtk4::Align::End);
                            self.captions.set_margin_start(16);
                            self.captions.set_margin_end(inset_x);
                        }
                        _ => {
                            self.captions.set_halign(gtk4::Align::Center);
                            self.captions.set_margin_start(16);
                            self.captions.set_margin_end(16);
                        }
                    }
                }
                if let Some(m) = markup {
                    self.captions.set_markup(&m);
                }
                if !self.captions.get_visible() {
                    self.captions.set_visible(true);
                }
            }
        }
    }

    /// Clear all composited frames, fallback frames, selection, and captions (New Project / empty).
    pub fn clear_frames(&self) {
        self.last_composited_seq.set(0);
        self.last_uploaded_seq.set(0);
        self.last_uploaded_webcam_seq.set(0);
        self.ssot_active.set(false);
        self.has_composited_webcam.set(false);
        *self.latest_footage_quad.borrow_mut() = None;
        *self.latest_frame.borrow_mut() = None;
        *self.latest_webcam.borrow_mut() = None;
        *self.cursor_samples.borrow_mut() = Arc::new(Vec::new());
        {
            let mut tex = self.gpu_textures.borrow_mut();
            tex.composited = None;
            tex.fallback_screen = None;
        }
        {
            let mut m = self.model.borrow_mut();
            m.timeline_sec = 0.0;
            m.selected_overlay_id = None;
        }
        self.cues.borrow_mut().clear();
        self.caption_memo.borrow_mut().clear();
        self.captions.set_text("");
        self.captions.set_visible(false);
        self.queue_redraw();
    }

    /// Present a composited SSOT frame from [`crate::compositor_bridge::AsyncCompositorWorker`]:
    /// - **Path A**: Zero-copy Vulkan DMA-BUF import (`DRM_FORMAT_ABGR8888` + `DRM_FORMAT_MOD_LINEAR`
    ///   + premultiplied RGBA8) via `DmabufTextureBuilder::build_with_release_func` holding the slot lease.
    /// - **Path B**: Zero-clone `gdk::MemoryTexture` (`MemoryFormat::R8g8b8a8Premultiplied`) on
    ///   `llvmpipe`/Xvfb/fallback hosts.
    ///
    /// Never switches the stack to `GtkGLArea`: if DMA-BUF import is unsupported or errors, returns
    /// [`PresentCompositedOutcome::DmabufRejected`] so the worker downgrades cleanly to Path B.
    pub fn present_composited_frame(&self, frame: CompositedFrame) -> PresentCompositedOutcome {
        if self.last_composited_seq.get() == frame.seq {
            return PresentCompositedOutcome::Unchanged;
        }
        let CompositedFrame {
            width,
            height,
            scene_w,
            scene_h,
            seq,
            footage_quad,
            has_webcam,
            payload,
            ..
        } = frame;

        let (tex, used_dmabuf) = match payload {
            CompositedFramePayload::Dmabuf {
                lease,
                stride,
                fourcc,
                modifier,
            } => {
                let Some(display) = gdk::Display::default() else {
                    return PresentCompositedOutcome::DmabufRejected;
                };
                if !display.dmabuf_formats().contains(fourcc, modifier) {
                    return PresentCompositedOutcome::DmabufRejected;
                }
                let builder = gdk::DmabufTextureBuilder::new();
                builder.set_display(&display);
                builder.set_width(width);
                builder.set_height(height);
                builder.set_fourcc(fourcc);
                builder.set_modifier(modifier);
                builder.set_premultiplied(true);
                builder.set_n_planes(1);
                builder.set_fd(0, lease.fd());
                builder.set_offset(0, 0);
                builder.set_stride(0, stride);
                // SAFETY: `lease` holds `Arc<ExportableStaging>` (keeping the DMA-BUF fd open and
                // protecting the slot from worker reuse via `Arc::strong_count > 1`) and `Arc<Gpu>`
                // until GTK invokes the release closure.
                match unsafe { builder.build_with_release_func(move || drop(lease)) } {
                    Ok(t) => (t, true),
                    Err(err) => {
                        eprintln!(
                            "[gpu-surface] DmabufTextureBuilder::build_with_release_func failed \
                             (downgrading to RGBA8 MemoryTexture): {err}"
                        );
                        return PresentCompositedOutcome::DmabufRejected;
                    }
                }
            }
            CompositedFramePayload::RgbaCpu { rgba } => {
                let stride = (width as usize).saturating_mul(4);
                let required = stride.saturating_mul(height as usize);
                if width == 0 || height == 0 || rgba.len() < required {
                    return PresentCompositedOutcome::Unchanged;
                }
                let bytes = glib::Bytes::from_owned(SharedRgbaBytes(rgba));
                let mem_tex = gdk::MemoryTexture::new(
                    width as i32,
                    height as i32,
                    gdk::MemoryFormat::R8g8b8a8Premultiplied,
                    &bytes,
                    stride,
                )
                .upcast::<gdk::Texture>();
                (mem_tex, false)
            }
        };

        self.last_composited_seq.set(seq);
        self.ssot_active.set(true);
        self.has_composited_webcam.set(has_webcam);
        *self.latest_footage_quad.borrow_mut() = footage_quad;
        self.gpu_textures.borrow_mut().composited = Some(tex);
        {
            let mut m = self.model.borrow_mut();
            m.scene_w = scene_w.max(2) as f32;
            m.scene_h = scene_h.max(2) as f32;
            if used_dmabuf {
                m.mode = SurfaceRenderMode::VulkanDmabufZeroCopy;
            }
        }
        if self.captions.get_visible() {
            self.captions.set_visible(false);
        }
        if self.stack.visible_child_name().as_deref() != Some("dmabuf") {
            self.stack.set_visible_child_name("dmabuf");
        }
        self.gpu_paintable.invalidate_contents();
        if self.has_dynamic_gizmo_overlay() {
            self.overlay_canvas.queue_draw();
        }
        PresentCompositedOutcome::Updated
    }

    /// Update raw decoded frames (used for Edit Clip / Inspector webcam crop dialogs and emergency
    /// no-Vulkan fallback when [`crate::compositor_bridge::AsyncCompositorWorker::is_available`] is
    /// `false`). When SSOT compositing is active, raw screen frames never override `composited`.
    pub fn update_decoded_frames(
        &self,
        frame: Option<DecodedFrame>,
        webcam: Option<DecodedFrame>,
        cursor: Arc<Vec<CursorPreviewSample>>,
    ) -> bool {
        let mut gpu_changed = false;
        let ssot = self.ssot_active.get();

        if let Some(f) = frame {
            if self.last_uploaded_seq.get() != f.seq {
                self.last_uploaded_seq.set(f.seq);
                if !ssot {
                    let stride = (f.width as usize).saturating_mul(4);
                    let tex_opt = if f.width > 0
                        && f.height > 0
                        && f.bgra.len() >= stride.saturating_mul(f.height as usize)
                    {
                        let bytes = glib::Bytes::from_owned(f.as_shared_bytes());
                        Some(
                            gdk::MemoryTexture::new(
                                f.width as i32,
                                f.height as i32,
                                gdk::MemoryFormat::B8g8r8a8Premultiplied,
                                &bytes,
                                stride,
                            )
                            .upcast::<gdk::Texture>(),
                        )
                    } else {
                        None
                    };
                    self.gpu_textures.borrow_mut().fallback_screen = tex_opt;
                    gpu_changed = true;
                }
                *self.latest_frame.borrow_mut() = Some(f);
            }
        } else if self.latest_frame.borrow().is_some() {
            self.last_uploaded_seq.set(0);
            *self.latest_frame.borrow_mut() = None;
            self.gpu_textures.borrow_mut().fallback_screen = None;
            if !ssot {
                gpu_changed = true;
            }
        }

        let mut webcam_changed = false;
        if let Some(cam) = webcam {
            if self.last_uploaded_webcam_seq.get() != cam.seq {
                self.last_uploaded_webcam_seq.set(cam.seq);
                *self.latest_webcam.borrow_mut() = Some(cam);
                webcam_changed = true;
            }
        } else if self.latest_webcam.borrow().is_some() {
            self.last_uploaded_webcam_seq.set(0);
            *self.latest_webcam.borrow_mut() = None;
            webcam_changed = true;
        }

        if !Arc::ptr_eq(&self.cursor_samples.borrow(), &cursor) {
            *self.cursor_samples.borrow_mut() = cursor;
        }

        if gpu_changed {
            self.gpu_paintable.invalidate_contents();
        }
        gpu_changed || webcam_changed
    }

    pub fn present_dmabuf_frame(&self, frame: &DmabufFrameDesc) -> Result<SurfaceRenderMode> {
        let Some(display) = gdk::Display::default() else {
            self.switch_to_gl_fallback();
            return Ok(SurfaceRenderMode::GlAreaFallback);
        };
        if !frame.is_supported_on_display(&display) {
            self.switch_to_gl_fallback();
            return Ok(SurfaceRenderMode::GlAreaFallback);
        }
        // SAFETY: caller owns/retains DMA-BUF FDs across texture import.
        let tex = unsafe { frame.build_gdk_texture(&display) }?;
        self.gpu_textures.borrow_mut().composited = Some(tex);
        self.ssot_active.set(true);
        self.dmabuf_picture.set_paintable(Some(&self.gpu_paintable));
        self.gpu_paintable.invalidate_contents();
        self.stack.set_visible_child_name("dmabuf");
        self.model.borrow_mut().mode = SurfaceRenderMode::VulkanDmabufZeroCopy;
        Ok(SurfaceRenderMode::VulkanDmabufZeroCopy)
    }

    pub fn switch_to_gl_fallback(&self) {
        self.stack.set_visible_child_name("gl");
        self.model.borrow_mut().mode = SurfaceRenderMode::GlAreaFallback;
        self.gl_area.queue_render();
    }

    pub fn set_timeline_sec(&self, sec: f64) {
        {
            let mut m = self.model.borrow_mut();
            if (m.timeline_sec - sec).abs() < 1e-6 {
                return;
            }
            m.timeline_sec = sec;
        }
        self.show_caption(sec);
        if !self.ssot_active.get() {
            self.gpu_paintable.invalidate_contents();
        }
        if self.has_dynamic_gizmo_overlay() {
            self.overlay_canvas.queue_draw();
        }
    }

    pub fn set_selected_overlay(&self, id: Option<String>) {
        self.model.borrow_mut().selected_overlay_id = id;
        self.overlay_canvas.queue_draw();
    }
}

fn rgba_from_tuple((r, g, b, a): (f64, f64, f64, f64)) -> gdk::RGBA {
    gdk::RGBA::new(r as f32, g as f32, b as f32, a as f32)
}

/// Use the same portable asset roots as the native exporter and the CLI.
pub fn resolve_wallpaper_path(spec: &str) -> Option<PathBuf> {
    let path = PathBuf::from(openscreen_app::settings_store::resolve_bundled_asset_path(
        spec,
    ));
    path.is_file().then_some(path)
}

fn rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let deg = std::f64::consts::PI / 180.0;
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -90.0 * deg, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, 90.0 * deg);
    cr.arc(x + rad, y + h - rad, rad, 90.0 * deg, 180.0 * deg);
    cr.arc(x + rad, y + rad, rad, 180.0 * deg, 270.0 * deg);
    cr.close_path();
}

pub(crate) fn parse_hex_rgb(spec: &str) -> Option<(f64, f64, f64)> {
    let hex = spec.trim().strip_prefix('#')?;
    if hex.len() == 3 {
        let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
        return Some((r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0));
    }
    if hex.len() >= 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some((r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0));
    }
    None
}

pub(crate) type LinearGradientSpec = (f64, Vec<(f64, f64, f64)>);

pub(crate) fn parse_linear_gradient_spec(
    spec: &str,
    grad_obj: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Option<LinearGradientSpec> {
    if let Some(obj) = grad_obj {
        let angle = obj
            .get("angleDeg")
            .and_then(|v| v.as_f64())
            .unwrap_or(135.0);
        let stops: Vec<(f64, f64, f64)> = obj
            .get("stops")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().and_then(parse_hex_rgb))
                    .collect()
            })
            .unwrap_or_default();
        if stops.len() >= 2 {
            return Some((angle, stops));
        }
    }
    let parsed = openscreen_core::style_math::parse_css_gradient_stops_and_angle(spec)?;
    let unpack = |rgb: u32| -> (f64, f64, f64) {
        (
            ((rgb >> 16) & 0xff) as f64 / 255.0,
            ((rgb >> 8) & 0xff) as f64 / 255.0,
            (rgb & 0xff) as f64 / 255.0,
        )
    };
    Some((
        parsed.angle_deg as f64,
        vec![unpack(parsed.start_rgb), unpack(parsed.end_rgb)],
    ))
}

pub(crate) fn paint_linear_gradient(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle_deg: f64,
    stops: &[(f64, f64, f64)],
) {
    let rad = (angle_deg - 90.0).to_radians();
    let dx = rad.cos();
    let dy = rad.sin();
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let half = ((w * dx.abs()) + (h * dy.abs())) * 0.5;
    let grad = gtk4::cairo::LinearGradient::new(
        cx - dx * half,
        cy - dy * half,
        cx + dx * half,
        cy + dy * half,
    );
    let last = (stops.len().saturating_sub(1)).max(1) as f64;
    for (i, &(r, g, b)) in stops.iter().enumerate() {
        grad.add_color_stop_rgb(i as f64 / last, r, g, b);
    }
    let _ = cr.set_source(&grad);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
}

pub(crate) fn resolve_active_camera_preset(doc: &AxcutDocument, timeline_sec: f64) -> String {
    let t_ms = timeline_sec * 1000.0;
    if let Some(regions) = &doc.layout_regions {
        if let Some(r) = regions
            .iter()
            .find(|r| t_ms >= r.start_ms && t_ms <= r.end_ms)
        {
            return r.preset.as_str().to_string();
        }
    }
    let le = doc.legacy_editor.as_ref();
    if let Some(preset) = le
        .and_then(|v| v.get("webcamLayoutPreset"))
        .and_then(|v| v.as_str())
    {
        return preset.to_string();
    }
    let show = le
        .and_then(|v| v.get("showWebcam"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if show {
        LayoutPreset::PictureInPicture.as_str().to_string()
    } else {
        LayoutPreset::NoWebcam.as_str().to_string()
    }
}

fn anchor_rect_in_bounds(
    anchor: &str,
    bounds: (f64, f64, f64, f64),
    size: (f64, f64),
) -> (f64, f64) {
    let (bx, by, bw, bh) = bounds;
    let (w, h) = size;
    let x = match anchor {
        "top-left" | "left" | "bottom-left" => bx,
        "top" | "center" | "bottom" => bx + (bw - w) * 0.5,
        _ => bx + (bw - w),
    };
    let y = match anchor {
        "top-left" | "top" | "top-right" => by,
        "left" | "center" | "right" => by + (bh - h) * 0.5,
        _ => by + (bh - h),
    };
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AnnotationStyle, AnnotationType, AxcutAnnotationRegion,
        AxcutZoomRegion, FontStyleKind, FontWeightKind, Point2D, Size2D, TextAlignKind,
        TextDecorationKind, ZoomFocus,
    };

    #[test]
    fn vulkan_dmabuf_handle_validates_with_openscreen_core() {
        let invalid = ZeroCopySurfaceHandle::VulkanDmabuf {
            dmabuf_fd: -1,
            vk_device: 0,
            width: 1920,
            height: 1080,
            fourcc: DRM_FORMAT_ARGB8888,
            modifier: DRM_FORMAT_MOD_LINEAR,
            scale_factor: 1.0,
        };
        assert!(invalid.validate().is_err());

        let valid = ZeroCopySurfaceHandle::VulkanDmabuf {
            dmabuf_fd: 7,
            vk_device: 0xdead_beef,
            width: 1920,
            height: 1080,
            fourcc: DRM_FORMAT_ARGB8888,
            modifier: DRM_FORMAT_MOD_LINEAR,
            scale_factor: 2.0,
        };
        assert!(valid.validate().is_ok());

        let frame = DmabufFrameDesc {
            width: 1920,
            height: 1080,
            fourcc: DRM_FORMAT_XRGB8888,
            modifier: DRM_FORMAT_MOD_LINEAR,
            scale_factor: 1.0,
            planes: vec![DmabufPlane {
                fd: 9,
                offset: 0,
                stride: 1920 * 4,
            }],
        };
        assert!(frame.validate().is_ok());
    }

    #[test]
    fn footage_rect_in_stage_projects_compositor_footage_quad_into_viewport() {
        let vp = ViewportRect {
            x: 100.0,
            y: 50.0,
            width: 800.0,
            height: 450.0,
            scale: 0.5,
        };
        let fq = FootageQuad {
            corners: [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]],
            projective: false,
        };
        let (fx, fy, fw, fh) = footage_rect_in_stage(vp, Some(fq));
        assert!((fx - 180.0).abs() < 1e-4);
        assert!((fy - 95.0).abs() < 1e-4);
        assert!((fw - 640.0).abs() < 1e-4);
        assert!((fh - 360.0).abs() < 1e-4);

        // Falls back cleanly to full composition viewport when no quad is available yet.
        assert_eq!(footage_rect_in_stage(vp, None), (100.0, 50.0, 800.0, 450.0));
    }

    #[test]
    fn caption_memo_state_hits_within_same_cue_and_invalidates_on_resize_or_settings() {
        let cues = vec![
            CaptionCue {
                id: "c1".into(),
                clip_index: Some(0),
                start_sec: 1.0,
                end_sec: 3.0,
                text: "Hello Linux GPU".into(),
            },
            CaptionCue {
                id: "c2".into(),
                clip_index: Some(0),
                start_sec: 4.0,
                end_sec: 6.0,
                text: "Zero-copy frame".into(),
            },
        ];
        let mut memo = CaptionMemoState::default();
        memo.refresh_settings(CaptionSettings {
            enabled: true,
            ..CaptionSettings::default()
        });

        let first = memo.compute_update(&cues, 1.2, 1280, 720);
        assert!(matches!(
            first,
            CaptionUpdateAction::Show {
                relayout: true,
                markup: Some(_),
                ..
            }
        ));

        assert_eq!(
            memo.compute_update(&cues, 1.5, 1280, 720),
            CaptionUpdateAction::Unchanged
        );
        assert_eq!(
            memo.compute_update(&cues, 2.8, 1280, 720),
            CaptionUpdateAction::Unchanged
        );

        assert_eq!(
            memo.compute_update(&cues, 3.5, 1280, 720),
            CaptionUpdateAction::Hide
        );
        assert_eq!(
            memo.compute_update(&cues, 3.8, 1280, 720),
            CaptionUpdateAction::Unchanged
        );

        let second = memo.compute_update(&cues, 4.2, 1280, 720);
        assert!(matches!(
            second,
            CaptionUpdateAction::Show {
                relayout: false,
                markup: Some(_),
                ..
            }
        ));

        let resized = memo.compute_update(&cues, 4.5, 1920, 1080);
        assert!(matches!(
            resized,
            CaptionUpdateAction::Show {
                relayout: true,
                markup: Some(_),
                ..
            }
        ));

        memo.refresh_settings(CaptionSettings {
            enabled: true,
            font_size: 64.0,
            ..CaptionSettings::default()
        });
        let restyled = memo.compute_update(&cues, 4.5, 1920, 1080);
        assert!(matches!(
            restyled,
            CaptionUpdateAction::Show {
                relayout: true,
                markup: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn overlay_projection_and_zoom_focus_hit_testing() {
        let mut doc = create_empty_document("gpu_stage", "GPU Stage", "2026-01-01T00:00:00Z");
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "zoom_focus_1".into(),
            start_ms: 1000.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: None,
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_1".into(),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            kind: AnnotationType::Text,
            content: "Hello".into(),
            text_content: Some("Hello".into()),
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 10.0 },
            size: Size2D {
                width: 30.0,
                height: 20.0,
            },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "transparent".into(),
                last_background_color: None,
                font_size: 24.0,
                font_family: "Inter".into(),
                font_weight: FontWeightKind::Bold,
                font_style: FontStyleKind::Normal,
                text_decoration: TextDecorationKind::None,
                text_align: TextAlignKind::Center,
                text_animation: None,
            },
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });

        let mut model = InteractiveStageModel {
            timeline_sec: 2.0,
            ..InteractiveStageModel::default()
        };
        let vp = model.viewport();
        let zoom_hit = model
            .hit_test(&doc, vp.x + vp.width * 0.5, vp.y + vp.height * 0.5)
            .expect("zoom badge hit");
        assert_eq!(zoom_hit.id, "zoom_focus_1");
        assert_eq!(zoom_hit.kind, OverlayKind::ZoomFocusBadge);

        let moved = model.apply_drag(
            &mut doc,
            &StageDragTarget::ZoomFocus("zoom_focus_1".into()),
            vp.width * 0.1,
            0.0,
        );
        assert!(moved);
        assert!((doc.zoom_ranges[0].focus.cx - 0.6).abs() < 1e-4);

        let ann_moved = model.apply_drag(
            &mut doc,
            &StageDragTarget::Annotation("ann_1".into()),
            vp.width * 0.05,
            vp.height * 0.05,
        );
        assert!(ann_moved);
        assert!((doc.annotations[0].position.x - 15.0).abs() < 1e-3);
        assert!((doc.annotations[0].position.y - 15.0).abs() < 1e-3);
    }

    #[test]
    fn paused_wallpaper_anim_clock_anchors_smoothly_and_resets_on_play_scrub_or_static() {
        let mut clock = PausedWallpaperAnimClock::default();
        let t0 = Instant::now();
        // First paused tick anchors at current programme_sec (no jump).
        assert_eq!(clock.step_paused(t0, 4.5, true, false, false), None);
        // Sub-cadence tick (< 33 ms) coalesces.
        assert_eq!(
            clock.step_paused(t0 + Duration::from_millis(10), 4.5, true, false, false),
            None
        );
        // After cadence elapsed, advances smoothly from 4.5 s.
        let s1 = clock
            .step_paused(t0 + Duration::from_millis(50), 4.5, true, false, false)
            .expect("paused anim step");
        assert!((s1 - 4.55).abs() < 1e-3);

        // Playing or scrubbing resets the clock and yields None (Export 1:1 parity).
        assert_eq!(
            clock.step_paused(t0 + Duration::from_millis(100), 4.5, true, true, false),
            None
        );
        assert_eq!(
            clock.step_paused(t0 + Duration::from_millis(150), 6.0, true, false, true),
            None
        );
        // Static/solid wallpaper resets and returns None.
        assert_eq!(
            clock.step_paused(t0 + Duration::from_millis(200), 6.0, false, false, false),
            None
        );
        // Re-entering pause re-anchors cleanly at 6.0 s.
        assert_eq!(
            clock.step_paused(t0 + Duration::from_millis(250), 6.0, true, false, false),
            None
        );
        let s2 = clock
            .step_paused(t0 + Duration::from_millis(300), 6.0, true, false, false)
            .expect("re-anchored paused step");
        assert!((s2 - 6.05).abs() < 1e-3);
    }

    /// Old annotations keep their place until touched, then reach the padding; blurs stay put.
    #[test]
    fn annotations_reach_the_padding_and_blurs_stay_on_the_footage() {
        let mut doc: AxcutDocument = serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": { "id": "p", "title": "P",
                "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" },
            "assets": [{ "id": "a", "kind": "video", "label": "A", "originalPath": "/a.mp4",
                "durationSec": 10.0,
                "video": { "codec": "h264", "width": 1920, "height": 1080, "fps": 30.0 } }],
            "timeline": { "clips": [{ "id": "c", "assetId": "a", "sourceStartSec": 0.0,
                "sourceEndSec": 10.0, "timelineStartSec": 0.0, "timelineEndSec": 10.0,
                "wordRefs": [], "origin": "user" }]},
            "legacyEditor": { "aspectRatio": "16:9", "padding": 50.0 }
        }))
        .unwrap();
        for kind in [AnnotationType::Text, AnnotationType::Figure, AnnotationType::Blur] {
            let mut doc = {
                let command = openscreen_core::commands::DocumentCommand::AddAnnotation {
                    kind,
                    start_ms: 0.0,
                    end_ms: 5000.0,
                    content: "Callout".into(),
                    x: 40.0,
                    y: 40.0,
                    width: 20.0,
                    height: 20.0,
                };
                openscreen_core::commands::apply_command_raw(&mut doc, command).unwrap();
                doc.annotations[0].space = None;
                let made = doc.clone();
                doc.annotations.clear();
                made
            };
            let id = doc.annotations[0].id.clone();
            let mut model =
                InteractiveStageModel { timeline_sec: 1.0, ..InteractiveStageModel::default() };
            let vp = model.viewport();
            let before = model.overlays(&doc)[0].clone();
            let target = StageDragTarget::Annotation(id.clone());
            assert!(!model.apply_drag(&mut doc, &target, 0.0, 0.0), "a click changes nothing");
            assert!(model.apply_drag(&mut doc, &target, 10.0, 0.0));
            let after = model.overlays(&doc)[0].clone();
            assert!((after.x - before.x - 10.0).abs() < 0.5, "{kind:?} follows the pointer");
            assert!((after.y - before.y).abs() < 0.5, "{kind:?} does not jump");

            model.apply_drag(&mut doc, &target, -5000.0, -5000.0);
            let corner = model.overlays(&doc)[0].clone();
            match kind {
                AnnotationType::Blur => assert!(corner.x > vp.x + 10.0 && corner.y > vp.y + 10.0),
                AnnotationType::Text => assert!((corner.x - vp.x).abs() < 0.5),
                _ => assert!(corner.x < vp.x, "an arrow touches the edge, not its box"),
            }
        }
    }

    #[test]
    fn annotation_gimbal_resize_scales_text_font_size_without_rounding_drift() {
        assert_eq!(scale_annotation_font_size(24.0, 20.0, 40.0), 48.0);
        assert_eq!(scale_annotation_font_size(24.0, 20.0, 5.0), 12.0);
        assert_eq!(scale_annotation_font_size(120.0, 20.0, 50.0), 160.0);

        let mut doc = create_empty_document("ann_font", "Ann Font", "2026-01-01T00:00:00Z");
        doc.annotations.push(AxcutAnnotationRegion {
            id: "txt_1".into(),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            kind: AnnotationType::Text,
            content: "Scale me".into(),
            text_content: Some("Scale me".into()),
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 10.0 },
            size: Size2D {
                width: 30.0,
                height: 20.0,
            },
            style: AnnotationStyle {
                color: "#ffffff".into(),
                background_color: "transparent".into(),
                last_background_color: None,
                font_size: 24.0,
                font_family: "Inter".into(),
                font_weight: FontWeightKind::Bold,
                font_style: FontStyleKind::Normal,
                text_decoration: TextDecorationKind::None,
                text_align: TextAlignKind::Center,
                text_animation: None,
            },
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });

        let mut model = InteractiveStageModel {
            timeline_sec: 1.0,
            selected_overlay_id: Some("txt_1".into()),
            ..InteractiveStageModel::default()
        };
        let vp = model.viewport();
        // 20 tiny incremental steps totaling +20% height (20 -> 40) must double font size 24 -> 48
        // without getting stuck at 24 from per-step rounding!
        let step_dy = (vp.height * 0.20) / 20.0;
        for _ in 0..20 {
            assert!(model.apply_drag(
                &mut doc,
                &StageDragTarget::AnnotationResize("txt_1".into()),
                0.0,
                step_dy,
            ));
        }
        assert!((doc.annotations[0].size.height - 40.0).abs() < 0.2);
        assert_eq!(doc.annotations[0].style.font_size, 48.0);
        model.clear_drag_anchors();

        // NW corner hit test & resize without prior selection
        model.selected_overlay_id = None;
        let ob = model.overlays(&doc)[0].clone();
        assert_eq!(
            model.pick_drag_target(&doc, ob.x, ob.y),
            Some(StageDragTarget::AnnotationResizeCorner(
                "txt_1".into(),
                ResizeCorner::Nw
            ))
        );
        assert_eq!(stage_hover_cursor_name(&model, &doc, ob.x, ob.y), "nwse-resize");
        assert_eq!(
            stage_hover_cursor_name(&model, &doc, ob.x + ob.width, ob.y),
            "nesw-resize"
        );
        assert!(model.apply_drag(
            &mut doc,
            &StageDragTarget::AnnotationResizeCorner("txt_1".into(), ResizeCorner::Nw),
            vp.width * 0.05,
            vp.height * 0.05,
        ));
        assert!((doc.annotations[0].position.x - 15.0).abs() < 0.2);
        assert!((doc.annotations[0].position.y - 15.0).abs() < 0.2);
        assert!((doc.annotations[0].size.width - 25.0).abs() < 0.2);
        assert!((doc.annotations[0].size.height - 35.0).abs() < 0.2);
        model.clear_drag_anchors();
    }

    #[test]
    fn zoom_focus_auto_and_auto_focus_all_hide_reticle_and_disable_drag() {
        let mut doc = create_empty_document("zoom_auto", "Zoom Auto", "2026-01-01T00:00:00Z");
        doc.zoom_ranges.push(AxcutZoomRegion {
            id: "z1".into(),
            start_ms: 0.0,
            end_ms: 4000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            depth: 2,
            focus: ZoomFocus { cx: 0.5, cy: 0.5 },
            focus_mode: Some(ZoomFocusMode::Manual),
            rotation_preset: None,
            custom_scale: None,
            source: None,
            hide_cursor: None,
        });
        let mut model = InteractiveStageModel {
            timeline_sec: 1.0,
            selected_overlay_id: Some("z1".into()),
            ..InteractiveStageModel::default()
        };
        let vp = model.viewport();
        let cx = vp.x + vp.width * 0.5;
        let cy = vp.y + vp.height * 0.5;

        // Manual focus exposes ZoomFocusBadge and allows dragging.
        assert!(!is_zoom_focus_auto(&doc, &doc.zoom_ranges[0]));
        assert!(model
            .overlays(&doc)
            .iter()
            .any(|b| b.kind == OverlayKind::ZoomFocusBadge));
        assert!(model.pick_drag_target(&doc, cx, cy).is_some());

        // Switching region to Auto hides ZoomFocusBadge and blocks drag.
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Auto);
        assert!(is_zoom_focus_auto(&doc, &doc.zoom_ranges[0]));
        assert!(!model
            .overlays(&doc)
            .iter()
            .any(|b| b.kind == OverlayKind::ZoomFocusBadge));
        assert!(model.pick_drag_target(&doc, cx, cy).is_none());
        assert!(!model.apply_drag(&mut doc, &StageDragTarget::ZoomFocus("z1".into()), 20.0, 0.0));

        // Project-level `autoFocusAll: true` also hides gimbal even when region is Manual.
        doc.zoom_ranges[0].focus_mode = Some(ZoomFocusMode::Manual);
        set_legacy_editor_field(&mut doc, "autoFocusAll", serde_json::json!(true));
        assert!(is_zoom_focus_auto(&doc, &doc.zoom_ranges[0]));
        assert!(!model
            .overlays(&doc)
            .iter()
            .any(|b| b.kind == OverlayKind::ZoomFocusBadge));
        assert!(model.pick_drag_target(&doc, cx, cy).is_none());
    }
}
