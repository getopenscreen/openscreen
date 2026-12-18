//! Lucide v0.545.0 vector icon bridge backed directly by `openscreen_app::lucide_data`.
//!
//! Renders canonical `VectorIcon` geometry into crisp SVG strings and `gdk4::Texture` /
//! `gtk4::Image` widgets so HUD, HeaderBar, Inspector Rail, and Timeline icons match v2.5.0.

use std::fmt::Write as _;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use openscreen_app::lucide_data::{icon_shapes, SvgShape, VectorIcon};
use openscreen_app::settings_store::resolve_cursor_sprite_entries;

const OFFICIAL_BRAND_MARK_PNG: &[u8] = include_bytes!("../../../../src/assets/openscreen-mark.png");

/// Build a standalone 24×24 Lucide SVG document for `icon` with stroke color `color_hex`
/// (e.g. `"#828c99"`, `"#10b981"`, `"#ffffff"`) and pixel size `size_px`.
pub fn lucide_icon_svg(icon: VectorIcon, size_px: u32, color_hex: &str, stroke_width: f32) -> String {
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size_px}" height="{size_px}" viewBox="0 0 24 24" fill="none" stroke="{color_hex}" stroke-width="{stroke_width}" stroke-linecap="round" stroke-linejoin="round">"#
    );
    for shape in icon_shapes(icon) {
        match *shape {
            SvgShape::Path(d) => {
                let _ = write!(svg, r#"<path d="{d}"/>"#);
            }
            SvgShape::Circle { cx, cy, r } => {
                if icon == VectorIcon::RecordDot {
                    let _ = write!(
                        svg,
                        r#"<circle cx="{cx}" cy="{cy}" r="{r}" fill="{color_hex}"/>"#
                    );
                } else {
                    let _ = write!(svg, r#"<circle cx="{cx}" cy="{cy}" r="{r}"/>"#);
                }
            }
            SvgShape::Rect {
                x,
                y,
                width,
                height,
                rx,
            } => {
                let _ = write!(
                    svg,
                    r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="{rx}"/>"#
                );
            }
            SvgShape::Line { x1, y1, x2, y2 } => {
                let _ = write!(
                    svg,
                    r#"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"/>"#
                );
            }
            SvgShape::Polyline(pts) => {
                let mut pstr = String::new();
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i > 0 {
                        pstr.push(' ');
                    }
                    let _ = write!(pstr, "{x},{y}");
                }
                let _ = write!(svg, r#"<polyline points="{pstr}"/>"#);
            }
            SvgShape::Polygon(pts) => {
                let mut pstr = String::new();
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i > 0 {
                        pstr.push(' ');
                    }
                    let _ = write!(pstr, "{x},{y}");
                }
                let _ = write!(svg, r#"<polygon points="{pstr}"/>"#);
            }
        }
    }
    svg.push_str("</svg>");
    svg
}

/// Build the iconic OpenScreen green aperture brand emblem SVG.
pub fn openscreen_brand_svg(size_px: u32) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size_px}" height="{size_px}" viewBox="0 0 24 24" fill="none">
<circle cx="12" cy="12" r="10" fill="#10b981" fill-opacity="0.16" stroke="#10b981" stroke-width="2"/>
<circle cx="12" cy="12" r="4" fill="#10b981"/>
<line x1="14.31" y1="8" x2="20.05" y2="17.94" stroke="#10b981" stroke-width="1.6"/>
<line x1="9.69" y1="8" x2="21.17" y2="8" stroke="#10b981" stroke-width="1.6"/>
<line x1="7.38" y1="12" x2="13.12" y2="2.06" stroke="#10b981" stroke-width="1.6"/>
</svg>"##
    )
}

/// Create a `gdk4::Texture` from raw SVG markup (returns `None` if SVG codec is unavailable).
pub fn svg_to_texture(svg: &str) -> Option<gdk::Texture> {
    let bytes = glib::Bytes::from_owned(svg.as_bytes().to_vec());
    gdk::Texture::from_bytes(&bytes).ok()
}

/// Construct a `gtk4::Image` rendering a canonical `VectorIcon` from `openscreen_app::lucide_data`,
/// falling back cleanly to `fallback_icon_name` if the runtime lacks SVG decoding.
pub fn lucide_image(
    icon: VectorIcon,
    size_px: i32,
    color_hex: &str,
    fallback_icon_name: &str,
) -> gtk4::Image {
    let svg = lucide_icon_svg(icon, size_px.max(12) as u32, color_hex, 1.9);
    let img = if let Some(tex) = svg_to_texture(&svg) {
        gtk4::Image::from_paintable(Some(&tex))
    } else {
        gtk4::Image::from_icon_name(fallback_icon_name)
    };
    img.set_pixel_size(size_px);
    img.set_size_request(size_px, size_px);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    img
}

/// Construct a `gtk4::Image` for the official OpenScreen brand emblem (`openscreen-mark.png`).
pub fn brand_logo_image(size_px: i32) -> gtk4::Image {
    let bytes = glib::Bytes::from_static(OFFICIAL_BRAND_MARK_PNG);
    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
        let img = gtk4::Image::from_paintable(Some(&tex));
        img.set_pixel_size(size_px);
        img.set_size_request(size_px, size_px);
        return img;
    }
    let svg = openscreen_brand_svg(size_px.max(16) as u32);
    if let Some(tex) = svg_to_texture(&svg) {
        let img = gtk4::Image::from_paintable(Some(&tex));
        img.set_pixel_size(size_px);
        img
    } else {
        let img = gtk4::Image::from_icon_name("camera-video-symbolic");
        img.set_pixel_size(size_px);
        img
    }
}

/// Construct a `gtk4::Image` showing a bundled cursor PNG sprite for `(theme_id, state)`.
pub fn cursor_sprite_image(theme_id: &str, state: &str, size_px: i32) -> Option<gtk4::Image> {
    let entries = resolve_cursor_sprite_entries(theme_id);
    let entry = entries
        .iter()
        .find(|e| e.state == state)
        .or_else(|| entries.iter().find(|e| e.state == "arrow"))?;
    let tex = gdk::Texture::from_filename(&entry.path).ok()?;
    let img = gtk4::Image::from_paintable(Some(&tex));
    img.set_pixel_size(size_px);
    img.set_size_request(size_px, size_px);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    Some(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lucide_svg_renders_valid_markup_from_shared_openscreen_app() {
        let svg = lucide_icon_svg(VectorIcon::Clapperboard, 18, "#828c99", 1.9);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("viewBox=\"0 0 24 24\""));
        assert!(svg.contains("#828c99"));
        assert!(svg.ends_with("</svg>"));

        let rec = lucide_icon_svg(VectorIcon::RecordDot, 16, "#ef4444", 2.0);
        assert!(rec.contains("fill=\"#ef4444\""));
    }
}
