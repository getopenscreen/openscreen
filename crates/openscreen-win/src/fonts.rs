//! Private DirectWrite font collection (`#[cfg(windows)]`) loading OpenScreen v2.5.0's
//! bundled typography (`Geist`, `Geist Mono`, `Vazirmatn`, plus `public/fonts/*.ttf` for
//! captions & annotations) via `IDWriteFactory5` without requiring OS font installation.

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::path::Path;

#[cfg(windows)]
use anyhow::{Context, Result};
#[cfg(windows)]
use windows::core::{Interface, PCWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::BOOL;
#[cfg(windows)]
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontCollection1,
    IDWriteFontFileStream, IDWriteInMemoryFontFileLoader, IDWriteTypography,
    DWRITE_CONTAINER_TYPE_WOFF2, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
};

#[cfg(windows)]
const GEIST_VARIABLE_WOFF2: &[u8] = include_bytes!("../../../src/assets/fonts/Geist-Variable.woff2");
#[cfg(windows)]
const GEIST_MONO_VARIABLE_WOFF2: &[u8] =
    include_bytes!("../../../src/assets/fonts/GeistMono-Variable.woff2");
#[cfg(windows)]
const VAZIRMATN_VARIABLE_WOFF2: &[u8] =
    include_bytes!("../../../src/assets/fonts/Vazirmatn-Variable.woff2");

#[cfg(windows)]
pub struct BundledFontCollection {
    factory: IDWriteFactory,
    loader: IDWriteInMemoryFontFileLoader,
    collection: IDWriteFontCollection,
    pub tabular_typography: Option<IDWriteTypography>,
    pub has_geist: bool,
    pub has_geist_mono: bool,
    pub has_vazirmatn: bool,
    // Keep unpacked font byte buffers alive for the lifetime of the in-memory font file loader.
    _buffers: Vec<Vec<u8>>,
}

#[cfg(windows)]
impl Drop for BundledFontCollection {
    fn drop(&mut self) {
        unsafe {
            let _ = self.factory.UnregisterFontFileLoader(&self.loader);
        }
    }
}

#[cfg(windows)]
impl BundledFontCollection {
    pub fn load(dwrite_factory: &IDWriteFactory, public_dir: Option<&Path>) -> Result<Self> {
        let factory5: IDWriteFactory5 = dwrite_factory
            .cast()
            .context("IDWriteFactory5 unavailable (requires Windows 10 1703+)")?;
        let loader = unsafe { factory5.CreateInMemoryFontFileLoader() }
            .context("CreateInMemoryFontFileLoader failed")?;
        unsafe { dwrite_factory.RegisterFontFileLoader(&loader) }
            .context("RegisterFontFileLoader failed")?;

        let builder = unsafe { factory5.CreateFontSetBuilder() }
            .context("IDWriteFactory5::CreateFontSetBuilder failed")?;

        let mut buffers: Vec<Vec<u8>> = Vec::new();
        for (name, woff2_bytes) in [
            ("Geist-Variable.woff2", GEIST_VARIABLE_WOFF2),
            ("GeistMono-Variable.woff2", GEIST_MONO_VARIABLE_WOFF2),
            ("Vazirmatn-Variable.woff2", VAZIRMATN_VARIABLE_WOFF2),
        ] {
            match unpack_woff2_to_vec(&factory5, woff2_bytes) {
                Ok(ttf_bytes) => {
                    let ff = unsafe {
                        loader.CreateInMemoryFontFileReference(
                            dwrite_factory,
                            ttf_bytes.as_ptr() as *const c_void,
                            ttf_bytes.len() as u32,
                            None,
                        )
                    };
                    match ff {
                        Ok(font_file) => {
                            if let Err(err) = unsafe { builder.AddFontFile(&font_file) } {
                                eprintln!("[fonts] AddFontFile failed for {name}: {err}");
                            } else {
                                buffers.push(ttf_bytes);
                            }
                        }
                        Err(err) => {
                            eprintln!("[fonts] CreateInMemoryFontFileReference failed for {name}: {err}");
                        }
                    }
                }
                Err(err) => {
                    eprintln!("[fonts] WOFF2 unpack failed for {name}: {err:#}");
                }
            }
        }

        // Also register static TTF caption/annotation faces from `public/fonts/*.ttf`.
        if let Some(pub_dir) = public_dir {
            let fonts_dir = pub_dir.join("fonts");
            if let Ok(entries) = std::fs::read_dir(&fonts_dir) {
                let mut paths: Vec<std::path::PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
                    })
                    .collect();
                paths.sort();
                for path in paths {
                    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                    if let Ok(font_file) =
                        unsafe { factory5.CreateFontFileReference(PCWSTR(wide.as_ptr()), None) }
                    {
                        let _ = unsafe { builder.AddFontFile(&font_file) };
                    }
                }
            }
        }

        let font_set = unsafe { builder.CreateFontSet() }.context("CreateFontSet failed")?;
        let collection1: IDWriteFontCollection1 =
            unsafe { factory5.CreateFontCollectionFromFontSet(&font_set) }
                .context("CreateFontCollectionFromFontSet failed")?;
        let collection: IDWriteFontCollection = collection1.cast()?;

        let has_geist = family_exists(&collection, "Geist");
        let has_geist_mono = family_exists(&collection, "Geist Mono");
        let has_vazirmatn = family_exists(&collection, "Vazirmatn");

        let tabular_typography = unsafe { dwrite_factory.CreateTypography() }.ok().and_then(|t| {
            let feat = DWRITE_FONT_FEATURE {
                nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                parameter: 1,
            };
            unsafe { t.AddFontFeature(feat) }.ok().map(|()| t)
        });

        Ok(Self {
            factory: dwrite_factory.clone(),
            loader,
            collection,
            tabular_typography,
            has_geist,
            has_geist_mono,
            has_vazirmatn,
            _buffers: buffers,
        })
    }

    pub fn collection(&self) -> &IDWriteFontCollection {
        &self.collection
    }

    pub fn has_family(&self, family_name: &str) -> bool {
        family_exists(&self.collection, family_name)
    }
}

