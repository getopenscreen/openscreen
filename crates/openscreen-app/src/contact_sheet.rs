//! Contact sheet composition, JPEG cropping, pixel-diff change detection, and
//! timestamp grid sampling matching v2.5 `electron/mcp/contact-sheet.ts` and
//! `electron/mcp/media-tools.ts#frameTimes`.

use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use serde::{Deserialize, Serialize};

/// Width of a composed contact sheet, matching a single `getFrames` image.
pub const SHEET_WIDTH: u32 = 1280;
/// Pixel gap between adjacent tiles on a sheet.
pub const GAP: u32 = 2;
/// Dark grey (`#202020`) background behind tiles and for missing frames.
pub const BACKGROUND: u8 = 32;
/// Per-channel delta above which a pixel counts as changed between two frames.
pub const CHANGE_THRESHOLD: u8 = 8;
/// Default JPEG encode quality matching Electron `frame-images.ts` and compositor `to_jpeg`.
pub const JPEG_QUALITY: u8 = 85;
/// Maximum frames in a single `getFrames` call.
pub const MAX_FRAMES: usize = 12;
/// Maximum tiles in a single `getContactSheet` call (6×6).
pub const MAX_SHEET_FRAMES: usize = 36;
/// Maximum before/after pairs in a single `getBeforeAfter` call (6 rows × 2 columns).
pub const MAX_PAIRS: usize = 6;
/// Margin before EOF so video decoders never seek past the last frame (`1 / 60` s).
pub const END_MARGIN_SEC: f64 = 1.0 / 60.0;

const GLYPH_WIDTH: u32 = 5;
const GLYPH_HEIGHT: u32 = 7;

/// Part of a frame, as fractions (`0..=1`) of its width and height from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Whole-pixel rectangle inside an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Summary of where two equal-sized frames differ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedRegion {
    /// Fraction (`0..=1`) of pixels whose RGB channels differed by more than `CHANGE_THRESHOLD`.
    pub share: f64,
    /// Tight bounding box of all changed pixels in normalized `0..=1` coordinates.
    pub region: FrameRegion,
}

/// Raw RGBA8 pixel buffer (`width * height * 4` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// One tile to place on a contact sheet (`jpeg = None` keeps the cell dark with its label).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactSheetTile {
    pub jpeg: Option<Vec<u8>>,
    pub label: String,
}

/// One before/after moment pair for `getBeforeAfter` (2-column paired contact sheets).
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeAfterPair {
    pub sec: f64,
    pub before_jpeg: Option<Vec<u8>>,
    pub after_jpeg: Option<Vec<u8>>,
}

/// Per-moment change summary returned alongside a `getBeforeAfter` paired sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeforeAfterMomentReport {
    pub sec: f64,
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_share: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<FrameRegion>,
}

/// Composed 2-column before/after contact sheet plus per-moment diff telemetry.
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeAfterSheet {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub moments: Vec<BeforeAfterMomentReport>,
}

/// Compute frame timestamps to grab, matching `electron/mcp/media-tools.ts#frameTimes`.
///
/// - When `at_sec` is `Some`, each time is clamped into `[0, max(0, duration_sec - 1/60)]`.
/// - When neither `start_sec` nor `end_sec` is given, `count` times are centered in equal slices
///   across `[0, duration_sec]`, clamped to `last`.
/// - When either `start_sec` or `end_sec` is given, `count` times run inclusively from `from`
///   to `to` (or `(from + to) / 2` when `count == 1`).
pub fn frame_times(
    duration_sec: f64,
    at_sec: Option<&[f64]>,
    count: usize,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
) -> Vec<f64> {
    let dur = if duration_sec.is_finite() {
        duration_sec.max(0.0)
    } else {
        0.0
    };
    let last = (dur - END_MARGIN_SEC).max(0.0);
    if let Some(times) = at_sec {
        return times
            .iter()
            .map(|&t| {
                if t.is_finite() {
                    t.max(0.0).min(last)
                } else {
                    0.0
                }
            })
            .collect();
    }
    if count == 0 {
        return Vec::new();
    }
    if start_sec.is_none() && end_sec.is_none() {
        return (0..count)
            .map(|i| (((i as f64 + 0.5) * dur) / (count as f64)).min(last).max(0.0))
            .collect();
    }
    let from = start_sec
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(0.0)
        .min(last);
    let to = end_sec
        .filter(|v| v.is_finite())
        .unwrap_or(last)
        .max(0.0)
        .min(last)
        .max(from);
    if count == 1 {
        return vec![(from + to) * 0.5];
    }
    (0..count)
        .map(|i| from + ((to - from) * (i as f64)) / ((count - 1) as f64))
        .collect()
}

