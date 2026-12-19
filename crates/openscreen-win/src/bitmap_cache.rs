//! GPU bitmap cache decoding embedded PNGs (`openscreen-mark.png`) and on-disk JPEG/PNG
//! assets (`public/wallpapers/thumbs/*.jpg`, `public/cursors/**/*.png`) into `ID2D1Bitmap1`.

use std::path::{Path, PathBuf};

/// Real OpenScreen brand mark PNG bundled from Electron's `src/assets/openscreen-mark.png`.
pub const OPENSCREEN_MARK_PNG: &[u8] = include_bytes!("../../../src/assets/openscreen-mark.png");

/// Bundled 2x HiDPI annotated ElevenLabs API Key Setup Guide visuals (`#314`).
pub const ELEVENLABS_GUIDE_STEP1_PNG: &[u8] =
    include_bytes!("../../../public/guides/elevenlabs-api-step1.png");
pub const ELEVENLABS_GUIDE_STEP2_PNG: &[u8] =
    include_bytes!("../../../public/guides/elevenlabs-api-step2.png");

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
    // A portable release must never embed or search the build machine's checkout.
    #[cfg(any(debug_assertions, test))]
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

/// Precomputed off-UI-thread sidebar webcam preview bitmaps (1 static frame, blurred backdrop,
/// and optional ONNX alpha-matted cutout) so Camera tab mode switches take 0 ms and timeline scrub
/// performs zero video decoding (`#196`, `#200`).
#[derive(Clone)]
pub struct WebcamSidebarAssets {
    pub cam_path: String,
    pub width: u32,
    pub height: u32,
    pub static_bgra: Vec<u8>,
    pub blur_bgra: Vec<u8>,
    pub cutout_bgra: Option<Vec<u8>>,
}

fn fast_box_blur_rgba(src: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    if width == 0 || height == 0 || radius == 0 || src.len() < width * height * 4 {
        return src.to_vec();
    }
    let mut cur = src.to_vec();
    let mut tmp = vec![0u8; width * height * 4];
    let r = radius.min(width.saturating_sub(1)).min(height.saturating_sub(1)).max(1);
    let win = (2 * r + 1) as u32;
    // 3-pass separable horizontal + vertical box blur (~3 ms at 480x270 on background thread)
    // yields a smooth cubic B-spline Gaussian fallback when D2D GaussianBlur effect is unavailable.
    for _pass in 0..3 {
        // Horizontal
        for y in 0..height {
            let row = y * width * 4;
            let mut sum = [0u32; 4];
            for dx in -(r as isize)..=(r as isize) {
                let sx = dx.clamp(0, (width - 1) as isize) as usize;
                let off = row + sx * 4;
                for c in 0..4 {
                    sum[c] += cur[off + c] as u32;
                }
            }
            for x in 0..width {
                let dst = row + x * 4;
                for c in 0..4 {
                    tmp[dst + c] = (sum[c] / win) as u8;
                }
                let rem_x = (x as isize - r as isize).clamp(0, (width - 1) as isize) as usize;
                let add_x = (x as isize + r as isize + 1).clamp(0, (width - 1) as isize) as usize;
                let ro = row + rem_x * 4;
                let ao = row + add_x * 4;
                for c in 0..4 {
                    sum[c] = sum[c] + cur[ao + c] as u32 - cur[ro + c] as u32;
                }
            }
        }
        // Vertical
        for x in 0..width {
            let mut sum = [0u32; 4];
            for dy in -(r as isize)..=(r as isize) {
                let sy = dy.clamp(0, (height - 1) as isize) as usize;
                let off = (sy * width + x) * 4;
                for c in 0..4 {
                    sum[c] += tmp[off + c] as u32;
                }
            }
            for y in 0..height {
                let dst = (y * width + x) * 4;
                for c in 0..4 {
                    cur[dst + c] = (sum[c] / win) as u8;
                }
                let rem_y = (y as isize - r as isize).clamp(0, (height - 1) as isize) as usize;
                let add_y = (y as isize + r as isize + 1).clamp(0, (height - 1) as isize) as usize;
                let ro = (rem_y * width + x) * 4;
                let ao = (add_y * width + x) * 4;
                for c in 0..4 {
                    sum[c] = sum[c] + tmp[ao + c] as u32 - tmp[ro + c] as u32;
                }
            }
        }
    }
    cur
}

