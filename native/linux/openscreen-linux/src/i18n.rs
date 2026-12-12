//! 18-locale localization loader, RTL detection, and Pango RTL/CJK layout helpers.
//!
//! Mirrors `src/i18n/config.ts` and `src/i18n/locales/`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use gtk4::pango;
use gtk4::prelude::*;
use serde_json::Value;

/// Exact 18 locales supported by OpenScreen (`src/i18n/config.ts`).
pub const SUPPORTED_LOCALES: &[&str] = &[
    "en", "ar", "cs", "de", "es", "fa", "fr", "it", "ja-JP", "ko-KR", "nl", "pl", "pt-BR", "ru",
    "tr", "vi", "zh-CN", "zh-TW",
];

pub const DEFAULT_LOCALE: &str = "en";

pub const I18N_NAMESPACES: &[&str] = &[
    "common",
    "dialogs",
    "editor",
    "launch",
    "settings",
    "shortcuts",
    "timeline",
];

pub fn locale_display_name(code: &str) -> &'static str {
    match code {
        "en" => "English",
        "ar" => "العربية",
        "cs" => "Čeština",
        "de" => "Deutsch",
        "es" => "Español",
        "fa" => "فارسی",
        "fr" => "Français",
        "it" => "Italiano",
        "ja-JP" => "日本語",
        "ko-KR" => "한국어",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt-BR" => "Português (Brasil)",
        "ru" => "Русский",
        "tr" => "Türkçe",
        "vi" => "Tiếng Việt",
        "zh-CN" => "简体中文",
        "zh-TW" => "繁體中文",
        _ => "English",
    }
}

pub fn normalize_locale(locale: &str) -> &'static str {
    let trimmed = locale.trim();
    if let Some(exact) = SUPPORTED_LOCALES
        .iter()
        .copied()
        .find(|l| l.eq_ignore_ascii_case(trimmed))
    {
        return exact;
    }
    let base = trimmed.split(['-', '_']).next().unwrap_or("");
    if base.eq_ignore_ascii_case("ja") {
        return "ja-JP";
    }
    if base.eq_ignore_ascii_case("ko") {
        return "ko-KR";
    }
    if base.eq_ignore_ascii_case("pt") {
        return "pt-BR";
    }
    if base.eq_ignore_ascii_case("zh") {
        return if trimmed.to_ascii_lowercase().contains("tw")
            || trimmed.to_ascii_lowercase().contains("hant")
        {
            "zh-TW"
        } else {
            "zh-CN"
        };
    }
    SUPPORTED_LOCALES
        .iter()
        .copied()
        .find(|l| l.eq_ignore_ascii_case(base))
        .unwrap_or(DEFAULT_LOCALE)
}

pub fn is_rtl_locale(locale: &str) -> bool {
    let base = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(base.as_str(), "ar" | "fa" | "he" | "ur")
}

pub fn is_cjk_locale(locale: &str) -> bool {
    let norm = normalize_locale(locale);
    matches!(norm, "ja-JP" | "ko-KR" | "zh-CN" | "zh-TW")
}

