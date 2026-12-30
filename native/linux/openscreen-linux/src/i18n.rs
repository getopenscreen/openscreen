//! 18-locale localization loader backed directly by `openscreen_app::theme::LocaleBundle`
//! with GTK4 / Pango RTL & CJK layout helpers.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use gtk4::pango;
use gtk4::prelude::*;
pub use openscreen_app::theme::{is_rtl_locale, resolve_locale_bundle, LocaleBundle, SUPPORTED_LOCALES};

pub const DEFAULT_LOCALE: &str = "en";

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

pub fn locale_short_code(code: &str) -> &'static str {
    match normalize_locale(code) {
        "en" => "EN",
        "ar" => "AR",
        "cs" => "CS",
        "de" => "DE",
        "es" => "ES",
        "fa" => "FA",
        "fr" => "FR",
        "it" => "IT",
        "ja-JP" => "JA",
        "ko-KR" => "KO",
        "nl" => "NL",
        "pl" => "PL",
        "pt-BR" => "PT",
        "ru" => "RU",
        "tr" => "TR",
        "vi" => "VI",
        "zh-CN" => "ZH",
        "zh-TW" => "TW",
        _ => "EN",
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

pub fn is_cjk_locale(locale: &str) -> bool {
    let norm = normalize_locale(locale);
    matches!(norm, "ja-JP" | "ko-KR" | "zh-CN" | "zh-TW")
}

/// Built-in English/French fallback labels when external `src/i18n/locales/` JSON files
/// are not on disk or do not yet contain a key.
fn builtin_fallback_for_locale(locale: &str, key: &str) -> Option<&'static str> {
    let fr = locale.starts_with("fr");
    let fa = locale.starts_with("fa");
    Some(match key {
        "common.actions.cancel" => {
            if fr {
                "Annuler"
            } else if fa {
                "لغو"
            } else {
                "Cancel"
            }
        }
        "dialogs.recording.quitTitle" => {
            if fr {
                "Un enregistrement est en cours. Enregistrer avant de quitter ?"
            } else if fa {
                "ضبط در حال انجام است. پیش از خروج ذخیره شود؟"
            } else {
                "A recording is in progress. Save before quitting?"
            }
        }
        "dialogs.recording.quitDetail" => {
            if fr {
                "OpenScreen est toujours en train d'enregistrer. Enregistrez et quittez pour conserver la capture, ignorez et quittez, ou annulez pour continuer l'enregistrement."
            } else if fa {
                "OpenScreen هنوز در حال ضبط است. برای نگه‌داشتن ضبط ذخیره و خروج را بزنید، برای خروج بدون ذخیره آن را نادیده بگیرید، یا انصراف بزنید تا ضبط ادامه یابد."
            } else {
                "OpenScreen is still recording. Save and quit to keep your recording, discard and quit, or cancel to keep recording."
            }
        }
        "dialogs.recording.saveAndQuit" => {
            if fr {
                "Enregistrer et quitter"
            } else if fa {
                "ذخیره و خروج"
            } else {
                "Save & Quit"
            }
        }
        "dialogs.recording.discardAndQuit" => {
            if fr {
                "Ignorer et quitter"
            } else if fa {
                "صرف‌نظر و خروج"
            } else {
                "Discard & Quit"
            }
        }
        "dialogs.recording.quitSaveFailedTitle" => {
            if fr {
                "Impossible d'enregistrer la capture"
            } else if fa {
                "ذخیرهٔ ضبط ممکن نشد"
            } else {
                "Recording could not be saved"
            }
        }
        "dialogs.recording.quitSaveFailedDetail" => {
            if fr {
                "La capture n'a pas pu être terminée et enregistrée. Quittez quand même et perdez-la, ou annulez pour rester dans OpenScreen."
            } else if fa {
                "نهایی کردن و ذخیرهٔ ضبط ممکن نشد. می‌توانید با وجود از دست رفتن آن خارج شوید یا با انصراف در OpenScreen بمانید."
            } else {
                "The recording could not be finished and saved. Quit anyway and lose it, or cancel to stay in OpenScreen."
            }
        }
        "dialogs.recording.quitAnyway" => {
            if fr {
                "Quitter quand même"
            } else if fa {
                "خروج به هر حال"
            } else {
                "Quit Anyway"
            }
        }
        "dialogs.sttDownload.title" => {
            if fr {
                "Télécharger les modèles de reconnaissance vocale ?"
            } else if fa {
                "مدل‌های تشخیص گفتار دانلود شوند؟"
            } else {
                "Download speech recognition models?"
            }
        }
        "dialogs.sttDownload.body" => {
            if fr {
                "La transcription locale nécessite le téléchargement des modèles de reconnaissance vocale Whisper et de détection de voix (~266 Mo). Rien n'est téléchargé sans votre accord."
            } else if fa {
                "رونویسی محلی نیازمند دانلود مدل‌های تشخیص گفتار Whisper و تشخیص صدا (~266 مگابایت) است. بدون تأیید شما هیچ فایلی دانلود نمی‌شود."
            } else {
                "Local transcription requires downloading the Whisper speech recognition and voice detection models (~266 MB). Nothing is downloaded without your approval."
            }
        }
        "dialogs.sttDownload.confirm" => {
            if fr {
                "Télécharger (~266 Mo)"
            } else if fa {
                "دانلود (~266 مگابایت)"
            } else {
                "Download (~266 MB)"
            }
        }
        "dialogs.sttDownload.notNow" => {
            if fr {
                "Plus tard"
            } else if fa {
                "بعداً"
            } else {
                "Not now"
            }
        }
        "dialogs.sttDownload.disableAuto" => {
            if fr {
                "Ne plus demander"
            } else if fa {
                "دیگر نپرس"
            } else {
                "Don't ask again"
            }
        }
        "editor.project.openFailed" => {
            if fr {
                "Impossible d'ouvrir le projet"
            } else if fa {
                "باز کردن پروژه ممکن نشد"
            } else {
                "Could not open project"
            }
        }
        "editor.topbar.modes.media" => "Media",
        "editor.topbar.modes.edit" => "Edit",
        "editor.topbar.modes.rec" => "Record",
        "editor.topbar.saved" => "Saved",
        "editor.topbar.unsaved" => "Unsaved",
        "editor.topbar.export" => "Export",
        "editor.topbar.toggleChatPanel" => "AI Chat",
        "editor.transport.output" => {
            if fr {
                "Sortie"
            } else if fa {
                "خروجی"
            } else {
                "Output"
            }
        }
        "editor.chat.send" => "Send",
        "editor.chat.stop" => "Stop",
        "editor.chat.compactContext" => "Compact",
        "editor.chat.composerPlaceholder" => "Describe the edit you want.",
        "editor.chat.acp.wizardTitle" => "Connect an AI Agent (ACP)",
        "editor.chat.acp.wizardSubtitle" => "OpenScreen attaches its Live MCP tools to your chosen ACP harness so it can inspect and edit this project directly.",
        "editor.chat.acp.checkAgain" => "Check again",
        "editor.chat.acp.connect" => "Connect",
        "editor.chat.acp.switchHarness" => "Switch harness",
        "editor.chat.acp.allowEdits" => "Allow OpenScreen edits",
        "editor.chat.acp.useFalKey" => "Use my fal.ai key",
        "editor.chat.acp.installOpenCode" => "Install OpenCode",
        "editor.chat.acp.browseRegistry" => "Browse ACP Registry",
        "editor.chat.acp.thinking" => "Thinking…",
        "editor.chat.acp.undoAi" => "Undo AI",
        "editor.chat.acp.allow" => "Allow",
        "editor.chat.acp.deny" => "Deny",
        "editor.chat.acp.switchToOpenCodeFal" => "Switch to OpenCode + fal.ai",
        "editor.exportDialog.exportMp4" => "Export MP4",
        "editor.exportDialog.exportGif" => "Export GIF",
        "editor.providerSettings.title" => "AI settings",
        "settings.effects.title" => "Composition",
        "settings.layout.title" => "Camera layout",
        "settings.audio.title" => {
            if fa {
                "صدا"
            } else {
                "Audio"
            }
        }
        "settings.audio.mixToMono" => {
            if fr {
                "Mixer stéréo en mono"
            } else if fa {
                "تبدیل استریو به مونو"
            } else {
                "Mix stereo to mono"
            }
        }
        "settings.audio.mixToMonoHint" => {
            if fr {
                "Combine à parts égales les canaux gauche et droit — corrige les micros XLR ou interfaces audio mono"
            } else {
                "Combines left and right channels equally — fixes single-channel XLR or audio interface microphones"
            }
        }
        "settings.audio.loudnessPreset" => {
            if fr {
                "Normalisation du volume"
            } else if fa {
                "نرمال‌سازی بلندی صدا"
            } else {
                "Loudness normalization"
            }
        }
        "settings.audio.loudnessPresetHint" => {
            if fr {
                "Niveau sonore intégré cible pour l'aperçu et l'exportation de la voix"
            } else {
                "Target integrated loudness for voice playback and export"
            }
        }
        "settings.audio.loudnessOff" => {
            if fr {
                "Désactivée"
            } else if fa {
                "خاموش"
            } else {
                "Off"
            }
        }
        "settings.audio.loudnessBroadcast" => "Broadcast (−23 LUFS)",
        "settings.audio.loudnessPodcast" => "Podcast (−16 LUFS)",
        "settings.audio.loudnessYouTube" => "YouTube (−14 LUFS)",
        "settings.audio.loudnessLoud" => {
            if fr {
                "Fort (−12 LUFS)"
            } else if fa {
                "بلند (‎−12 LUFS)"
            } else {
                "Loud (−12 LUFS)"
            }
        }
        "settings.cursor.title" => "Cursor",
        "settings.transcript.title" => "Transcript",
        "settings.captions.title" => "Captions",
        "editor.topbar.openScreenMenu" => {
            if fr {
                "Menu OpenScreen"
            } else if fa {
                "منوی OpenScreen"
            } else {
                "OpenScreen menu"
            }
        }
        "editor.transcript.generate" => {
            if fr {
                "✧ Générer…"
            } else if fa {
                "✧ تولید…"
            } else {
                "✧ Generate…"
            }
        }
        "launch.tooltips.dragBar" => {
            if fr {
                "Déplacer la barre d’enregistrement"
            } else if fa {
                "کشیدن نوار ضبط"
            } else {
                "Drag HUD bar"
            }
        }
        "launch.deviceSettings.noSignal" => {
            if fr {
                "Aucun signal"
            } else if fa {
                "بدون سیگنال"
            } else {
                "No signal"
            }
        }
        "launch.deviceSettings.mutedInSystem" => {
            if fr {
                "Coupé dans le système"
            } else if fa {
                "در صدای سیستم بی‌صدا شده"
            } else {
                "Muted in system audio"
            }
        }
        "launch.record" => "Record",
        "launch.openStudio" => "Open Studio",
        "launch.hideBar" => "Hide bar",
        _ => return None,
    })
}

