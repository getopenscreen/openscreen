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
use openscreen_core::document::Rotation3DPreset;

const OFFICIAL_BRAND_MARK_PNG: &[u8] = include_bytes!("../../../../src/assets/openscreen-mark.png");

/// Build a standalone 24×24 Lucide SVG document for `icon` with stroke color `color_hex`
/// (e.g. `"#828c99"`, `"#009c65"`, `"#ffffff"`) and pixel size `size_px`.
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
    include_str!("../../../../src/assets/openscreen-mark.svg").replacen(
        "<svg ",
        &format!(r#"<svg width="{size_px}" height="{size_px}" "#),
        1,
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

/// Build the exact v2.5 `32×22` 3D camera / Orbit tile SVG (`FloatingInspector.tsx:222-233`).
pub fn zoom_camera_preset_svg(preset: Option<Rotation3DPreset>, color_hex: &str) -> String {
    let body = match preset {
        None => r#"<rect x="6.5" y="5.5" width="19" height="11" rx="1.5"/>"#,
        Some(Rotation3DPreset::Orbit) => {
            r#"<rect x="10.5" y="7.5" width="11" height="7" rx="1"/><ellipse cx="16" cy="11" rx="14" ry="7.5" stroke-dasharray="2 2.5"/>"#
        }
        Some(Rotation3DPreset::Left) => {
            r#"<polygon points="6.1,6.2 25.9,4.7 24.7,17.3 7.2,15.1"/>"#
        }
        Some(Rotation3DPreset::Right) => {
            r#"<polygon points="6.1,4.7 25.9,6.2 24.8,15.1 7.3,17.3"/>"#
        }
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="22" viewBox="0 0 32 22" fill="none" stroke="{color_hex}" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}

/// Construct a `32×22` GTK4 widget rendering the exact v2.5 3D camera / Orbit vector tile icon.
pub fn zoom_camera_preset_widget(preset: Option<Rotation3DPreset>, color_hex: &str) -> gtk4::Widget {
    let svg = zoom_camera_preset_svg(preset, color_hex);
    if let Some(tex) = svg_to_texture(&svg) {
        let pic = gtk4::Picture::new();
        pic.set_paintable(Some(&tex));
        pic.set_can_shrink(true);
        pic.set_content_fit(gtk4::ContentFit::Contain);
        pic.set_size_request(32, 22);
        pic.set_halign(gtk4::Align::Center);
        pic.set_valign(gtk4::Align::Center);
        return pic.upcast();
    }
    let img = gtk4::Image::from_icon_name("video-display-symbolic");
    img.set_pixel_size(18);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    img.upcast()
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

/// Paints an icon centred on a point of a Cairo drawing. Nothing without SVG decoding.
pub fn paint_lucide(cr: &gtk4::cairo::Context, icon: VectorIcon, cx: f64, cy: f64, size: f64, color_hex: &'static str) {
    use gtk4::cairo;
    // Sharp up to a 300 % display.
    const DETAIL: f64 = 3.0;
    type Key = (VectorIcon, u32, &'static str);
    thread_local! {
        static DRAWN: std::cell::RefCell<Vec<(Key, Option<cairo::ImageSurface>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let px = (size * DETAIL).round().max(1.0) as u32;
    let draw = || {
        let texture = svg_to_texture(&lucide_icon_svg(icon, px, color_hex, 2.0))?;
        let (width, height) = (texture.width(), texture.height());
        let stride = cairo::Format::ARgb32.stride_for_width(width as u32).ok()?;
        let mut data = vec![0; stride as usize * height as usize];
        texture.download(&mut data, stride as usize);
        cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, width, height, stride).ok()
    };
    DRAWN.with_borrow_mut(|drawn| {
        let key = (icon, px, color_hex);
        let found = drawn.iter().position(|(k, _)| *k == key).unwrap_or_else(|| {
            drawn.push((key, draw()));
            drawn.len() - 1
        });
        let Some(surface) = &drawn[found].1 else { return };
        let scale = size / f64::from(surface.width().max(1));
        let _ = cr.save();
        cr.translate(cx - size / 2.0, cy - size / 2.0);
        cr.scale(scale, scale);
        if cr.set_source_surface(surface, 0.0, 0.0).is_ok() {
            let _ = cr.paint();
        }
        let _ = cr.restore();
    });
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

    #[test]
    fn zoom_camera_preset_svg_matches_exact_v25_camera_icons() {
        let off = zoom_camera_preset_svg(None, "#cbd5e1");
        assert!(off.contains(r#"viewBox="0 0 32 22""#));
        assert!(off.contains(r#"stroke-width="1.75""#));
        assert!(off.contains(r#"<rect x="6.5" y="5.5" width="19" height="11" rx="1.5"/>"#));

        let orbit = zoom_camera_preset_svg(Some(Rotation3DPreset::Orbit), "#cbd5e1");
        assert!(orbit.contains(r#"<rect x="10.5" y="7.5" width="11" height="7" rx="1"/>"#));
        assert!(orbit.contains(
            r#"<ellipse cx="16" cy="11" rx="14" ry="7.5" stroke-dasharray="2 2.5"/>"#
        ));

        let left = zoom_camera_preset_svg(Some(Rotation3DPreset::Left), "#cbd5e1");
        assert!(left.contains(r#"points="6.1,6.2 25.9,4.7 24.7,17.3 7.2,15.1""#));

        let right = zoom_camera_preset_svg(Some(Rotation3DPreset::Right), "#cbd5e1");
        assert!(right.contains(r#"points="6.1,4.7 25.9,6.2 24.8,15.1 7.3,17.3""#));
    }

    #[test]
    fn openscreen_brand_svg_embeds_six_blade_009c65_mark() {
        let svg = openscreen_brand_svg(24);
        assert!(svg.contains(r#"width="24" height="24""#));
        assert!(svg.contains(r##"fill="#009C65""##));
        assert_eq!(svg.matches(" Z").count(), 6, "brand SVG must have 6 aperture blades");
        assert_eq!(
            svg.matches("A14 14").count(),
            18,
            "6 blades x 3 corners must preserve 1.4% rounding"
        );
        let pkg_svg = include_str!("../../packaging/com.getopenscreen.OpenScreen.svg");
        assert!(pkg_svg.contains(r##"fill="#009C65""##));
        assert_eq!(pkg_svg.matches(" Z").count(), 6);
    }
}
