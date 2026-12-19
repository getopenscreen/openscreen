//! Zero-copy Vulkan/DMA-BUF GPU preview surface (`ZeroCopySurfaceHandle::VulkanDmabuf`),
//! `GdkDmabufTextureBuilder`, `GtkGLArea` fallback, and interactive `GtkOverlay`
//! annotation / zoom-focus / PiP layer driven by `openscreen_core::surface`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{bail, Result};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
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
use crate::video_player::{sample_cursor_detailed_at, CursorPreviewSample, DecodedFrame};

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
    let Ok(surf) = gtk4::cairo::ImageSurface::create_for_data(
        (*frame.bgra).clone(),
        gtk4::cairo::Format::ARgb32,
        frame.width as i32,
        frame.height as i32,
        (frame.width * 4) as i32,
    ) else {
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

/// Interactive GTK4 preview host combining `GtkPicture` (for zero-copy DMA-BUF `gdk4::Texture`),
/// `GtkGLArea` (OpenGL ES/desktop fallback), and `GtkOverlay` interactive annotation/zoom/PiP layer.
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
    last_uploaded_seq: RefCell<u64>,
    captions: gtk4::Label,
    cues: RefCell<Vec<openscreen_core::captions::CaptionCue>>,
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
        dmabuf_picture.set_content_fit(gtk4::ContentFit::Contain);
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
        let wallpaper_cache: Rc<RefCell<HashMap<String, Option<gtk4::cairo::ImageSurface>>>> =
            Rc::new(RefCell::new(HashMap::new()));
        type BlurSurfaceCache =
            Rc<RefCell<HashMap<(String, u32), Option<gtk4::cairo::ImageSurface>>>>;
        let blur_cache: BlurSurfaceCache = Rc::new(RefCell::new(HashMap::new()));

        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let frame_ref = Rc::clone(&latest_frame);
            let cam_ref = Rc::clone(&latest_webcam);
            let cur_ref = Rc::clone(&cursor_samples);
            let wp_cache_ref = Rc::clone(&wallpaper_cache);
            let blur_cache_ref = Rc::clone(&blur_cache);
            overlay_canvas.set_draw_func(move |_area, cr, width, height| {
                let mut m = model_ref.borrow_mut();
                m.container_w = width as f32;
                m.container_h = height as f32;
                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();

                // Stage letterbox canvas (`#0a0d12` dark / `#eaeef3` light)
                let (br, bg, bb, ba) = tok.bg.to_cairo_tuple();
                cr.set_source_rgba(br, bg, bb, ba);
                cr.rectangle(0.0, 0.0, width as f64, height as f64);
                let _ = cr.fill();

                // Read composition styling from `legacy_editor`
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
                    .unwrap_or("none");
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

                let video_aspect = frame_ref
                    .borrow()
                    .as_ref()
                    .map(|f| (f.width.max(1) as f64) / (f.height.max(1) as f64))
                    .unwrap_or(16.0 / 9.0);
                let clip = doc_borrow.timeline.clips.iter().rev()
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
                } else if doc_borrow.timeline.clips.iter().any(|c| c.crop_region.is_some()) {
                    m.scene_w as f64 / m.scene_h.max(1.0) as f64
                } else {
                    (1.0 - 2.0 * pad_ratio).max(0.2) * video_aspect + 2.0 * pad_ratio
                };
                let max_w = (width as f64 - 28.0).max(64.0);
                let max_h = (height as f64 - 31.0).max(64.0);
                let (vw, vh) = if max_w / max_h > canvas_aspect {
                    let h = max_h;
                    (h * canvas_aspect, h)
                } else {
                    let w = max_w;
                    (w, w / canvas_aspect)
                };
                let vx = ((width as f64 - vw) * 0.5).round();
                let vy = ((height as f64 - vh) * 0.5).round();
                m.composition_viewport = Some(ViewportRect {
                    x: vx as f32,
                    y: vy as f32,
                    width: vw as f32,
                    height: vh as f32,
                    scale: (vw as f32 / m.scene_w.max(1.0))
                        .min(vh as f32 / m.scene_h.max(1.0)),
                });
                let overlays = m.overlays(&doc_borrow);

                // Soft outer drop shadow under composition card
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.34);
                rounded_rect(cr, vx, vy + 6.0, vw, vh, 16.0);
                let _ = cr.fill();

                // Composited Wallpaper / Gradient / Solid Color Backdrop (with optional live blur)
                let _ = cr.save();
                rounded_rect(cr, vx, vy, vw, vh, 16.0);
                cr.clip();

                let mut wp_drawn = false;
                if let Some((r, g, b)) = parse_hex_rgb(&wallpaper_spec) {
                    cr.set_source_rgb(r, g, b);
                    cr.rectangle(vx, vy, vw, vh);
                    let _ = cr.fill();
                    wp_drawn = true;
                } else if let Some((angle_deg, stops)) = parse_linear_gradient_spec(
                    &wallpaper_spec,
                    le.and_then(|v| v.get("wallpaperGradient")).and_then(|v| v.as_object()),
                ) {
                    let blur_bucket = (bg_blur_pct / 5.0).round() as u32;
                    if blur_bucket > 0 {
                        let mut bcache = blur_cache_ref.borrow_mut();
                        if bcache.len() > 24 {
                            bcache.clear();
                        }
                        let entry = bcache
                            .entry((wallpaper_spec.clone(), blur_bucket))
                            .or_insert_with(|| {
                                make_gradient_surface(220, 140, angle_deg, &stops)
                                    .and_then(|s| blur_cairo_surface(&s, (blur_bucket as usize).clamp(1, 20)))
                            });
                        if let Some(surf) = entry.as_ref() {
                            draw_surface_cover(cr, surf, vx, vy, vw, vh);
                            wp_drawn = true;
                        }
                    }
                    if !wp_drawn {
                        paint_linear_gradient(cr, vx, vy, vw, vh, angle_deg, &stops);
                        wp_drawn = true;
                    }
                } else {
                    let blur_bucket = (bg_blur_pct / 5.0).round() as u32;
                    let base_surf_opt = {
                        let mut cache = wp_cache_ref.borrow_mut();
                        cache
                            .entry(wallpaper_spec.clone())
                            .or_insert_with(|| load_wallpaper_surface(&wallpaper_spec))
                            .clone()
                    };
                    if let Some(base_surf) = base_surf_opt.as_ref() {
                        if blur_bucket > 0 {
                            let mut bcache = blur_cache_ref.borrow_mut();
                            if bcache.len() > 24 {
                                bcache.clear();
                            }
                            let entry = bcache
                                .entry((wallpaper_spec.clone(), blur_bucket))
                                .or_insert_with(|| {
                                    blur_cairo_surface(base_surf, (blur_bucket as usize).clamp(1, 20))
                                });
                            if let Some(blurred) = entry.as_ref() {
                                draw_surface_cover(cr, blurred, vx, vy, vw, vh);
                                wp_drawn = true;
                            }
                        }
                        if !wp_drawn {
                            draw_surface_cover(cr, base_surf, vx, vy, vw, vh);
                            wp_drawn = true;
                        }
                    }
                }
                if !wp_drawn {
                    paint_linear_gradient(
                        cr,
                        vx,
                        vy,
                        vw,
                        vh,
                        135.0,
                        &[(0.85, 0.42, 0.36), (0.38, 0.46, 0.78), (0.52, 0.72, 0.28)],
                    );
                }

                // Resolve active Camera Layout preset (checking timeline layout_regions first, then document default)
                let active_layout_preset = resolve_active_camera_preset(&doc_borrow, m.timeline_sec);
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

                // Video frame inside equal-padded rounded frame (leaving space for device frame bezels when enabled)
                let pad_px = (vh * pad_ratio).round();
                let (frame_pad_top, frame_pad_bottom, frame_pad_x) = match frame_style {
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

                let has_cam_frame = cam_ref.borrow().is_some();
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

                // Active zoom transform at current timeline_sec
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

                if use_cam_only {
                    if let Some(cf) = cam_ref.borrow().as_ref() {
                        paint_webcam_box(
                            cr,
                            cf,
                            (fx, fy, fw, fh),
                            rad,
                            webcam_mirrored,
                            webcam_crop,
                            shadow_intensity,
                        );
                    }
                } else {
                    // Layered soft drop shadow under video frame / device frame
                    if shadow_intensity > 0.01 {
                        let (sx, sy, sw, sh) = (
                            fx - frame_pad_x,
                            fy - frame_pad_top,
                            fw + frame_pad_x * 2.0,
                            fh + frame_pad_top + frame_pad_bottom * 0.5,
                        );
                        for (spread, dy, alpha_mul) in
                            [(8.0, 6.0, 0.14), (4.0, 4.0, 0.22), (1.0, 2.0, 0.28)]
                        {
                            cr.set_source_rgba(0.0, 0.0, 0.0, alpha_mul * shadow_intensity);
                            rounded_rect(
                                cr,
                                sx - spread * 0.3,
                                sy + dy,
                                sw + spread * 0.6,
                                sh + spread * 0.3,
                                rad + 4.0,
                            );
                            let _ = cr.fill();
                        }
                    }

                    // Device frame back-plate / bezel around `(fx, fy, fw, fh)`
                    if frame_style != "none" {
                        draw_device_frame_backdrop(
                            cr,
                            (fx, fy, fw, fh),
                            rad,
                            frame_style,
                            frame_dark,
                        );
                    }

                    // Paint decoded real video frame (BGRA -> Cairo ImageSurface)
                    let inner_rad = match frame_style {
                        "window" => 0.0,
                        "laptop" | "monitor" => 4.0,
                        "phone" => 14.0,
                        _ => rad,
                    };
                    let _ = cr.save();
                    if frame_style == "window" {
                        // Top flush with titlebar, rounded bottom corners
                        rounded_rect(cr, fx, fy, fw, fh, inner_rad);
                    } else {
                        rounded_rect(cr, fx, fy, fw, fh, inner_rad);
                    }
                    cr.clip();
                    if let Some(frame) = frame_ref.borrow().as_ref() {
                        let pivot_x = fx + zcx * fw;
                        let pivot_y = fy + zcy * fh;
                        cr.translate(pivot_x, pivot_y);
                        cr.scale(zoom_scale, zoom_scale);
                        cr.translate(-pivot_x, -pivot_y);
                        let effective_crop = if follow_fill {
                            let cur_samples = cur_ref.borrow();
                            let (ccx, ccy) = sample_cursor_detailed_at(&cur_samples, m.timeline_sec)
                                .map(|(x, y, _, _, _)| (x, y))
                                .unwrap_or((0.5, 0.5));
                            compute_follow_cursor_crop(crop, source_aspect, fw / fh.max(1.0), ccx, ccy)
                        } else {
                            crop
                        };
                        paint_clip_frame(cr, frame, (fx, fy, fw, fh), source_aspect, effective_crop, turned);
                    } else {
                        let (sr, sg, sb, sa) = tok.surface_1.to_cairo_tuple();
                        cr.set_source_rgba(sr, sg, sb, sa);
                        cr.rectangle(fx, fy, fw, fh);
                        let _ = cr.fill();
                    }

                    // Live cursor overlay from `.cursor.json` honoring `cursorShow`, `cursorAutoHide`, `cursorTheme`, `cursorSize`, `cursorAlwaysArrow`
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
                    let zoom_hides_cursor = active_zoom.and_then(|z| z.hide_cursor).unwrap_or(false);
                    if cursor_show && !zoom_hides_cursor {
                        let cur_samples = cur_ref.borrow();
                        if let Some((cx, cy, visible, clicked, raw_state)) =
                            sample_cursor_detailed_at(&cur_samples, m.timeline_sec)
                        {
                            let auto_hidden = cursor_auto_hide && m.timeline_sec >= 2.0 && {
                                let window_start_ms = (m.timeline_sec - 2.0) * 1000.0;
                                let now_ms = m.timeline_sec * 1000.0;
                                !cur_samples.iter().any(|pt| {
                                    pt.time_ms >= window_start_ms
                                        && pt.time_ms <= now_ms
                                        && (pt.interaction_type.as_deref() == Some("click")
                                            || (pt.cx - cx).abs() > 0.005
                                            || (pt.cy - cy).abs() > 0.005)
                                })
                            };
                            if visible && !auto_hidden {
                                let (cx, cy) = if turned { (1.0 - cx, 1.0 - cy) } else { (cx, cy) };
                                let px = fx + (cx - crop.x) / crop.width * fw;
                                let py = fy + (cy - crop.y) / crop.height * fh;
                                let base_unit = fw.min(fh);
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
                            }
                        }
                    }

                    let _ = cr.restore();

                    // Selected Zoom Region crop reticle + focus target crosshair (unzoomed 1:1 stage space, LIN-A2)
                    if let Some(sel_id) = m.selected_overlay_id.as_deref() {
                        if let Some(z) = doc_borrow.zoom_ranges.iter().find(|z| z.id == sel_id) {
                            let zs = effective_zoom_scale(z.depth, z.custom_scale);
                            let rw = fw / zs;
                            let rh = fh / zs;
                            let rx = (fx + z.focus.cx * fw - rw * 0.5).clamp(fx, fx + fw - rw);
                            let ry = (fy + z.focus.cy * fh - rh * 0.5).clamp(fy, fy + fh - rh);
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

                    // Device frame foreground details (phone Dynamic Island / home bar)
                    if frame_style == "phone" {
                        draw_phone_foreground_details(cr, fx, fy, fw, fh, frame_dark);
                    }
                }

                // Render webcam in Dual Frame / Vertical Stack / Picture-in-Picture (honoring No Webcam!)
                if let Some((bx, by, bw, bh)) = block_cam_rect {
                    if !m.pip_dragging {
                        m.pip_rect_norm = None;
                    }
                    if let Some(cf) = cam_ref.borrow().as_ref() {
                        paint_webcam_box(
                            cr,
                            cf,
                            (bx, by, bw, bh),
                            rad.max(8.0),
                            webcam_mirrored,
                            webcam_crop,
                            webcam_shadow,
                        );
                    }
                } else if use_pip {
                    if let Some(cf) = cam_ref.borrow().as_ref() {
                        let reactive_mul = if webcam_reactive_zoom && active_zoom.is_some() {
                            0.76
                        } else {
                            1.0
                        };
                        let base_h = (vh * (webcam_size_preset / 100.0) * 0.62 * reactive_mul)
                            .clamp(42.0, vh * 0.48);
                        let (pip_w, pip_h) = if webcam_shape == "original" {
                            let cam_ar = (cf.width.max(1) as f64) / (cf.height.max(1) as f64);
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
                                    (vx + margin, vy + margin, (vw - margin * 2.0).max(1.0), (vh - margin * 2.0).max(1.0)),
                                    (pip_w, pip_h),
                                )
                            }
                        } else {
                            let (ax, ay) = anchor_rect_in_bounds(
                                webcam_anchor,
                                (vx + margin, vy + margin, (vw - margin * 2.0).max(1.0), (vh - margin * 2.0).max(1.0)),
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
                        paint_webcam_box(
                            cr,
                            cf,
                            (rx, ry, pip_w, pip_h),
                            pip_rad,
                            webcam_mirrored,
                            webcam_crop,
                            webcam_shadow,
                        );
                        if m.pip_dragging {
                            let (r, g, b, a) = tok.brand.to_cairo_tuple();
                            cr.set_source_rgba(r, g, b, a);
                            cr.set_line_width(2.0);
                            rounded_rect(cr, rx, ry, pip_w, pip_h, pip_rad);
                            let _ = cr.stroke();
                        }
                    }
                } else if !m.pip_dragging {
                    m.pip_rect_norm = None;
                }

                // Live rich annotations inside the composition viewport (Text / Arrow / Blur / Image)
                for ann in &doc_borrow.annotations {
                    if t_ms < ann.start_ms || t_ms > ann.end_ms {
                        continue;
                    }
                    let ax = vx + (ann.position.x / 100.0) * vw;
                    let ay = vy + (ann.position.y / 100.0) * vh;
                    let aw = ((ann.size.width / 100.0) * vw).max(24.0);
                    let ah = ((ann.size.height / 100.0) * vh).max(18.0);
                    let selected = m.selected_overlay_id.as_deref() == Some(ann.id.as_str());
                    draw_rich_annotation(cr, ann, (ax, ay, aw, ah), vh, selected, &tok);
                }
                let _ = cr.restore();

                // Interactive selection hit outlines + bottom-right resize knob for selected annotations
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
                    rounded_rect(cr, ob.x as f64, ob.y as f64, ob.width as f64, ob.height as f64, 6.0);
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
            drag.connect_drag_update(move |_g, offset_x, offset_y| {
                let mut guard = drag_ref.borrow_mut();
                if let Some((target, last_x, last_y)) = guard.as_mut() {
                    let dx = (offset_x - *last_x) as f32;
                    let dy = (offset_y - *last_y) as f32;
                    *last_x = offset_x;
                    *last_y = offset_y;
                    let mut m = model_ref.borrow_mut();
                    let mut d = doc_ref.borrow_mut();
                    if m.apply_drag(&mut d, target, dx, dy) {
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
            drag.connect_drag_end(move |_g, _ox, _oy| {
                if let Some((target, _, _)) = drag_ref.borrow_mut().take() {
                    if matches!(target, StageDragTarget::Pip) {
                        model_ref.borrow_mut().pip_dragging = false;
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
            drag.connect_cancel(move |_g, _seq| {
                if let Some((StageDragTarget::Pip, _, _)) = drag_ref.borrow_mut().take() {
                    model_ref.borrow_mut().pip_dragging = false;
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
            last_uploaded_seq: RefCell::new(0),
        };
        stage.refresh_document(&stage.doc.borrow());
        stage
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
    }

    /// The compositor consumes clip-local cues. Project each cue back to
    /// its own occurrence for the editor clock, including repeated assets.
    fn refresh_captions(&self, doc: &AxcutDocument) {
        use openscreen_core::captions::{raw_caption_cues, read_caption_settings};
        let settings = read_caption_settings(doc);
        self.captions.set_visible(false);
        self.captions.set_text("");
        self.cues.borrow_mut().clear();
        if !settings.enabled {
            return;
        }
        self.cues.replace(raw_caption_cues(doc, &settings));
        self.show_caption(self.model.borrow().timeline_sec);
    }

    fn show_caption(&self, sec: f64) {
        use openscreen_core::captions::{active_caption_cue_at, read_caption_settings};
        let cues = self.cues.borrow();
        let Some(cue) = active_caption_cue_at(&cues, sec) else {
            self.captions.set_visible(false);
            return;
        };
        let settings = read_caption_settings(&self.doc.borrow());
        let h = self.root.height().max(120) as f32;
        let w = self.root.width().max(200) as f32;
        let inset_y = ((h * settings.inset_y / 100.).round() as i32).max(18);
        let inset_x = ((w * settings.inset_x / 100.).round() as i32).max(16);
        let top = settings.anchor_v == "top";
        self.captions.set_margin_top(if top { inset_y } else { 0 });
        self.captions.set_margin_bottom(if top { 0 } else { inset_y });
        self.captions.set_valign(if top { gtk4::Align::Start } else { gtk4::Align::End });
        match settings.anchor_h.as_str() {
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
        let font = (settings.font_size * h / 1080.).clamp(10., 64.);
        let background = if settings.background_enabled {
            format!(
                " background=\"{}\" background_alpha=\"{}%\"",
                glib::markup_escape_text(&settings.background_color),
                (settings.background_opacity * 100.).round() as i32
            )
        } else {
            String::new()
        };
        let markup = format!(
            "<span font_family=\"{}\" size=\"{}\" weight=\"{}\" foreground=\"{}\"{}> {} </span>",
            glib::markup_escape_text(&settings.font_family),
            (font * 768.) as i32,
            if settings.font_weight == "bold" { "bold" } else { "normal" },
            glib::markup_escape_text(&settings.color),
            background,
            glib::markup_escape_text(&cue.text),
        );
        if self.captions.label() != markup {
            self.captions.set_markup(&markup);
        }
        self.captions.set_visible(true);
    }

    /// Clear all decoded frames, webcam frame, cursor samples, selection, and captions
    /// (called on New Project or whenever the timeline becomes empty).
    pub fn clear_frames(&self) {
        *self.last_uploaded_seq.borrow_mut() = 0;
        *self.latest_frame.borrow_mut() = None;
        *self.latest_webcam.borrow_mut() = None;
        *self.cursor_samples.borrow_mut() = Arc::new(Vec::new());
        self.dmabuf_picture.set_paintable(gdk::Paintable::NONE);
        {
            let mut m = self.model.borrow_mut();
            m.timeline_sec = 0.0;
            m.selected_overlay_id = None;
        }
        self.cues.borrow_mut().clear();
        self.captions.set_text("");
        self.captions.set_visible(false);
        self.overlay_canvas.queue_draw();
    }

    /// Update the stage with the latest asynchronously decoded video frame, webcam frame, and cursor
    /// samples without blocking the GTK main thread. Also uploads a GPU `gdk4::MemoryTexture`
    /// onto `dmabuf_picture` when the frame sequence advances.
    pub fn update_decoded_frames(
        &self,
        frame: Option<DecodedFrame>,
        webcam: Option<DecodedFrame>,
        cursor: Arc<Vec<CursorPreviewSample>>,
    ) -> bool {
        let mut changed = false;
        if let Some(f) = frame {
            if *self.last_uploaded_seq.borrow() != f.seq {
                *self.last_uploaded_seq.borrow_mut() = f.seq;
                let stride = (f.width * 4) as usize;
                let bytes = glib::Bytes::from_owned((*f.bgra).clone());
                let tex = gdk::MemoryTexture::new(
                    f.width as i32,
                    f.height as i32,
                    gdk::MemoryFormat::B8g8r8a8,
                    &bytes,
                    stride,
                );
                self.dmabuf_picture.set_paintable(Some(&tex));
                *self.latest_frame.borrow_mut() = Some(f);
                changed = true;
            }
        } else if self.latest_frame.borrow().is_some() {
            *self.last_uploaded_seq.borrow_mut() = 0;
            *self.latest_frame.borrow_mut() = None;
            self.dmabuf_picture.set_paintable(gdk::Paintable::NONE);
            changed = true;
        }
        let webcam_changed = self.latest_webcam.borrow().as_ref().map(|f| f.seq)
            != webcam.as_ref().map(|f| f.seq);
        if webcam_changed {
            *self.latest_webcam.borrow_mut() = webcam;
            changed = true;
        }
        *self.cursor_samples.borrow_mut() = cursor;
        if changed {
            self.overlay_canvas.queue_draw();
        }
        changed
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
        self.dmabuf_picture.set_paintable(Some(&tex));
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
        self.model.borrow_mut().timeline_sec = sec;
        self.show_caption(sec);
        self.overlay_canvas.queue_draw();
    }

    pub fn set_selected_overlay(&self, id: Option<String>) {
        self.model.borrow_mut().selected_overlay_id = id;
        self.overlay_canvas.queue_draw();
    }
}

/// Use the same portable asset roots as the native exporter and the CLI.
pub fn resolve_wallpaper_path(spec: &str) -> Option<PathBuf> {
    let path = PathBuf::from(openscreen_app::settings_store::resolve_bundled_asset_path(spec));
    path.is_file().then_some(path)
}

fn load_wallpaper_surface(spec: &str) -> Option<gtk4::cairo::ImageSurface> {
    let path = resolve_wallpaper_path(spec)?;
    let tex = gdk::Texture::from_filename(&path).ok()?;
    let w = tex.width();
    let h = tex.height();
    if w <= 0 || h <= 0 {
        return None;
    }
    let stride = (w as usize) * 4;
    let mut buf = vec![0u8; stride * (h as usize)];
    tex.download(&mut buf, stride);
    let full = gtk4::cairo::ImageSurface::create_for_data(
        buf,
        gtk4::cairo::Format::ARgb32,
        w,
        h,
        stride as i32,
    )
    .ok()?;
    // Pre-downscale high-res (e.g. 4K) wallpapers once on load so 60+ FPS stage redraws stay < 1 ms
    let max_dim = 960.0;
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
        let angle = obj.get("angleDeg").and_then(|v| v.as_f64()).unwrap_or(135.0);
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

fn make_gradient_surface(
    w: i32,
    h: i32,
    angle_deg: f64,
    stops: &[(f64, f64, f64)],
) -> Option<gtk4::cairo::ImageSurface> {
    let surf = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, w, h).ok()?;
    if let Ok(cr) = gtk4::cairo::Context::new(&surf) {
        paint_linear_gradient(&cr, 0.0, 0.0, w as f64, h as f64, angle_deg, stops);
    }
    Some(surf)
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

/// Fast separable 2-pass box blur on a downscaled copy of `src` for crisp real-time `Blur background`.
fn blur_cairo_surface(
    src: &gtk4::cairo::ImageSurface,
    radius: usize,
) -> Option<gtk4::cairo::ImageSurface> {
    let sw = src.width().max(1) as f64;
    let sh = src.height().max(1) as f64;
    let target_w = 200.0_f64.min(sw);
    let scale = target_w / sw;
    let dw = (sw * scale).round().max(4.0) as i32;
    let dh = (sh * scale).round().max(4.0) as i32;

    let mut small = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, dw, dh).ok()?;
    if let Ok(cr) = gtk4::cairo::Context::new(&small) {
        cr.scale(dw as f64 / sw, dh as f64 / sh);
        let _ = cr.set_source_surface(src, 0.0, 0.0);
        let _ = cr.paint();
    }
    small.flush();
    let w = dw as usize;
    let h = dh as usize;
    let stride = small.stride() as usize;
    let raw = small.data().ok()?;
    let mut buf = vec![0u8; w * h * 4];
    for y in 0..h {
        let row_src = &raw[y * stride..y * stride + w * 4];
        buf[y * w * 4..(y + 1) * w * 4].copy_from_slice(row_src);
    }
    drop(raw);

    let r = radius.clamp(1, (w.min(h) / 3).max(1));
    let mut tmp = vec![0u8; buf.len()];
    for _pass in 0..2 {
        // Horizontal pass
        for y in 0..h {
            let row = y * w * 4;
            for c in 0..4 {
                let mut sum: usize = 0;
                for dx in 0..=r {
                    sum += buf[row + dx.min(w - 1) * 4 + c] as usize;
                }
                sum += (buf[row + c] as usize) * r;
                let denom = 2 * r + 1;
                for x in 0..w {
                    tmp[row + x * 4 + c] = (sum / denom) as u8;
                    let add_x = (x + r + 1).min(w - 1);
                    let rem_x = x.saturating_sub(r);
                    sum = sum + buf[row + add_x * 4 + c] as usize
                        - buf[row + rem_x * 4 + c] as usize;
                }
            }
        }
        // Vertical pass
        for x in 0..w {
            for c in 0..4 {
                let mut sum: usize = 0;
                for dy in 0..=r {
                    sum += tmp[dy.min(h - 1) * w * 4 + x * 4 + c] as usize;
                }
                sum += (tmp[x * 4 + c] as usize) * r;
                let denom = 2 * r + 1;
                for y in 0..h {
                    buf[y * w * 4 + x * 4 + c] = (sum / denom) as u8;
                    let add_y = (y + r + 1).min(h - 1);
                    let rem_y = y.saturating_sub(r);
                    sum = sum + tmp[add_y * w * 4 + x * 4 + c] as usize
                        - tmp[rem_y * w * 4 + x * 4 + c] as usize;
                }
            }
        }
    }

    gtk4::cairo::ImageSurface::create_for_data(
        buf,
        gtk4::cairo::Format::ARgb32,
        dw,
        dh,
        (w * 4) as i32,
    )
    .ok()
}

pub(crate) fn resolve_active_camera_preset(doc: &AxcutDocument, timeline_sec: f64) -> String {
    let t_ms = timeline_sec * 1000.0;
    if let Some(regions) = &doc.layout_regions {
        if let Some(r) = regions.iter().find(|r| t_ms >= r.start_ms && t_ms <= r.end_ms) {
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
        AxcutClipCropRegion { x, y: base.y, width: new_w, height: base.height }
    } else {
        let new_h = (base.height * (cur_aspect / target_aspect)).clamp(0.1, base.height);
        let y = (cy - new_h * 0.5).clamp(base.y, base.y + base.height - new_h);
        AxcutClipCropRegion { x: base.x, y, width: base.width, height: new_h }
    }
}

fn paint_webcam_box(
    cr: &gtk4::cairo::Context,
    cf: &DecodedFrame,
    rect: (f64, f64, f64, f64),
    radius: f64,
    mirrored: bool,
    crop: Option<AxcutClipCropRegion>,
    shadow_intensity: f64,
) {
    let (rx, ry, rw, rh) = rect;
    if shadow_intensity > 0.01 {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.36 * shadow_intensity);
        rounded_rect(cr, rx, ry + 3.0, rw, rh, radius);
        let _ = cr.fill();
    }
    let _ = cr.save();
    rounded_rect(cr, rx, ry, rw, rh, radius);
    cr.clip();
    let cw_i = cf.width as i32;
    let ch_i = cf.height as i32;
    if let Ok(csurf) = gtk4::cairo::ImageSurface::create_for_data(
        (*cf.bgra).clone(),
        gtk4::cairo::Format::ARgb32,
        cw_i,
        ch_i,
        cw_i * 4,
    ) {
        let cw = cw_i.max(1) as f64;
        let ch = ch_i.max(1) as f64;
        let crop_r = crop.unwrap_or(FULL_FRAME);
        let crop_px_w = (cw * crop_r.width).max(1.0);
        let crop_px_h = (ch * crop_r.height).max(1.0);
        let s = (rw / crop_px_w).max(rh / crop_px_h);
        let draw_w = crop_px_w * s;
        let draw_h = crop_px_h * s;
        if mirrored {
            cr.translate(rx + rw, ry);
            cr.scale(-1.0, 1.0);
            cr.translate((rw - draw_w) * 0.5, (rh - draw_h) * 0.5);
        } else {
            cr.translate(rx + (rw - draw_w) * 0.5, ry + (rh - draw_h) * 0.5);
        }
        cr.scale(s, s);
        cr.translate(-cw * crop_r.x, -ch * crop_r.y);
        let _ = cr.set_source_surface(&csurf, 0.0, 0.0);
        let _ = cr.paint();
    }
    let _ = cr.restore();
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
            cr.set_source_rgba(if dark { 1.0 } else { 0.0 }, if dark { 1.0 } else { 0.0 }, if dark { 1.0 } else { 0.0 }, 0.14);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            // Traffic light window controls
            for (idx, (r_c, g_c, b_c)) in [
                (1.0, 0.37, 0.34),
                (0.99, 0.74, 0.18),
                (0.16, 0.78, 0.25),
            ]
            .into_iter()
            .enumerate()
            {
                cr.set_source_rgb(r_c, g_c, b_c);
                cr.arc(bx + 14.0 + idx as f64 * 14.0, by + bar_h * 0.5, 4.2, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        }
        "laptop" => {
            let bezel = 10.0;
            let bx = fx - bezel;
            let by = fy - bezel;
            let bw = fw + bezel * 2.0;
            let bh = fh + bezel * 2.0;
            let (body_r, body_g, body_b) = if dark { (0.09, 0.10, 0.13) } else { (0.86, 0.88, 0.91) };
            let (base_r, base_g, base_b) = if dark { (0.22, 0.25, 0.30) } else { (0.78, 0.81, 0.85) };
            cr.set_source_rgb(body_r, body_g, body_b);
            rounded_rect(cr, bx, by, bw, bh, 12.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
            // Top webcam dot
            cr.set_source_rgba(0.35, 0.42, 0.52, 0.9);
            cr.arc(fx + fw * 0.5, by + bezel * 0.5, 2.2, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            // Laptop aluminum base deck
            let deck_extra = (bw * 0.09).clamp(14.0, 42.0);
            let deck_y = by + bh;
            let deck_h = 12.0;
            cr.set_source_rgb(base_r, base_g, base_b);
            rounded_rect(cr, bx - deck_extra, deck_y, bw + deck_extra * 2.0, deck_h, 5.0);
            let _ = cr.fill();
            // Thumb notch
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
            // Stand neck + foot
            let stand_w = (bw * 0.14).clamp(24.0, 64.0);
            let foot_w = (bw * 0.34).clamp(64.0, 150.0);
            let stand_col = if dark { (0.20, 0.23, 0.28) } else { (0.74, 0.78, 0.83) };
            cr.set_source_rgb(stand_col.0, stand_col.1, stand_col.2);
            cr.rectangle(fx + (fw - stand_w) * 0.5, by + bh, stand_w, 16.0);
            let _ = cr.fill();
            rounded_rect(cr, fx + (fw - foot_w) * 0.5, by + bh + 14.0, foot_w, 6.0, 3.0);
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
    // Dynamic Island pill at top center
    let pill_w = (fw * 0.22).clamp(32.0, 72.0);
    cr.set_source_rgb(0.05, 0.06, 0.08);
    rounded_rect(cr, fx + (fw - pill_w) * 0.5, fy + 6.0, pill_w, 10.0, 5.0);
    let _ = cr.fill();
    // Home bar at bottom
    let bar_w = (fw * 0.34).clamp(44.0, 110.0);
    if dark {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
    } else {
        cr.set_source_rgba(0.15, 0.18, 0.24, 0.65);
    }
    rounded_rect(cr, fx + (fw - bar_w) * 0.5, fy + fh - 8.0, bar_w, 3.5, 2.0);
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
            if ann.style.background_color != "transparent" && !ann.style.background_color.is_empty() {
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
                ArrowDirection::Down => (ax + aw * 0.5, ay + ah * 0.15, ax + aw * 0.5, ay + ah * 0.85),
                ArrowDirection::Left => (ax + aw * 0.85, ay + ah * 0.5, ax + aw * 0.15, ay + ah * 0.5),
                ArrowDirection::Right => (ax + aw * 0.15, ay + ah * 0.5, ax + aw * 0.85, ay + ah * 0.5),
                ArrowDirection::UpRight => (ax + aw * 0.15, ay + ah * 0.85, ax + aw * 0.85, ay + ah * 0.15),
                ArrowDirection::UpLeft => (ax + aw * 0.85, ay + ah * 0.85, ax + aw * 0.15, ay + ah * 0.15),
                ArrowDirection::DownRight => (ax + aw * 0.15, ay + ah * 0.15, ax + aw * 0.85, ay + ah * 0.85),
                ArrowDirection::DownLeft => (ax + aw * 0.85, ay + ah * 0.15, ax + aw * 0.15, ay + ah * 0.85),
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
                        let shade = if (row + col).is_multiple_of(2) { 0.24 } else { 0.42 };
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
                if let Ok(tex) = gdk::Texture::from_filename(path) {
                    let w = tex.width();
                    let h = tex.height();
                    if w > 0 && h > 0 {
                        let stride = (w as usize) * 4;
                        let mut bgra = vec![0u8; stride * (h as usize)];
                        tex.download(&mut bgra, stride);
                        if let Ok(surf) = gtk4::cairo::ImageSurface::create_for_data(
                            bgra,
                            gtk4::cairo::Format::ARgb32,
                            w,
                            h,
                            stride as i32,
                        ) {
                            let _ = cr.save();
                            rounded_rect(cr, ax, ay, aw, ah, 6.0);
                            cr.clip();
                            draw_surface_cover(cr, &surf, ax, ay, aw, ah);
                            let _ = cr.restore();
                            drew = true;
                        }
                    }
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
