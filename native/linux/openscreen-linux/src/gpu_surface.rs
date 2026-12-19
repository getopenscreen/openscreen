//! Zero-copy Vulkan/DMA-BUF GPU preview surface (`ZeroCopySurfaceHandle::VulkanDmabuf`),
//! `GdkDmabufTextureBuilder`, GPU-accelerated `StageGpuPaintable` (`GtkPicture` + `GskRenderNode`s
//! via `gdk::MemoryTexture` / DMA-BUF `gdk::Texture`), `GtkGLArea` fallback, and transparent
//! vector-only `GtkOverlay` gizmo / annotation / cursor layer driven by `openscreen_core::surface`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{bail, Result};
use gtk4::glib::subclass::prelude::ObjectSubclassIsExt;
use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use openscreen_core::captions::{
    active_caption_cue_at, raw_caption_cues, read_caption_settings, CaptionCue, CaptionSettings,
};
use openscreen_core::document::{
    AnnotationType, ArrowDirection, AxcutClipCropRegion, AxcutDocument, BlurShape, BlurType,
    LayoutPreset,
};
use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::scene::effective_zoom_scale;
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time,
    validate_zero_copy_surface, OverlayHitBox, OverlayKind, ViewportRect,
};

use crate::theme::{mark_custom_cursor, RgbaColorGtkExt, ThemeTokens};
use crate::ui_state::{
    display_crop, move_annotation_pct, move_zoom_focus, set_legacy_editor_field, FULL_FRAME,
};
use crate::video_player::{
    cursor_is_auto_hidden, sample_cursor_detailed_at, CursorPreviewSample, DecodedFrame,
};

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

/// The decoder fits every source into a padded preview texture. Unpad it before
/// applying the clip's display-space crop so portrait and wide clips agree.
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VideoTextureRects {
    pub unpadded: (f64, f64, f64, f64),
    pub draw: (f64, f64, f64, f64),
}

/// Compute unpadded and padded texture rects in stage pixel coordinates for GPU GSK presentation,
/// algebraically matching `paint_clip_frame`'s unpadding and crop math without CPU rasterization.
pub(crate) fn compute_video_texture_draw_rect(
    viewport: (f64, f64, f64, f64),
    tex_size: (f64, f64),
    source_aspect: f64,
    crop: AxcutClipCropRegion,
) -> Option<VideoTextureRects> {
    let (x, y, w, h) = viewport;
    let (tw, th) = tex_size;
    if tw <= 0.0 || th <= 0.0 || w <= 0.0 || h <= 0.0 || source_aspect <= 0.0 {
        return None;
    }
    let src_w = tw.min(th * source_aspect);
    let src_h = th.min(tw / source_aspect);
    if src_w <= 0.0 || src_h <= 0.0 || crop.width <= 0.0 || crop.height <= 0.0 {
        return None;
    }
    let uw = w / crop.width;
    let uh = h / crop.height;
    let ux = x - crop.x * uw;
    let uy = y - crop.y * uh;
    let dx = ux + ((src_w - tw) * 0.5 / src_w) * uw;
    let dy = uy + ((src_h - th) * 0.5 / src_h) * uh;
    let dw = (tw / src_w) * uw;
    let dh = (th / src_h) * uh;
    Some(VideoTextureRects {
        unpadded: (ux, uy, uw, uh),
        draw: (dx, dy, dw, dh),
    })
}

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
    /// GPU `GdkPaintable` host mounted on `dmabuf_picture` (`GtkPicture`) so video frames,
    /// DMA-BUF textures, webcam PiP, wallpapers, rounded clips, blur, and drop shadows render
    /// through GTK4's GPU GSK scene graph instead of CPU Cairo pixel compositing.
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

/// GPU texture slots updated only when frame sequences advance or `present_dmabuf_frame` fires.
#[derive(Default)]
struct GpuStageTextures {
    screen: Option<gdk::Texture>,
    webcam: Option<gdk::Texture>,
}

/// Pure caption layout + markup memoization state keyed by `(settings_rev, root_w, root_h, cue_id)`.
/// Eliminates per-frame `read_caption_settings` JSON parsing and redundant GTK layout relayouts.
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

/// Shared layout geometry computed identically for both the GPU `StageGpuPaintable` layer
/// and the transparent vector-only `overlay_canvas`.
struct StageLayoutGeometry {
    vx: f64,
    vy: f64,
    vw: f64,
    vh: f64,
    fx: f64,
    fy: f64,
    fw: f64,
    fh: f64,
    rad: f64,
    inner_rad: f64,
    frame_pad_top: f64,
    frame_pad_bottom: f64,
    frame_pad_x: f64,
    shadow_intensity: f64,
    bg_blur_pct: f64,
    frame_style: String,
    frame_dark: bool,
    wallpaper_spec: String,
    source_aspect: f64,
    crop: AxcutClipCropRegion,
    effective_crop: AxcutClipCropRegion,
    turned: bool,
    zoom_scale: f64,
    zcx: f64,
    zcy: f64,
    zoom_hides_cursor: bool,
    use_cam_only: bool,
    block_cam_rect: Option<(f64, f64, f64, f64)>,
    pip_rect: Option<(f64, f64, f64, f64, f64)>,
    webcam_mirrored: bool,
    webcam_crop: Option<AxcutClipCropRegion>,
    webcam_shadow: f64,
}

