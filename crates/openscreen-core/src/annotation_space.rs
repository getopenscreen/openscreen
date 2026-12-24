//! Which box an annotation is measured against, and how it moves from one to the other.
//!
//! Text, images and arrows sit on the output frame (`space: "frame"`), so they go anywhere in it,
//! padding included, and neither the padding nor the footage's size moves them. A privacy blur
//! stays on the footage (no `space`): it must follow what it hides.
//!
//! An annotation saved before it had a `space` still draws on the footage, unchanged. [`reanchor`]
//! moves it to the frame, without moving it on screen, the first time its geometry or type is
//! edited. Same rules as v2.5 (`src/lib/ai-edition/annotations/placement.ts`).

use crate::document::{
    AnnotationType, ArrowDirection, AxcutAnnotationRegion, AxcutDocument, AxcutTimeline,
    FontWeightKind, Point2D, Size2D, TextAlignKind,
};
use crate::scene::{
    build_scene_description, compute_export_dimensions, fit_text_font_size_rel, is_transparent_bg,
    SceneOutput, SceneRect,
};
use crate::timeline::{resolve_region_ids, RegionPillOptions, DEFAULT_COALESCE_EPSILON_SEC};

const FRAME_SPACE: &str = "frame";

/// `[x, y, width, height]`, in percent of the box it is measured against.
type PctRect = [f64; 4];

pub fn is_on_frame(ann: &AxcutAnnotationRegion) -> bool {
    ann.space.as_deref() == Some(FRAME_SPACE)
}

/// The `space` a new annotation of this kind starts with.
pub fn default_space(kind: AnnotationType) -> Option<String> {
    (kind != AnnotationType::Blur).then(|| FRAME_SPACE.to_owned())
}

/// The footage at rest (no zoom) at `timeline_sec`, as fractions of the output frame: the box the
/// compositor measures an annotation without `space` against. `None` without any clip.
pub fn footage_rect_at(doc: &AxcutDocument, timeline_sec: f64) -> Option<SceneRect> {
    let clips = &doc.timeline.clips;
    let index = clips
        .iter()
        .position(|c| timeline_sec >= c.timeline_start_sec && timeline_sec < c.timeline_end_sec)
        .or_else(|| clips.len().checked_sub(1))?;
    // Only what the layout depends on: the scene is then cheap to resolve, and always the one drawn.
    let layout_doc = AxcutDocument {
        schema_version: doc.schema_version,
        project: doc.project.clone(),
        assets: doc.assets.clone(),
        transcript: None,
        transcripts: Vec::new(),
        timeline: AxcutTimeline { clips: clips.clone(), ..AxcutTimeline::default() },
        annotations: Vec::new(),
        zoom_ranges: Vec::new(),
        shader_effects: None,
        shader_effect_ranges: None,
        audio_tracks: Vec::new(),
        layout_regions: doc.layout_regions.clone(),
        legacy_editor: doc.legacy_editor.clone(),
        original_narration: None,
        voice_spans: Default::default(),
    };
    let (width, height) = compute_export_dimensions(&layout_doc, "1080p", None);
    let scene = build_scene_description(&layout_doc, SceneOutput { width, height, fps: None });
    let clip = &clips[index];
    let source_sec =
        (clip.source_start_sec + (timeline_sec - clip.timeline_start_sec).max(0.0)) as f32;
    scene
        .layout_regions
        .iter()
        .find(|r| r.clip_index == index && source_sec >= r.start_sec && source_sec < r.end_sec)
        .map(|r| r.layout.screen_rect)
        .or_else(|| scene.layout.layout_by_clip.get(index)?.as_ref().map(|l| l.screen_rect))
        .or(scene.layout.screen_rect)
        .filter(|r| r.width > 0.0 && r.height > 0.0)
}