/// Embedded English fallback dictionary so headless/packaged binaries always render labels even
/// when external `src/i18n/locales/` JSON files are not staged beside the executable.
fn builtin_messages(locale: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let norm = normalize_locale(locale);

    // Core UI labels (overridden automatically when disk locales are loaded).
    let en_defaults: &[(&str, &str)] = &[
        ("editor.topbar.modes.media", "Media"),
        ("editor.topbar.modes.edit", "Edit"),
        ("editor.topbar.modes.rec", "Rec"),
        ("editor.topbar.saved", "Saved"),
        ("editor.topbar.unsaved", "Unsaved"),
        ("editor.topbar.export", "Export"),
        ("editor.topbar.toggleChatPanel", "AI Chat"),
        ("editor.chat.send", "Send"),
        ("editor.chat.compactContext", "Compact"),
        ("editor.chat.composerPlaceholder", "Describe the edit you want."),
        ("editor.exportDialog.exportMp4", "Export MP4"),
        ("editor.exportDialog.exportGif", "Export GIF"),
        ("editor.providerSettings.title", "AI settings"),
        ("settings.effects.title", "Composition"),
        ("settings.layout.title", "Camera layout"),
        ("settings.audio.title", "Audio"),
        ("settings.cursor.title", "Cursor"),
        ("settings.transcript.title", "Transcript"),
        ("settings.captions.title", "Captions"),
        ("launch.record", "Record"),
        ("launch.openStudio", "Open Studio"),
        ("launch.hideBar", "Hide bar"),
    ];
    for &(k, v) in en_defaults {
        map.insert(k.to_string(), v.to_string());
    }

    match norm {
        "fr" => {
            map.insert("editor.topbar.modes.media".into(), "Médias".into());
            map.insert("editor.topbar.modes.edit".into(), "Éditer".into());
            map.insert("editor.topbar.modes.rec".into(), "Enregistrer".into());
            map.insert("editor.topbar.saved".into(), "Enregistré".into());
            map.insert("editor.topbar.unsaved".into(), "Non enregistré".into());
            map.insert("editor.topbar.export".into(), "Exporter".into());
            map.insert("editor.topbar.toggleChatPanel".into(), "Chat IA".into());
            map.insert("editor.chat.send".into(), "Envoyer".into());
            map.insert("launch.record".into(), "Enregistrer".into());
            map.insert("launch.openStudio".into(), "Ouvrir le Studio".into());
        }
        "ar" => {
            map.insert("editor.topbar.modes.media".into(), "الوسائط".into());
            map.insert("editor.topbar.modes.edit".into(), "تحرير".into());
            map.insert("editor.topbar.modes.rec".into(), "تسجيل".into());
            map.insert("editor.topbar.export".into(), "تصدير".into());
            map.insert("launch.record".into(), "تسجيل".into());
        }
        "fa" => {
            map.insert("editor.topbar.modes.media".into(), "رسانه".into());
            map.insert("editor.topbar.modes.edit".into(), "ویرایش".into());
            map.insert("editor.topbar.modes.rec".into(), "ضبط".into());
            map.insert("editor.topbar.export".into(), "خروجی".into());
        }
        "ja-JP" => {
            map.insert("editor.topbar.modes.media".into(), "メディア".into());
            map.insert("editor.topbar.modes.edit".into(), "編集".into());
            map.insert("editor.topbar.modes.rec".into(), "録画".into());
            map.insert("editor.topbar.export".into(), "書き出し".into());
        }
        "ko-KR" => {
            map.insert("editor.topbar.modes.media".into(), "미디어".into());
            map.insert("editor.topbar.modes.edit".into(), "편집".into());
            map.insert("editor.topbar.modes.rec".into(), "녹화".into());
            map.insert("editor.topbar.export".into(), "내보내기".into());
        }
        "zh-CN" => {
            map.insert("editor.topbar.modes.media".into(), "媒体".into());
            map.insert("editor.topbar.modes.edit".into(), "编辑".into());
            map.insert("editor.topbar.modes.rec".into(), "录制".into());
            map.insert("editor.topbar.export".into(), "导出".into());
        }
        "zh-TW" => {
            map.insert("editor.topbar.modes.media".into(), "媒體".into());
            map.insert("editor.topbar.modes.edit".into(), "編輯".into());
            map.insert("editor.topbar.modes.rec".into(), "錄製".into());
            map.insert("editor.topbar.export".into(), "匯出".into());
        }
        _ => {}
    }

    map
}

fn flatten_json(prefix: &str, value: &Value, out: &mut HashMap<String, String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_json(&next, v, out);
            }
        }
        Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        _ => {}
    }
}

/// Runtime i18n catalog supporting all 18 locales + disk JSON loading + `{{var}}` interpolation.
#[derive(Debug, Clone)]
pub struct LocaleCatalog {
    pub locale: String,
    pub rtl: bool,
    pub cjk: bool,
    strings: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

impl LocaleCatalog {
    pub fn load(locale: &str, locales_root: Option<&Path>) -> Self {
        let norm = normalize_locale(locale).to_string();
        let mut fallback = builtin_messages(DEFAULT_LOCALE);
        let mut strings = builtin_messages(&norm);

        if let Some(root) = locales_root {
            load_locale_dir(&root.join(DEFAULT_LOCALE), &mut fallback);
            load_locale_dir(&root.join(&norm), &mut strings);
        }

        Self {
            rtl: is_rtl_locale(&norm),
            cjk: is_cjk_locale(&norm),
            locale: norm,
            strings,
            fallback,
        }
    }

