//! Which box an annotation is measured against, and how it moves from one to the other.
//!
//! Text, images and arrows sit on the output frame (`space: "frame"`), so they go anywhere in it,
//! padding included, and neither the padding nor the footage's size moves them. A privacy blur
//! stays on the footage (no `space`): it must follow what it hides.
//!
//! An annotation saved before it had a `space` still draws on the footage, unchanged. [`reanchor`]
//! moves it to the frame, without moving it on screen, the first time its geometry or type is
//! edited. Same rules as v2.5 (`src/lib/ai-edition/annotations/placement.ts`).

use std::borrow::Cow;

use crate::annotation_content::{drawn_bounds, text_of};
use crate::document::{
    AnnotationType, AxcutAnnotationRegion, AxcutDocument, AxcutTimeline, FontWeightKind, Point2D,
    Size2D, TextAlignKind,
};
use crate::scene::{
    build_scene_description, compute_export_dimensions, fit_text_font_size_rel, is_transparent_bg,
    SceneOutput, SceneRect, ROUNDNESS_REFERENCE_PX,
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
        spoken_voices: Default::default(),
        markers: Vec::new(),
        color_lut: None,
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
    let fitted = |ann: &AxcutAnnotationRegion| letters_rel(ann, frame_aspect);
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
    ann.position = placed(ann, frame_aspect).position;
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
        let across = drawn_rect(ann, f64::from(from_aspect), from_aspect)[2];
        let shrink = (100.0 / (across * scale)).min(1.0);
        let (nw, nh) = (w * scale * shrink, h * shrink);
        set_rect(ann, [x + (w - nw) * 0.5, y + (h - nh) * 0.5, nw, nh]);
        ann.position = placed(ann, to_aspect).position;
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

/// Height of the letters the scene draws, as a fraction of the height of the text's reference.
fn letters_rel(ann: &AxcutAnnotationRegion, frame_aspect: f32) -> f32 {
    fit_text_font_size_rel(
        text_of(ann),
        ann.size.width as f32 / 100.0,
        ann.size.height as f32 / 100.0,
        frame_aspect,
        matches!(ann.style.font_weight, FontWeightKind::Bold),
        !is_transparent_bg(&ann.style.background_color),
    )
}

/// What is really drawn of `ann`, in percent of its reference: letters and plate, arrow or image
/// instead of the larger box that holds them. `aspect` is the width over the height of that
/// reference; `frame_aspect`, the frame's, sizes the letters.
pub fn drawn_rect(ann: &AxcutAnnotationRegion, aspect: f64, frame_aspect: f32) -> PctRect {
    // A caption fills its band and a blur its zone.
    if ann.kind == AnnotationType::Blur || ann.annotation_source.is_some() {
        return rect_of(ann);
    }
    let [x, y, w, h] = rect_of(ann);
    let height = ROUNDNESS_REFERENCE_PX;
    let width = height * aspect as f32;
    let size = [w as f32 / 100.0 * width, h as f32 / 100.0 * height];
    let font_px = match ann.kind {
        AnnotationType::Text => letters_rel(ann, frame_aspect) * height,
        _ => 0.0,
    };
    let [l, t, r, b] = drawn_bounds(ann, size, font_px);
    let pct = |px: f32, len: f32| f64::from(px / len) * 100.0;
    [x + pct(l, width), y + pct(t, height), pct(r - l, width), pct(b - t, height)]
}

/// The largest box a kind may have, as a fraction of its reference. What is drawn is smaller than
/// its box, so the box must pass the frame for the content to fill it.
pub fn max_box(kind: AnnotationType) -> f32 {
    match kind {
        AnnotationType::Text => 1.5,
        AnnotationType::Figure => 2.0,
        AnnotationType::Image | AnnotationType::Blur => 1.0,
    }
}

/// The annotation with what is drawn of it pushed back inside the frame: its box may pass the edges, its
/// content may not. Longer letters fill more of a box than the ones it was placed with.
pub fn placed(ann: &AxcutAnnotationRegion, frame_aspect: f32) -> Cow<'_, AxcutAnnotationRegion> {
    let [x, y, w, h] = rect_of(ann);
    let boxed = x >= 0.0 && y >= 0.0 && x + w <= 100.0 && y + h <= 100.0;
    if boxed || !is_on_frame(ann) || ann.annotation_source.is_some() {
        return Cow::Borrowed(ann);
    }
    let [dx, dy, dw, dh] = drawn_rect(ann, f64::from(frame_aspect), frame_aspect);
    let mut ann = ann.clone();
    ann.position.x += clamp_start(dx, dw) - dx;
    ann.position.y += clamp_start(dy, dh) - dy;
    Cow::Owned(ann)
}

/// Start of a segment kept in 0..100, untouched when it is longer than that.
fn clamp_start(start: f64, len: f64) -> f64 {
    if len > 100.0 {
        start
    } else {
        start.clamp(0.0, 100.0 - len)
    }
}