/// Convert a normalized [`FrameRegion`] into a non-empty [`PixelRect`] inside `width x height`.
pub fn region_rect(width: u32, height: u32, region: &FrameRegion) -> PixelRect {
    if width == 0 || height == 0 {
        return PixelRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let x = ((region.x * width as f64).round() as i64).clamp(0, (width - 1) as i64) as u32;
    let y = ((region.y * height as f64).round() as i64).clamp(0, (height - 1) as i64) as u32;
    let rw = ((region.width * width as f64).round() as i64).clamp(1, (width - x) as i64) as u32;
    let rh = ((region.height * height as f64).round() as i64).clamp(1, (height - y) as i64) as u32;
    PixelRect {
        x,
        y,
        width: rw,
        height: rh,
    }
}

/// Tile width in pixels so `columns` tiles + `(columns - 1) * GAP` fit inside `SHEET_WIDTH`.
pub fn tile_width_for(columns: usize) -> u32 {
    let cols = columns.max(1) as u32;
    SHEET_WIDTH.saturating_sub(GAP.saturating_mul(cols - 1)) / cols
}

/// Default column count matching `media-tools.ts#getContactSheet`.
pub fn default_columns(tile_count: usize) -> usize {
    if tile_count > 24 {
        6
    } else if tile_count > 12 {
        5
    } else {
        4
    }
}

/// Decode an encoded image (JPEG/PNG) into an RGBA8 [`Bitmap`], downscaling to `max_width`
/// (if `max_width > 0` and image is wider; never upscales).
pub fn decode_jpeg_to_bitmap(jpeg: &[u8], max_width: u32) -> Result<Bitmap> {
    let dyn_img = image::load_from_memory(jpeg)
        .context("a frame is not a picture this build can decode")?;
    let rgba = dyn_img.to_rgba8();
    let resized = downscale_rgba(rgba, max_width);
    let (width, height) = resized.dimensions();
    Ok(Bitmap {
        width,
        height,
        pixels: resized.into_raw(),
    })
}

/// Encode an RGBA8 [`Bitmap`] into JPEG bytes at `JPEG_QUALITY` (85).
pub fn encode_bitmap_to_jpeg(bitmap: &Bitmap) -> Result<Vec<u8>> {
    let rgba = RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.pixels.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "bitmap buffer ({} bytes) does not match {}x{} RGBA8",
                bitmap.pixels.len(),
                bitmap.width,
                bitmap.height
            )
        })?;
    let rgb = DynamicImage::ImageRgba8(rgba).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .context("failed to encode contact sheet JPEG")?;
    Ok(out)
}

/// Crop `jpeg` to normalized `region`, downscaling only when wider than `max_width` (if > 0).
pub fn crop_jpeg(jpeg: &[u8], region: &FrameRegion, max_width: u32) -> Result<Vec<u8>> {
    let img = image::load_from_memory(jpeg)
        .context("a frame is not a picture this build can decode")?;
    let rect = region_rect(img.width(), img.height(), region);
    let cropped = img.crop_imm(rect.x, rect.y, rect.width, rect.height).to_rgba8();
    let fitted = downscale_rgba(cropped, max_width);
    let rgb = DynamicImage::ImageRgba8(fitted).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .context("failed to encode cropped JPEG")?;
    Ok(out)
}

