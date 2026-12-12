//! Design tokens faithful to `design/tokens/v4.css` and 18-locale direction metadata.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Exact palette from `design/tokens/v4.css` (Light & Dark themes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub bg: RgbaColor,
    pub surface: RgbaColor,
    pub surface_1: RgbaColor,
    pub surface_2: RgbaColor,
    pub border: RgbaColor,
    pub fg: RgbaColor,
    pub fg_emphasis: RgbaColor,
    pub muted: RgbaColor,
    pub brand: RgbaColor,
    pub accent_on: RgbaColor,
    pub playhead: RgbaColor,
    pub zoom: RgbaColor,
    pub annotation: RgbaColor,
    pub speed: RgbaColor,
    pub danger: RgbaColor,
    pub titlebar_h: f32,
    pub rail_w: f32,
    pub inspector_w: f32,
    pub bottom_h: f32,
}

impl ThemeTokens {
    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: RgbaColor::from_hex(0xf8fafc, 1.0),
            surface: RgbaColor::from_hex(0xffffff, 1.0),
            surface_1: RgbaColor::from_hex(0xf1f5f9, 1.0),
            surface_2: RgbaColor::from_hex(0xe2e8f0, 1.0),
            border: RgbaColor::from_hex(0xe2e8f0, 1.0),
            fg: RgbaColor::from_hex(0x0f172a, 1.0),
            fg_emphasis: RgbaColor::from_hex(0x020617, 1.0),
            muted: RgbaColor::from_hex(0x64748b, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            accent_on: RgbaColor::from_hex(0x04221a, 1.0),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xeab308, 1.0),
            speed: RgbaColor::from_hex(0xf97316, 1.0),
            danger: RgbaColor::from_hex(0xef4444, 1.0),
            titlebar_h: 34.0,
            rail_w: 48.0,
            inspector_w: 320.0,
            bottom_h: 224.0,
        }
    }

    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: RgbaColor::from_hex(0x0a0d12, 1.0),
            surface: RgbaColor::from_hex(0x14181f, 1.0),
            surface_1: RgbaColor::from_hex(0x191d26, 1.0),
            surface_2: RgbaColor::from_hex(0x1c2029, 1.0),
            border: RgbaColor::from_hex(0x252a35, 1.0),
            fg: RgbaColor::from_hex(0xe6e9ef, 1.0),
            fg_emphasis: RgbaColor::from_hex(0xffffff, 1.0),
            muted: RgbaColor::from_hex(0x8b95a3, 1.0),
            brand: RgbaColor::from_hex(0x10b981, 1.0),
            accent_on: RgbaColor::from_hex(0x0a0d12, 1.0),
            playhead: RgbaColor::from_hex(0x6c55ff, 1.0),
            zoom: RgbaColor::from_hex(0x3b82f6, 1.0),
            annotation: RgbaColor::from_hex(0xeab308, 1.0),
            speed: RgbaColor::from_hex(0xf97316, 1.0),
            danger: RgbaColor::from_hex(0xf87171, 1.0),
            titlebar_h: 34.0,
            rail_w: 48.0,
            inspector_w: 320.0,
            bottom_h: 224.0,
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
#[derive(Debug, Clone, Default)]
pub struct LocaleBundle {
    pub locale: String,
    pub rtl: bool,
    pub strings: std::collections::HashMap<String, String>,
}

impl LocaleBundle {
    pub fn load_from_dir(locales_root: &std::path::Path, locale: &str) -> Self {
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
            strings,
        }
    }

    pub fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.strings.get(key).map(String::as_str).unwrap_or(fallback)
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