fn rgba_to_premul_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let r = px[0] as u16;
        let g = px[1] as u16;
        let b = px[2] as u16;
        let a = px[3] as u16;
        bgra.push(((b * a + 127) / 255) as u8);
        bgra.push(((g * a + 127) / 255) as u8);
        bgra.push(((r * a + 127) / 255) as u8);
        bgra.push(px[3]);
    }
    bgra
}

/// Background-thread helper (NEVER called on the UI thread): extracts ONE static representative
/// webcam frame (`480x270`), precomputes a soft blurred backdrop, and runs ONNX `Segmenter` once
/// (dropping the session immediately) to produce a premultiplied alpha-matted cutout bitmap.
pub fn build_webcam_sidebar_assets(cam_path: &str, sample_sec: f64) -> Option<WebcamSidebarAssets> {
    let png = crate::settings_store::decode_video_frame_png(cam_path, sample_sec, 480, 270)?;
    let img = image::load_from_memory(&png).ok()?;
    let rgba_img = img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let raw_rgba = rgba_img.into_raw();
    let static_bgra = rgba_to_premul_bgra(&raw_rgba);
    let blurred_rgba = fast_box_blur_rgba(&raw_rgba, w as usize, h as usize, 18);
    let blur_bgra = rgba_to_premul_bgra(&blurred_rgba);

    #[cfg(feature = "compositor-bridge")]
    let cutout_bgra = {
        let _ = crate::settings_store::ensure_onnx_runtime_env();
        if openscreen_compositor::segmentation::runtime_available() {
            crate::settings_store::resolve_selfie_segmentation_model().and_then(|model_path| {
                let mut seg =
                    openscreen_compositor::segmentation::Segmenter::load(&model_path).ok()?;
                let mw = openscreen_compositor::segmentation::MODEL_WIDTH as usize;
                let mh = openscreen_compositor::segmentation::MODEL_HEIGHT as usize;
                let mut rgb = Vec::with_capacity(mw * mh * 3);
                let sw = w as usize;
                let sh = h as usize;
                for my in 0..mh {
                    let sy = ((my * sh) / mh).min(sh - 1);
                    for mx in 0..mw {
                        let sx = ((mx * sw) / mw).min(sw - 1);
                        let off = (sy * sw + sx) * 4;
                        rgb.push(raw_rgba[off]);
                        rgb.push(raw_rgba[off + 1]);
                        rgb.push(raw_rgba[off + 2]);
                    }
                }
                let mask = seg.run(&rgb).ok()?.to_vec();
                drop(seg);
                // Bilinear upsample 256x144 matte -> (w x h) and premultiply BGRA8
                let mut out = Vec::with_capacity(sw * sh * 4);
                for y in 0..sh {
                    let fy = ((y as f32 + 0.5) * (mh as f32) / (sh as f32) - 0.5)
                        .clamp(0.0, (mh - 1) as f32);
                    let y0 = fy.floor() as usize;
                    let y1 = (y0 + 1).min(mh - 1);
                    let ty = fy - y0 as f32;
                    for x in 0..sw {
                        let fx = ((x as f32 + 0.5) * (mw as f32) / (sw as f32) - 0.5)
                            .clamp(0.0, (mw - 1) as f32);
                        let x0 = fx.floor() as usize;
                        let x1 = (x0 + 1).min(mw - 1);
                        let tx = fx - x0 as f32;
                        let m00 = mask[y0 * mw + x0] as f32;
                        let m10 = mask[y0 * mw + x1] as f32;
                        let m01 = mask[y1 * mw + x0] as f32;
                        let m11 = mask[y1 * mw + x1] as f32;
                        let m0 = m00 + (m10 - m00) * tx;
                        let m1 = m01 + (m11 - m01) * tx;
                        let a_f = (m0 + (m1 - m0) * ty).clamp(0.0, 255.0);
                        let a = a_f.round() as u16;
                        let off = (y * sw + x) * 4;
                        let r = raw_rgba[off] as u16;
                        let g = raw_rgba[off + 1] as u16;
                        let b = raw_rgba[off + 2] as u16;
                        out.push(((b * a + 127) / 255) as u8);
                        out.push(((g * a + 127) / 255) as u8);
                        out.push(((r * a + 127) / 255) as u8);
                        out.push(a as u8);
                    }
                }
                Some(out)
            })
        } else {
            None
        }
    };
    #[cfg(not(feature = "compositor-bridge"))]
    let cutout_bgra: Option<Vec<u8>> = None;

    Some(WebcamSidebarAssets {
        cam_path: cam_path.to_string(),
        width: w,
        height: h,
        static_bgra,
        blur_bgra,
        cutout_bgra,
    })
}