/// Put annotation `id` in the box its kind belongs to, leaving it where it is on screen. Every
/// fragment of its pill moves with it. Returns whether anything changed.
pub fn reanchor(doc: &mut AxcutDocument, id: &str, timeline_sec: f64) -> bool {
    let misplaced =
        |a: &AxcutAnnotationRegion| is_on_frame(a) != (a.kind != AnnotationType::Blur);
    if !doc.annotations.iter().any(|a| a.id == id && misplaced(a)) {
        return false;
    }
    let footage = footage_rect_at(doc, timeline_sec);
    let (width, height) = compute_export_dimensions(doc, "1080p", None);
    let frame_aspect = width as f32 / height.max(1) as f32;
    let ids = resolve_region_ids(
        &doc.annotations,
        id,
        DEFAULT_COALESCE_EPSILON_SEC,
        RegionPillOptions::default(),
    );
    let mut changed = false;
    for ann in doc.annotations.iter_mut().filter(|a| ids.contains(&a.id) && misplaced(a)) {
        match (ann.kind, footage) {
            (AnnotationType::Blur, footage) => {
                if let Some(f) = footage {
                    set_rect(ann, frame_to_footage(rect_of(ann), f));
                }
                ann.space = None;
            }
            (_, Some(f)) => move_to_frame(ann, f, frame_aspect),
            // No footage to convert through: its numbers would jump, so it stays as it is.
            (_, None) => continue,
        }
        changed = true;
    }
    changed
}

fn move_to_frame(ann: &mut AxcutAnnotationRegion, footage: SceneRect, frame_aspect: f32) {
    let fitted = |ann: &AxcutAnnotationRegion| {
        let content = ann.text_content.as_deref().filter(|s| !s.is_empty()).unwrap_or(&ann.content);
        fit_text_font_size_rel(
            content,
            ann.size.width as f32 / 100.0,
            ann.size.height as f32 / 100.0,
            frame_aspect,
            matches!(ann.style.font_weight, FontWeightKind::Bold),
            !is_transparent_bg(&ann.style.background_color),
        )
    };
    let drawn = fitted(ann) * footage.height;
    let rect = footage_to_frame(rect_of(ann), footage);
    set_rect(ann, rect);
    ann.space = default_space(ann.kind);
    ann.style.font_size = (ann.style.font_size * f64::from(footage.height)).round().clamp(8.0, 200.0);

    // Letters fill their box, and the fit takes the footage to have the frame's shape. When it
    // does not, the same box would give larger letters: tighten it to keep their size.
    if ann.kind == AnnotationType::Text && drawn < fitted(ann) * 0.95 {
        let [x, y, w, h] = rect;
        let anchor = match ann.style.text_align {
            TextAlignKind::Left => 0.0,
            TextAlignKind::Center => 0.5,
            TextAlignKind::Right => 1.0,
        };
        // The fit has fixed margins, so it is not quite proportional: correct the scale twice.
        let mut scale = 1.0;
        for _ in 0..3 {
            scale *= f64::from(drawn / fitted(ann).max(1e-6)).min(1.0 / scale);
            let (sw, sh) = (w * scale, h * scale);
            set_rect(ann, [x + (w - sw) * anchor, y + (h - sh) * 0.5, sw, sh]);
        }
    }
}

/// Keep the shape of what sits on the frame when the frame goes from one aspect ratio (width over
/// height) to another: same centre, same size against the frame's height, smaller only if it would
/// no longer fit across.
pub fn refit(doc: &mut AxcutDocument, from_aspect: f32, to_aspect: f32) -> bool {
    if !(from_aspect > 0.0 && to_aspect > 0.0) || (from_aspect - to_aspect).abs() < 1e-4 {
        return false;
    }
    let scale = f64::from(from_aspect / to_aspect);
    let mut changed = false;
    for ann in &mut doc.annotations {
        // A caption's box spans the frame, whatever its shape.
        if !is_on_frame(ann) || ann.annotation_source.is_some() {
            continue;
        }
        let [x, y, w, h] = rect_of(ann);
        let shrink = (100.0 / (w * scale)).min(1.0);
        let (nw, nh) = (w * scale * shrink, h * shrink);
        set_rect(ann, [x + (w - nw) * 0.5, y + (h - nh) * 0.5, nw, nh]);
        changed = true;
    }
    changed
}