/// Runtime i18n catalog delegating directly to `openscreen_app::theme::LocaleBundle`.
#[derive(Debug, Clone)]
pub struct LocaleCatalog {
    pub locale: String,
    pub rtl: bool,
    pub cjk: bool,
    pub bundle: LocaleBundle,
}

impl LocaleCatalog {
    pub fn load(locale: &str, locales_root: Option<&Path>) -> Self {
        let norm = normalize_locale(locale).to_string();
        let bundle = resolve_locale_bundle(locales_root, &norm);
        Self {
            rtl: is_rtl_locale(&norm),
            cjk: is_cjk_locale(&norm),
            locale: norm,
            bundle,
        }
    }

    pub fn discover_locales_dir() -> Option<PathBuf> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(bin) = exe.parent() {
                let packaged = bin.join("../share/openscreen/locales");
                if packaged.is_dir() {
                    return Some(packaged);
                }
            }
        }
        let candidates = [
            PathBuf::from("src/i18n/locales"),
            PathBuf::from("../../../src/i18n/locales"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../src/i18n/locales"),
        ];
        candidates.into_iter().find(|p| p.is_dir())
    }

    pub fn from_system_language() -> Self {
        let locale = gtk4::glib::language_names()
            .first()
            .and_then(|code| code.split('.').next())
            .unwrap_or("en")
            .replace('_', "-");
        Self::load_default(&locale)
    }

    pub fn load_default(locale: &str) -> Self {
        let dir = Self::discover_locales_dir();
        Self::load(locale, dir.as_deref())
    }

    pub fn t(&self, key: &str) -> String {
        let fallback = builtin_fallback_for_locale(&self.locale, key).unwrap_or(key);
        self.bundle.get(key, fallback).to_string()
    }

    pub fn t_or<'a>(&'a self, key: &str, fallback: &'a str) -> String {
        let resolved_fallback = builtin_fallback_for_locale(&self.locale, key).unwrap_or(fallback);
        self.bundle.get(key, resolved_fallback).to_string()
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