#[cfg(windows)]
mod win_impl {
    use std::collections::{HashMap, HashSet, VecDeque};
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

    use super::{ELEVENLABS_GUIDE_STEP1_PNG, ELEVENLABS_GUIDE_STEP2_PNG, OPENSCREEN_MARK_PNG};
    use crate::ui_model::RectF;

    /// Bounded LRU capacity for cached `ID2D1BitmapBrush1` COM objects keyed by `ID2D1Bitmap1` pointer.
    const BITMAP_BRUSH_CACHE_CAP: usize = 64;

    #[derive(Default)]
    pub struct BitmapCache {
        bitmaps: HashMap<String, ID2D1Bitmap1>,
        png_hashes: HashMap<String, u64>,
        failed_keys: HashSet<String>,
        /// Cached `ID2D1BitmapBrush1` per live bitmap pointer (holding a strong ref to the
        /// `ID2D1Bitmap1` so the raw address cannot ABA-collide while resident, `WIN-P0-3`).
        bitmap_brushes: HashMap<usize, (ID2D1Bitmap1, ID2D1BitmapBrush1)>,
        brush_order: VecDeque<usize>,
    }

    fn fnv1a_bytes(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (bytes.len() as u64);
        // Sample length + head/middle/tail stride for O(1) change detection on large PNGs.
        let step = (bytes.len() / 64).max(1);
        for &b in bytes.iter().step_by(step) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h
    }

    impl BitmapCache {
        fn evict_brush_for_bitmap(&mut self, bmp: &ID2D1Bitmap1) {
            let ptr = bmp.as_raw() as usize;
            if self.bitmap_brushes.remove(&ptr).is_some() {
                if let Some(pos) = self.brush_order.iter().position(|&p| p == ptr) {
                    self.brush_order.remove(pos);
                }
            }
        }

        /// Return a cached `ID2D1BitmapBrush1` for `bitmap`, creating it at most once (`WIN-P0-3`).
        ///
        /// # Safety
        /// `d2d` and `bitmap` must belong to the same valid Direct2D device context.
        pub unsafe fn get_or_create_bitmap_brush(
            &mut self,
            d2d: &ID2D1DeviceContext,
            bitmap: &ID2D1Bitmap1,
        ) -> Option<ID2D1BitmapBrush1> {
            let ptr = bitmap.as_raw() as usize;
            if let Some((_, brush)) = self.bitmap_brushes.get(&ptr) {
                if let Some(pos) = self.brush_order.iter().position(|&p| p == ptr) {
                    self.brush_order.remove(pos);
                    self.brush_order.push_back(ptr);
                }
                return Some(brush.clone());
            }
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
            };
            let brush: ID2D1BitmapBrush1 = d2d.CreateBitmapBrush(bitmap, Some(&props), None).ok()?;
            while self.bitmap_brushes.len() >= BITMAP_BRUSH_CACHE_CAP {
                if let Some(oldest) = self.brush_order.pop_front() {
                    self.bitmap_brushes.remove(&oldest);
                } else {
                    break;
                }
            }
            self.bitmap_brushes
                .insert(ptr, (bitmap.clone(), brush.clone()));
            self.brush_order.push_back(ptr);
            Some(brush)
        }

        #[cfg(test)]
        pub fn cached_brush_count(&self) -> usize {
            self.bitmap_brushes.len()
        }

        /// Draw `bitmap` cover-fitted inside a rounded rectangle using a cached `ID2D1BitmapBrush1`.
        ///
        /// # Safety
        /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside `BeginDraw`/`EndDraw`.
        pub unsafe fn draw_rounded_cover(
            &mut self,
            d2d: &ID2D1DeviceContext,
            bitmap: &ID2D1Bitmap1,
            rect: RectF,
            radius: f32,
        ) {
            let Some(brush) = self.get_or_create_bitmap_brush(d2d, bitmap) else {
                return;
            };
            draw_rounded_cover_with_brush(d2d, bitmap, &brush, rect, radius);
        }

        /// Draw `bitmap` fitted/rotated/mirrored inside `rect` using a cached `ID2D1BitmapBrush1`.
        ///
        /// # Safety
        /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside `BeginDraw`/`EndDraw`.
        #[allow(clippy::too_many_arguments)]
        pub unsafe fn draw_fitted_frame(
            &mut self,
            d2d: &ID2D1DeviceContext,
            bitmap: &ID2D1Bitmap1,
            rect: RectF,
            radius: f32,
            rotation_deg: i32,
            mirror_x: bool,
            cover: bool,
        ) {
            self.draw_fitted_frame_alpha(d2d, bitmap, rect, radius, rotation_deg, mirror_x, cover, 1.0);
        }