/// Run an edit that may reshape the frame, and [`refit`] the annotations if it did.
pub fn refit_after<R>(doc: &mut AxcutDocument, edit: impl FnOnce(&mut AxcutDocument) -> R) -> R {
    let aspect = |doc: &AxcutDocument| {
        doc.annotations
            .iter()
            .any(is_on_frame)
            .then(|| crate::scene::resolve_document_aspect_ratio(doc, None))
    };
    let before = aspect(doc);
    let result = edit(doc);
    if let (Some(from), Some(to)) = (before, aspect(doc)) {
        refit(doc, from, to);
    }
    result
}

/// How far each edge of a drawn arrow sits inside its box, in percent of that box's reference:
/// `[left, top, right, bottom]`. Zero for every other kind. `aspect` is the reference's width over
/// its height. The compositor draws an arrow in the middle of its box, half its size
/// (`arrow_segments_viewbox`), so the box may leave the frame while the arrow does not.
pub fn drawn_insets(ann: &AxcutAnnotationRegion, aspect: f64) -> [f64; 4] {
    if ann.kind != AnnotationType::Figure {
        return [0.0; 4];
    }
    let (direction, stroke) = ann
        .figure_data
        .as_ref()
        .map_or((ArrowDirection::Right, 4.0), |f| (f.arrow_direction, f.stroke_width));
    let (margin_x, margin_y) = match direction {
        ArrowDirection::Up | ArrowDirection::Down => (35.0, 20.0),
        ArrowDirection::Left | ArrowDirection::Right => (20.0, 35.0),
        _ => (25.0, 25.0),
    };
    let half = stroke.max(0.0) * 0.5;
    let (w, h) = (ann.size.width * aspect, ann.size.height);
    let unit = w.min(h) / 100.0;
    let x = ((w - 100.0 * unit) * 0.5 + (margin_x - half) * unit) / aspect;
    let y = (h - 100.0 * unit) * 0.5 + (margin_y - half) * unit;
    [x, y, x, y]
}

fn rect_of(ann: &AxcutAnnotationRegion) -> PctRect {
    [ann.position.x, ann.position.y, ann.size.width, ann.size.height]
}

/// Write a rect, pushed back into its box. Only an arrow's box may start outside of it.
fn set_rect(ann: &mut AxcutAnnotationRegion, [x, y, w, h]: PctRect) {
    let (w, h) = (w.max(0.1), h.max(0.1));
    let inside = |start: f64, len: f64| {
        if ann.kind == AnnotationType::Figure {
            start.clamp(-len, 100.0)
        } else {
            start.clamp(0.0, (100.0 - len).max(0.0))
        }
    };
    let position = Point2D { x: inside(x, w), y: inside(y, h) };
    ann.position = position;
    ann.size = Size2D { width: w, height: h };
}

fn footage_to_frame([x, y, w, h]: PctRect, footage: SceneRect) -> PctRect {
    let [fx, fy, fw, fh] = [footage.x, footage.y, footage.width, footage.height].map(f64::from);
    [fx * 100.0 + x * fw, fy * 100.0 + y * fh, w * fw, h * fh]
}

