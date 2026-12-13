//! GPU bitmap cache decoding embedded PNGs (`openscreen-mark.png`) and on-disk JPEG/PNG
//! assets (`public/wallpapers/thumbs/*.jpg`, `public/cursors/**/*.png`) into `ID2D1Bitmap1`.

use std::path::{Path, PathBuf};

/// Real OpenScreen brand mark PNG bundled from Electron's `src/assets/openscreen-mark.png`.
pub const OPENSCREEN_MARK_PNG: &[u8] = include_bytes!("../../../src/assets/openscreen-mark.png");

/// Exact wallpaper picker order matching `src/lib/wallpaper.ts` (`WALLPAPER_ORDER`).
pub const WALLPAPER_ORDER: [u8; 18] = [11, 1, 3, 4, 5, 6, 7, 8, 9, 10, 2, 12, 13, 14, 15, 16, 17, 18];

/// Locate the `public/` directory containing `wallpapers/thumbs/wallpaper11.jpg` and `cursors/`.
pub fn resolve_public_dir(custom: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = custom {
        if dir.join("wallpapers/thumbs/wallpaper11.jpg").is_file() {
            return Some(dir.to_path_buf());
        }
        let sub = dir.join("public");
        if sub.join("wallpapers/thumbs/wallpaper11.jpg").is_file() {
            return Some(sub);
        }
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(6) {
            roots.push(anc.to_path_buf());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            roots.push(anc.to_path_buf());
        }
    }
    for anc in Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().take(5) {
        roots.push(anc.to_path_buf());
    }

    for root in roots {
        let public = root.join("public");
        if public.join("wallpapers/thumbs/wallpaper11.jpg").is_file() {
            return Some(public);
        }
        let resources_public = root.join("resources/public");
        if resources_public.join("wallpapers/thumbs/wallpaper11.jpg").is_file() {
            return Some(resources_public);
        }
        if root.join("wallpapers/thumbs/wallpaper11.jpg").is_file() {
            return Some(root);
        }
    }
    None
}

#[cfg(windows)]
mod win_impl {
    use std::collections::{HashMap, HashSet};
    use std::path::Path;

    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        ID2D1Bitmap1, ID2D1BitmapBrush1, ID2D1DeviceContext, D2D1_BITMAP_BRUSH_PROPERTIES1,
        D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_EXTEND_MODE_CLAMP,
        D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows_core::Interface;

    use super::OPENSCREEN_MARK_PNG;
    use crate::ui_model::RectF;

    #[derive(Default)]
    pub struct BitmapCache {
        bitmaps: HashMap<String, ID2D1Bitmap1>,
        failed_keys: HashSet<String>,
    }

    impl BitmapCache {
        pub fn get_brand_logo(&mut self, d2d: &ID2D1DeviceContext) -> Option<&ID2D1Bitmap1> {
            const KEY: &str = "__openscreen_mark__";
            if !self.bitmaps.contains_key(KEY) && !self.failed_keys.contains(KEY) {
                if let Some(bmp) = decode_to_d2d_bitmap(d2d, OPENSCREEN_MARK_PNG) {
                    self.bitmaps.insert(KEY.to_string(), bmp);
                } else {
                    self.failed_keys.insert(KEY.to_string());
                }
            }
            self.bitmaps.get(KEY)
        }

        pub fn set_memory_png_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            key: &str,
            bytes: &[u8],
        ) -> Option<&ID2D1Bitmap1> {
            if let Some(bmp) = decode_to_d2d_bitmap(d2d, bytes) {
                self.failed_keys.remove(key);
                self.bitmaps.insert(key.to_string(), bmp);
                return self.bitmaps.get(key);
            }
            None
        }