        /// Draw `bitmap` with opacity using a cached `ID2D1BitmapBrush1`.
        ///
        /// # Safety
        /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside `BeginDraw`/`EndDraw`.
        #[allow(clippy::too_many_arguments)]
        pub unsafe fn draw_fitted_frame_alpha(
            &mut self,
            d2d: &ID2D1DeviceContext,
            bitmap: &ID2D1Bitmap1,
            rect: RectF,
            radius: f32,
            rotation_deg: i32,
            mirror_x: bool,
            cover: bool,
            opacity: f32,
        ) {
            if opacity <= 0.001 {
                return;
            }
            let Some(brush) = self.get_or_create_bitmap_brush(d2d, bitmap) else {
                return;
            };
            draw_fitted_frame_with_brush(
                d2d,
                bitmap,
                &brush,
                rect,
                radius,
                rotation_deg,
                mirror_x,
                cover,
                opacity,
            );
        }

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

        pub fn get_guide_image(
            &mut self,
            d2d: &ID2D1DeviceContext,
            idx: usize,
        ) -> Option<&ID2D1Bitmap1> {
            let (key, bytes): (&str, &[u8]) = match idx {
                0 => ("__guide_el_step1__", ELEVENLABS_GUIDE_STEP1_PNG),
                1 => ("__guide_el_step2__", ELEVENLABS_GUIDE_STEP2_PNG),
                _ => return None,
            };
            if !self.bitmaps.contains_key(key) && !self.failed_keys.contains(key) {
                if let Some(bmp) = decode_to_d2d_bitmap(d2d, bytes) {
                    self.bitmaps.insert(key.to_string(), bmp);
                } else {
                    self.failed_keys.insert(key.to_string());
                }
            }
            self.bitmaps.get(key)
        }