/// Configure a `gtk4::Widget` and its `pango::Context` for the active locale.
pub fn configure_widget_pango_locale(widget: &impl IsA<gtk4::Widget>, catalog: &LocaleCatalog) {
    widget.set_direction(catalog.gtk_direction());
    let ctx = widget.pango_context();
    ctx.set_base_dir(catalog.pango_direction());
    ctx.set_language(Some(&catalog.pango_language()));
}

/// Configure a standalone `pango::Layout` for the active locale.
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

type LocaleBinding = Box<dyn Fn(&LocaleCatalog)>;

/// Dynamic localization registry allowing GTK4 widgets to re-apply translations live
/// whenever the active locale changes (e.g., EN <-> FR).
#[derive(Default)]
pub struct LocaleRegistry {
    bindings: RefCell<Vec<LocaleBinding>>,
}

impl LocaleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind_custom(&self, f: impl Fn(&LocaleCatalog) + 'static) {
        self.bindings.borrow_mut().push(Box::new(f));
    }

    pub fn bind_label(&self, label: &gtk4::Label, key: &'static str, fallback: &'static str) {
        let weak = label.downgrade();
        self.bind_custom(move |cat| {
            if let Some(lbl) = weak.upgrade() {
                lbl.set_text(&cat.t_or(key, fallback));
            }
        });
    }

    pub fn bind_button(&self, button: &gtk4::Button, key: &'static str, fallback: &'static str) {
        let weak = button.downgrade();
        self.bind_custom(move |cat| {
            if let Some(btn) = weak.upgrade() {
                btn.set_label(&cat.t_or(key, fallback));
            }
        });
    }

    pub fn bind_toggle(
        &self,
        button: &gtk4::ToggleButton,
        key: &'static str,
        fallback: &'static str,
    ) {
        let weak = button.downgrade();
        self.bind_custom(move |cat| {
            if let Some(btn) = weak.upgrade() {
                btn.set_label(&cat.t_or(key, fallback));
            }
        });
    }

    pub fn bind_tooltip(
        &self,
        widget: &impl IsA<gtk4::Widget>,
        key: &'static str,
        fallback: &'static str,
    ) {
        let weak = widget.as_ref().downgrade();
        self.bind_custom(move |cat| {
            if let Some(w) = weak.upgrade() {
                w.set_tooltip_text(Some(&cat.t_or(key, fallback)));
            }
        });
    }

    pub fn apply(&self, catalog: &LocaleCatalog) {
        for f in self.bindings.borrow().iter() {
            f(catalog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_18_locales_via_openscreen_app_and_detects_rtl_and_cjk() {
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
            assert!(!locale_short_code(loc).is_empty());
        }

        let cat_en = LocaleCatalog::load("en", dir.as_deref());
        let interpolated = cat_en.t_with("hello {{name}}", &[("name", "Linux")]);
        assert_eq!(interpolated, "hello Linux");
    }

    #[test]
    fn french_locale_resolves_record_topbar_composition_export_and_ai_strings() {
        let dir = LocaleCatalog::discover_locales_dir();
        if dir.is_none() {
            return;
        }
        let fr = LocaleCatalog::load("fr", dir.as_deref());
        assert_eq!(fr.t_or("editor.rec.startRecording", "Start recording"), "Démarrer l'enregistrement");
        assert_eq!(fr.t_or("editor.rec.cancel", "Cancel"), "Annuler");
        assert_eq!(fr.t_or("editor.rec.systemAudio", "System audio"), "Audio système");
        assert_eq!(fr.t_or("editor.rec.editableCursor", "Editable cursor"), "Curseur éditable");
        assert_eq!(fr.t_or("editor.rec.systemPicker", "Your system will ask what to share"), "Le système vous demandera quoi partager");
        assert_eq!(fr.t_or("settings.stylePresets.button", "Presets"), "Préréglages");
        assert_eq!(fr.t_or("editor.topbar.export", "Export"), "Exporter");
        assert_eq!(fr.t_or("settings.background.gradient", "Gradient"), "Dégradé");
        assert_eq!(fr.t_or("settings.background.color", "Color"), "Couleur");
        assert_eq!(fr.t_or("settings.effects.blurBg", "Blur background"), "Flou arrière-plan");
        assert_eq!(fr.t_or("editor.exportDialog.title", "Export"), "Exporter");
        assert_eq!(fr.t_or("editor.providerSettings.title", "AI settings"), "Paramètres IA");
    }

    #[test]
    fn en_and_fr_fallbacks_cover_quit_stt_opt_in_and_project_open_error() {
        let en = LocaleCatalog::load("en", None);
        let fr = LocaleCatalog::load("fr", None);

        assert_eq!(
            en.t("dialogs.recording.quitTitle"),
            "A recording is in progress. Save before quitting?"
        );
        assert_eq!(en.t("dialogs.recording.saveAndQuit"), "Save & Quit");
        assert_eq!(en.t("dialogs.recording.discardAndQuit"), "Discard & Quit");
        assert!(en.t("dialogs.sttDownload.body").contains("266 MB"));
        assert!(en.t("dialogs.sttDownload.confirm").contains("266 MB"));
        assert_eq!(en.t("editor.project.openFailed"), "Could not open project");

        assert!(fr.t("dialogs.recording.quitTitle").contains("enregistrement"));
        assert_eq!(
            fr.t("dialogs.recording.saveAndQuit"),
            "Enregistrer et quitter"
        );
        assert_eq!(
            fr.t("dialogs.recording.discardAndQuit"),
            "Ignorer et quitter"
        );
        assert!(fr.t("dialogs.sttDownload.body").contains("266 Mo"));
        assert!(fr.t("dialogs.sttDownload.confirm").contains("266 Mo"));
        assert_eq!(
            fr.t("editor.project.openFailed"),
            "Impossible d'ouvrir le projet"
        );
    }

    #[test]
    fn persian_locale_is_rtl_and_covers_builtin_dialog_fallbacks() {
        let fa = LocaleCatalog::load("fa", None);
        assert!(fa.rtl);
        assert_eq!(fa.t("common.actions.cancel"), "لغو");
        assert_eq!(fa.t("dialogs.recording.saveAndQuit"), "ذخیره و خروج");
        assert_eq!(fa.t("dialogs.recording.discardAndQuit"), "صرف‌نظر و خروج");
        assert!(fa.t("dialogs.sttDownload.body").contains("Whisper"));
        assert!(fa.t("dialogs.sttDownload.confirm").contains("دانلود"));
        assert_eq!(fa.t("editor.project.openFailed"), "باز کردن پروژه ممکن نشد");
    }
}