        /// Upload raw top-down premultiplied BGRA8 pixels into a cached `ID2D1Bitmap1`,
        /// reusing the existing GPU bitmap in-place via `CopyFromMemory` when dimensions match
        /// (zero GPU allocation churn at 30–60 FPS for live camera preview & source thumbnails).
        pub fn set_bgra_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            key: &str,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Option<&ID2D1Bitmap1> {
            let stride = width.checked_mul(4)?;
            let needed = (stride as usize).checked_mul(height as usize)?;
            if width == 0 || height == 0 || bgra.len() < needed {
                return None;
            }
            let can_reuse = self.bitmaps.get(key).is_some_and(|existing| {
                let sz = unsafe { existing.GetPixelSize() };
                sz.width == width && sz.height == height
            });
            if can_reuse {
                if let Some(existing) = self.bitmaps.get(key) {
                    let ok = unsafe { existing.CopyFromMemory(None, bgra.as_ptr().cast(), stride) }
                        .is_ok();
                    if ok {
                        return self.bitmaps.get(key);
                    }
                }
            }
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                ..Default::default()
            };
            let bmp = unsafe {
                d2d.CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(bgra.as_ptr().cast()),
                    stride,
                    &props,
                )
            }
            .ok()?;
            self.failed_keys.remove(key);
            self.bitmaps.insert(key.to_string(), bmp);
            self.bitmaps.get(key)
        }

        pub fn remove_bitmap(&mut self, key: &str) {
            self.bitmaps.remove(key);
            self.failed_keys.remove(key);
        }

        pub fn get_cached_bitmap(&self, key: &str) -> Option<&ID2D1Bitmap1> {
            self.bitmaps.get(key)
        }

        pub fn get_file_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            path: &Path,
        ) -> Option<&ID2D1Bitmap1> {
            let key = path.to_string_lossy().into_owned();
            if !self.bitmaps.contains_key(&key) && !self.failed_keys.contains(&key) {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Some(bmp) = decode_to_d2d_bitmap(d2d, &bytes) {
                        self.bitmaps.insert(key.clone(), bmp);
                    } else {
                        self.failed_keys.insert(key.clone());
                    }
                } else {
                    self.failed_keys.insert(key.clone());
                }
            }
            self.bitmaps.get(&key)
        }

        pub fn get_data_url_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            data_url: &str,
        ) -> Option<&ID2D1Bitmap1> {
            let key = format!("data:{}", data_url.len());
            if !self.bitmaps.contains_key(&key) && !self.failed_keys.contains(&key) {
                // Fast check for data:image/...;base64,... or fallback file path
                if let Some(path) = data_url.strip_prefix("file:///") {
                    return self.get_file_bitmap(d2d, Path::new(path));
                }
                self.failed_keys.insert(key.clone());
            }
            self.bitmaps.get(&key)
        }

        pub fn get_wallpaper_thumb(
            &mut self,
            d2d: &ID2D1DeviceContext,
            public_dir: &Path,
            wallpaper_num: u8,
        ) -> Option<&ID2D1Bitmap1> {
            let thumb = public_dir.join(format!("wallpapers/thumbs/wallpaper{wallpaper_num}.jpg"));
            if thumb.is_file() {
                return self.get_file_bitmap(d2d, &thumb);
            }
            let full = public_dir.join(format!("wallpapers/wallpaper{wallpaper_num}.jpg"));
            self.get_file_bitmap(d2d, &full)
        }

        pub fn get_cursor_sprite(
            &mut self,
            d2d: &ID2D1DeviceContext,
            public_dir: &Path,
            theme_id: &str,
            sprite: &str,
        ) -> Option<&ID2D1Bitmap1> {
            let path = public_dir.join(format!("cursors/{theme_id}/{sprite}.png"));
            if path.is_file() {
                return self.get_file_bitmap(d2d, &path);
            }
            let fallback = public_dir.join(format!("cursors/default/{sprite}.png"));
            self.get_file_bitmap(d2d, &fallback)
        }

        pub fn get_video_frame_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            video_path: &str,
            time_sec: f64,
            max_w: u32,
            max_h: u32,
        ) -> Option<&ID2D1Bitmap1> {
            let bucket_ms = ((time_sec.max(0.0) * 1000.0) / 250.0).round() as u64 * 250;
            let key = format!("vframe:{video_path}@{bucket_ms}@{max_w}x{max_h}");
            if !self.bitmaps.contains_key(&key) && !self.failed_keys.contains(&key) {
                // Evict stale video frame bitmaps so long scrubbing stays bounded.
                if self
                    .bitmaps
                    .keys()
                    .filter(|k| k.starts_with("vframe:"))
                    .count()
                    >= 12
                {
                    let stale: Vec<String> = self
                        .bitmaps
                        .keys()
                        .filter(|k| k.starts_with("vframe:"))
                        .take(4)
                        .cloned()
                        .collect();
                    for s in stale {
                        self.bitmaps.remove(&s);
                    }
                }
                let sample_sec = bucket_ms as f64 / 1000.0;
                if let Some(png) =
                    crate::settings_store::decode_video_frame_png(video_path, sample_sec, max_w, max_h)
                {
                    if let Some(bmp) = decode_to_d2d_bitmap(d2d, &png) {
                        self.bitmaps.insert(key.clone(), bmp);
                    } else {
                        self.failed_keys.insert(key.clone());
                    }
                } else {
                    self.failed_keys.insert(key.clone());
                }
            }
            self.bitmaps.get(&key)
        }
    }

    pub fn decode_to_d2d_bitmap(
        d2d: &ID2D1DeviceContext,
        bytes: &[u8],
    ) -> Option<ID2D1Bitmap1> {
        let img = image::load_from_memory(bytes).ok()?;
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        let raw = rgba.into_raw();
        let mut bgra = Vec::with_capacity(raw.len());
        for &[rc, gc, bc, ac] in raw.as_chunks::<4>().0 {
            let r = rc as u16;
            let g = gc as u16;
            let b = bc as u16;
            let a = ac as u16;
            let pr = ((r * a + 127) / 255) as u8;
            let pg = ((g * a + 127) / 255) as u8;
            let pb = ((b * a + 127) / 255) as u8;
            bgra.push(pb);
            bgra.push(pg);
            bgra.push(pr);
            bgra.push(ac);
        }

        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };

        unsafe {
            d2d.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(bgra.as_ptr() as *const _),
                w * 4,
                &props,
            )
            .ok()
        }
    }

    /// Draw a bitmap scaled cleanly with CSS `object-fit: cover` / `background-size: cover`
    /// inside a rounded rectangle via `ID2D1BitmapBrush1`.
    ///
    /// # Safety
    /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside a `BeginDraw`/`EndDraw` pair.
    pub unsafe fn draw_rounded_cover_bitmap(
        d2d: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap1,
        rect: RectF,
        radius: f32,
    ) {
        let bmp_size = bitmap.GetSize();
        if bmp_size.width <= 0.0 || bmp_size.height <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0
        {
            return;
        }
        let scale = (rect.width / bmp_size.width).max(rect.height / bmp_size.height);
        let draw_w = bmp_size.width * scale;
        let draw_h = bmp_size.height * scale;
        let ox = rect.x + (rect.width - draw_w) * 0.5;
        let oy = rect.y + (rect.height - draw_h) * 0.5;

        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let Ok(brush): windows_core::Result<ID2D1BitmapBrush1> =
            d2d.CreateBitmapBrush(bitmap, Some(&props), None)
        else {
            return;
        };

        let mat = windows::Foundation::Numerics::Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: ox,
            M32: oy,
        };
        let brush_base: windows::Win32::Graphics::Direct2D::ID2D1Brush = match brush.cast() {
            Ok(b) => b,
            Err(_) => return,
        };
        brush_base.SetTransform(&mat);
        let d2d_r = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: rect.x,
            top: rect.y,
            right: rect.x + rect.width,
            bottom: rect.y + rect.height,
        };
        if radius > 0.2 {
            d2d.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_r,
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
        } else {
            d2d.FillRectangle(&d2d_r, &brush);
        }
    }

    /// Draw a decoded frame bitmap fitted inside `rect` with optional rotation (`0|90|180|270`)
    /// and horizontal mirroring, clipped cleanly to a rounded rectangle.
    ///
    /// # Safety
    /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside a `BeginDraw`/`EndDraw` pair.
    pub unsafe fn draw_fitted_frame_bitmap(
        d2d: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap1,
        rect: RectF,
        radius: f32,
        rotation_deg: i32,
        mirror_x: bool,
        cover: bool,
    ) {
        let bmp_size = bitmap.GetSize();
        if bmp_size.width <= 0.0 || bmp_size.height <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0
        {
            return;
        }
        let deg = rotation_deg.rem_euclid(360);
        let swapped = deg == 90 || deg == 270;
        let eff_w = if swapped { bmp_size.height } else { bmp_size.width };
        let eff_h = if swapped { bmp_size.width } else { bmp_size.height };
        let scale = if cover {
            (rect.width / eff_w).max(rect.height / eff_h)
        } else {
            (rect.width / eff_w).min(rect.height / eff_h)
        };
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let Ok(brush): windows_core::Result<ID2D1BitmapBrush1> =
            d2d.CreateBitmapBrush(bitmap, Some(&props), None)
        else {
            return;
        };
        let brush_base: windows::Win32::Graphics::Direct2D::ID2D1Brush = match brush.cast() {
            Ok(b) => b,
            Err(_) => return,
        };
        let cx_src = bmp_size.width * 0.5;
        let cy_src = bmp_size.height * 0.5;
        let cx_dst = rect.x + rect.width * 0.5;
        let cy_dst = rect.y + rect.height * 0.5;
        let sx = if mirror_x { -scale } else { scale };
        let sy = scale;
        let (m11, m12, m21, m22) = match deg {
            90 => (0.0, sx, -sy, 0.0),
            180 => (-sx, 0.0, 0.0, -sy),
            270 => (0.0, -sx, sy, 0.0),
            _ => (sx, 0.0, 0.0, sy),
        };
        let tx = cx_dst - (cx_src * m11 + cy_src * m21);
        let ty = cy_dst - (cx_src * m12 + cy_src * m22);
        let mat = windows::Foundation::Numerics::Matrix3x2 {
            M11: m11,
            M12: m12,
            M21: m21,
            M22: m22,
            M31: tx,
            M32: ty,
        };
        brush_base.SetTransform(&mat);
        let draw_rect = if cover {
            rect
        } else {
            // Restrict draw bounds to the exact aspect-fitted bitmap rect so `D2D1_EXTEND_MODE_CLAMP`
            // never smears opaque border pixels (e.g. non-square 83x139 `default/arrow.png`) across margins!
            let dst_w = (eff_w * scale).min(rect.width);
            let dst_h = (eff_h * scale).min(rect.height);
            RectF {
                x: rect.x + (rect.width - dst_w) * 0.5,
                y: rect.y + (rect.height - dst_h) * 0.5,
                width: dst_w,
                height: dst_h,
            }
        };
        let d2d_r = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: draw_rect.x,
            top: draw_rect.y,
            right: draw_rect.x + draw_rect.width,
            bottom: draw_rect.y + draw_rect.height,
        };
        if radius > 0.2 {
            d2d.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d2d_r,
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
        } else {
            d2d.FillRectangle(&d2d_r, &brush);
        }
    }
}

#[cfg(windows)]
pub use win_impl::{
    decode_to_d2d_bitmap, draw_fitted_frame_bitmap, draw_rounded_cover_bitmap, BitmapCache,
};