    /// Resolve default workspace `src/i18n/locales` if present at compile/run time.
    pub fn discover_locales_dir() -> Option<PathBuf> {
        let candidates = [
            PathBuf::from("src/i18n/locales"),
            PathBuf::from("../../../src/i18n/locales"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../src/i18n/locales"),
        ];
        candidates.into_iter().find(|p| p.is_dir())
    }

    pub fn load_default(locale: &str) -> Self {
        let dir = Self::discover_locales_dir();
        Self::load(locale, dir.as_deref())
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .or_else(|| self.fallback.get(key))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn t_with(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let mut s = self.t(key);
        for &(name, val) in vars {
            s = s.replace(&format!("{{{{{name}}}}}"), val);
        }
        s
    }

    pub fn pango_language(&self) -> pango::Language {
        pango::Language::from_string(&self.locale)
    }

    pub fn pango_direction(&self) -> pango::Direction {
        if self.rtl {
            pango::Direction::Rtl
        } else {
            pango::Direction::Ltr
        }
    }

    pub fn gtk_direction(&self) -> gtk4::TextDirection {
        if self.rtl {
            gtk4::TextDirection::Rtl
        } else {
            gtk4::TextDirection::Ltr
        }
    }
}

fn load_locale_dir(dir: &Path, out: &mut HashMap<String, String>) {
    if !dir.is_dir() {
        return;
    }
    for &ns in I18N_NAMESPACES {
        let path = dir.join(format!("{ns}.json"));
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                flatten_json(ns, &val, out);
            }
        }
    }
}

/// Configure a `gtk4::Widget` and its `pango::Context` for the active locale
/// (RTL/LTR base direction and CJK/Arabic BCP-47 language tag).
pub fn configure_widget_pango_locale(widget: &impl IsA<gtk4::Widget>, catalog: &LocaleCatalog) {
    widget.set_direction(catalog.gtk_direction());
    let ctx = widget.pango_context();
    ctx.set_base_dir(catalog.pango_direction());
    ctx.set_language(Some(&catalog.pango_language()));
}

/// Configure a standalone `pango::Layout` for the active locale (RTL base dir, CJK/Arabic
/// language tag, wrapping, and alignment).
pub fn configure_pango_layout_for_locale(layout: &pango::Layout, catalog: &LocaleCatalog) {
    let ctx = layout.context();
    ctx.set_base_dir(catalog.pango_direction());
    ctx.set_language(Some(&catalog.pango_language()));
    layout.set_auto_dir(true);
    layout.set_alignment(if catalog.rtl {
        pango::Alignment::Right
    } else {
        pango::Alignment::Left
    });
    layout.set_wrap(pango::WrapMode::WordChar);
}

/// Apply global GTK4 text direction (`LTR` / `RTL`) on the active display thread.
pub fn apply_gtk_locale_direction(catalog: &LocaleCatalog) {
    gtk4::Widget::set_default_direction(catalog.gtk_direction());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_18_locales_and_detects_rtl_and_cjk() {
        assert_eq!(SUPPORTED_LOCALES.len(), 18);
        assert!(is_rtl_locale("ar"));
        assert!(is_rtl_locale("fa"));
        assert!(!is_rtl_locale("fr"));
        assert!(is_cjk_locale("ja-JP"));
        assert!(is_cjk_locale("ko-KR"));
        assert!(is_cjk_locale("zh-CN"));
        assert!(is_cjk_locale("zh-TW"));
        assert_eq!(normalize_locale("ja"), "ja-JP");
        assert_eq!(normalize_locale("zh_Hant"), "zh-TW");
        assert_eq!(normalize_locale("unknown-xx"), "en");

        let dir = LocaleCatalog::discover_locales_dir();
        for &loc in SUPPORTED_LOCALES {
            let cat = LocaleCatalog::load(loc, dir.as_deref());
            assert_eq!(cat.locale, loc);
            assert!(!cat.t("editor.topbar.export").is_empty());
            assert!(!locale_display_name(loc).is_empty());
        }

        let cat_en = LocaleCatalog::load("en", dir.as_deref());
        let interpolated = cat_en.t_with("hello {{name}}", &[("name", "Linux")]);
        assert_eq!(interpolated, "hello Linux");
    }
}
