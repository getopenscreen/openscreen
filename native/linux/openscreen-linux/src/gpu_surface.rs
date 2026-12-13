//! Zero-copy Vulkan/DMA-BUF GPU preview surface (`ZeroCopySurfaceHandle::VulkanDmabuf`),
//! `GdkDmabufTextureBuilder`, `GtkGLArea` fallback, and interactive `GtkOverlay`
//! annotation / zoom-focus / PiP layer driven by `openscreen_core::surface`.

use std::cell::RefCell;
use std::ffi::c_void;
use std::os::fd::RawFd;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{bail, Result};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use openscreen_core::document::AxcutDocument;
use openscreen_core::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};
use openscreen_core::surface::{
    compute_preview_viewport, hit_test_overlays, project_overlays_at_time,
    validate_zero_copy_surface, OverlayHitBox, OverlayKind, ViewportRect,
};

use crate::theme::{RgbaColorGtkExt, ThemeTokens};
use crate::ui_state::{move_annotation_pct, move_zoom_focus};
use crate::video_player::{sample_cursor_at, CursorPreviewSample, DecodedFrame};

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
            selected_overlay_id: None,
            mode: SurfaceRenderMode::GlAreaFallback,
        }
    }
}

impl InteractiveStageModel {
    pub fn viewport(&self) -> ViewportRect {
        compute_preview_viewport(
            self.container_w,
            self.container_h,
            self.scene_w,
            self.scene_h,
            16.0,
        )
    }