fn compute_stage_layout(
    width: f64,
    height: f64,
    doc_borrow: &AxcutDocument,
    m: &mut InteractiveStageModel,
    screen_dims: Option<(u32, u32)>,
    cam_dims: Option<(u32, u32)>,
    cur_samples: &[CursorPreviewSample],
) -> StageLayoutGeometry {
    m.container_w = width as f32;
    m.container_h = height as f32;

    let le = doc_borrow.legacy_editor.as_ref();
    let pad_pct = le
        .and_then(|v| v.get("padding"))
        .and_then(|v| v.as_f64())
        .unwrap_or(45.0)
        .clamp(0.0, 100.0);
    let border_rad_src = le
        .and_then(|v| v.get("borderRadius"))
        .and_then(|v| v.as_f64())
        .unwrap_or(12.0)
        .clamp(0.0, 48.0);
    let shadow_intensity = le
        .and_then(|v| v.get("shadowIntensity"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let bg_blur_pct = le
        .and_then(|v| v.get("backgroundBlur"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);
    let frame_style = le
        .and_then(|v| v.get("frame").or_else(|| v.get("frameStyle")))
        .and_then(|v| v.as_str())
        .unwrap_or("none")
        .to_string();
    let frame_dark = le
        .and_then(|v| v.get("frameTheme"))
        .and_then(|v| v.as_str())
        .map(|s| s.eq_ignore_ascii_case("dark"))
        .unwrap_or(true);
    let aspect_ratio_spec = le
        .and_then(|v| v.get("aspectRatio"))
        .and_then(|v| v.as_str())
        .unwrap_or("auto");
    let format_follow_cursor = le
        .and_then(|v| v.get("formatFollowCursor"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let wallpaper_spec = le
        .and_then(|v| v.get("wallpaper"))
        .and_then(|v| v.as_str())
        .unwrap_or(openscreen_core::scene::DEFAULT_WALLPAPER)
        .to_string();

    let video_aspect = screen_dims
        .map(|(w, h)| (w.max(1) as f64) / (h.max(1) as f64))
        .unwrap_or(16.0 / 9.0);
    let clip = doc_borrow
        .timeline
        .clips
        .iter()
        .rev()
        .find(|c| c.timeline_start_sec <= m.timeline_sec);
    let crop = clip.map(display_crop).unwrap_or(FULL_FRAME);
    let turned = clip.is_some_and(|c| c.rotation == Some(180));
    let source_aspect = clip
        .and_then(|c| doc_borrow.assets.iter().find(|a| a.id == c.asset_id))
        .and_then(|a| a.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map(|v| v.width as f64 / v.height as f64)
        .unwrap_or(video_aspect);
    let pad_ratio = (pad_pct / 100.0) * 0.193;
    let fixed_format_aspect = match aspect_ratio_spec {
        "16:9" => Some(16.0 / 9.0),
        "9:16" => Some(9.0 / 16.0),
        "1:1" => Some(1.0),
        "4:3" => Some(4.0 / 3.0),
        "4:5" => Some(4.0 / 5.0),
        "native" => Some(source_aspect),
        _ => None,
    };
    let canvas_aspect = if let Some(ar) = fixed_format_aspect {
        ar
    } else if doc_borrow
        .timeline
        .clips
        .iter()
        .any(|c| c.crop_region.is_some())
    {
        m.scene_w as f64 / m.scene_h.max(1.0) as f64
    } else {
        (1.0 - 2.0 * pad_ratio).max(0.2) * video_aspect + 2.0 * pad_ratio
    };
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

    let active_layout_preset = resolve_active_camera_preset(doc_borrow, m.timeline_sec);
    let webcam_mirrored = le
        .and_then(|v| v.get("webcamMirrored").or_else(|| v.get("webcamMirror")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let webcam_reactive_zoom = le
        .and_then(|v| v.get("webcamReactiveZoom"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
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
    let webcam_shadow = le
        .and_then(|v| v.get("webcamShadowIntensity"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let webcam_size_preset = le
        .and_then(|v| v.get("webcamSizePreset"))
        .and_then(|v| v.as_f64())
        .unwrap_or(24.0)
        .clamp(10.0, 50.0);
    let webcam_crop = parse_webcam_crop_from_le(le);

    let pad_px = (vh * pad_ratio).round();
    let (frame_pad_top, frame_pad_bottom, frame_pad_x) = match frame_style.as_str() {
        "window" => (22.0, 4.0, 4.0),
        "laptop" => (10.0, 22.0, 12.0),
        "phone" => (16.0, 16.0, 10.0),
        "monitor" => (8.0, 28.0, 8.0),
        _ => (0.0, 0.0, 0.0),
    };
    let content_x = vx + pad_px + frame_pad_x;
    let content_y = vy + pad_px + frame_pad_top;
    let content_w = (vw - 2.0 * pad_px - 2.0 * frame_pad_x).max(24.0);
    let content_h = (vh - 2.0 * pad_px - frame_pad_top - frame_pad_bottom).max(24.0);

    let has_cam_frame = cam_dims.is_some();
    let use_dual = active_layout_preset == "dual-frame" && has_cam_frame;
    let use_vertical = active_layout_preset == "vertical-stack" && has_cam_frame;
    let use_cam_only = active_layout_preset == "camera-only" && has_cam_frame;
    let use_pip = active_layout_preset == "picture-in-picture" && has_cam_frame;

    let (avail_screen_x, avail_screen_y, avail_screen_w, avail_screen_h, block_cam_rect) =
        if use_dual {
            let gap = 10.0;
            let cam_frac = ((webcam_size_preset / 100.0) * 1.25).clamp(0.25, 0.50);
            let cam_w = (content_w - gap) * cam_frac;
            let scr_w = (content_w - gap - cam_w).max(20.0);
            (
                content_x,
                content_y,
                scr_w,
                content_h,
                Some((content_x + scr_w + gap, content_y, cam_w, content_h)),
            )
        } else if use_vertical {
            let gap = 10.0;
            let cam_frac = ((webcam_size_preset / 100.0) * 1.4).clamp(0.28, 0.52);
            let cam_h = (content_h - gap) * cam_frac;
            let scr_h = (content_h - gap - cam_h).max(20.0);
            (
                content_x,
                content_y,
                content_w,
                scr_h,
                Some((content_x, content_y + scr_h + gap, content_w, cam_h)),
            )
        } else {
            (content_x, content_y, content_w, content_h, None)
        };

    let aspect = source_aspect * crop.width / crop.height;
    let follow_fill = format_follow_cursor
        && fixed_format_aspect.is_some()
        && aspect_ratio_spec != "native"
        && frame_style == "none"
        && !use_dual
        && !use_vertical
        && !use_cam_only;
    let (fw, fh) = if follow_fill || use_cam_only {
        (avail_screen_w, avail_screen_h)
    } else {
        (
            avail_screen_w.min(avail_screen_h * aspect),
            avail_screen_h.min(avail_screen_w / aspect),
        )
    };
    let fx = avail_screen_x + (avail_screen_w - fw) * 0.5;
    let fy = avail_screen_y + (avail_screen_h - fh) * 0.5;
    let rad = (border_rad_src * (fh / 1080.0) * 1.15).clamp(0.0, 24.0);
    let inner_rad = match frame_style.as_str() {
        "window" => 0.0,
        "laptop" | "monitor" => 4.0,
        "phone" => 14.0,
        _ => rad,
    };

    let t_ms = m.timeline_sec * 1000.0;
    let active_zoom = doc_borrow
        .zoom_ranges
        .iter()
        .find(|z| t_ms >= z.start_ms && t_ms <= z.end_ms);
    let (zoom_scale, zcx, zcy) = if let Some(z) = active_zoom {
        let s = effective_zoom_scale(z.depth, z.custom_scale);
        (s, z.focus.cx.clamp(0.0, 1.0), z.focus.cy.clamp(0.0, 1.0))
    } else {
        (1.0, 0.5, 0.5)
    };
    let zoom_hides_cursor = active_zoom.and_then(|z| z.hide_cursor).unwrap_or(false);

    let effective_crop = if follow_fill {
        let (ccx, ccy) = sample_cursor_detailed_at(cur_samples, m.timeline_sec)
            .map(|(x, y, _, _, _)| (x, y))
            .unwrap_or((0.5, 0.5));
        compute_follow_cursor_crop(crop, source_aspect, fw / fh.max(1.0), ccx, ccy)
    } else {
        crop
    };

    let pip_rect = if block_cam_rect.is_some() {
        if !m.pip_dragging {
            m.pip_rect_norm = None;
        }
        None
    } else if use_pip {
        if let Some((cw, ch)) = cam_dims {
            let reactive_mul = if webcam_reactive_zoom && active_zoom.is_some() {
                0.76
            } else {
                1.0
            };
            let base_h = (vh * (webcam_size_preset / 100.0) * 0.62 * reactive_mul)
                .clamp(42.0, vh * 0.48);
            let (pip_w, pip_h) = if webcam_shape == "original" {
                let cam_ar = (cw.max(1) as f64) / (ch.max(1) as f64);
                ((base_h * cam_ar).min(vw * 0.48), base_h)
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
        } else {
            None
        }
    } else {
        if !m.pip_dragging {
            m.pip_rect_norm = None;
        }
        None
    };

    StageLayoutGeometry {
        vx,
        vy,
        vw,
        vh,
        fx,
        fy,
        fw,
        fh,
        rad,
        inner_rad,
        frame_pad_top,
        frame_pad_bottom,
        frame_pad_x,
        shadow_intensity,
        bg_blur_pct,
        frame_style,
        frame_dark,
        wallpaper_spec,
        source_aspect,
        crop,
        effective_crop,
        turned,
        zoom_scale,
        zcx,
        zcy,
        zoom_hides_cursor,
        use_cam_only,
        block_cam_rect,
        pip_rect,
        webcam_mirrored,
        webcam_crop,
        webcam_shadow,
    }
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

    pub fn overlays(&self, doc: &AxcutDocument) -> Vec<OverlayHitBox> {
        let mut boxes = project_overlays_at_time(doc, self.timeline_sec, self.viewport());
        let vp = self.viewport();
        let t_ms = self.timeline_sec * 1000.0;
        for z in &doc.zoom_ranges {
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

    fn annotation_resize_handle_hit(&self, doc: &AxcutDocument, px: f32, py: f32) -> Option<String> {
        let sel_id = self.selected_overlay_id.as_deref()?;
        let boxes = self.overlays(doc);
        let ob = boxes
            .iter()
            .find(|b| b.id == sel_id && !matches!(b.kind, OverlayKind::ZoomFocusBadge))?;
        let rx = ob.x + ob.width;
        let ry = ob.y + ob.height;
        if (px - rx).abs() <= Self::ANN_RESIZE_HANDLE_PX
            && (py - ry).abs() <= Self::ANN_RESIZE_HANDLE_PX
        {
            return Some(ob.id.clone());
        }
        None
    }

    pub fn pick_drag_target(&self, doc: &AxcutDocument, px: f32, py: f32) -> Option<StageDragTarget> {
        if let Some(id) = self.annotation_resize_handle_hit(doc, px, py) {
            return Some(StageDragTarget::AnnotationResize(id));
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
        let vp = self.viewport();
        let dx_norm = dx_px / vp.width.max(1.0);
        let dy_norm = dy_px / vp.height.max(1.0);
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
                    return move_annotation_pct(doc, id, nx, ny);
                }
                false
            }
            StageDragTarget::AnnotationResize(id) => {
                if let Some(a) = doc.annotations.iter_mut().find(|a| a.id == *id) {
                    let max_w = (100.0 - a.position.x).clamp(6.0, 100.0);
                    let max_h = (100.0 - a.position.y).clamp(6.0, 100.0);
                    a.size.width = (a.size.width + (dx_norm as f64) * 100.0).clamp(6.0, max_w);
                    a.size.height = (a.size.height + (dy_norm as f64) * 100.0).clamp(6.0, max_h);
                    return true;
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageDragTarget {
    Pip,
    ZoomFocus(String),
    Annotation(String),
    AnnotationResize(String),
}

/// Resolve the hover cursor for the interactive stage overlay canvas.
pub fn stage_hover_cursor_name(
    model: &InteractiveStageModel,
    doc: &AxcutDocument,
    x: f32,
    y: f32,
) -> &'static str {
    match model.pick_drag_target(doc, x, y) {
        Some(StageDragTarget::AnnotationResize(_)) => "nwse-resize",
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

/// Interactive GTK4 preview host combining `GtkPicture` (GPU `StageGpuPaintable` carrying
/// zero-copy DMA-BUF `gdk4::Texture` or zero-clone `gdk4::MemoryTexture` quads),
/// `GtkGLArea` fallback, and a transparent gizmo-only `GtkOverlay` annotation/zoom/cursor layer.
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
    last_uploaded_seq: Cell<u64>,
    last_uploaded_webcam_seq: Cell<u64>,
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
        gl_area.connect_render(|_area, _ctx| {
            // GL context active for compositor/EGLImage fallback; background cleared cleanly.
            gtk4::glib::Propagation::Stop
        });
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
        type WallpaperTextureCache = Rc<RefCell<HashMap<String, Option<gdk::Texture>>>>;
        let wallpaper_tex_cache: WallpaperTextureCache = Rc::new(RefCell::new(HashMap::new()));

        // GPU presentation layer on `dmabuf_picture`: renders letterbox canvas, drop shadows,
        // wallpaper/gradient/blur, screen video texture (DMA-BUF or zero-clone MemoryTexture),
        // and webcam PiP/dual/vertical/camera-only textures purely through GPU GSK RenderNodes.
        let gpu_paintable = {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let tex_ref = Rc::clone(&gpu_textures);
            let cur_ref = Rc::clone(&cursor_samples);
            let wp_cache_ref = Rc::clone(&wallpaper_tex_cache);
            StageGpuPaintable::new(move |snapshot, width, height| {
                if width <= 1.0 || height <= 1.0 {
                    return;
                }
                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();
                let textures = tex_ref.borrow();
                let cur_samples = cur_ref.borrow();
                let screen_dims = textures
                    .screen
                    .as_ref()
                    .map(|t| (t.width().max(1) as u32, t.height().max(1) as u32));
                let cam_dims = textures
                    .webcam
                    .as_ref()
                    .map(|t| (t.width().max(1) as u32, t.height().max(1) as u32));
                let mut m = model_ref.borrow_mut();
                let lay = compute_stage_layout(
                    width,
                    height,
                    &doc_borrow,
                    &mut m,
                    screen_dims,
                    cam_dims,
                    &cur_samples,
                );
                drop(m);

                // 1. Stage letterbox canvas fill on GPU.
                snapshot.append_color(
                    &rgba_from_tuple(tok.bg.to_cairo_tuple()),
                    &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );

                // 2. Soft outer drop shadow under composition card on GPU.
                let card_rect = graphene::Rect::new(
                    lay.vx as f32,
                    lay.vy as f32,
                    lay.vw as f32,
                    lay.vh as f32,
                );
                let card_rrect = gsk::RoundedRect::from_rect(card_rect, 16.0);
                snapshot.append_outset_shadow(
                    &card_rrect,
                    &gdk::RGBA::new(0.0, 0.0, 0.0, 0.34),
                    0.0,
                    6.0,
                    0.0,
                    12.0,
                );

                // 3. Composition rounded clip + wallpaper / gradient / GPU blur.
                snapshot.push_rounded_clip(&card_rrect);
                let le = doc_borrow.legacy_editor.as_ref();
                let blur_px = if lay.bg_blur_pct > 0.5 {
                    (lay.bg_blur_pct / 100.0) * 28.0
                } else {
                    0.0
                };
                if blur_px > 0.0 {
                    snapshot.push_blur(blur_px);
                }
                let mut wp_drawn = false;
                if let Some((r, g, b)) = parse_hex_rgb(&lay.wallpaper_spec) {
                    snapshot.append_color(
                        &gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0),
                        &card_rect,
                    );
                    wp_drawn = true;
                } else if let Some((angle_deg, stops)) = parse_linear_gradient_spec(
                    &lay.wallpaper_spec,
                    le.and_then(|v| v.get("wallpaperGradient"))
                        .and_then(|v| v.as_object()),
                ) {
                    snapshot_linear_gradient(
                        snapshot, lay.vx, lay.vy, lay.vw, lay.vh, angle_deg, &stops,
                    );
                    wp_drawn = true;
                } else {
                    let tex_opt = {
                        let mut cache = wp_cache_ref.borrow_mut();
                        if cache.len() >= 32 && !cache.contains_key(&lay.wallpaper_spec) {
                            cache.clear();
                        }
                        cache
                            .entry(lay.wallpaper_spec.clone())
                            .or_insert_with(|| {
                                resolve_wallpaper_path(&lay.wallpaper_spec)
                                    .and_then(|p| gdk::Texture::from_filename(&p).ok())
                            })
                            .clone()
                    };
                    if let Some(wp_tex) = tex_opt.as_ref() {
                        snapshot_texture_cover(snapshot, wp_tex, lay.vx, lay.vy, lay.vw, lay.vh);
                        wp_drawn = true;
                    }
                }
                if !wp_drawn {
                    snapshot_linear_gradient(
                        snapshot,
                        lay.vx,
                        lay.vy,
                        lay.vw,
                        lay.vh,
                        135.0,
                        &[
                            (0.85, 0.42, 0.36),
                            (0.38, 0.46, 0.78),
                            (0.52, 0.72, 0.28),
                        ],
                    );
                }
                if blur_px > 0.0 {
                    snapshot.pop();
                }

                // 4. Primary screen (or camera-only) GPU texture pass.
                if lay.use_cam_only {
                    if let Some(cam_tex) = textures.webcam.as_ref() {
                        snapshot_webcam_texture(
                            snapshot,
                            cam_tex,
                            (lay.fx, lay.fy, lay.fw, lay.fh),
                            lay.rad,
                            lay.webcam_mirrored,
                            lay.webcam_crop,
                            lay.shadow_intensity,
                        );
                    }
                } else {
                    if lay.shadow_intensity > 0.01 {
                        let srect = graphene::Rect::new(
                            (lay.fx - lay.frame_pad_x) as f32,
                            (lay.fy - lay.frame_pad_top) as f32,
                            (lay.fw + lay.frame_pad_x * 2.0) as f32,
                            (lay.fh + lay.frame_pad_top + lay.frame_pad_bottom * 0.5) as f32,
                        );
                        let srrect = gsk::RoundedRect::from_rect(srect, (lay.rad + 4.0) as f32);
                        snapshot.append_outset_shadow(
                            &srrect,
                            &gdk::RGBA::new(0.0, 0.0, 0.0, (0.45 * lay.shadow_intensity) as f32),
                            0.0,
                            5.0,
                            2.0,
                            14.0,
                        );
                    }

                    // Device bezel sits directly behind the GPU screen video quad.
                    if lay.frame_style != "none" {
                        let cr = snapshot.append_cairo(&card_rect);
                        draw_device_frame_backdrop(
                            &cr,
                            (lay.fx, lay.fy, lay.fw, lay.fh),
                            lay.rad,
                            &lay.frame_style,
                            lay.frame_dark,
                        );
                    }

                    let vid_rect = graphene::Rect::new(
                        lay.fx as f32,
                        lay.fy as f32,
                        lay.fw as f32,
                        lay.fh as f32,
                    );
                    let vid_rrect = gsk::RoundedRect::from_rect(vid_rect, lay.inner_rad as f32);
                    snapshot.push_rounded_clip(&vid_rrect);
                    if let Some(screen_tex) = textures.screen.as_ref() {
                        snapshot_clip_texture(
                            snapshot,
                            screen_tex,
                            (lay.fx, lay.fy, lay.fw, lay.fh),
                            lay.source_aspect,
                            lay.effective_crop,
                            lay.turned,
                            (lay.zoom_scale, lay.zcx, lay.zcy),
                        );
                    } else {
                        snapshot.append_color(
                            &rgba_from_tuple(tok.surface_1.to_cairo_tuple()),
                            &vid_rect,
                        );
                    }
                    snapshot.pop();
                }

                // 5. Webcam PiP / Dual / Vertical Stack GPU texture pass.
                if let Some((bx, by, bw, bh)) = lay.block_cam_rect {
                    if let Some(cam_tex) = textures.webcam.as_ref() {
                        snapshot_webcam_texture(
                            snapshot,
                            cam_tex,
                            (bx, by, bw, bh),
                            lay.rad.max(8.0),
                            lay.webcam_mirrored,
                            lay.webcam_crop,
                            lay.webcam_shadow,
                        );
                    }
                } else if let Some((rx, ry, rw, rh, pip_rad)) = lay.pip_rect {
                    if let Some(cam_tex) = textures.webcam.as_ref() {
                        snapshot_webcam_texture(
                            snapshot,
                            cam_tex,
                            (rx, ry, rw, rh),
                            pip_rad,
                            lay.webcam_mirrored,
                            lay.webcam_crop,
                            lay.webcam_shadow,
                        );
                    }
                }

                snapshot.pop();
            })
        };
        dmabuf_picture.set_paintable(Some(&gpu_paintable));

        // Transparent gizmo-only Cairo overlay: NEVER paints opaque background, wallpaper,
        // or video pixels — draws ONLY cursor sprites, zoom reticle, device foreground details,
        // annotations (with cached Image surfaces), and interactive selection/drag outlines.
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let frame_ref = Rc::clone(&latest_frame);
            let cam_ref = Rc::clone(&latest_webcam);
            let tex_ref = Rc::clone(&gpu_textures);
            let cur_ref = Rc::clone(&cursor_samples);
            overlay_canvas.set_draw_func(move |_area, cr, width, height| {
                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();
                let cur_samples = cur_ref.borrow();
                let screen_dims = tex_ref
                    .borrow()
                    .screen
                    .as_ref()
                    .map(|t| (t.width().max(1) as u32, t.height().max(1) as u32))
                    .or_else(|| frame_ref.borrow().as_ref().map(|f| (f.width, f.height)));
                let cam_dims = tex_ref
                    .borrow()
                    .webcam
                    .as_ref()
                    .map(|t| (t.width().max(1) as u32, t.height().max(1) as u32))
                    .or_else(|| cam_ref.borrow().as_ref().map(|f| (f.width, f.height)));

                let mut m = model_ref.borrow_mut();
                let lay = compute_stage_layout(
                    width as f64,
                    height as f64,
                    &doc_borrow,
                    &mut m,
                    screen_dims,
                    cam_dims,
                    &cur_samples,
                );
                let overlays = m.overlays(&doc_borrow);
                let t_ms = m.timeline_sec * 1000.0;
                let le = doc_borrow.legacy_editor.as_ref();

                // Clip composition overlays to the composition rounded card.
                let _ = cr.save();
                rounded_rect(cr, lay.vx, lay.vy, lay.vw, lay.vh, 16.0);
                cr.clip();

                if !lay.use_cam_only {
                    // Live cursor overlay from `.cursor.json` (with O(log N) binary-search auto-hide).
                    let cursor_show = le
                        .and_then(|v| v.get("cursorShow"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let cursor_auto_hide = le
                        .and_then(|v| v.get("cursorAutoHide"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let cursor_always_arrow = le
                        .and_then(|v| v.get("cursorAlwaysArrow"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let cursor_theme = le
                        .and_then(|v| v.get("cursorTheme"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("default");
                    let cursor_size = le
                        .and_then(|v| v.get("cursorSize"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(3.6)
                        .clamp(0.5, 6.0);

                    if cursor_show && !lay.zoom_hides_cursor && !cur_samples.is_empty() {
                        if let Some((cx, cy, visible, clicked, raw_state)) =
                            sample_cursor_detailed_at(&cur_samples, m.timeline_sec)
                        {
                            let auto_hidden = cursor_auto_hide
                                && cursor_is_auto_hidden(&cur_samples, m.timeline_sec, cx, cy);
                            if visible && !auto_hidden {
                                let _ = cr.save();
                                rounded_rect(cr, lay.fx, lay.fy, lay.fw, lay.fh, lay.inner_rad);
                                cr.clip();
                                let pivot_x = lay.fx + lay.zcx * lay.fw;
                                let pivot_y = lay.fy + lay.zcy * lay.fh;
                                cr.translate(pivot_x, pivot_y);
                                cr.scale(lay.zoom_scale, lay.zoom_scale);
                                cr.translate(-pivot_x, -pivot_y);

                                let (cx, cy) = if lay.turned {
                                    (1.0 - cx, 1.0 - cy)
                                } else {
                                    (cx, cy)
                                };
                                let px = lay.fx + (cx - lay.crop.x) / lay.crop.width * lay.fw;
                                let py = lay.fy + (cy - lay.crop.y) / lay.crop.height * lay.fh;
                                let base_unit = lay.fw.min(lay.fh);
                                let sprite_h = ((34.0 / 1080.0) * base_unit * cursor_size).max(10.0);
                                if clicked {
                                    cr.set_source_rgba(0.06, 0.72, 0.50, 0.35);
                                    cr.arc(px, py, sprite_h * 0.45, 0.0, std::f64::consts::TAU);
                                    let _ = cr.fill();
                                }
                                let state_key = if cursor_always_arrow {
                                    "arrow".to_string()
                                } else {
                                    raw_state
                                };
                                let mut drew_sprite = false;
                                type CursorSpriteCacheEntry =
                                    Option<(f32, f32, gtk4::cairo::ImageSurface)>;
                                thread_local! {
                                    static CURSOR_SURF_CACHE: RefCell<HashMap<(String, String), CursorSpriteCacheEntry>> =
                                        RefCell::new(HashMap::new());
                                }
                                CURSOR_SURF_CACHE.with(|cache| {
                                    let mut map = cache.borrow_mut();
                                    let cached = map
                                        .entry((cursor_theme.to_string(), state_key.clone()))
                                        .or_insert_with(|| {
                                            let entries = openscreen_app::settings_store::resolve_cursor_sprite_entries(cursor_theme);
                                            let entry = entries
                                                .iter()
                                                .find(|e| e.state == state_key)
                                                .or_else(|| entries.iter().find(|e| e.state == "arrow"))?;
                                            let tex = gdk::Texture::from_filename(&entry.path).ok()?;
                                            let w = tex.width();
                                            let h = tex.height();
                                            if w <= 0 || h <= 0 {
                                                return None;
                                            }
                                            let stride = (w as usize) * 4;
                                            let mut bgra = vec![0u8; stride * (h as usize)];
                                            tex.download(&mut bgra, stride);
                                            let surf = gtk4::cairo::ImageSurface::create_for_data(
                                                bgra,
                                                gtk4::cairo::Format::ARgb32,
                                                w,
                                                h,
                                                stride as i32,
                                            )
                                            .ok()?;
                                            Some((entry.hotspot_x, entry.hotspot_y, surf))
                                        });
                                    if let Some((hx, hy, surf)) = cached.as_ref() {
                                        let sw = surf.width().max(1) as f64;
                                        let sh = surf.height().max(1) as f64;
                                        let scale = sprite_h / sh;
                                        let draw_w = sw * scale;
                                        let draw_h = sprite_h;
                                        let ox = px - *hx as f64 * draw_w;
                                        let oy = py - *hy as f64 * draw_h;
                                        let _ = cr.save();
                                        cr.translate(ox, oy);
                                        cr.scale(scale, scale);
                                        let _ = cr.set_source_surface(surf, 0.0, 0.0);
                                        let _ = cr.paint();
                                        let _ = cr.restore();
                                        drew_sprite = true;
                                    }
                                });
                                if !drew_sprite {
                                    let s = (cursor_size / 1.8).clamp(0.6, 2.2);
                                    cr.set_source_rgb(0.05, 0.06, 0.08);
                                    cr.move_to(px, py);
                                    cr.line_to(px, py + 17.5 * s);
                                    cr.line_to(px + 4.8 * s, py + 13.0 * s);
                                    cr.line_to(px + 11.2 * s, py + 12.0 * s);
                                    cr.close_path();
                                    let _ = cr.fill_preserve();
                                    cr.set_source_rgb(1.0, 1.0, 1.0);
                                    cr.set_line_width(1.3);
                                    let _ = cr.stroke();
                                }
                                let _ = cr.restore();
                            }
                        }
                    }

                    // Selected Zoom Region crop reticle + focus target crosshair (unzoomed 1:1 stage space, LIN-A2).
                    if let Some(sel_id) = m.selected_overlay_id.as_deref() {
                        if let Some(z) = doc_borrow.zoom_ranges.iter().find(|z| z.id == sel_id) {
                            let zs = effective_zoom_scale(z.depth, z.custom_scale);
                            let rw = lay.fw / zs;
                            let rh = lay.fh / zs;
                            let rx = (lay.fx + z.focus.cx * lay.fw - rw * 0.5)
                                .clamp(lay.fx, lay.fx + lay.fw - rw);
                            let ry = (lay.fy + z.focus.cy * lay.fh - rh * 0.5)
                                .clamp(lay.fy, lay.fy + lay.fh - rh);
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

                    // Device frame foreground details (phone Dynamic Island / home bar).
                    if lay.frame_style == "phone" {
                        draw_phone_foreground_details(
                            cr,
                            lay.fx,
                            lay.fy,
                            lay.fw,
                            lay.fh,
                            lay.frame_dark,
                        );
                    }
                }

                // Active PiP drag brand outline.
                if m.pip_dragging {
                    if let Some((rx, ry, pip_w, pip_h, pip_rad)) = lay.pip_rect {
                        let (r, g, b, a) = tok.brand.to_cairo_tuple();
                        cr.set_source_rgba(r, g, b, a);
                        cr.set_line_width(2.0);
                        rounded_rect(cr, rx, ry, pip_w, pip_h, pip_rad);
                        let _ = cr.stroke();
                    }
                }

                // Live rich annotations inside the composition viewport (Text / Arrow / Blur / cached Image).
                for ann in &doc_borrow.annotations {
                    if t_ms < ann.start_ms || t_ms > ann.end_ms {
                        continue;
                    }
                    let ax = lay.vx + (ann.position.x / 100.0) * lay.vw;
                    let ay = lay.vy + (ann.position.y / 100.0) * lay.vh;
                    let aw = ((ann.size.width / 100.0) * lay.vw).max(24.0);
                    let ah = ((ann.size.height / 100.0) * lay.vh).max(18.0);
                    let selected = m.selected_overlay_id.as_deref() == Some(ann.id.as_str());
                    draw_rich_annotation(cr, ann, (ax, ay, aw, ah), lay.vh, selected, &tok);
                }
                let _ = cr.restore();

                // Interactive selection hit outlines + bottom-right resize knob for selected annotations.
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
                    let hx = (ob.x + ob.width) as f64 - 4.5;
                    let hy = (ob.y + ob.height) as f64 - 4.5;
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                    rounded_rect(cr, hx, hy, 9.0, 9.0, 2.5);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(r, g, b, a);
                    cr.set_line_width(1.5);
                    let _ = cr.stroke();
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
                    m.hit_test(&d, x as f32, y as f32).map(|h| h.id)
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
            let set_cur = Rc::clone(&apply_stage_cur);
            drag.connect_drag_begin(move |g, start_x, start_y| {
                let target = {
                    let m = model_ref.borrow();
                    let d = doc_ref.borrow();
                    m.pick_drag_target(&d, start_x as f32, start_y as f32)
                };
                if let Some(t) = target {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    if matches!(t, StageDragTarget::Pip) {
                        model_ref.borrow_mut().pip_dragging = true;
                    }
                    mut_cb(false); // push undo snapshot before mutating document
                    let drag_cur = if matches!(t, StageDragTarget::AnnotationResize(_)) {
                        "nwse-resize"
                    } else {
                        "grabbing"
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
            last_uploaded_seq: Cell::new(0),
            last_uploaded_webcam_seq: Cell::new(0),
        };
        stage.refresh_document(&stage.doc.borrow());
        stage
    }

    /// Invalidate both the GPU `StageGpuPaintable` presentation layer and the vector gizmo overlay.
    pub fn queue_redraw(&self) {
        self.gpu_paintable.invalidate_contents();
        self.overlay_canvas.queue_draw();
    }

    fn has_dynamic_gizmo_overlay(&self) -> bool {
        let m = self.model.borrow();
        if m.selected_overlay_id.is_some() || m.pip_dragging {
            return true;
        }
        if !self.cursor_samples.borrow().is_empty() {
            return true;
        }
        let doc = self.doc.borrow();
        if !doc.annotations.is_empty() {
            return true;
        }
        doc.legacy_editor
            .as_ref()
            .and_then(|v| v.get("frame").or_else(|| v.get("frameStyle")))
            .and_then(|v| v.as_str())
            == Some("phone")
    }

    pub fn refresh_document(&self, doc: &AxcutDocument) {
        // A clip crop can change the export canvas. Compute it once per edit,
        // keeping a single canvas across occurrences with different framing.
        let (w, h) = crate::exporter::dimensions_for(doc, crate::ui_state::UiExportQuality::Source);
        {
            let mut model = self.model.borrow_mut();
            model.scene_w = w as f32;
            model.scene_h = h as f32;
        }
        self.refresh_captions(doc);
        self.queue_redraw();
    }

    /// The compositor consumes clip-local cues. Project each cue back to
    /// its own occurrence for the editor clock, including repeated assets.
    /// Parses `CaptionSettings` ONCE per document mutation instead of every video frame.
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
        if !enabled {
            return;
        }
        self.cues.replace(cues);
        self.show_caption(self.model.borrow().timeline_sec);
    }

    fn show_caption(&self, sec: f64) {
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

    /// Clear all decoded frames, webcam frame, cursor samples, selection, and captions
    /// (called on New Project or whenever the timeline becomes empty).
    pub fn clear_frames(&self) {
        self.last_uploaded_seq.set(0);
        self.last_uploaded_webcam_seq.set(0);
        *self.latest_frame.borrow_mut() = None;
        *self.latest_webcam.borrow_mut() = None;
        *self.cursor_samples.borrow_mut() = Arc::new(Vec::new());
        {
            let mut tex = self.gpu_textures.borrow_mut();
            tex.screen = None;
            tex.webcam = None;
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

    /// Update the stage with the latest asynchronously decoded video frame, webcam frame, and cursor
    /// samples without blocking the GTK main thread. Builds zero-clone GPU `gdk4::MemoryTexture`s
    /// backed directly by `Arc<Vec<u8>>` (`SharedBgraBytes`) whenever a frame sequence advances.
    pub fn update_decoded_frames(
        &self,
        frame: Option<DecodedFrame>,
        webcam: Option<DecodedFrame>,
        cursor: Arc<Vec<CursorPreviewSample>>,
    ) -> bool {
        let mut gpu_changed = false;
        let mut cursor_changed = false;

        if let Some(f) = frame {
            if self.last_uploaded_seq.get() != f.seq {
                self.last_uploaded_seq.set(f.seq);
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
                self.gpu_textures.borrow_mut().screen = tex_opt;
                *self.latest_frame.borrow_mut() = Some(f);
                gpu_changed = true;
            }
        } else if self.latest_frame.borrow().is_some() {
            self.last_uploaded_seq.set(0);
            *self.latest_frame.borrow_mut() = None;
            self.gpu_textures.borrow_mut().screen = None;
            gpu_changed = true;
        }

        if let Some(cam) = webcam {
            if self.last_uploaded_webcam_seq.get() != cam.seq {
                self.last_uploaded_webcam_seq.set(cam.seq);
                let stride = (cam.width as usize).saturating_mul(4);
                let tex_opt = if cam.width > 0
                    && cam.height > 0
                    && cam.bgra.len() >= stride.saturating_mul(cam.height as usize)
                {
                    let bytes = glib::Bytes::from_owned(cam.as_shared_bytes());
                    Some(
                        gdk::MemoryTexture::new(
                            cam.width as i32,
                            cam.height as i32,
                            gdk::MemoryFormat::B8g8r8a8Premultiplied,
                            &bytes,
                            stride,
                        )
                        .upcast::<gdk::Texture>(),
                    )
                } else {
                    None
                };
                self.gpu_textures.borrow_mut().webcam = tex_opt;
                *self.latest_webcam.borrow_mut() = Some(cam);
                gpu_changed = true;
            }
        } else if self.latest_webcam.borrow().is_some() {
            self.last_uploaded_webcam_seq.set(0);
            *self.latest_webcam.borrow_mut() = None;
            self.gpu_textures.borrow_mut().webcam = None;
            gpu_changed = true;
        }

        if !Arc::ptr_eq(&self.cursor_samples.borrow(), &cursor) {
            *self.cursor_samples.borrow_mut() = cursor;
            cursor_changed = true;
        }

        if gpu_changed {
            self.gpu_paintable.invalidate_contents();
        }
        if cursor_changed || (gpu_changed && self.has_dynamic_gizmo_overlay()) {
            self.overlay_canvas.queue_draw();
        }
        gpu_changed || cursor_changed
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
        self.gpu_textures.borrow_mut().screen = Some(tex);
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
        self.gpu_paintable.invalidate_contents();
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

fn snapshot_linear_gradient(
    snapshot: &gtk4::Snapshot,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle_deg: f64,
    stops: &[(f64, f64, f64)],
) {
    if stops.len() < 2 || w <= 0.0 || h <= 0.0 {
        return;
    }
    let rad = (angle_deg - 90.0).to_radians();
    let dx = rad.cos();
    let dy = rad.sin();
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let half = ((w * dx.abs()) + (h * dy.abs())) * 0.5;
    let start = graphene::Point::new((cx - dx * half) as f32, (cy - dy * half) as f32);
    let end = graphene::Point::new((cx + dx * half) as f32, (cy + dy * half) as f32);
    let last = (stops.len().saturating_sub(1)).max(1) as f32;
    let gsk_stops: Vec<gsk::ColorStop> = stops
        .iter()
        .enumerate()
        .map(|(i, &(r, g, b))| {
            gsk::ColorStop::new(
                i as f32 / last,
                gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0),
            )
        })
        .collect();
    snapshot.append_linear_gradient(
        &graphene::Rect::new(x as f32, y as f32, w as f32, h as f32),
        &start,
        &end,
        &gsk_stops,
    );
}

fn snapshot_texture_cover(
    snapshot: &gtk4::Snapshot,
    tex: &gdk::Texture,
    vx: f64,
    vy: f64,
    vw: f64,
    vh: f64,
) {
    let sw = tex.width().max(1) as f64;
    let sh = tex.height().max(1) as f64;
    let scale = (vw / sw).max(vh / sh);
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let dx = vx + (vw - draw_w) * 0.5;
    let dy = vy + (vh - draw_h) * 0.5;
    snapshot.append_scaled_texture(
        tex,
        gsk::ScalingFilter::Trilinear,
        &graphene::Rect::new(dx as f32, dy as f32, draw_w as f32, draw_h as f32),
    );
}

fn snapshot_clip_texture(
    snapshot: &gtk4::Snapshot,
    tex: &gdk::Texture,
    viewport: (f64, f64, f64, f64),
    source_aspect: f64,
    crop: AxcutClipCropRegion,
    turned: bool,
    zoom: (f64, f64, f64),
) {
    let (fx, fy, fw, fh) = viewport;
    let (zoom_scale, zcx, zcy) = zoom;
    let Some(rects) = compute_video_texture_draw_rect(
        viewport,
        (tex.width() as f64, tex.height() as f64),
        source_aspect,
        crop,
    ) else {
        return;
    };
    let (ux, uy, uw, uh) = rects.unpadded;
    let (dx, dy, dw, dh) = rects.draw;

    snapshot.save();
    if (zoom_scale - 1.0).abs() > 1e-4 {
        let pivot_x = (fx + zcx * fw) as f32;
        let pivot_y = (fy + zcy * fh) as f32;
        snapshot.translate(&graphene::Point::new(pivot_x, pivot_y));
        snapshot.scale(zoom_scale as f32, zoom_scale as f32);
        snapshot.translate(&graphene::Point::new(-pivot_x, -pivot_y));
    }
    if turned {
        snapshot.translate(&graphene::Point::new(
            (2.0 * ux + uw) as f32,
            (2.0 * uy + uh) as f32,
        ));
        snapshot.scale(-1.0, -1.0);
    }
    snapshot.append_scaled_texture(
        tex,
        gsk::ScalingFilter::Linear,
        &graphene::Rect::new(dx as f32, dy as f32, dw as f32, dh as f32),
    );
    snapshot.restore();
}

fn snapshot_webcam_texture(
    snapshot: &gtk4::Snapshot,
    cam_tex: &gdk::Texture,
    rect: (f64, f64, f64, f64),
    radius: f64,
    mirrored: bool,
    crop: Option<AxcutClipCropRegion>,
    shadow_intensity: f64,
) {
    let (rx, ry, rw, rh) = rect;
    let bounds = graphene::Rect::new(rx as f32, ry as f32, rw as f32, rh as f32);
    let rrect = gsk::RoundedRect::from_rect(bounds, radius as f32);
    if shadow_intensity > 0.01 {
        snapshot.append_outset_shadow(
            &rrect,
            &gdk::RGBA::new(0.0, 0.0, 0.0, (0.36 * shadow_intensity) as f32),
            0.0,
            3.0,
            0.0,
            8.0,
        );
    }
    snapshot.push_rounded_clip(&rrect);
    let cw = cam_tex.width().max(1) as f64;
    let ch = cam_tex.height().max(1) as f64;
    let crop_r = crop.unwrap_or(FULL_FRAME);
    let crop_px_w = (cw * crop_r.width).max(1.0);
    let crop_px_h = (ch * crop_r.height).max(1.0);
    let s = (rw / crop_px_w).max(rh / crop_px_h);
    let draw_w = crop_px_w * s;
    let draw_h = crop_px_h * s;
    snapshot.save();
    let (ox, oy) = if mirrored {
        snapshot.translate(&graphene::Point::new((rx + rw) as f32, ry as f32));
        snapshot.scale(-1.0, 1.0);
        (
            (rw - draw_w) * 0.5 - cw * crop_r.x * s,
            (rh - draw_h) * 0.5 - ch * crop_r.y * s,
        )
    } else {
        (
            rx + (rw - draw_w) * 0.5 - cw * crop_r.x * s,
            ry + (rh - draw_h) * 0.5 - ch * crop_r.y * s,
        )
    };
    snapshot.append_scaled_texture(
        cam_tex,
        gsk::ScalingFilter::Linear,
        &graphene::Rect::new(ox as f32, oy as f32, (cw * s) as f32, (ch * s) as f32),
    );
    snapshot.restore();
    snapshot.pop();
}

/// Use the same portable asset roots as the native exporter and the CLI.
pub fn resolve_wallpaper_path(spec: &str) -> Option<PathBuf> {
    let path = PathBuf::from(openscreen_app::settings_store::resolve_bundled_asset_path(
        spec,
    ));
    path.is_file().then_some(path)
}

fn decode_image_to_cairo_surface(path: &str, max_dim: f64) -> Option<gtk4::cairo::ImageSurface> {
    let tex = gdk::Texture::from_filename(path).ok()?;
    let w = tex.width();
    let h = tex.height();
    if w <= 0 || h <= 0 {
        return None;
    }
    let stride = (w as usize) * 4;
    let mut bgra = vec![0u8; stride * (h as usize)];
    tex.download(&mut bgra, stride);
    let full = gtk4::cairo::ImageSurface::create_for_data(
        bgra,
        gtk4::cairo::Format::ARgb32,
        w,
        h,
        stride as i32,
    )
    .ok()?;
    if (w as f64) <= max_dim && (h as f64) <= max_dim {
        return Some(full);
    }
    let scale = (max_dim / (w as f64)).min(max_dim / (h as f64));
    let dw = ((w as f64) * scale).round().max(1.0) as i32;
    let dh = ((h as f64) * scale).round().max(1.0) as i32;
    let scaled = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, dw, dh).ok()?;
    if let Ok(cr) = gtk4::cairo::Context::new(&scaled) {
        cr.scale(scale, scale);
        let _ = cr.set_source_surface(&full, 0.0, 0.0);
        let _ = cr.paint();
    }
    Some(scaled)
}

fn load_cached_image_annotation_surface(path: &str) -> Option<gtk4::cairo::ImageSurface> {
    thread_local! {
        static IMAGE_ANN_SURF_CACHE: RefCell<HashMap<String, Option<gtk4::cairo::ImageSurface>>> =
            RefCell::new(HashMap::new());
    }
    IMAGE_ANN_SURF_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some(existing) = map.get(path) {
            return existing.clone();
        }
        if map.len() >= 64 {
            map.clear();
        }
        let loaded = decode_image_to_cairo_surface(path, 1024.0);
        map.insert(path.to_string(), loaded.clone());
        loaded
    })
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
    let trimmed = spec.trim();
    let inner = trimmed
        .strip_prefix("linear-gradient(")
        .and_then(|s| s.strip_suffix(')'))?;
    let mut angle = 135.0;
    let mut stops = Vec::new();
    for (idx, part) in inner.split(',').enumerate() {
        let p = part.trim();
        if idx == 0 && !p.starts_with('#') {
            let lower = p.to_ascii_lowercase();
            if let Some(deg_s) = lower.strip_suffix("deg") {
                if let Ok(d) = deg_s.trim().parse::<f64>() {
                    angle = d;
                    continue;
                }
            }
        }
        if let Some(tok) = p.split_whitespace().next() {
            if let Some(rgb) = parse_hex_rgb(tok) {
                stops.push(rgb);
            }
        }
    }
    (stops.len() >= 2).then_some((angle, stops))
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

fn draw_surface_cover(
    cr: &gtk4::cairo::Context,
    surf: &gtk4::cairo::ImageSurface,
    vx: f64,
    vy: f64,
    vw: f64,
    vh: f64,
) {
    let sw = surf.width().max(1) as f64;
    let sh = surf.height().max(1) as f64;
    let scale = (vw / sw).max(vh / sh);
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let dx = vx + (vw - draw_w) * 0.5;
    let dy = vy + (vh - draw_h) * 0.5;
    let _ = cr.save();
    cr.translate(dx, dy);
    cr.scale(scale, scale);
    let _ = cr.set_source_surface(surf, 0.0, 0.0);
    let _ = cr.paint();
    let _ = cr.restore();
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

fn parse_webcam_crop_from_le(le: Option<&serde_json::Value>) -> Option<AxcutClipCropRegion> {
    let obj = le?.get("webcamCropRegion")?.as_object()?;
    let x = obj.get("x")?.as_f64()?;
    let y = obj.get("y")?.as_f64()?;
    let width = obj.get("width")?.as_f64()?;
    let height = obj.get("height")?.as_f64()?;
    if width > 0.05 && height > 0.05 {
        Some(AxcutClipCropRegion {
            x: x.clamp(0.0, 0.95),
            y: y.clamp(0.0, 0.95),
            width: width.clamp(0.05, 1.0 - x.clamp(0.0, 0.95)),
            height: height.clamp(0.05, 1.0 - y.clamp(0.0, 0.95)),
        })
    } else {
        None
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

fn compute_follow_cursor_crop(
    base: AxcutClipCropRegion,
    source_aspect: f64,
    target_aspect: f64,
    cx: f64,
    cy: f64,
) -> AxcutClipCropRegion {
    let cur_aspect = source_aspect * base.width / base.height.max(1e-4);
    if (cur_aspect - target_aspect).abs() < 0.02 {
        return base;
    }
    if cur_aspect > target_aspect {
        let new_w = (base.width * (target_aspect / cur_aspect)).clamp(0.1, base.width);
        let x = (cx - new_w * 0.5).clamp(base.x, base.x + base.width - new_w);
        AxcutClipCropRegion {
            x,
            y: base.y,
            width: new_w,
            height: base.height,
        }
    } else {
        let new_h = (base.height * (cur_aspect / target_aspect)).clamp(0.1, base.height);
        let y = (cy - new_h * 0.5).clamp(base.y, base.y + base.height - new_h);
        AxcutClipCropRegion {
            x: base.x,
            y,
            width: base.width,
            height: new_h,
        }
    }
}

fn draw_device_frame_backdrop(
    cr: &gtk4::cairo::Context,
    rect: (f64, f64, f64, f64),
    rad: f64,
    frame_style: &str,
    dark: bool,
) {
    let (fx, fy, fw, fh) = rect;
    match frame_style {
        "window" => {
            let bar_h = 22.0;
            let bx = fx - 1.0;
            let by = fy - bar_h;
            let bw = fw + 2.0;
            let bh = fh + bar_h + 1.0;
            let r = rad.max(10.0);
            if dark {
                cr.set_source_rgb(0.13, 0.15, 0.19);
            } else {
                cr.set_source_rgb(0.93, 0.94, 0.96);
            }
            rounded_rect(cr, bx, by, bw, bh, r);
            let _ = cr.fill_preserve();
            let c = if dark { 1.0 } else { 0.0 };
            cr.set_source_rgba(c, c, c, 0.14);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            for (idx, (r_c, g_c, b_c)) in [
                (1.0, 0.37, 0.34),
                (0.99, 0.74, 0.18),
                (0.16, 0.78, 0.25),
            ]
            .into_iter()
            .enumerate()
            {
                cr.set_source_rgb(r_c, g_c, b_c);
                cr.arc(
                    bx + 14.0 + idx as f64 * 14.0,
                    by + bar_h * 0.5,
                    4.2,
                    0.0,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
            }
        }
        "laptop" => {
            let bezel = 10.0;
            let bx = fx - bezel;
            let by = fy - bezel;
            let bw = fw + bezel * 2.0;
            let bh = fh + bezel * 2.0;
            let (body_r, body_g, body_b) = if dark {
                (0.09, 0.10, 0.13)
            } else {
                (0.86, 0.88, 0.91)
            };
            let (base_r, base_g, base_b) = if dark {
                (0.22, 0.25, 0.30)
            } else {
                (0.78, 0.81, 0.85)
            };
            cr.set_source_rgb(body_r, body_g, body_b);
            rounded_rect(cr, bx, by, bw, bh, 12.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
            cr.set_source_rgba(0.35, 0.42, 0.52, 0.9);
            cr.arc(
                fx + fw * 0.5,
                by + bezel * 0.5,
                2.2,
                0.0,
                std::f64::consts::TAU,
            );
            let _ = cr.fill();
            let deck_extra = (bw * 0.09).clamp(14.0, 42.0);
            let deck_y = by + bh;
            let deck_h = 12.0;
            cr.set_source_rgb(base_r, base_g, base_b);
            rounded_rect(
                cr,
                bx - deck_extra,
                deck_y,
                bw + deck_extra * 2.0,
                deck_h,
                5.0,
            );
            let _ = cr.fill();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
            rounded_rect(cr, fx + fw * 0.5 - 24.0, deck_y, 48.0, 4.0, 2.0);
            let _ = cr.fill();
        }
        "phone" => {
            let bx = fx - 8.0;
            let by = fy - 14.0;
            let bw = fw + 16.0;
            let bh = fh + 28.0;
            if dark {
                cr.set_source_rgb(0.09, 0.10, 0.13);
            } else {
                cr.set_source_rgb(0.88, 0.90, 0.93);
            }
            rounded_rect(cr, bx, by, bw, bh, 22.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.55, 0.62, 0.72, 0.55);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
        }
        "monitor" => {
            let bezel = 7.0;
            let chin = 14.0;
            let bx = fx - bezel;
            let by = fy - bezel;
            let bw = fw + bezel * 2.0;
            let bh = fh + bezel + chin;
            if dark {
                cr.set_source_rgb(0.11, 0.13, 0.17);
            } else {
                cr.set_source_rgb(0.86, 0.89, 0.92);
            }
            rounded_rect(cr, bx, by, bw, bh, 9.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            let stand_w = (bw * 0.14).clamp(24.0, 64.0);
            let foot_w = (bw * 0.34).clamp(64.0, 150.0);
            let stand_col = if dark {
                (0.20, 0.23, 0.28)
            } else {
                (0.74, 0.78, 0.83)
            };
            cr.set_source_rgb(stand_col.0, stand_col.1, stand_col.2);
            cr.rectangle(fx + (fw - stand_w) * 0.5, by + bh, stand_w, 16.0);
            let _ = cr.fill();
            rounded_rect(
                cr,
                fx + (fw - foot_w) * 0.5,
                by + bh + 14.0,
                foot_w,
                6.0,
                3.0,
            );
            let _ = cr.fill();
        }
        _ => {}
    }
}

fn draw_phone_foreground_details(
    cr: &gtk4::cairo::Context,
    fx: f64,
    fy: f64,
    fw: f64,
    fh: f64,
    dark: bool,
) {
    let pill_w = (fw * 0.22).clamp(32.0, 72.0);
    cr.set_source_rgb(0.05, 0.06, 0.08);
    rounded_rect(cr, fx + (fw - pill_w) * 0.5, fy + 6.0, pill_w, 10.0, 5.0);
    let _ = cr.fill();
    let bar_w = (fw * 0.34).clamp(44.0, 110.0);
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
    } else {
        cr.set_source_rgba(0.15, 0.18, 0.24, 0.65);
    }
    rounded_rect(
        cr,
        fx + (fw - bar_w) * 0.5,
        fy + fh - 8.0,
        bar_w,
        3.5,
        2.0,
    );
    let _ = cr.fill();
}

fn draw_rich_annotation(
    cr: &gtk4::cairo::Context,
    ann: &openscreen_core::document::AxcutAnnotationRegion,
    rect: (f64, f64, f64, f64),
    vh: f64,
    selected: bool,
    tok: &ThemeTokens,
) {
    let (ax, ay, aw, ah) = rect;
    match ann.kind {
        AnnotationType::Text => {
            if ann.style.background_color != "transparent"
                && !ann.style.background_color.is_empty()
            {
                if let Some((r, g, b)) = parse_hex_rgb(&ann.style.background_color) {
                    cr.set_source_rgba(r, g, b, 0.86);
                } else if ann.style.background_color.contains("255") {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.90);
                } else {
                    cr.set_source_rgba(0.06, 0.08, 0.12, 0.78);
                }
                rounded_rect(cr, ax, ay, aw, ah, 8.0);
                let _ = cr.fill();
            }
            let (tr, tg, tb) = parse_hex_rgb(&ann.style.color).unwrap_or((1.0, 1.0, 1.0));
            cr.set_source_rgba(tr, tg, tb, 0.98);
            let fs = (ann.style.font_size * (vh / 1080.0)).clamp(11.0, 48.0);
            cr.set_font_size(fs);
            let txt = ann.text_content.as_deref().unwrap_or(&ann.content);
            if let Ok(ext) = cr.text_extents(txt) {
                cr.move_to(
                    ax + (aw - ext.width()).max(8.0) * 0.5,
                    ay + (ah + ext.height()) * 0.5,
                );
            } else {
                cr.move_to(ax + 8.0, ay + ah * 0.65);
            }
            let _ = cr.show_text(txt);
        }
        AnnotationType::Figure => {
            let (dir, color_hex, stroke) = ann
                .figure_data
                .as_ref()
                .map(|f| (f.arrow_direction, f.color.as_str(), f.stroke_width))
                .unwrap_or((ArrowDirection::Right, "#10b981", 4.0));
            let (r, g, b) = parse_hex_rgb(color_hex).unwrap_or((0.06, 0.73, 0.51));
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(stroke.clamp(2.0, 16.0));
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            let (x0, y0, x1, y1) = match dir {
                ArrowDirection::Up => (ax + aw * 0.5, ay + ah * 0.85, ax + aw * 0.5, ay + ah * 0.15),
                ArrowDirection::Down => {
                    (ax + aw * 0.5, ay + ah * 0.15, ax + aw * 0.5, ay + ah * 0.85)
                }
                ArrowDirection::Left => {
                    (ax + aw * 0.85, ay + ah * 0.5, ax + aw * 0.15, ay + ah * 0.5)
                }
                ArrowDirection::Right => {
                    (ax + aw * 0.15, ay + ah * 0.5, ax + aw * 0.85, ay + ah * 0.5)
                }
                ArrowDirection::UpRight => (
                    ax + aw * 0.15,
                    ay + ah * 0.85,
                    ax + aw * 0.85,
                    ay + ah * 0.15,
                ),
                ArrowDirection::UpLeft => (
                    ax + aw * 0.85,
                    ay + ah * 0.85,
                    ax + aw * 0.15,
                    ay + ah * 0.15,
                ),
                ArrowDirection::DownRight => (
                    ax + aw * 0.15,
                    ay + ah * 0.15,
                    ax + aw * 0.85,
                    ay + ah * 0.85,
                ),
                ArrowDirection::DownLeft => (
                    ax + aw * 0.85,
                    ay + ah * 0.15,
                    ax + aw * 0.15,
                    ay + ah * 0.85,
                ),
            };
            cr.move_to(x0, y0);
            cr.line_to(x1, y1);
            let _ = cr.stroke();
            let ang = (y1 - y0).atan2(x1 - x0);
            let head = (stroke * 2.8).clamp(10.0, 24.0);
            cr.move_to(x1, y1);
            cr.line_to(x1 - head * (ang - 0.5).cos(), y1 - head * (ang - 0.5).sin());
            cr.move_to(x1, y1);
            cr.line_to(x1 - head * (ang + 0.5).cos(), y1 - head * (ang + 0.5).sin());
            let _ = cr.stroke();
        }
        AnnotationType::Blur => {
            let (kind, shape, block_size) = ann
                .blur_data
                .as_ref()
                .map(|b| (b.kind, b.shape, b.block_size))
                .unwrap_or((BlurType::Blur, BlurShape::Rectangle, 14.0));
            let _ = cr.save();
            if shape == BlurShape::Oval {
                let _ = cr.save();
                cr.new_path();
                cr.translate(ax + aw * 0.5, ay + ah * 0.5);
                cr.scale((aw * 0.5).max(1.0), (ah * 0.5).max(1.0));
                cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
                let _ = cr.restore();
                cr.clip();
            } else {
                rounded_rect(cr, ax, ay, aw, ah, 6.0);
                cr.clip();
            }
            if kind == BlurType::Mosaic {
                let cell = block_size.clamp(6.0, 32.0);
                let mut row = 0usize;
                let mut y = ay;
                while y < ay + ah {
                    let mut col = 0usize;
                    let mut x = ax;
                    while x < ax + aw {
                        let shade = if (row + col).is_multiple_of(2) {
                            0.24
                        } else {
                            0.42
                        };
                        cr.set_source_rgba(shade, shade + 0.04, shade + 0.08, 0.88);
                        cr.rectangle(x, y, cell, cell);
                        let _ = cr.fill();
                        x += cell;
                        col += 1;
                    }
                    y += cell;
                    row += 1;
                }
            } else {
                cr.set_source_rgba(0.18, 0.22, 0.28, 0.82);
                cr.rectangle(ax, ay, aw, ah);
                let _ = cr.fill();
            }
            let _ = cr.restore();
        }
        AnnotationType::Image => {
            let mut drew = false;
            if let Some(path) = ann.image_content.as_deref().filter(|p| !p.trim().is_empty()) {
                if let Some(surf) = load_cached_image_annotation_surface(path) {
                    let _ = cr.save();
                    rounded_rect(cr, ax, ay, aw, ah, 6.0);
                    cr.clip();
                    draw_surface_cover(cr, &surf, ax, ay, aw, ah);
                    let _ = cr.restore();
                    drew = true;
                }
            }
            if !drew {
                cr.set_source_rgba(0.16, 0.20, 0.26, 0.85);
                rounded_rect(cr, ax, ay, aw, ah, 6.0);
                let _ = cr.fill();
                cr.set_source_rgba(0.8, 0.85, 0.92, 0.85);
                cr.set_font_size(12.0);
                cr.move_to(ax + 8.0, ay + ah * 0.55);
                let _ = cr.show_text("Image");
            }
        }
    }
    if selected {
        let (r, g, b, a) = tok.brand.to_cairo_tuple();
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(2.0);
        rounded_rect(cr, ax, ay, aw, ah, 6.0);
        let _ = cr.stroke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openscreen_core::document::{
        create_empty_document, AnnotationStyle, AnnotationType, AxcutAnnotationRegion,
        AxcutZoomRegion, Point2D, Size2D, ZoomFocus,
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

        // First active frame formats markup + runs layout once.
        let first = memo.compute_update(&cues, 1.2, 1280, 720);
        assert!(matches!(
            first,
            CaptionUpdateAction::Show {
                relayout: true,
                markup: Some(_),
                ..
            }
        ));

        // Subsequent frames inside the same cue perform ZERO work.
        assert_eq!(
            memo.compute_update(&cues, 1.5, 1280, 720),
            CaptionUpdateAction::Unchanged
        );
        assert_eq!(
            memo.compute_update(&cues, 2.8, 1280, 720),
            CaptionUpdateAction::Unchanged
        );

        // Moving into a gap hides once, then stays Unchanged.
        assert_eq!(
            memo.compute_update(&cues, 3.5, 1280, 720),
            CaptionUpdateAction::Hide
        );
        assert_eq!(
            memo.compute_update(&cues, 3.8, 1280, 720),
            CaptionUpdateAction::Unchanged
        );

        // Entering cue 2 reuses cached layout (`relayout: false`) and only updates markup.
        let second = memo.compute_update(&cues, 4.2, 1280, 720);
        assert!(matches!(
            second,
            CaptionUpdateAction::Show {
                relayout: false,
                markup: Some(_),
                ..
            }
        ));

        // Resizing stage triggers relayout + scaled font markup.
        let resized = memo.compute_update(&cues, 4.5, 1920, 1080);
        assert!(matches!(
            resized,
            CaptionUpdateAction::Show {
                relayout: true,
                markup: Some(_),
                ..
            }
        ));

        // Settings revision bump invalidates cache cleanly.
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
    fn gpu_video_texture_draw_rect_unpads_portrait_and_applies_crop() {
        // 16:9 padded texture (960x540) carrying a 9:16 portrait source (src_w = 303.75, src_h = 540).
        let rects = compute_video_texture_draw_rect(
            (100.0, 50.0, 270.0, 480.0),
            (960.0, 540.0),
            9.0 / 16.0,
            FULL_FRAME,
        )
        .expect("valid draw rect");
        let unpadded = rects.unpadded;
        let draw = rects.draw;
        assert!((unpadded.0 - 100.0).abs() < 1e-6);
        assert!((unpadded.1 - 50.0).abs() < 1e-6);
        assert!((unpadded.2 - 270.0).abs() < 1e-6);
        assert!((unpadded.3 - 480.0).abs() < 1e-6);
        // Full padded width is wider than unpadded width, centered on viewport.
        assert!(draw.2 > 270.0);
        assert!((draw.0 + draw.2 * 0.5 - (100.0 + 135.0)).abs() < 1e-4);
        assert!((draw.1 - 50.0).abs() < 1e-6);
        assert!((draw.3 - 480.0).abs() < 1e-6);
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
                font_family: "Geist".into(),
                font_weight: Default::default(),
                font_style: Default::default(),
                text_decoration: Default::default(),
                text_align: Default::default(),
                text_animation: None,
            },
            z_index: 2,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });

        let mut model = InteractiveStageModel {
            timeline_sec: 2.0,
            ..Default::default()
        };
        let vp = model.viewport();
        let hit_zoom = model
            .hit_test(&doc, vp.x + vp.width * 0.5, vp.y + vp.height * 0.5)
            .expect("zoom badge hit");
        assert_eq!(hit_zoom.id, "zoom_focus_1");
        assert_eq!(hit_zoom.kind, OverlayKind::ZoomFocusBadge);

        // Drag zoom focus and PiP webcam rect
        let target_zoom = model
            .pick_drag_target(&doc, vp.x + vp.width * 0.5, vp.y + vp.height * 0.5)
            .expect("zoom drag target");
        assert!(model.apply_drag(&mut doc, &target_zoom, vp.width * 0.1, 0.0));
        assert!((doc.zoom_ranges[0].focus.cx - 0.6).abs() < 1e-4);

        let pip = model.pip_rect_norm.unwrap();
        let pip_px = vp.x + (pip.0 + pip.2 * 0.5) * vp.width;
        let pip_py = vp.y + (pip.1 + pip.3 * 0.5) * vp.height;
        let target_pip = model
            .pick_drag_target(&doc, pip_px, pip_py)
            .expect("pip drag target");
        assert_eq!(target_pip, StageDragTarget::Pip);
        assert!(model.apply_drag(&mut doc, &target_pip, -vp.width * 0.1, -vp.height * 0.1));
        assert!(model.pip_rect_norm.unwrap().0 < pip.0);
    }
}
