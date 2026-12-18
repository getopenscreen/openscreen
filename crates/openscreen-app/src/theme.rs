//! Design tokens faithful to `design/tokens/v4.css` and 18-locale direction metadata.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    pub const fn from_hex(hex: u32, a: f32) -> Self {
        let r = ((hex >> 16) & 0xff) as f32 / 255.0;
        let g = ((hex >> 8) & 0xff) as f32 / 255.0;
        let b = (hex & 0xff) as f32 / 255.0;
        Self { r, g, b, a }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Exact palette and layout metrics from `design/tokens/v4.css` (Light & Dark themes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub bg: RgbaColor,
    pub bg_glow: RgbaColor,
    pub surface: RgbaColor,
    pub surface_1: RgbaColor,
    pub surface_2: RgbaColor,
    pub surface_3: RgbaColor,
    pub surface_hi: RgbaColor,
    pub border: RgbaColor,
    pub border_soft: RgbaColor,
    pub border_hi: RgbaColor,
    pub shell_rule: RgbaColor,
    pub shell_rule_soft: RgbaColor,
    pub fg: RgbaColor,
    pub fg_2: RgbaColor,
    pub fg_emphasis: RgbaColor,
    pub muted: RgbaColor,
    pub meta: RgbaColor,
    pub brand: RgbaColor,
    pub brand_lo: RgbaColor,
    pub accent_on: RgbaColor,
    pub accent_soft: RgbaColor,
    pub accent_border: RgbaColor,
    pub playhead: RgbaColor,
    pub zoom: RgbaColor,
    pub annotation: RgbaColor,
    pub speed: RgbaColor,
    pub danger: RgbaColor,
    pub danger_soft: RgbaColor,
    pub warn: RgbaColor,
    pub warn_soft: RgbaColor,
    pub topbar_h: f32,
    pub rail_w: f32,
    pub inspector_w: f32,
    pub chat_w: f32,
    pub bottom_h: f32,
}

impl ThemeTokens {
    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: RgbaColor::from_hex(0xeaeef3, 1.0),
            bg_glow: RgbaColor::from_hex(0xffffff, 1.0),
            surface: RgbaColor::from_hex(0xffffff, 1.0),
            surface_1: RgbaColor::from_hex(0xf1f5f9, 1.0),
            surface_2: RgbaColor::from_hex(0xe2e8f0, 1.0),
            surface_3: RgbaColor::from_hex(0xcbd5e1, 1.0),
            surface_hi: RgbaColor::from_hex(0xffffff, 1.0),
            border: RgbaColor::from_hex(0xe2e8f0, 1.0),
            border_soft: RgbaColor::from_hex(0xe6eaef, 1.0),
            border_hi: RgbaColor::from_hex(0xcbd5e1, 1.0),
            shell_rule: RgbaColor::from_hex(0xcbd5e1, 1.0),
            shell_rule_soft: RgbaColor::from_hex(0xd3dbe4, 1.0),
            fg: RgbaColor::from_hex(0x0f172a, 1.0),
            fg_2: RgbaColor::from_hex(0x334155, 1.0),
            fg_emphasis: RgbaColor::from_hex(0x020617, 1.0),
            muted: RgbaColor::from_hex(0x64748b, 1.0),
            meta: RgbaColor::from_hex(0x6b7a90, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            brand_lo: RgbaColor::from_hex(0x059669, 1.0),
            accent_on: RgbaColor::from_hex(0x04221a, 1.0),
            accent_soft: RgbaColor::from_hex(0x10b981, 0.12),
            accent_border: RgbaColor::from_hex(0x10b981, 0.28),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xeab308, 1.0),
            speed: RgbaColor::from_hex(0xf97316, 1.0),
            danger: RgbaColor::from_hex(0xef4444, 1.0),
            danger_soft: RgbaColor::from_hex(0xef4444, 0.12),
            warn: RgbaColor::from_hex(0xf59e0b, 1.0),
            warn_soft: RgbaColor::from_hex(0xf59e0b, 0.14),
            topbar_h: 57.0,
            rail_w: 52.0,
            inspector_w: 316.0,
            chat_w: 392.0,
            bottom_h: 392.0,
        }
    }

    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: RgbaColor::from_hex(0x0a0d12, 1.0),
            bg_glow: RgbaColor::from_hex(0x13171f, 1.0),
            surface: RgbaColor::from_hex(0x14181f, 1.0),
            surface_1: RgbaColor::from_hex(0x191d26, 1.0),
            surface_2: RgbaColor::from_hex(0x1c2029, 1.0),
            surface_3: RgbaColor::from_hex(0x252a35, 1.0),
            surface_hi: RgbaColor::from_hex(0x2b313b, 1.0),
            border: RgbaColor::from_hex(0x252a35, 1.0),
            border_soft: RgbaColor::from_hex(0x1c2029, 1.0),
            border_hi: RgbaColor::from_hex(0x3a4150, 1.0),
            shell_rule: RgbaColor::from_hex(0x252a35, 1.0),
            shell_rule_soft: RgbaColor::from_hex(0x1c2029, 1.0),
            fg: RgbaColor::from_hex(0xe6e9ef, 1.0),
            fg_2: RgbaColor::from_hex(0xf3f5f8, 1.0),
            fg_emphasis: RgbaColor::from_hex(0xffffff, 1.0),
            muted: RgbaColor::from_hex(0x8b95a3, 1.0),
            meta: RgbaColor::from_hex(0x7a8491, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            brand_lo: RgbaColor::from_hex(0x34d399, 1.0),
            accent_on: RgbaColor::from_hex(0x0a0d12, 1.0),
            accent_soft: RgbaColor::from_hex(0x10b981, 0.14),
            accent_border: RgbaColor::from_hex(0x10b981, 0.30),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xfbbf24, 1.0),
            speed: RgbaColor::from_hex(0xfb923c, 1.0),
            danger: RgbaColor::from_hex(0xf87171, 1.0),
            danger_soft: RgbaColor::from_hex(0xf87171, 0.16),
            warn: RgbaColor::from_hex(0xfbbf24, 1.0),
            warn_soft: RgbaColor::from_hex(0xfbbf24, 0.16),
            topbar_h: 57.0,
            rail_w: 52.0,
            inspector_w: 316.0,
            chat_w: 392.0,
            bottom_h: 392.0,
        }
    }

    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }
}