/// Move or resize an annotation by what is drawn of it, from `start`, its state when the gesture
/// began. `handle` is the edge held on each axis: -1 left or top, 1 right or bottom, 0 none, so
/// `[0, 0]` moves. The pointer went `delta` percent of the reference, `aspect` wide for its height.
///
/// Only a blur changes shape: the others keep their proportions, around the opposite corner.
pub fn drag(
    start: &AxcutAnnotationRegion,
    handle: [i8; 2],
    delta: [f64; 2],
    aspect: f64,
) -> AxcutAnnotationRegion {
    const MIN_PCT: f64 = 2.0;
    let frame_aspect = aspect as f32;
    let drawn_of = |ann: &AxcutAnnotationRegion| drawn_rect(ann, aspect, frame_aspect);
    let mut ann = placed(start, frame_aspect).into_owned();
    let from = drawn_of(&ann);
    if ann.kind == AnnotationType::Image {
        set_rect(&mut ann, from);
    }
    if handle == [0, 0] {
        ann.position.x += clamp_start(from[0] + delta[0], from[2]) - from[0];
        ann.position.y += clamp_start(from[1] + delta[1], from[3]) - from[1];
        return ann;
    }

    // Per axis: the length asked for, and the most there is up to the edge of the reference.
    let axis = |i: usize| {
        let (origin, len) = (from[i], from[i + 2].max(1e-3));
        let room = match handle[i] {
            -1 => origin + len,
            1 => 100.0 - origin,
            _ => 100.0,
        }
        .max(len);
        (len + f64::from(handle[i]) * delta[i], len, room)
    };
    let (w, h) = (axis(0), axis(1));
    if ann.kind == AnnotationType::Blur {
        let fit = |(wanted, len, room): (f64, f64, f64)| wanted.clamp(MIN_PCT.min(len), room);
        let (nw, nh) = (fit(w), fit(h));
        let place = |i: usize, new: f64| from[i] + if handle[i] < 0 { from[i + 2] - new } else { 0.0 };
        set_rect(&mut ann, [place(0, nw), place(1, nh), nw, nh]);
        return ann;
    }

    let ratio = |(wanted, len, _): (f64, f64, f64)| wanted / len;
    let wanted = if (ratio(w) - 1.0).abs() >= (ratio(h) - 1.0).abs() { ratio(w) } else { ratio(h) };
    let least = (MIN_PCT / w.1).max(MIN_PCT / h.1).min(1.0);
    let cap = f64::from(max_box(ann.kind)) * 100.0;
    let most = (w.2 / w.1)
        .min(h.2 / h.1)
        .min((cap / ann.size.width).min(cap / ann.size.height).max(1.0))
        .max(least);
    let target = wanted.clamp(least, most);

    // Letters are not quite proportional to their box: correct the scale a few times.
    let Size2D { width, height } = ann.size;
    let mut scale = target;
    for _ in 0..4 {
        ann.size = Size2D { width: width * scale, height: height * scale };
        let got = drawn_of(&ann)[2] / from[2].max(1e-3);
        if (got - target).abs() < 1e-4 {
            break;
        }
        scale = (scale * target / got.max(1e-6)).clamp(1e-3, most.max(target) * 1.1);
    }
    let now = drawn_of(&ann);
    let shift = |i: usize| {
        let gap = from[i + 2] - now[i + 2];
        let anchor = match handle[i] {
            -1 => gap,
            1 => 0.0,
            _ => gap * 0.5,
        };
        clamp_start(from[i] + anchor, now[i + 2]) - now[i]
    };
    let (dx, dy) = (shift(0), shift(1));
    ann.position.x += dx;
    ann.position.y += dy;
    if ann.kind == AnnotationType::Text {
        let grown = now[3] / from[3].max(1e-3);
        ann.style.font_size = (start.style.font_size * grown).round().clamp(8.0, 200.0);
    }
    ann
}

fn rect_of(ann: &AxcutAnnotationRegion) -> PctRect {
    [ann.position.x, ann.position.y, ann.size.width, ann.size.height]
}