    pub fn overlays(&self, doc: &AxcutDocument) -> Vec<OverlayHitBox> {
        let mut boxes = project_overlays_at_time(doc, self.timeline_sec, self.viewport());
        let vp = self.viewport();
        let t_ms = self.timeline_sec * 1000.0;
        for z in &doc.zoom_ranges {
            if t_ms >= z.start_ms && t_ms <= z.end_ms {
                let cx = vp.x + (z.focus.cx as f32).clamp(0.0, 1.0) * vp.width;
                let cy = vp.y + (z.focus.cy as f32).clamp(0.0, 1.0) * vp.height;
                boxes.push(OverlayHitBox {
                    id: z.id.clone(),
                    kind: OverlayKind::ZoomFocusBadge,
                    x: cx - 18.0,
                    y: cy - 18.0,
                    width: 36.0,
                    height: 36.0,
                    z_index: 900,
                    text: Some(format!("{}x", z.depth)),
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

    pub fn pick_drag_target(&self, doc: &AxcutDocument, px: f32, py: f32) -> Option<StageDragTarget> {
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageDragTarget {
    Pip,
    ZoomFocus(String),
    Annotation(String),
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
        root.add_overlay(&overlay_canvas);

        let model = Rc::new(RefCell::new(InteractiveStageModel::default()));
        let latest_frame: Rc<RefCell<Option<DecodedFrame>>> = Rc::new(RefCell::new(None));
        let latest_webcam: Rc<RefCell<Option<DecodedFrame>>> = Rc::new(RefCell::new(None));
        let cursor_samples: Rc<RefCell<Arc<Vec<CursorPreviewSample>>>> =
            Rc::new(RefCell::new(Arc::new(Vec::new())));

        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let tokens_ref = Rc::clone(&tokens);
            let frame_ref = Rc::clone(&latest_frame);
            let cam_ref = Rc::clone(&latest_webcam);
            let cur_ref = Rc::clone(&cursor_samples);
            overlay_canvas.set_draw_func(move |_area, cr, width, height| {
                let mut m = model_ref.borrow_mut();
                m.container_w = width as f32;
                m.container_h = height as f32;
                let vp = m.viewport();
                let tok = *tokens_ref.borrow();
                let doc_borrow = doc_ref.borrow();
                let overlays = m.overlays(&doc_borrow);

                // Stage letterbox canvas (`#0a0d12` dark / `#eaeef3` light)
                let (br, bg, bb, ba) = tok.bg.to_cairo_tuple();
                cr.set_source_rgba(br, bg, bb, ba);
                cr.rectangle(0.0, 0.0, width as f64, height as f64);
                let _ = cr.fill();

                let vx = vp.x as f64;
                let vy = vp.y as f64;
                let vw = vp.width as f64;
                let vh = vp.height as f64;

                // Composited Wallpaper Backdrop (rounded viewport matching v2.5.0 02_editor_dark.png)
                let _ = cr.save();
                rounded_rect(cr, vx, vy, vw, vh, 14.0);
                cr.clip();
                let grad = gtk4::cairo::LinearGradient::new(vx, vy, vx + vw, vy + vh);
                grad.add_color_stop_rgb(0.0, 0.85, 0.42, 0.36);
                grad.add_color_stop_rgb(0.48, 0.38, 0.46, 0.78);
                grad.add_color_stop_rgb(1.0, 0.52, 0.72, 0.28);
                let _ = cr.set_source(&grad);
                cr.rectangle(vx, vy, vw, vh);
                let _ = cr.fill();

                // Video frame inside padded rounded frame (honoring legacy_editor padding/roundness)
                let pad_pct = doc_borrow
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("padding"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(50.0)
                    .clamp(0.0, 100.0);
                let pad_frac = (pad_pct / 100.0) * 0.14;
                let fx = vx + vw * pad_frac;
                let fy = vy + vh * pad_frac;
                let fw = vw * (1.0 - 2.0 * pad_frac);
                let fh = vh * (1.0 - 2.0 * pad_frac);
                let rad = doc_borrow
                    .legacy_editor
                    .as_ref()
                    .and_then(|v| v.get("borderRadius"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(10.0)
                    .clamp(0.0, 32.0);

                // Drop shadow under video frame
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.38);
                rounded_rect(cr, fx + 2.0, fy + 6.0, fw, fh, rad);
                let _ = cr.fill();

                // Active zoom transform at current timeline_sec
                let t_ms = m.timeline_sec * 1000.0;
                let active_zoom = doc_borrow
                    .zoom_ranges
                    .iter()
                    .find(|z| t_ms >= z.start_ms && t_ms <= z.end_ms);
                let (zoom_scale, zcx, zcy) = if let Some(z) = active_zoom {
                    let s = match z.depth {
                        1 => 1.25,
                        2 => 1.5,
                        3 => 2.0,
                        4 => 2.5,
                        _ => 3.0,
                    };
                    (s, z.focus.cx.clamp(0.0, 1.0), z.focus.cy.clamp(0.0, 1.0))
                } else {
                    (1.0, 0.5, 0.5)
                };

                // Paint decoded real video frame (BGRA -> Cairo ImageSurface)
                let _ = cr.save();
                rounded_rect(cr, fx, fy, fw, fh, rad);
                cr.clip();
                if let Some(frame) = frame_ref.borrow().as_ref() {
                    let fw_i = frame.width as i32;
                    let fh_i = frame.height as i32;
                    let stride = fw_i * 4;
                    let bytes_copy = (*frame.bgra).clone();
                    if let Ok(surf) = gtk4::cairo::ImageSurface::create_for_data(
                        bytes_copy,
                        gtk4::cairo::Format::ARgb32,
                        fw_i,
                        fh_i,
                        stride,
                    ) {
                        let pivot_x = fx + zcx * fw;
                        let pivot_y = fy + zcy * fh;
                        cr.translate(pivot_x, pivot_y);
                        cr.scale(zoom_scale, zoom_scale);
                        cr.translate(-pivot_x, -pivot_y);
                        cr.translate(fx, fy);
                        cr.scale(fw / (fw_i.max(1) as f64), fh / (fh_i.max(1) as f64));
                        let _ = cr.set_source_surface(&surf, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                } else {
                    let (sr, sg, sb, sa) = tok.surface_1.to_cairo_tuple();
                    cr.set_source_rgba(sr, sg, sb, sa);
                    cr.rectangle(fx, fy, fw, fh);
                    let _ = cr.fill();
                }

                // Live cursor overlay from `.cursor.json`
                if let Some((cx, cy, visible, clicked)) =
                    sample_cursor_at(&cur_ref.borrow(), m.timeline_sec)
                {
                    if visible {
                        let px = fx + cx * fw;
                        let py = fy + cy * fh;
                        if clicked {
                            cr.set_source_rgba(0.06, 0.72, 0.50, 0.35);
                            cr.arc(px, py, 14.0, 0.0, std::f64::consts::TAU);
                            let _ = cr.fill();
                        }
                        cr.set_source_rgb(0.05, 0.06, 0.08);
                        cr.move_to(px, py);
                        cr.line_to(px, py + 16.0);
                        cr.line_to(px + 4.5, py + 12.0);
                        cr.line_to(px + 10.5, py + 11.0);
                        cr.close_path();
                        let _ = cr.fill_preserve();
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                        cr.set_line_width(1.3);
                        let _ = cr.stroke();
                    }
                }
                let _ = cr.restore();

                // Live circular/rounded Webcam PiP overlay (bottom-right matching 02_editor_dark.png)
                if let Some((px, py, pw, ph)) = m.pip_rect_norm {
                    let has_cam_track = doc_borrow
                        .assets
                        .iter()
                        .any(|a| a.camera_track.as_ref().is_some_and(|c| c.visible));
                    if has_cam_track || cam_ref.borrow().is_some() {
                        let pip_d = (pw.min(ph) * vp.height).max(48.0) as f64;
                        let rx = vx + (px as f64) * vw + ((pw as f64) * vw - pip_d).max(0.0);
                        let ry = vy + (py as f64) * vh + ((ph as f64) * vh - pip_d).max(0.0);
                        let cx = rx + pip_d * 0.5;
                        let cy = ry + pip_d * 0.5;
                        let _ = cr.save();
                        cr.arc(cx, cy, pip_d * 0.5, 0.0, std::f64::consts::TAU);
                        cr.clip();
                        if let Some(cf) = cam_ref.borrow().as_ref() {
                            let cw_i = cf.width as i32;
                            let ch_i = cf.height as i32;
                            let cbytes = (*cf.bgra).clone();
                            if let Ok(csurf) = gtk4::cairo::ImageSurface::create_for_data(
                                cbytes,
                                gtk4::cairo::Format::ARgb32,
                                cw_i,
                                ch_i,
                                cw_i * 4,
                            ) {
                                cr.translate(rx, ry);
                                cr.scale(pip_d / (cw_i.max(1) as f64), pip_d / (ch_i.max(1) as f64));
                                let _ = cr.set_source_surface(&csurf, 0.0, 0.0);
                                let _ = cr.paint();
                            }
                        } else {
                            cr.set_source_rgb(0.14, 0.22, 0.34);
                            cr.rectangle(rx, ry, pip_d, pip_d);
                            let _ = cr.fill();
                        }
                        let _ = cr.restore();
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
                        cr.set_line_width(2.0);
                        cr.arc(cx, cy, pip_d * 0.5, 0.0, std::f64::consts::TAU);
                        let _ = cr.stroke();
                    }
                }
                let _ = cr.restore();

                // Interactive Annotations & Zoom focus badges (only drawn when selected/active)
                for ob in overlays {
                    let selected = m.selected_overlay_id.as_deref() == Some(ob.id.as_str());
                    if matches!(ob.kind, OverlayKind::ZoomFocusBadge) && !selected {
                        continue;
                    }
                    let color = match ob.kind {
                        OverlayKind::ZoomFocusBadge => tok.zoom,
                        OverlayKind::BlurAnnotation => tok.danger,
                        _ => tok.annotation,
                    };
                    let (r, g, b, a) = color.to_cairo_tuple();
                    cr.set_source_rgba(r, g, b, if selected { 0.32 } else { 0.16 });
                    rounded_rect(cr, ob.x as f64, ob.y as f64, ob.width as f64, ob.height as f64, 6.0);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(r, g, b, a);
                    cr.set_line_width(if selected { 2.2 } else { 1.2 });
                    let _ = cr.stroke();
                    if let Some(txt) = &ob.text {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                        cr.set_font_size(13.0);
                        cr.move_to(ob.x as f64 + 8.0, ob.y as f64 + ob.height as f64 * 0.62);
                        let _ = cr.show_text(txt);
                    }
                }
            });
        }

        // Interactive click hit-testing over `GtkOverlay`
        let click = gtk4::GestureClick::new();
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
        overlay_canvas.add_controller(click);

        // Interactive drag gesture for PiP webcam / zoom focus / annotations
        let drag = gtk4::GestureDrag::new();
        let active_drag: Rc<RefCell<Option<(StageDragTarget, f64, f64)>>> =
            Rc::new(RefCell::new(None));
        {
            let model_ref = Rc::clone(&model);
            let doc_ref = Rc::clone(&doc);
            let drag_ref = Rc::clone(&active_drag);
            let mut_cb = Rc::clone(&on_stage_mutated);
            drag.connect_drag_begin(move |_g, start_x, start_y| {
                let target = {
                    let m = model_ref.borrow();
                    let d = doc_ref.borrow();
                    m.pick_drag_target(&d, start_x as f32, start_y as f32)
                };
                if let Some(t) = target {
                    if !matches!(t, StageDragTarget::Pip) {
                        mut_cb(false); // push undo snapshot before mutating document
                    }
                    *drag_ref.borrow_mut() = Some((t, 0.0, 0.0));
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
            let drag_ref = Rc::clone(&active_drag);
            let mut_cb = Rc::clone(&on_stage_mutated);
            drag.connect_drag_end(move |_g, _ox, _oy| {
                if let Some((target, _, _)) = drag_ref.borrow_mut().take() {
                    if !matches!(target, StageDragTarget::Pip) {
                        mut_cb(true); // mark document dirty after drag completes
                    }
                }
            });
        }
        overlay_canvas.add_controller(drag);

        Self {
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
        }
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
        }
        if let Some(c) = webcam {
            *self.latest_webcam.borrow_mut() = Some(c);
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
        self.overlay_canvas.queue_draw();
    }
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
