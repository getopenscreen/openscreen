//! Zero-copy GPU surface contracts, viewport letterbox geometry, and overlay hit-testing.
//!
//! Aligns `openscreen-core` with Windows DirectComposition (`IDCompositionDevice` +
//! `IDXGISwapChain1`), macOS `CAMetalLayer`, and Linux Vulkan/DMA-BUF without CPU readback.

use serde::{Deserialize, Serialize};

use crate::document::{AnnotationType, AxcutDocument};
use crate::ffi_abi::{OsGpuBackend, OsGpuSurfaceDesc};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayKind {
    TextAnnotation,
    ImageAnnotation,
    FigureAnnotation,
    BlurAnnotation,
    ZoomFocusBadge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayHitBox {
    pub id: String,
    pub kind: OverlayKind,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub z_index: u32,
    pub text: Option<String>,
}

/// Safe descriptor validation for an FFI [`OsGpuSurfaceDesc`] handle before GPU attach.
pub fn validate_zero_copy_surface(desc: &OsGpuSurfaceDesc) -> Result<(), &'static str> {
    if desc.width == 0 || desc.height == 0 {
        return Err("surface dimensions must be non-zero");
    }
    if !desc.scale_factor.is_finite() || desc.scale_factor <= 0.0 {
        return Err("surface scale_factor must be positive finite");
    }
    if desc.native_handle.is_null() {
        return Err("zero-copy surface requires a non-null native_handle");
    }
    match desc.backend {
        OsGpuBackend::D3D11 | OsGpuBackend::Metal | OsGpuBackend::VulkanDmabuf => Ok(()),
    }
}

/// Compute aspect-preserving viewport coordinates centered within a host container.
pub fn compute_preview_viewport(
    container_w: f32,
    container_h: f32,
    scene_w: f32,
    scene_h: f32,
    padding_px: f32,
) -> ViewportRect {
    let pad = padding_px.max(0.0);
    let avail_w = (container_w - pad * 2.0).max(1.0);
    let avail_h = (container_h - pad * 2.0).max(1.0);
    let src_w = scene_w.max(1.0);
    let src_h = scene_h.max(1.0);

    let scale = (avail_w / src_w).min(avail_h / src_h);
    let width = src_w * scale;
    let height = src_h * scale;
    let x = pad + (avail_w - width) * 0.5;
    let y = pad + (avail_h - height) * 0.5;

    ViewportRect {
        x,
        y,
        width,
        height,
        scale,
    }
}

/// Project visible annotations at `timeline_sec` into pixel-space [`OverlayHitBox`] items
/// sorted from lowest to highest `z_index`.
pub fn project_overlays_at_time(
    doc: &AxcutDocument,
    timeline_sec: f64,
    viewport: ViewportRect,
) -> Vec<OverlayHitBox> {
    let t_ms = timeline_sec * 1000.0;
    let mut boxes: Vec<OverlayHitBox> = doc
        .annotations
        .iter()
        .filter(|ann| t_ms >= ann.start_ms && t_ms <= ann.end_ms)
        .map(|ann| {
            let kind = match ann.kind {
                AnnotationType::Text => OverlayKind::TextAnnotation,
                AnnotationType::Image => OverlayKind::ImageAnnotation,
                AnnotationType::Figure => OverlayKind::FigureAnnotation,
                AnnotationType::Blur => OverlayKind::BlurAnnotation,
            };
            // Annotation position & size in AxcutDocument are percentage [0..100] coordinates.
            // An arrow against the left or top edge has a box that starts before it.
            let min_pos = if ann.kind == AnnotationType::Figure { -1.0 } else { 0.0 };
            let norm_x = (ann.position.x / 100.0).clamp(min_pos, 1.0) as f32;
            let norm_y = (ann.position.y / 100.0).clamp(min_pos, 1.0) as f32;
            let norm_w = (ann.size.width / 100.0).clamp(0.01, 1.0) as f32;
            let norm_h = (ann.size.height / 100.0).clamp(0.01, 1.0) as f32;
            OverlayHitBox {
                id: ann.id.clone(),
                kind,
                x: viewport.x + norm_x * viewport.width,
                y: viewport.y + norm_y * viewport.height,
                width: norm_w * viewport.width,
                height: norm_h * viewport.height,
                z_index: ann.z_index,
                text: ann
                    .text_content
                    .clone()
                    .or_else(|| (!ann.content.is_empty()).then(|| ann.content.clone())),
            }
        })
        .collect();

    boxes.sort_by_key(|b| b.z_index);
    boxes
}