        pub fn set_memory_png_bitmap(
            &mut self,
            d2d: &ID2D1DeviceContext,
            key: &str,
            bytes: &[u8],
        ) -> Option<&ID2D1Bitmap1> {
            let hash = fnv1a_bytes(bytes);
            if self.png_hashes.get(key) == Some(&hash) && self.bitmaps.contains_key(key) {
                return self.bitmaps.get(key);
            }
            if let Some(bmp) = decode_to_d2d_bitmap(d2d, bytes) {
                self.failed_keys.remove(key);
                self.png_hashes.insert(key.to_string(), hash);
                if let Some(old) = self.bitmaps.insert(key.to_string(), bmp) {
                    self.evict_brush_for_bitmap(&old);
                }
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
            if let Some(old) = self.bitmaps.insert(key.to_string(), bmp) {
                self.evict_brush_for_bitmap(&old);
            }
            self.bitmaps.get(key)
        }

        pub fn remove_bitmap(&mut self, key: &str) {
            if let Some(old) = self.bitmaps.remove(key) {
                self.evict_brush_for_bitmap(&old);
            }
            self.png_hashes.remove(key);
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

    unsafe fn draw_rounded_cover_with_brush(
        d2d: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap1,
        brush: &ID2D1BitmapBrush1,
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
        brush_base.SetOpacity(1.0);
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
                brush,
            );
        } else {
            d2d.FillRectangle(&d2d_r, brush);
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
        draw_rounded_cover_with_brush(d2d, bitmap, &brush, rect, radius);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_fitted_frame_with_brush(
        d2d: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap1,
        brush: &ID2D1BitmapBrush1,
        rect: RectF,
        radius: f32,
        rotation_deg: i32,
        mirror_x: bool,
        cover: bool,
        opacity: f32,
    ) {
        let op = opacity.clamp(0.0, 1.0);
        if op <= 0.001 {
            return;
        }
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
        brush_base.SetOpacity(op);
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
                brush,
            );
        } else {
            d2d.FillRectangle(&d2d_r, brush);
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
        draw_fitted_frame_bitmap_alpha(d2d, bitmap, rect, radius, rotation_deg, mirror_x, cover, 1.0);
    }

    /// Same as [`draw_fitted_frame_bitmap`] with brush opacity (`0.0..=1.0`), used to blend
    /// the cached blurred backdrop smoothly over the static camera frame on live slider drag.
    ///
    /// # Safety
    /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside a `BeginDraw`/`EndDraw` pair.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn draw_fitted_frame_bitmap_alpha(
        d2d: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap1,
        rect: RectF,
        radius: f32,
        rotation_deg: i32,
        mirror_x: bool,
        cover: bool,
        opacity: f32,
    ) {
        let op = opacity.clamp(0.0, 1.0);
        if op <= 0.001 {
            return;
        }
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
        draw_fitted_frame_with_brush(
            d2d,
            bitmap,
            &brush,
            rect,
            radius,
            rotation_deg,
            mirror_x,
            cover,
            op,
        );
    }

    /// Draw a GPU-blurred cover-fitted rounded frame using Direct2D's built-in
    /// `CLSID_D2D1GaussianBlur` effect (`D2D1_BORDER_MODE_HARD`, zero CPU work, real-time
    /// `blur_pct` 0..100% response matching the main compositor Gaussian bokeh).
    /// Returns `true` if drawn on GPU; returns `false` if effect creation fails so callers can
    /// fall back to the precomputed 3-pass `__cam_blur__` bitmap at 100% opacity.
    ///
    /// # Safety
    /// `d2d` and `bitmap` must belong to the same valid active Direct2D device context inside a `BeginDraw`/`EndDraw` pair.
    pub unsafe fn draw_gaussian_blurred_cover_bitmap(
        d2d: &ID2D1DeviceContext,
        effect_slot: &mut Option<windows::Win32::Graphics::Direct2D::ID2D1Effect>,
        bitmap: &ID2D1Bitmap1,
        rect: RectF,
        radius: f32,
        mirror_x: bool,
        blur_pct: f32,
    ) -> bool {
        use windows::Win32::Graphics::Direct2D::Common::{D2D1_BORDER_MODE_HARD, D2D_RECT_F};
        use windows::Win32::Graphics::Direct2D::{
            CLSID_D2D1GaussianBlur, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_IMAGE_BRUSH_PROPERTIES,
            D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
        };

        if rect.width <= 1.0 || rect.height <= 1.0 {
            return false;
        }
        let clamped_pct = blur_pct.clamp(0.0, 100.0);
        if clamped_pct <= 0.1 {
            draw_fitted_frame_bitmap(d2d, bitmap, rect, radius, 0, mirror_x, true);
            return true;
        }
        let sz = bitmap.GetSize();
        if sz.width <= 1.0 || sz.height <= 1.0 {
            return false;
        }

        if effect_slot.is_none() {
            match d2d.CreateEffect(&CLSID_D2D1GaussianBlur) {
                Ok(fx) => *effect_slot = Some(fx),
                Err(_) => return false,
            }
        }
        let Some(effect) = effect_slot.as_ref() else {
            return false;
        };

        // Dynamic real-time Gaussian sigma: 2.0 px at subtle low values -> 9.0 px at 50% -> 16.0 px at 100%.
        let frac = clamped_pct / 100.0;
        let std_dev: f32 = (2.0 + frac * 14.0).clamp(0.0, 16.0);
        effect.SetInput(0, bitmap, false);
        if effect
            .SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &std_dev.to_ne_bytes(),
            )
            .is_err()
        {
            return false;
        }
        let hard_mode = D2D1_BORDER_MODE_HARD.0 as u32;
        let _ = effect.SetValue(
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &hard_mode.to_ne_bytes(),
        );
        let Ok(output) = effect.GetOutput() else {
            return false;
        };

        let img_props = D2D1_IMAGE_BRUSH_PROPERTIES {
            sourceRectangle: D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: sz.width,
                bottom: sz.height,
            },
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        let Ok(brush) = d2d.CreateImageBrush(&output, &img_props, None) else {
            return false;
        };
        let Ok(brush_base): windows_core::Result<windows::Win32::Graphics::Direct2D::ID2D1Brush> =
            brush.cast()
        else {
            return false;
        };

        let scale = (rect.width / sz.width).max(rect.height / sz.height);
        let ox = rect.x + (rect.width - sz.width * scale) * 0.5;
        let oy = rect.y + (rect.height - sz.height * scale) * 0.5;
        let mat = if mirror_x {
            windows::Foundation::Numerics::Matrix3x2 {
                M11: -scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: ox + sz.width * scale,
                M32: oy,
            }
        } else {
            windows::Foundation::Numerics::Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: ox,
                M32: oy,
            }
        };
        brush_base.SetTransform(&mat);

        let d2d_r = D2D_RECT_F {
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
        true
    }
}

#[cfg(windows)]
pub use win_impl::{
    decode_to_d2d_bitmap, draw_fitted_frame_bitmap, draw_fitted_frame_bitmap_alpha,
    draw_gaussian_blurred_cover_bitmap, draw_rounded_cover_bitmap, BitmapCache,
};
