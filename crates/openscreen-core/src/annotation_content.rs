//! What an annotation really shows inside its box: letters and their plate, an arrow's strokes, an
//! image kept in proportion. The selection frame hugs it, so it can sit flush against an edge.
//!
//! Text is measured with the bundled fonts and laid out like the three rasterizers do
//! (`compositor/src/text_{linux,windows,macos}.rs`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

use harfrust::{FontRef, ShaperData, UnicodeBuffer};

use crate::document::{
    AnnotationStyle, AnnotationType, ArrowDirection, AxcutAnnotationRegion, FontStyleKind,
    FontWeightKind, TextAlignKind, TextDecorationKind,
};
use crate::scene::is_transparent_bg;
use crate::text_plate;

/// `[left, top, right, bottom]`, in pixels from the box's corner.
type Bounds = [f32; 4];

/// The letters as the scene holds them.
pub fn text_of(ann: &AxcutAnnotationRegion) -> &str {
    ann.text_content.as_deref().filter(|s| !s.is_empty()).unwrap_or(&ann.content)
}

/// Where the content of `ann` is drawn in a box of `size` pixels, with letters `font_px` high.
pub fn drawn_bounds(ann: &AxcutAnnotationRegion, size: [f32; 2], font_px: f32) -> Bounds {
    let whole = [0.0, 0.0, size[0], size[1]];
    let drawn = match ann.kind {
        AnnotationType::Blur => None,
        AnnotationType::Text => text_bounds(text_of(ann), &ann.style, size, font_px),
        AnnotationType::Figure => Some(arrow_bounds(ann, size)),
        AnnotationType::Image => image_bounds(ann, size),
    };
    drawn
        .map(|[l, t, r, b]| [l.max(0.0), t.max(0.0), r.min(size[0]), b.min(size[1])])
        .filter(|[l, t, r, b]| r - l > 0.5 && b - t > 0.5)
        .unwrap_or(whole)
}

/// The compositor draws an arrow in the middle of its box, on a square 100 units wide
/// (`arrow_segments_viewbox`).
fn arrow_bounds(ann: &AxcutAnnotationRegion, [w, h]: [f32; 2]) -> Bounds {
    let (direction, stroke) = ann
        .figure_data
        .as_ref()
        .map_or((ArrowDirection::Right, 4.0), |f| (f.arrow_direction, f.stroke_width as f32));
    let (margin_x, margin_y) = match direction {
        ArrowDirection::Up | ArrowDirection::Down => (35.0, 20.0),
        ArrowDirection::Left | ArrowDirection::Right => (20.0, 35.0),
        _ => (25.0, 25.0),
    };
    let half = stroke.max(0.0) * 0.5;
    let unit = w.min(h) / 100.0;
    let x = (w - 100.0 * unit) * 0.5 + (margin_x - half) * unit;
    let y = (h - 100.0 * unit) * 0.5 + (margin_y - half) * unit;
    [x, y, w - x, h - y]
}

fn image_bounds(ann: &AxcutAnnotationRegion, [w, h]: [f32; 2]) -> Option<Bounds> {
    let source = ann.image_content.as_deref().filter(|s| !s.is_empty()).unwrap_or(&ann.content);
    let (iw, ih) = image_size(source)?;
    let scale = (w / iw as f32).min(h / ih as f32);
    let (x, y) = ((w - iw as f32 * scale) * 0.5, (h - ih as f32 * scale) * 0.5);
    Some([x, y, w - x, h - y])
}

/// Width and height of an image given as a path or a data URI. Kept once read: the frame asks for
/// it at every redraw.
fn image_size(source: &str) -> Option<(u32, u32)> {
    static SIZES: Mutex<Option<HashMap<u64, (u32, u32)>>> = Mutex::new(None);
    if source.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    let key = hasher.finish();
    let mut sizes = SIZES.lock().unwrap_or_else(|e| e.into_inner());
    let sizes = sizes.get_or_insert_with(HashMap::new);
    if let Some(size) = sizes.get(&key) {
        return Some(*size);
    }
    let size = match decode_data_uri(source) {
        Some(bytes) => image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions(),
        None => image::ImageReader::open(source).ok()?.with_guessed_format().ok()?.into_dimensions(),
    }
    .ok()
    .filter(|(w, h)| *w > 0 && *h > 0)?;
    sizes.insert(key, size);
    Some(size)
}