/// Pixel-diff two equal-sized RGBA8 bitmaps (`CHANGE_THRESHOLD = 8`), returning the changed
/// pixel share and normalized bounding box, or `None` when no pixel changed.
pub fn changed_region_bitmaps(before: &Bitmap, after: &Bitmap) -> Option<ChangedRegion> {
    if before.width == 0
        || before.height == 0
        || before.width != after.width
        || before.height != after.height
    {
        return None;
    }
    let width = before.width as usize;
    let height = before.height as usize;
    let expected = width * height * 4;
    if before.pixels.len() < expected || after.pixels.len() < expected {
        return None;
    }

    let mut changed: u64 = 0;
    let mut left = width;
    let mut top = height;
    let mut right = 0usize;
    let mut bottom = 0usize;

    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let at = (row + x) * 4;
            if before.pixels[at].abs_diff(after.pixels[at]) <= CHANGE_THRESHOLD
                && before.pixels[at + 1].abs_diff(after.pixels[at + 1]) <= CHANGE_THRESHOLD
                && before.pixels[at + 2].abs_diff(after.pixels[at + 2]) <= CHANGE_THRESHOLD
            {
                continue;
            }
            changed += 1;
            if x < left {
                left = x;
            }
            if x > right {
                right = x;
            }
            if y < top {
                top = y;
            }
            if y > bottom {
                bottom = y;
            }
        }
    }

    if changed == 0 {
        return None;
    }
    Some(ChangedRegion {
        share: (changed as f64) / ((width * height) as f64),
        region: FrameRegion {
            x: (left as f64) / (width as f64),
            y: (top as f64) / (height as f64),
            width: ((right - left + 1) as f64) / (width as f64),
            height: ((bottom - top + 1) as f64) / (height as f64),
        },
    })
}

/// Decode two JPEGs and compute their pixel-diff [`ChangedRegion`] (`CHANGE_THRESHOLD = 8`).
pub fn changed_region(before_jpeg: &[u8], after_jpeg: &[u8]) -> Result<Option<ChangedRegion>> {
    let before = decode_jpeg_to_bitmap(before_jpeg, 0)?;
    let after = decode_jpeg_to_bitmap(after_jpeg, 0)?;
    if before.width != after.width || before.height != after.height {
        bail!(
            "cannot compare frames of different dimensions ({}x{} vs {}x{})",
            before.width,
            before.height,
            after.width,
            after.height
        );
    }
    Ok(changed_region_bitmaps(&before, &after))
}

/// Lay out pre-decoded bitmaps into an RGBA8 contact sheet, drawing crisp 5×7 timestamp labels
/// onto each tile (including dark cells for missing frames).
pub fn compose_contact_sheet_bitmaps(
    tiles: &[(Option<&Bitmap>, &str)],
    columns: usize,
    tile_width: u32,
    tile_height: u32,
) -> Bitmap {
    let cols = columns.max(1) as u32;
    let scale = ((tile_width as f64 / 160.0).round() as u32).max(2);
    let row_height = tile_height.max((GLYPH_HEIGHT + 2) * scale);
    let rows = tiles.len().div_ceil(cols as usize).max(1) as u32;
    let width = cols * tile_width + (cols - 1) * GAP;
    let height = rows * row_height + (rows - 1) * GAP;

    let mut pixels = vec![BACKGROUND; (width as usize) * (height as usize) * 4];
    let mut sheet = Bitmap {
        width,
        height,
        pixels: Vec::new(),
    };
    std::mem::swap(&mut sheet.pixels, &mut pixels);

    for (i, (bitmap, label)) in tiles.iter().enumerate() {
        let col = (i as u32) % cols;
        let row = (i as u32) / cols;
        let left = col * (tile_width + GAP);
        let top = row * (row_height + GAP);
        if let Some(bm) = bitmap {
            blit(&mut sheet, bm, left, top, tile_width, tile_height);
        }
        draw_label(&mut sheet, label, left, top, scale);
    }

    for alpha in sheet.pixels.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    sheet
}