/// Hit-test overlays from highest `z_index` to lowest at point `(px, py)`.
pub fn hit_test_overlays(overlays: &[OverlayHitBox], px: f32, py: f32) -> Option<&OverlayHitBox> {
    overlays
        .iter()
        .rev()
        .filter(|b| px >= b.x && px <= b.x + b.width && py >= b.y && py <= b.y + b.height)
        .max_by_key(|b| b.z_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        create_empty_document, AnnotationStyle, AxcutAnnotationRegion, Point2D, Size2D,
    };
    use std::ffi::c_void;

    #[test]
    fn viewport_letterboxing_and_overlay_hit_test() {
        let vp = compute_preview_viewport(1000.0, 600.0, 1920.0, 1080.0, 20.0);
        // Available 960 x 560: 960 / 1920 = 0.5, 560 / 1080 = 0.5185 -> scale = 0.5 -> 960x540
        assert!((vp.width - 960.0).abs() < 1e-3);
        assert!((vp.height - 540.0).abs() < 1e-3);
        assert!((vp.x - 20.0).abs() < 1e-3);
        assert!((vp.y - 30.0).abs() < 1e-3);

        let mut doc = create_empty_document("vp", "VP", "2026-01-01T00:00:00Z");
        let style = AnnotationStyle {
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
        };
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_back".into(),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            kind: AnnotationType::Text,
            content: "Back".into(),
            text_content: Some("Back".into()),
            image_content: None,
            space: None,
            position: Point2D { x: 10.0, y: 10.0 },
            size: Size2D {
                width: 40.0,
                height: 20.0,
            },
            style: style.clone(),
            z_index: 1,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });
        doc.annotations.push(AxcutAnnotationRegion {
            id: "ann_front".into(),
            start_ms: 0.0,
            end_ms: 5000.0,
            clip_id: None,
            source_start_sec: None,
            source_end_sec: None,
            kind: AnnotationType::Figure,
            content: "Front".into(),
            text_content: None,
            image_content: None,
            space: None,
            position: Point2D { x: 15.0, y: 12.0 },
            size: Size2D {
                width: 20.0,
                height: 15.0,
            },
            style,
            z_index: 5,
            annotation_source: None,
            figure_data: None,
            blur_data: None,
        });

        let overlays = project_overlays_at_time(&doc, 1.0, vp);
        assert_eq!(overlays.len(), 2);
        // Point inside overlapping area hits higher z-index `ann_front`
        let hit = hit_test_overlays(&overlays, vp.x + vp.width * 0.2, vp.y + vp.height * 0.15)
            .unwrap();
        assert_eq!(hit.id, "ann_front");
    }

    #[test]
    fn zero_copy_surface_validation() {
        let bad = OsGpuSurfaceDesc {
            backend: OsGpuBackend::Metal,
            width: 1920,
            height: 1080,
            scale_factor: 2.0,
            native_handle: std::ptr::null_mut(),
            device_handle: std::ptr::null_mut(),
        };
        assert!(validate_zero_copy_surface(&bad).is_err());

        let mut dummy: u8 = 1;
        let good = OsGpuSurfaceDesc {
            backend: OsGpuBackend::Metal,
            width: 1920,
            height: 1080,
            scale_factor: 2.0,
            native_handle: (&mut dummy as *mut u8) as *mut c_void,
            device_handle: std::ptr::null_mut(),
        };
        assert!(validate_zero_copy_surface(&good).is_ok());
    }
}