struct Face {
    name: String,
    bold: bool,
    outlines: ttf_parser::Face<'static>,
    font: FontRef<'static>,
    shaper: ShaperData,
}

/// The bundled fonts, or none: sizes are then estimated.
fn faces() -> &'static [Face] {
    static FACES: OnceLock<Vec<Face>> = OnceLock::new();
    FACES.get_or_init(|| {
        #[allow(unused_mut)]
        let mut files = crate::fonts::embedded_font_files();
        #[cfg(test)]
        if files.is_empty() {
            let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fonts");
            files = crate::fonts::font_files_in(std::path::Path::new(repo));
        }
        files
            .iter()
            .filter_map(|path| {
                let (name, weight) = path.file_stem()?.to_str()?.split_once('-')?;
                let data: &'static [u8] = Box::leak(std::fs::read(path).ok()?.into_boxed_slice());
                let font = FontRef::from_index(data, 0).ok()?;
                Some(Face {
                    name: name.to_ascii_lowercase(),
                    bold: weight == "Bold",
                    outlines: ttf_parser::Face::parse(data, 0).ok()?,
                    shaper: ShaperData::new(&font),
                    font,
                })
            })
            .collect()
    })
}

fn face_for(family: &str, bold: bool) -> Option<&'static Face> {
    let wanted = family.replace(' ', "").to_ascii_lowercase();
    let find = |name: &str| faces().iter().find(|f| f.name == name && f.bold == bold);
    find(&wanted).or_else(|| find("inter"))
}

/// One shaped run, in em: its advance, and its ink as `[left, top, right, bottom]` with y going up.
struct Run {
    advance: f32,
    ink: Option<[f32; 4]>,
}

fn shape(face: Option<&Face>, text: &str) -> Run {
    let mut run = Run { advance: 0.0, ink: None };
    let mut push = |advance: f32, ink: Option<[f32; 4]>| {
        if let Some([l, t, r, b]) = ink {
            let ink = [run.advance + l, t, run.advance + r, b];
            run.ink = Some(run.ink.map_or(ink, |[il, it, ir, ib]| {
                [il.min(ink[0]), it.max(ink[1]), ir.max(ink[2]), ib.min(ink[3])]
            }));
        }
        run.advance += advance;
    };
    // A character the font lacks is drawn by another one: about square for CJK and emoji.
    let guess = |c: Option<char>| {
        let width = match c {
            Some(c) if c.is_whitespace() => return (0.3, None),
            Some(c) if c as u32 >= 0x2E80 => 1.0,
            _ => 0.58,
        };
        (width, Some([0.03, 0.8, width - 0.03, -0.1]))
    };
    let Some(face) = face else {
        text.chars().for_each(|c| {
            let (advance, ink) = guess(Some(c));
            push(advance, ink);
        });
        return run;
    };
    let em = f32::from(face.outlines.units_per_em()).max(1.0);
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let shaped = face.shaper.shaper(&face.font).build().shape(buffer, &[]);
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            let (advance, ink) = guess(text[info.cluster as usize..].chars().next());
            push(advance, ink);
            continue;
        }
        let ink = face.outlines.glyph_bounding_box(ttf_parser::GlyphId(info.glyph_id as u16)).map(|b| {
            let (dx, dy) = (pos.x_offset as f32, pos.y_offset as f32);
            [
                (f32::from(b.x_min) + dx) / em,
                (f32::from(b.y_max) + dy) / em,
                (f32::from(b.x_max) + dx) / em,
                (f32::from(b.y_min) + dy) / em,
            ]
        });
        push(pos.x_advance as f32 / em, ink);
    }
    run
}

/// The lines the rasterizers break `content` into, `width` em wide at most.
fn lines(face: Option<&Face>, content: &str, width: f32) -> Vec<Run> {
    let mut out = Vec::new();
    for paragraph in content.split('\n') {
        let paragraph = paragraph.trim_end_matches('\r');
        let (mut start, mut end) = (0, 0);
        for (stop, _) in unicode_linebreak::linebreaks(paragraph) {
            let fits = shape(face, paragraph[start..stop].trim_end()).advance <= width + 1e-3;
            if !fits && end > start {
                out.push(shape(face, paragraph[start..end].trim_end()));
                start = end;
            }
            end = stop;
        }
        out.push(shape(face, paragraph[start..].trim_end()));
    }
    out
}