/// Compose up to [`MAX_SHEET_FRAMES`] (36) JPEG tiles into a single `<= 1280px` wide JPEG
/// contact sheet with `#202020` gaps and crisp 5×7 pixel timestamp labels.
///
/// Returns `(jpeg_bytes, sheet_width, sheet_height)`.
pub fn compose_contact_sheet(
    tiles: &[ContactSheetTile],
    columns: usize,
) -> Result<(Vec<u8>, u32, u32)> {
    if tiles.is_empty() {
        bail!("Cannot compose a contact sheet with zero tiles");
    }
    if columns == 0 {
        bail!("Contact sheet column count must be at least 1");
    }
    if tiles.len() > MAX_SHEET_FRAMES {
        bail!(
            "Contact sheet supports at most {MAX_SHEET_FRAMES} tiles, got {}",
            tiles.len()
        );
    }

    let tile_width = tile_width_for(columns);
    let mut decoded: Vec<Option<Bitmap>> = Vec::with_capacity(tiles.len());
    for tile in tiles {
        let bm = match &tile.jpeg {
            Some(bytes) => Some(decode_jpeg_to_bitmap(bytes, tile_width)?),
            None => None,
        };
        decoded.push(bm);
    }

    let tile_height = decoded
        .iter()
        .filter_map(|b| b.as_ref().map(|bm| bm.height))
        .max()
        .unwrap_or(0);
    if tile_height == 0 {
        bail!("No frame to show: the video ends before these times.");
    }

    let refs: Vec<(Option<&Bitmap>, &str)> = decoded
        .iter()
        .zip(tiles.iter())
        .map(|(bm, t)| (bm.as_ref(), t.label.as_str()))
        .collect();

    let sheet = compose_contact_sheet_bitmaps(&refs, columns, tile_width, tile_height);
    let jpeg = encode_bitmap_to_jpeg(&sheet)?;
    Ok((jpeg, sheet.width, sheet.height))
}

/// Compose up to [`MAX_PAIRS`] (6) before/after moment pairs into a 2-column paired contact
/// sheet (`left = checkpoint`, `right = current`) with per-moment diff telemetry.
pub fn compose_before_after_sheet(
    pairs: &[BeforeAfterPair],
    region: Option<&FrameRegion>,
) -> Result<BeforeAfterSheet> {
    if pairs.is_empty() {
        bail!("Cannot compose a before/after sheet with zero moments");
    }
    if pairs.len() > MAX_PAIRS {
        bail!(
            "Before/after comparison supports at most {MAX_PAIRS} pairs, got {}",
            pairs.len()
        );
    }

    type DecodedSide = (Option<Bitmap>, Option<(u32, u32)>);
    type DecodedPair = (Option<Bitmap>, Option<Bitmap>, Option<(u32, u32)>);

    let tile_width = tile_width_for(2);
    let mut decoded_pairs: Vec<DecodedPair> = Vec::with_capacity(pairs.len());

    for pair in pairs {
        let decode_side = |opt: Option<&Vec<u8>>| -> Result<DecodedSide> {
            let Some(bytes) = opt else {
                return Ok((None, None));
            };
            let full = image::load_from_memory(bytes)
                .context("a frame is not a picture this build can decode")?;
            let orig_dims = (full.width(), full.height());
            let working = if let Some(reg) = region {
                let rect = region_rect(full.width(), full.height(), reg);
                full.crop_imm(rect.x, rect.y, rect.width, rect.height).to_rgba8()
            } else {
                full.to_rgba8()
            };
            let fitted = downscale_rgba(working, tile_width);
            let (w, h) = fitted.dimensions();
            Ok((
                Some(Bitmap {
                    width: w,
                    height: h,
                    pixels: fitted.into_raw(),
                }),
                Some(orig_dims),
            ))
        };
        let (before_bm, _) = decode_side(pair.before_jpeg.as_ref())?;
        let (after_bm, after_dims) = decode_side(pair.after_jpeg.as_ref())?;
        decoded_pairs.push((before_bm, after_bm, after_dims));
    }

    let tile_height = decoded_pairs
        .iter()
        .flat_map(|(b, a, _)| [b.as_ref().map(|x| x.height), a.as_ref().map(|x| x.height)])
        .flatten()
        .max()
        .unwrap_or(0);
    if tile_height == 0 {
        bail!("No frame to show: the project ends before these times.");
    }

    let labels: Vec<String> = pairs.iter().map(|p| format!("{:.2}s", p.sec)).collect();
    let mut sheet_tiles: Vec<(Option<&Bitmap>, &str)> = Vec::with_capacity(pairs.len() * 2);
    for (idx, (before_bm, after_bm, _)) in decoded_pairs.iter().enumerate() {
        sheet_tiles.push((before_bm.as_ref(), labels[idx].as_str()));
        sheet_tiles.push((after_bm.as_ref(), labels[idx].as_str()));
    }

    let sheet = compose_contact_sheet_bitmaps(&sheet_tiles, 2, tile_width, tile_height);
    let jpeg = encode_bitmap_to_jpeg(&sheet)?;

    let mut moments = Vec::with_capacity(pairs.len());
    for (pair, (before_bm, after_bm, after_dims)) in pairs.iter().zip(decoded_pairs.iter()) {
        let at = round_digits(pair.sec, 2);
        let (Some(before), Some(after)) = (before_bm.as_ref(), after_bm.as_ref()) else {
            let missing = match (before_bm.is_some(), after_bm.is_some()) {
                (false, false) => "both",
                (false, true) => "checkpoint",
                (true, false) => "now",
                (true, true) => unreachable!(),
            };
            moments.push(BeforeAfterMomentReport {
                sec: at,
                changed: missing != "both",
                missing: Some(missing.to_owned()),
                changed_share: None,
                region: None,
            });
            continue;
        };
        if before.width != after.width || before.height != after.height {
            moments.push(BeforeAfterMomentReport {
                sec: at,
                changed: true,
                missing: None,
                changed_share: None,
                region: None,
            });
            continue;
        }
        let Some(change) = changed_region_bitmaps(before, after) else {
            moments.push(BeforeAfterMomentReport {
                sec: at,
                changed: false,
                missing: None,
                changed_share: None,
                region: None,
            });
            continue;
        };
        let placed = if let Some(reg) = region {
            if let Some((w, h)) = *after_dims {
                let cut = region_rect(w, h, reg);
                FrameRegion {
                    x: (cut.x as f64 + change.region.x * cut.width as f64) / (w as f64),
                    y: (cut.y as f64 + change.region.y * cut.height as f64) / (h as f64),
                    width: (change.region.width * cut.width as f64) / (w as f64),
                    height: (change.region.height * cut.height as f64) / (h as f64),
                }
            } else {
                let cw = reg.width.min(1.0 - reg.x);
                let ch = reg.height.min(1.0 - reg.y);
                FrameRegion {
                    x: reg.x + change.region.x * cw,
                    y: reg.y + change.region.y * ch,
                    width: change.region.width * cw,
                    height: change.region.height * ch,
                }
            }
        } else {
            change.region
        };
        moments.push(BeforeAfterMomentReport {
            sec: at,
            changed: true,
            missing: None,
            changed_share: Some(round_digits(change.share, 4)),
            region: Some(FrameRegion {
                x: round_digits(placed.x, 4),
                y: round_digits(placed.y, 4),
                width: round_digits(placed.width, 4),
                height: round_digits(placed.height, 4),
            }),
        });
    }

    Ok(BeforeAfterSheet {
        jpeg,
        width: sheet.width,
        height: sheet.height,
        moments,
    })
}