/// The 18 locales matching `src/i18n/locales/*`.
pub const SUPPORTED_LOCALES: &[&str] = &[
    "ar", "cs", "de", "en", "es", "fa", "fr", "it", "ja-JP", "ko-KR", "nl", "pl", "pt-BR", "ru",
    "tr", "vi", "zh-CN", "zh-TW",
];

pub fn is_rtl_locale(locale: &str) -> bool {
    let base = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(base.as_str(), "ar" | "fa" | "he" | "ur")
}

/// Loaded i18n JSON namespaces from `src/i18n/locales/<locale>/*.json` with English fallback.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleBundle {
    pub locale: String,
    pub rtl: bool,
    pub locales_root: Option<PathBuf>,
    pub strings: std::collections::HashMap<String, String>,
}

impl LocaleBundle {
    pub fn load_from_dir(locales_root: &Path, locale: &str) -> Self {
        let mut strings = std::collections::HashMap::new();
        for lang in ["en", locale] {
            let dir = locales_root.join(lang);
            if !dir.is_dir() {
                continue;
            }
            for ns in [
                "common",
                "dialogs",
                "editor",
                "launch",
                "settings",
                "shortcuts",
                "timeline",
            ] {
                let path = dir.join(format!("{ns}.json"));
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        flatten_json_strings(ns, &val, &mut strings);
                    }
                }
            }
        }
        Self {
            locale: locale.to_string(),
            rtl: is_rtl_locale(locale),
            locales_root: Some(locales_root.to_path_buf()),
            strings,
        }
    }

    pub fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.strings
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
    }
}

/// Discover `src/i18n/locales` or packaged `locales/` across common dev/installed paths.
pub fn resolve_locale_bundle(locales_dir: Option<&Path>, locale: &str) -> LocaleBundle {
    if let Some(dir) = locales_dir {
        if dir.is_dir() {
            return LocaleBundle::load_from_dir(dir, locale);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(5) {
            for candidate in [ancestor.join("locales"), ancestor.join("src/i18n/locales")] {
                if candidate.is_dir() {
                    return LocaleBundle::load_from_dir(&candidate, locale);
                }
            }
        }
    }
    for rel in [
        "src/i18n/locales",
        "../src/i18n/locales",
        "../../src/i18n/locales",
    ] {
        let p = Path::new(rel);
        if p.is_dir() {
            return LocaleBundle::load_from_dir(p, locale);
        }
    }
    #[cfg(any(debug_assertions, test))]
    {
        let manifest_locales =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/i18n/locales");
        if manifest_locales.is_dir() {
            return LocaleBundle::load_from_dir(&manifest_locales, locale);
        }
    }
    LocaleBundle {
        locale: locale.to_string(),
        rtl: is_rtl_locale(locale),
        locales_root: None,
        strings: Default::default(),
    }
}

fn flatten_json_strings(
    prefix: &str,
    val: &serde_json::Value,
    out: &mut std::collections::HashMap<String, String>,
) {
    match val {
        serde_json::Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                flatten_json_strings(&format!("{prefix}.{k}"), v, out);
            }
        }
        _ => {}
    }
}