fn frame_to_footage([x, y, w, h]: PctRect, footage: SceneRect) -> PctRect {
    let [fx, fy, fw, fh] = [footage.x, footage.y, footage.width, footage.height].map(f64::from);
    [(x - fx * 100.0) / fw, (y - fy * 100.0) / fh, (w / fw).min(100.0), (h / fh).min(100.0)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{apply_command_raw, DocumentCommand};
    use crate::document::validate_document;
    use crate::scene::{SceneAnnotation, SceneDescription};

    /// One 16:9 recording with a wide padding, in a frame of the given format.
    fn doc(aspect_ratio: &str) -> AxcutDocument {
        serde_json::from_value(serde_json::json!({
            "schemaVersion": 9,
            "project": {
                "id": "p", "title": "P",
                "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z"
            },
            "assets": [{
                "id": "a", "kind": "video", "label": "A", "originalPath": "/a.mp4",
                "durationSec": 10.0,
                "video": { "codec": "h264", "width": 1920, "height": 1080, "fps": 30.0 }
            }],
            "timeline": { "clips": [{
                "id": "c", "assetId": "a", "sourceStartSec": 0.0, "sourceEndSec": 10.0,
                "timelineStartSec": 0.0, "timelineEndSec": 10.0, "wordRefs": [], "origin": "user"
            }]},
            "legacyEditor": {
                "aspectRatio": aspect_ratio, "padding": 50.0, "formatFollowCursor": false
            }
        }))
        .expect("test document")
    }

    fn add(doc: &mut AxcutDocument, kind: AnnotationType) -> String {
        let command = DocumentCommand::AddAnnotation {
            kind,
            start_ms: 1000.0,
            end_ms: 3000.0,
            content: "Callout".into(),
            x: 60.0,
            y: 10.0,
            width: 30.0,
            height: 20.0,
        };
        apply_command_raw(doc, command).unwrap().1.unwrap()
    }

    fn scene(doc: &AxcutDocument) -> SceneDescription {
        let (width, height) = compute_export_dimensions(doc, "1080p", None);
        build_scene_description(doc, SceneOutput { width, height, fps: None })
    }

    /// The rect the compositor draws, and its letters' height, as fractions of the frame.
    fn drawn(doc: &AxcutDocument) -> ([f32; 4], f32) {
        let scene = scene(doc);
        let a: &SceneAnnotation = &scene.annotations[0];
        let r = if a.space.as_deref() == Some("frame") {
            SceneRect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }
        } else {
            scene.layout.screen_rect.unwrap()
        };
        let rect = [r.x + a.x * r.width, r.y + a.y * r.height, a.w * r.width, a.h * r.height];
        (rect, a.text.as_ref().map_or(0.0, |t| t.font_size_rel * r.height))
    }

    fn assert_near(a: [f32; 4], b: [f32; 4]) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3), "{a:?} != {b:?}");
    }

    #[test]
    fn a_new_annotation_lives_on_the_frame_and_a_blur_on_the_footage() {
        for (kind, on_frame) in [
            (AnnotationType::Text, true),
            (AnnotationType::Image, true),
            (AnnotationType::Figure, true),
            (AnnotationType::Blur, false),
        ] {
            let mut doc = doc("16:9");
            add(&mut doc, kind);
            assert_eq!(is_on_frame(&doc.annotations[0]), on_frame, "{kind:?}");
        }
    }

    #[test]
    fn a_text_reaches_the_corner_of_the_padding() {
        let mut doc = doc("16:9");
        add(&mut doc, AnnotationType::Text);
        doc.annotations[0].position = Point2D { x: 0.0, y: 0.0 };
        let footage = footage_rect_at(&doc, 1.0).unwrap();
        assert!(footage.x > 0.05 && footage.y > 0.05, "the padding shows: {footage:?}");
        assert_near(drawn(&doc).0, [0.0, 0.0, 0.3, 0.2]);
    }

    #[test]
    fn an_older_annotation_moves_to_the_frame_without_moving_on_screen() {
        for kind in [AnnotationType::Text, AnnotationType::Image, AnnotationType::Figure] {
            let mut doc = doc("16:9");
            let id = add(&mut doc, kind);
            doc.annotations[0].space = None;
            let (rect, letters) = drawn(&doc);
            assert!(reanchor(&mut doc, &id, 1.5));
            assert!(is_on_frame(&doc.annotations[0]));
            let (after, after_letters) = drawn(&doc);
            assert_near(after, rect);
            assert!((after_letters - letters).abs() <= letters * 0.02, "{letters} {after_letters}");
            assert!(!reanchor(&mut doc, &id, 1.5), "nothing left to move");
        }
    }

    #[test]
    fn letters_keep_their_size_when_the_footage_and_the_frame_differ_in_shape() {
        let mut doc = doc("9:16");
        let id = add(&mut doc, AnnotationType::Text);
        doc.annotations[0].space = None;
        let (rect, letters) = drawn(&doc);
        reanchor(&mut doc, &id, 1.5);
        let (after, after_letters) = drawn(&doc);
        assert!((after_letters - letters).abs() <= letters * 0.05, "{letters} {after_letters}");
        for axis in 0..2 {
            let center = |r: [f32; 4]| r[axis] + r[axis + 2] * 0.5;
            assert!((center(after) - center(rect)).abs() < 1e-3);
        }
    }

    #[test]
    fn a_type_change_swaps_the_box_and_nothing_moves() {
        let mut doc = doc("16:9");
        let id = add(&mut doc, AnnotationType::Image);
        doc.annotations[0].position = Point2D { x: 40.0, y: 40.0 };
        let (rect, _) = drawn(&doc);
        doc.annotations[0].kind = AnnotationType::Blur;
        assert!(reanchor(&mut doc, &id, 1.5));
        assert_eq!(doc.annotations[0].space, None);
        assert_near(drawn(&doc).0, rect);
        doc.annotations[0].kind = AnnotationType::Image;
        assert!(reanchor(&mut doc, &id, 1.5));
        assert_near(drawn(&doc).0, rect);
    }

    #[test]
    fn a_blur_made_from_an_annotation_in_the_padding_comes_back_onto_the_footage() {
        let mut doc = doc("16:9");
        let id = add(&mut doc, AnnotationType::Image);
        doc.annotations[0].position = Point2D { x: 0.0, y: 0.0 };
        doc.annotations[0].kind = AnnotationType::Blur;
        reanchor(&mut doc, &id, 1.5);
        validate_document(&doc).unwrap();
        assert_eq!(doc.annotations[0].position, Point2D { x: 0.0, y: 0.0 });
    }

    #[test]
    fn a_new_format_keeps_the_shape_and_the_centre() {
        let mut doc = doc("16:9");
        add(&mut doc, AnnotationType::Image);
        doc.annotations[0].position = Point2D { x: 35.0, y: 40.0 };
        let shape = |doc: &AxcutDocument| {
            let a = &doc.annotations[0];
            a.size.width / a.size.height
                * f64::from(crate::scene::resolve_document_aspect_ratio(doc, None))
        };
        let before = shape(&doc);
        refit_after(&mut doc, |d| d.legacy_editor.as_mut().unwrap()["aspectRatio"] = "9:16".into());
        assert!((shape(&doc) - before).abs() < 1e-3);
        let a = &doc.annotations[0];
        assert!((a.position.x + a.size.width * 0.5 - 50.0).abs() < 1e-3);
        assert!((a.position.y + a.size.height * 0.5 - 50.0).abs() < 1e-3);
    }

    #[test]
    fn an_arrow_touches_the_edge_of_the_frame() {
        let mut doc = doc("16:9");
        add(&mut doc, AnnotationType::Figure);
        let [left, top, _, _] = drawn_insets(&doc.annotations[0], 16.0 / 9.0);
        assert!(left > 0.0 && top > 0.0);
        doc.annotations[0].position = Point2D { x: -left, y: -top };
        validate_document(&doc).unwrap();
        let (rect, _) = drawn(&doc);
        assert!((f64::from(rect[0]) * 100.0 + left).abs() < 1e-3);
        assert!((f64::from(rect[1]) * 100.0 + top).abs() < 1e-3);
    }
}