fn downscale_rgba(img: RgbaImage, max_width: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if max_width == 0 || w <= max_width {
        return img;
    }
    let new_h = ((u64::from(h) * u64::from(max_width) + u64::from(w) / 2) / u64::from(w)).max(1)
        as u32;
    image::imageops::resize(&img, max_width, new_h, FilterType::Triangle)
}

fn glyph_rows(ch: char) -> Option<&'static [&'static str; 7]> {
    match ch {
        '0' => Some(&[".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."]),
        '1' => Some(&["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."]),
        '2' => Some(&[".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"]),
        '3' => Some(&[".###.", "#...#", "....#", "..##.", "....#", "#...#", ".###."]),
        '4' => Some(&["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."]),
        '5' => Some(&["#####", "#....", "####.", "....#", "....#", "#...#", ".###."]),
        '6' => Some(&["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."]),
        '7' => Some(&["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."]),
        '8' => Some(&[".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."]),
        '9' => Some(&[".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."]),
        '.' => Some(&[".....", ".....", ".....", ".....", ".....", ".##..", ".##.."]),
        's' => Some(&[".....", ".....", ".####", "#....", ".###.", "....#", "####."]),
        '-' => Some(&[".....", ".....", ".....", "#####", ".....", ".....", "....."]),
        ':' => Some(&[".....", ".##..", ".##..", ".....", ".##..", ".##..", "....."]),
        _ => None,
    }
}