/// Where the letters, or the plate behind them, are drawn in a box of `[w, h]` pixels.
pub fn text_bounds(
    content: &str,
    style: &AnnotationStyle,
    [w, h]: [f32; 2],
    font_px: f32,
) -> Option<Bounds> {
    if content.trim().is_empty() || font_px <= 0.0 {
        return None;
    }
    let face = face_for(&style.font_family, style.font_weight == FontWeightKind::Bold);
    let (ascent, descent) = face.map_or((0.97, 0.24), |f| {
        let em = f32::from(f.outlines.units_per_em()).max(1.0);
        (f32::from(f.outlines.ascender()) / em, -f32::from(f.outlines.descender()) / em)
    });
    // cosmic-text is given a fixed line height; DirectWrite and CoreText use the font's own.
    let line_h = if cfg!(target_os = "linux") { 1.4 } else { ascent + descent };
    let baseline = (line_h - ascent - descent) * 0.5 + ascent;

    let avail = text_plate::layout_width(w, font_px);
    let lines = lines(face, content, avail / font_px);
    let block_w = lines.iter().fold(0.0f32, |m, l| m.max(l.advance * font_px)).min(avail);
    let block_h = lines.len() as f32 * line_h * font_px;
    let left = (w - avail) * 0.5;
    let top = ((h - block_h) * 0.5).max(0.0);
    let start = |width: f32| match style.text_align {
        TextAlignKind::Left => left,
        TextAlignKind::Center => left + (avail - width) * 0.5,
        TextAlignKind::Right => left + avail - width,
    };

    if !is_transparent_bg(&style.background_color) {
        let (pad_x, pad_y) = text_plate::padding(font_px);
        let x = start(block_w);
        return Some([x - pad_x, top - pad_y, x + block_w + pad_x, top + block_h + pad_y]);
    }

    // No bundled font has an italic file: two rasterizers slant the letters, CoreText does not.
    let slanted = style.font_style == FontStyleKind::Italic && !cfg!(target_os = "macos");
    let slant = if slanted { 0.25 } else { 0.0 };
    let underlined = style.text_decoration == TextDecorationKind::Underline;
    let mut bounds: Option<Bounds> = None;
    for (i, line) in lines.iter().enumerate() {
        let Some([l, t, r, b]) = line.ink else { continue };
        let x = start(line.advance * font_px);
        let y = top + (i as f32 * line_h + baseline) * font_px;
        let b = if underlined { b.min(-0.15) } else { b };
        let ink = [
            x + (l + slant * b.min(0.0)) * font_px,
            y - t * font_px,
            x + (r + slant * t.max(0.0)) * font_px,
            y - b * font_px,
        ];
        bounds = Some(bounds.map_or(ink, |a| {
            [a[0].min(ink[0]), a[1].min(ink[1]), a[2].max(ink[2]), a[3].max(ink[3])]
        }));
    }
    bounds
}

/// Décode une data URL base64 (`data:image/png;base64,AAAA…`) en octets. `None` si ce n'en est
/// pas une — l'appelant retombe alors sur une lecture disque.
///
/// Écrit à la main plutôt qu'avec une dépendance : c'est le seul usage de base64 du projet, et le
/// décodeur tient en quinze lignes vérifiables. Les caractères hors alphabet (retours à la ligne
/// d'un URI replié, `=` de padding) sont ignorés, ce qui rend la fonction tolérante sans être
/// laxiste : un caractère invalide ne peut pas décaler le flux, il est simplement absent.
pub fn decode_data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.strip_prefix("data:")?;
    let comma = rest.find(',')?;
    if !rest[..comma].contains("base64") {
        return None;
    }
    let payload = &rest[comma + 1..];
    let sextet = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32 + 26),
            b'0'..=b'9' => Some((c - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(payload.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in payload.bytes() {
        let Some(v) = sextet(byte) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