/// Write a rect. An image or a blur is pushed back into its reference; the box of letters or of an
/// arrow may pass it ([`placed`]).
fn set_rect(ann: &mut AxcutAnnotationRegion, [x, y, w, h]: PctRect) {
    let (w, h) = (w.max(0.1), h.max(0.1));
    let inside = |start: f64, len: f64| match ann.kind {
        AnnotationType::Text | AnnotationType::Figure => start.min(100.0),
        AnnotationType::Image | AnnotationType::Blur => start.clamp(0.0, (100.0 - len).max(0.0)),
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

    /// Every kind that keeps its proportions, long letters, plate and image included.
    fn contents() -> Vec<AxcutDocument> {
        let png = std::env::temp_dir().join("openscreen-annotation-space-300x100.png");
        image::RgbaImage::new(300, 100).save(&png).unwrap();
        let mut docs = Vec::new();
        for (kind, content, background, align) in [
            (AnnotationType::Text, "Callout", "#ffffff", TextAlignKind::Center),
            (AnnotationType::Text, "Callout", "transparent", TextAlignKind::Center),
            (AnnotationType::Text, "A longer note, on\nseveral lines", "#ffffff", TextAlignKind::Left),
            (AnnotationType::Text, "A longer note, on\nseveral lines", "transparent", TextAlignKind::Right),
            (AnnotationType::Figure, "", "transparent", TextAlignKind::Center),
            (AnnotationType::Image, png.to_str().unwrap(), "transparent", TextAlignKind::Center),
        ] {
            let mut doc = doc("16:9");
            add(&mut doc, kind);
            let ann = &mut doc.annotations[0];
            ann.content = content.into();
            ann.text_content = None;
            ann.image_content = None;
            ann.style.background_color = background.into();
            ann.style.text_align = align;
            docs.push(doc);
        }
        docs
    }

    const WIDE: f64 = 16.0 / 9.0;

    fn drawn_pct(ann: &AxcutAnnotationRegion) -> PctRect {
        drawn_rect(ann, WIDE, WIDE as f32)
    }

    #[test]
    fn what_is_drawn_is_smaller_than_its_box_and_touches_all_four_edges() {
        for mut doc in contents() {
            let start = doc.annotations[0].clone();
            let from = drawn_pct(&start);
            assert!(from[2] < 29.9 || from[3] < 19.9, "{:?} hugs: {from:?}", start.kind);
            for (delta, corner) in [
                ([-500.0, -500.0], [0.0, 0.0]),
                ([500.0, 500.0], [100.0 - from[2], 100.0 - from[3]]),
            ] {
                let moved = drag(&start, [0, 0], delta, WIDE);
                let to = drawn_pct(&moved);
                assert!((to[0] - corner[0]).abs() < 0.01 && (to[1] - corner[1]).abs() < 0.01, "{to:?}");
                assert!((to[2] - from[2]).abs() < 0.01, "a move keeps the size");
                // The scene draws it there, and a gesture that goes on does not jump.
                doc.annotations[0] = moved.clone();
                validate_document(&doc).unwrap();
                let (rect, _) = drawn(&doc);
                assert!((f64::from(rect[0]) * 100.0 - moved.position.x).abs() < 1e-3);
                assert!((f64::from(rect[1]) * 100.0 - moved.position.y).abs() < 1e-3);
                assert_eq!(drag(&moved, [0, 0], [0.0, 0.0], WIDE).position, moved.position);
            }
        }
    }

    #[test]
    fn a_corner_resizes_what_is_drawn_around_the_opposite_one() {
        for doc in contents() {
            let start = &doc.annotations[0];
            let from = drawn_pct(start);
            let grown = drawn_pct(&drag(start, [-1, 1], [-from[2] * 0.5, 0.0], WIDE));
            assert!((grown[2] / from[2] - 1.5).abs() < 0.01, "{:?} {from:?} {grown:?}", start.kind);
            assert!((grown[3] / from[3] - 1.5).abs() < 0.05, "{from:?} {grown:?}");
            assert!((grown[0] + grown[2] - from[0] - from[2]).abs() < 0.05, "right edge");
            assert!((grown[1] - from[1]).abs() < 0.05, "top edge");
            // Pulled far away, it stops at the edges.
            let huge = drawn_pct(&drag(start, [-1, 1], [-900.0, 900.0], WIDE));
            assert!(huge[0] > -0.01 && huge[1] + huge[3] < 100.01, "{huge:?}");
            let tiny = drawn_pct(&drag(start, [-1, 1], [900.0, 0.0], WIDE));
            assert!(tiny[2] > 1.0 && tiny[3] > 1.0, "{tiny:?}");
        }
    }

    #[test]
    fn a_blur_keeps_its_box_and_its_free_shape() {
        let mut doc = doc("16:9");
        add(&mut doc, AnnotationType::Blur);
        let start = &doc.annotations[0];
        let resized = drag(start, [1, 0], [5.0, 40.0], WIDE);
        assert_eq!(rect_of(&resized), [60.0, 10.0, 35.0, 20.0]);
        assert_eq!(rect_of(&drag(start, [0, 0], [-90.0, 90.0], WIDE)), [0.0, 80.0, 30.0, 20.0]);
    }

    #[test]
    fn longer_letters_in_a_corner_stay_in_the_frame() {
        let mut doc = doc("16:9");
        add(&mut doc, AnnotationType::Text);
        doc.annotations[0] = drag(&doc.annotations[0], [0, 0], [-500.0, -500.0], WIDE);
        assert!(doc.annotations[0].position.x < 0.0, "the box passes the edge");
        doc.annotations[0].text_content = Some("Callouts everywhere in\nthe whole corner".into());
        let scene = scene(&doc);
        let mut placed = doc.annotations[0].clone();
        placed.position.x = f64::from(scene.annotations[0].x) * 100.0;
        placed.position.y = f64::from(scene.annotations[0].y) * 100.0;
        let to = drawn_pct(&placed);
        assert!(to[0] > -0.01 && to[1] > -0.01, "{to:?}");
    }
}