fn blit(
    sheet: &mut Bitmap,
    source: &Bitmap,
    left: u32,
    top: u32,
    max_width: u32,
    max_height: u32,
) {
    let copy_w = source
        .width
        .min(max_width)
        .min(sheet.width.saturating_sub(left)) as usize;
    let copy_h = source
        .height
        .min(max_height)
        .min(sheet.height.saturating_sub(top)) as usize;
    let row_bytes = copy_w * 4;
    for y in 0..copy_h {
        let src_start = y * (source.width as usize) * 4;
        let dst_start = (((top as usize) + y) * (sheet.width as usize) + (left as usize)) * 4;
        sheet.pixels[dst_start..dst_start + row_bytes]
            .copy_from_slice(&source.pixels[src_start..src_start + row_bytes]);
    }
}

fn fill_rect(sheet: &mut Bitmap, left: u32, top: u32, width: u32, height: u32, value: u8) {
    let right = sheet.width.min(left.saturating_add(width)) as usize;
    let bottom = sheet.height.min(top.saturating_add(height)) as usize;
    for y in (top as usize)..bottom {
        let row = y * (sheet.width as usize);
        for x in (left as usize)..right {
            let at = (row + x) * 4;
            sheet.pixels[at] = value;
            sheet.pixels[at + 1] = value;
            sheet.pixels[at + 2] = value;
        }
    }
}

fn draw_label(sheet: &mut Bitmap, label: &str, left: u32, top: u32, scale: u32) {
    let advance = (GLYPH_WIDTH + 1) * scale;
    let char_count = label.chars().count() as u32;
    fill_rect(
        sheet,
        left,
        top,
        char_count * advance + scale,
        (GLYPH_HEIGHT + 2) * scale,
        0,
    );
    for (index, ch) in label.chars().enumerate() {
        let Some(rows) = glyph_rows(ch) else {
            continue;
        };
        for (y, row) in rows.iter().enumerate() {
            for (x, b) in row.bytes().enumerate() {
                if b != b'#' {
                    continue;
                }
                fill_rect(
                    sheet,
                    left + scale + (index as u32) * advance + (x as u32) * scale,
                    top + scale + (y as u32) * scale,
                    scale,
                    scale,
                    255,
                );
            }
        }
    }
}