#[cfg(windows)]
fn family_exists(collection: &IDWriteFontCollection, family_name: &str) -> bool {
    let wide: Vec<u16> = family_name.encode_utf16().chain(Some(0)).collect();
    let mut idx = 0_u32;
    let mut exists = BOOL(0);
    unsafe { collection.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists) }.is_ok()
        && exists.as_bool()
}

#[cfg(windows)]
fn unpack_woff2_to_vec(factory5: &IDWriteFactory5, woff2_bytes: &[u8]) -> Result<Vec<u8>> {
    let stream: IDWriteFontFileStream = unsafe {
        factory5.UnpackFontFile(
            DWRITE_CONTAINER_TYPE_WOFF2,
            woff2_bytes.as_ptr() as *const c_void,
            woff2_bytes.len() as u32,
        )
    }
    .context("IDWriteFactory5::UnpackFontFile(WOFF2) failed")?;
    let file_size = unsafe { stream.GetFileSize() }.context("GetFileSize failed")?;
    if file_size == 0 || file_size > 32 * 1024 * 1024 {
        anyhow::bail!("unexpected unpacked font size: {file_size}");
    }
    let mut start: *mut c_void = std::ptr::null_mut();
    let mut ctx: *mut c_void = std::ptr::null_mut();
    unsafe {
        stream
            .ReadFileFragment(&mut start, 0, file_size, &mut ctx)
            .context("ReadFileFragment failed")?;
    }
    let out = if start.is_null() {
        Vec::new()
    } else {
        let slice = unsafe { std::slice::from_raw_parts(start as *const u8, file_size as usize) };
        slice.to_vec()
    };
    unsafe {
        stream.ReleaseFileFragment(ctx);
    }
    Ok(out)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::bitmap_cache::resolve_public_dir;
    use windows::Win32::Graphics::DirectWrite::{DWriteCreateFactory, DWRITE_FACTORY_TYPE_SHARED};

    #[test]
    fn loads_geist_and_geist_mono_and_bundled_ttfs_into_private_collection() {
        let dwrite: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("dwrite factory");
        let pub_dir = resolve_public_dir(None);
        let fonts = BundledFontCollection::load(&dwrite, pub_dir.as_deref())
            .expect("BundledFontCollection::load");
        assert!(fonts.has_geist, "Geist must load from embedded Geist-Variable.woff2");
        assert!(
            fonts.has_geist_mono,
            "Geist Mono must load from embedded GeistMono-Variable.woff2"
        );
        assert!(
            fonts.has_vazirmatn,
            "Vazirmatn must load from embedded Vazirmatn-Variable.woff2"
        );
        assert!(fonts.tabular_typography.is_some());
        if pub_dir.is_some() {
            assert!(fonts.has_family("Inter"), "Inter TTF should load from public/fonts");
            assert!(fonts.has_family("Oswald"), "Oswald TTF should load from public/fonts");
        }
    }
}