fn round_digits(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_bitmap(width: u32, height: u32, r: u8, g: u8, b: u8) -> Bitmap {
        let mut pixels = vec![255u8; (width as usize) * (height as usize) * 4];
        #[allow(clippy::chunks_exact_to_as_chunks)]
        for px in pixels.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        Bitmap {
            width,
            height,
            pixels,
        }
    }

    fn flat_jpeg(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        encode_bitmap_to_jpeg(&flat_bitmap(width, height, r, g, b)).unwrap()
    }

    #[test]
    fn frame_times_matches_media_tools_edge_cases() {
        // Explicit times clamped to duration - 1/60s.
        let t = frame_times(10.0, Some(&[0.0, 5.0, 12.0]), 6, None, None);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0], 0.0);
        assert_eq!(t[1], 5.0);
        assert!((t[2] - (10.0 - END_MARGIN_SEC)).abs() < 1e-9);

        // Full video spread: centered in equal slices, clear of frame 0.
        let spread = frame_times(12.0, None, 4, None, None);
        assert_eq!(spread, vec![1.5, 4.5, 7.5, 10.5]);

        // Bounded span: inclusive endpoints.
        let span = frame_times(10.0, None, 3, Some(2.0), Some(6.0));
        assert_eq!(span, vec![2.0, 4.0, 6.0]);

        // Single frame over span: midpoint.
        let single = frame_times(10.0, None, 1, Some(2.0), Some(6.0));
        assert_eq!(single, vec![4.0]);

        // Zero duration clamps safely to 0.
        assert_eq!(frame_times(0.0, None, 2, None, None), vec![0.0, 0.0]);
        assert_eq!(frame_times(10.0, None, 0, None, None), Vec::<f64>::new());
    }

    #[test]
    fn region_rect_and_tile_width_parity() {
        assert_eq!(
            region_rect(
                1920,
                1080,
                &FrameRegion {
                    x: 0.5,
                    y: 0.25,
                    width: 0.25,
                    height: 0.5
                }
            ),
            PixelRect {
                x: 960,
                y: 270,
                width: 480,
                height: 540
            }
        );
        // Never overflows or becomes empty.
        assert_eq!(
            region_rect(
                100,
                50,
                &FrameRegion {
                    x: 1.0,
                    y: 1.0,
                    width: 0.001,
                    height: 0.001
                }
            ),
            PixelRect {
                x: 99,
                y: 49,
                width: 1,
                height: 1
            }
        );
        assert_eq!(tile_width_for(4), 318);
        assert_eq!(tile_width_for(2), 639);
        assert!(6 * tile_width_for(6) + 5 * GAP <= SHEET_WIDTH);
    }

    #[test]
    fn contact_sheet_2x2_and_3x2_jpeg_roundtrip_and_dimensions() {
        let tiles_2x2 = vec![
            ContactSheetTile {
                jpeg: Some(flat_jpeg(1920, 1080, 40, 80, 180)),
                label: "1.00s".into(),
            },
            ContactSheetTile {
                jpeg: Some(flat_jpeg(1920, 1080, 180, 80, 40)),
                label: "2.50s".into(),
            },
            ContactSheetTile {
                jpeg: Some(flat_jpeg(1920, 1080, 40, 180, 80)),
                label: "4.00s".into(),
            },
            ContactSheetTile {
                jpeg: None,
                label: "12.40s".into(),
            },
        ];
        let (jpeg_2x2, w2, h2) = compose_contact_sheet(&tiles_2x2, 2).unwrap();
        assert_eq!(&jpeg_2x2[0..2], &[0xff, 0xd8], "must be a valid JPEG");
        assert!(w2 <= SHEET_WIDTH, "sheet width {w2} must be <= {SHEET_WIDTH}");
        assert_eq!(w2, 2 * tile_width_for(2) + GAP);
        let decoded = decode_jpeg_to_bitmap(&jpeg_2x2, 0).unwrap();
        assert_eq!((decoded.width, decoded.height), (w2, h2));

        // 3x2 sheet (3 columns, 2 rows = 6 tiles)
        let tiles_3x2: Vec<ContactSheetTile> = (0..6)
            .map(|i| ContactSheetTile {
                jpeg: Some(flat_jpeg(1280, 720, (i * 40) as u8, 100, 150)),
                label: format!("{}.00s", i + 1),
            })
            .collect();
        let (jpeg_3x2, w3, h3) = compose_contact_sheet(&tiles_3x2, 3).unwrap();
        assert_eq!(&jpeg_3x2[0..2], &[0xff, 0xd8]);
        assert!(w3 <= SHEET_WIDTH);
        assert_eq!(w3, 3 * tile_width_for(3) + 2 * GAP);
        let dec3 = decode_jpeg_to_bitmap(&jpeg_3x2, 0).unwrap();
        assert_eq!((dec3.width, dec3.height), (w3, h3));
    }

    #[test]
    fn crop_jpeg_extracts_normalized_quadrant_and_respects_max_width() {
        // 400x200 image: left half red, right half blue.
        let mut bm = flat_bitmap(400, 200, 220, 20, 20);
        for y in 0..200usize {
            for x in 200..400usize {
                let at = (y * 400 + x) * 4;
                bm.pixels[at] = 20;
                bm.pixels[at + 1] = 20;
                bm.pixels[at + 2] = 220;
            }
        }
        let src = encode_bitmap_to_jpeg(&bm).unwrap();
        let cropped = crop_jpeg(
            &src,
            &FrameRegion {
                x: 0.5,
                y: 0.0,
                width: 0.5,
                height: 1.0,
            },
            100,
        )
        .unwrap();
        let out = decode_jpeg_to_bitmap(&cropped, 0).unwrap();
        assert_eq!((out.width, out.height), (100, 100));
        // Center pixel of the right half must be blue.
        let center = (50 * 100 + 50) * 4;
        assert!(out.pixels[center + 2] > 180 && out.pixels[center] < 60);
    }

    #[test]
    fn changed_region_bitmap_and_jpeg_bounding_box_accuracy() {
        // Exact pixel test matching contact-sheet.test.ts.
        let before = flat_bitmap(100, 50, 60, 60, 60);
        assert_eq!(changed_region_bitmaps(&before, &before), None);

        // Delta <= 8 ignored; delta 9 detected.
        let mut subtle = before.clone();
        subtle.pixels[(5 * 100 + 5) * 4] = 68;
        assert_eq!(changed_region_bitmaps(&before, &subtle), None);
        subtle.pixels[(5 * 100 + 5) * 4] = 69;
        assert_eq!(
            changed_region_bitmaps(&before, &subtle).unwrap().share,
            1.0 / 5000.0
        );

        // Bounding box of a white 40x20 rectangle painted at (20, 10) inside 100x50.
        let mut after = flat_bitmap(100, 50, 60, 60, 60);
        for y in 10..30usize {
            for x in 20..60usize {
                let at = (y * 100 + x) * 4;
                after.pixels[at] = 240;
                after.pixels[at + 1] = 240;
                after.pixels[at + 2] = 240;
            }
        }
        let diff = changed_region_bitmaps(&before, &after).unwrap();
        assert!((diff.share - (800.0 / 5000.0)).abs() < 1e-9);
        assert!((diff.region.x - 0.2).abs() < 1e-9);
        assert!((diff.region.y - 0.2).abs() < 1e-9);
        assert!((diff.region.width - 0.4).abs() < 1e-9);
        assert!((diff.region.height - 0.4).abs() < 1e-9);

        // JPEG round-trip changed_region + paired before/after sheet.
        let b_jpg = encode_bitmap_to_jpeg(&before).unwrap();
        let a_jpg = encode_bitmap_to_jpeg(&after).unwrap();
        let jpg_diff = changed_region(&b_jpg, &a_jpg).unwrap().unwrap();
        assert!(jpg_diff.share > 0.10);
        assert!((jpg_diff.region.x - 0.2).abs() < 0.08);
        assert!((jpg_diff.region.y - 0.2).abs() < 0.08);

        let ba = compose_before_after_sheet(
            &[
                BeforeAfterPair {
                    sec: 1.0,
                    before_jpeg: Some(b_jpg.clone()),
                    after_jpeg: Some(b_jpg),
                },
                BeforeAfterPair {
                    sec: 2.5,
                    before_jpeg: Some(encode_bitmap_to_jpeg(&before).unwrap()),
                    after_jpeg: Some(a_jpg),
                },
            ],
            None,
        )
        .unwrap();
        assert_eq!(&ba.jpeg[0..2], &[0xff, 0xd8]);
        assert!(ba.width <= SHEET_WIDTH);
        assert_eq!(ba.moments.len(), 2);
        assert!(!ba.moments[0].changed);
        assert!(ba.moments[1].changed);
        assert!(ba.moments[1].region.is_some());
    }

    #[test]
    fn thin_strips_keep_label_height_and_sheet_enforces_tile_cap() {
        let tw = tile_width_for(2);
        let strip = flat_bitmap(tw, 1, 120, 120, 120);
        let sheet = compose_contact_sheet_bitmaps(
            &[
                (Some(&strip), "1.00s"),
                (Some(&strip), "2.00s"),
                (Some(&strip), "3.00s"),
            ],
            2,
            tw,
            1,
        );
        // Scale = round(639 / 160) = 4; label plate is 9 * 4 = 36 px tall.
        assert_eq!(sheet.height, 2 * 36 + GAP);
        // All pixels opaque.
        assert!(sheet.pixels.iter().skip(3).step_by(4).all(|&a| a == 255));
        // Gap row between rows 0 and 1 is BACKGROUND (32).
        let gap_pixel = sheet.pixels[(36 * sheet.width as usize) * 4];
        assert_eq!(gap_pixel, BACKGROUND);

        // Enforce 36-tile cap and non-empty check.
        assert!(compose_contact_sheet(&[], 4).is_err());
        let too_many: Vec<ContactSheetTile> = (0..37)
            .map(|i| ContactSheetTile {
                jpeg: None,
                label: format!("{i}.00s"),
            })
            .collect();
        assert!(compose_contact_sheet(&too_many, 6).is_err());
    }
}
