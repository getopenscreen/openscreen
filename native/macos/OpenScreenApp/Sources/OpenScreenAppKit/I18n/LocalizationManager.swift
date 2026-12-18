import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public struct LocaleDescriptor: Identifiable, Equatable, Sendable {
    public let code: String
    public let nativeName: String
    public let shortCode: String
    public let isRTL: Bool

    public var id: String { code }
}

/// 18-locale i18n catalog backed by Rust `openscreen-app` (`os_app_supported_locales_json`
/// and `os_app_locale_bundle_json`) with English fallback.
@MainActor
public final class LocalizationManager: ObservableObject {
    public static let shared = LocalizationManager()

    public nonisolated static let supportedLocales: [LocaleDescriptor] = [
        LocaleDescriptor(code: "en", nativeName: "English", shortCode: "EN", isRTL: false),
        LocaleDescriptor(code: "ar", nativeName: "العربية", shortCode: "AR", isRTL: true),
        LocaleDescriptor(code: "cs", nativeName: "Čeština", shortCode: "CS", isRTL: false),
        LocaleDescriptor(code: "de", nativeName: "Deutsch", shortCode: "DE", isRTL: false),
        LocaleDescriptor(code: "es", nativeName: "Español", shortCode: "ES", isRTL: false),
        LocaleDescriptor(code: "fa", nativeName: "فارسی", shortCode: "FA", isRTL: true),
        LocaleDescriptor(code: "fr", nativeName: "Français", shortCode: "FR", isRTL: false),
        LocaleDescriptor(code: "it", nativeName: "Italiano", shortCode: "IT", isRTL: false),
        LocaleDescriptor(code: "ja-JP", nativeName: "日本語", shortCode: "JA", isRTL: false),
        LocaleDescriptor(code: "ko-KR", nativeName: "한국어", shortCode: "KO", isRTL: false),
        LocaleDescriptor(code: "nl", nativeName: "Nederlands", shortCode: "NL", isRTL: false),
        LocaleDescriptor(code: "pl", nativeName: "Polski", shortCode: "PL", isRTL: false),
        LocaleDescriptor(code: "pt-BR", nativeName: "Português (Brasil)", shortCode: "PT", isRTL: false),
        LocaleDescriptor(code: "ru", nativeName: "Русский", shortCode: "RU", isRTL: false),
        LocaleDescriptor(code: "tr", nativeName: "Türkçe", shortCode: "TR", isRTL: false),
        LocaleDescriptor(code: "vi", nativeName: "Tiếng Việt", shortCode: "VI", isRTL: false),
        LocaleDescriptor(code: "zh-CN", nativeName: "简体中文", shortCode: "简", isRTL: false),
        LocaleDescriptor(code: "zh-TW", nativeName: "繁體中文", shortCode: "繁", isRTL: false),
    ]

    @Published public private(set) var rustBundle: LocaleBundleDTO?

    @Published public var currentLocale: String {
        didSet {
            UserDefaults.standard.set(currentLocale, forKey: "openscreen-locale")
            reloadRustBundle()
        }
    }

    public var descriptor: LocaleDescriptor {
        Self.descriptor(for: currentLocale)
    }

    public var isRTL: Bool {
        rustBundle?.rtl ?? descriptor.isRTL
    }

    public var layoutDirection: LayoutDirection {
        isRTL ? .rightToLeft : .leftToRight
    }

    public var appKitLayoutDirection: NSUserInterfaceLayoutDirection {
        isRTL ? .rightToLeft : .leftToRight
    }

    public init(locale: String? = nil) {
        let initial = locale ?? UserDefaults.standard.string(forKey: "openscreen-locale") ?? "en"
        let availableCodes = (try? OpenScreenAppServices.supportedLocales()) ?? Self.supportedLocales.map(\.code)
        self.currentLocale = availableCodes.contains(initial) ? initial : "en"
        reloadRustBundle()
    }

    private func reloadRustBundle() {
        rustBundle = try? OpenScreenAppServices.localeBundle(locale: currentLocale)
    }

    public static func descriptor(for code: String) -> LocaleDescriptor {
        if let exact = supportedLocales.first(where: { $0.code == code }) {
            return exact
        }
        let base = code.split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init)?.lowercased() ?? "en"
        return supportedLocales.first(where: { $0.code.lowercased().hasPrefix(base) }) ?? supportedLocales[0]
    }

    public func string(_ key: String, fallback: String? = nil) -> String {
        if let rustValue = rustBundle?.strings[key], !rustValue.isEmpty {
            return rustValue
        }
        if let localized = Self.translations[currentLocale]?[key] {
            return localized
        }
        if let enVal = Self.translations["en"]?[key] {
            return enVal
        }
        return fallback ?? key
    }

    public func modeLabel(_ mode: EditorMode) -> String {
        switch mode {
        case .media: return string("mode.media")
        case .edit: return string("mode.edit")
        case .rec: return string("mode.rec")
        }
    }

    public func facetLabel(_ facet: InspectorFacet) -> String {
        switch facet {
        case .effects: return string("facet.effects")
        case .background: return string("facet.background")
        case .layout: return string("facet.layout")
        case .audio: return string("facet.audio")
        case .cursor: return string("facet.cursor")
        case .transcript: return string("facet.transcript")
        }
    }

    private static let translations: [String: [String: String]] = [
        "en": [
            "mode.media": "Media",
            "mode.edit": "Edit",
            "mode.rec": "Record",
            "rec.start": "Start recording",
            "rec.cancel": "Cancel",
            "rec.hint": "Opens the recording bar and closes this editor window.",
            "rec.source": "Source",
            "rec.chooseSource": "Choose what to record",
            "rec.cameraPreview": "Turn on the camera for a live preview",
            "rec.systemAudio": "System audio",
            "rec.microphone": "Microphone",
            "rec.camera": "Camera",
            "rec.cursor": "Editable cursor",
            "rec.autoZoom": "Auto-zoom after recording",
            "rec.hideDesktop": "Hide desktop icons",
            "rec.folder": "Recordings folder",
            "rec.on": "On",
            "rec.off": "Off",
            "rec.picker.windowTitle": "Choose Capture Source",
            "rec.picker.title": "Select Capture Source",
            "rec.picker.useSystem": "macOS System Picker…",
            "rec.picker.refreshHint": "Refresh shareable displays & windows",
            "rec.picker.type": "Source Type",
            "rec.picker.screens": "Screens",
            "rec.picker.windows": "Windows",
            "rec.picker.permissions": "Review macOS Permissions…",
            "rec.picker.empty": "No shareable sources detected yet.",
            "rec.picker.refresh": "Refresh Sources",
            "rec.picker.share": "Share Selected",
            "rec.picker.systemSource": "System Selected Source",
            "rec.picker.systemSharing": "macOS Content Sharing Picker",
            "rec.picker.entireScreen": "Entire Screen",
            "rec.picker.display": "Display",
            "rec.picker.window": "Window",
            "topbar.export": "Export",
            "topbar.save": "Save",
            "topbar.saved": "Saved",
            "topbar.unsaved": "Unsaved",
            "topbar.undo": "Undo",
            "topbar.redo": "Redo",
            "topbar.settings": "Settings",
            "topbar.permissions": "Permissions",
            "facet.effects": "Composition",
            "facet.background": "Background",
            "facet.layout": "Layout",
            "facet.audio": "Audio",
            "facet.cursor": "Cursor",
            "facet.transcript": "Transcript",
            "facet.captions": "Captions",
            "chat.title": "AI Assistant",
            "chat.placeholder": "Describe the edit you want…",
            "chat.send": "Send",
            "transcript.empty": "No transcript yet. Transcribe media or import a project.",
            "hud.record": "Record",
            "hud.stop": "Stop",
            "hud.studio": "Open Studio",
            "hud.source": "Screen",
            "export.title": "Export Video or GIF",
            "settings.title": "OpenScreen Settings",
            "permissions.title": "macOS Permissions",
        ],
        "fr": [
            "mode.media": "Médias",
            "mode.edit": "Édition",
            "mode.rec": "Enregistrement",
            "rec.start": "Démarrer l’enregistrement",
            "rec.cancel": "Annuler",
            "rec.hint": "Ouvre la barre d’enregistrement et ferme cette fenêtre.",
            "rec.source": "Source",
            "rec.chooseSource": "Choisir une source",
            "rec.cameraPreview": "Activez la caméra pour voir un aperçu en direct.",
            "rec.systemAudio": "Audio du système",
            "rec.microphone": "Micro",
            "rec.camera": "Caméra",
            "rec.cursor": "Curseur modifiable",
            "rec.autoZoom": "Zoom auto après l’enregistrement",
            "rec.hideDesktop": "Masquer les icônes du bureau",
            "rec.folder": "Dossier des enregistrements",
            "rec.on": "Oui",
            "rec.off": "Non",
            "rec.picker.windowTitle": "Choisir une source de capture",
            "rec.picker.title": "Source de la capture",
            "rec.picker.useSystem": "Sélecteur macOS…",
            "rec.picker.refreshHint": "Actualiser les écrans et fenêtres disponibles",
            "rec.picker.type": "Type de source",
            "rec.picker.screens": "Écrans",
            "rec.picker.windows": "Fenêtres",
            "rec.picker.permissions": "Vérifier les autorisations de macOS…",
            "rec.picker.empty": "Aucune source disponible pour le moment.",
            "rec.picker.refresh": "Actualiser les sources",
            "rec.picker.share": "Partager la sélection",
            "rec.picker.systemSource": "Source choisie dans macOS",
            "rec.picker.systemSharing": "Sélecteur de partage de macOS",
            "rec.picker.entireScreen": "Écran entier",
            "rec.picker.display": "Écran",
            "rec.picker.window": "Fenêtre",
            "topbar.export": "Exporter",
            "topbar.save": "Enregistrer",
            "topbar.saved": "Enregistré",
            "topbar.unsaved": "Non enregistré",
            "topbar.undo": "Annuler",
            "topbar.redo": "Rétablir",
            "topbar.settings": "Réglages",
            "topbar.permissions": "Autorisations",
            "facet.effects": "Composition",
            "facet.background": "Arrière-plan",
            "facet.layout": "Disposition",
            "facet.audio": "Audio",
            "facet.cursor": "Curseur",
            "facet.transcript": "Transcription",
            "facet.captions": "Sous-titres",
            "chat.title": "Assistant IA",
            "chat.placeholder": "Décrivez le montage souhaité…",
            "chat.send": "Envoyer",
            "transcript.empty": "Aucune transcription pour le moment.",
            "hud.record": "Enregistrer",
            "hud.stop": "Arrêter",
            "hud.studio": "Ouvrir Studio",
            "hud.source": "Écran",
            "export.title": "Exporter en vidéo ou GIF",
            "settings.title": "Réglages OpenScreen",
            "permissions.title": "Autorisations macOS",
        ],
        "ar": [
            "mode.media": "الوسائط",
            "mode.edit": "تحرير",
            "mode.rec": "تسجيل",
            "topbar.export": "تصدير",
            "topbar.save": "حفظ",
            "topbar.saved": "تم الحفظ",
            "topbar.unsaved": "غير محفوظ",
            "topbar.undo": "تراجع",
            "topbar.redo": "إعادة",
            "topbar.settings": "الإعدادات",
            "topbar.permissions": "الأذونات",
            "facet.effects": "التكوين",
            "facet.background": "الخلفية",
            "facet.layout": "التخطيط",
            "facet.audio": "الصوت",
            "facet.cursor": "المؤشر",
            "facet.transcript": "النص",
            "chat.title": "المساعد الذكي",
            "chat.placeholder": "صف التعديل المطلوب…",
            "chat.send": "إرسال",
            "transcript.empty": "لا يوجد نص مفرغ بعد.",
            "hud.record": "تسجيل",
            "hud.stop": "إيقاف",
            "hud.studio": "فتح الاستوديو",
            "hud.source": "الشاشة",
            "export.title": "تصدير فيديو أو GIF",
            "settings.title": "إعدادات OpenScreen",
            "permissions.title": "أذونات macOS",
        ],
        "fa": [
            "mode.media": "رسانه",
            "mode.edit": "ویرایش",
            "mode.rec": "ضبط",
            "topbar.export": "خروجی",
            "topbar.save": "ذخیره",
            "topbar.saved": "ذخیره شد",
            "topbar.unsaved": "ذخیره‌نشده",
            "topbar.undo": "بازگشت",
            "topbar.redo": "انجام دوباره",
            "topbar.settings": "تنظیمات",
            "topbar.permissions": "دسترسی‌ها",
            "facet.effects": "ترکیب‌بندی",
            "facet.background": "پس‌زمینه",
            "facet.layout": "چیدمان",
            "facet.audio": "صدا",
            "facet.cursor": "نشانگر",
            "facet.transcript": "رونویسی",
            "chat.title": "دستیار هوش مصنوعی",
            "chat.placeholder": "ویرایش مورد نظر را بنویسید…",
            "chat.send": "ارسال",
            "transcript.empty": "هنوز متنی رونویسی نشده است.",
            "hud.record": "ضبط",
            "hud.stop": "توقف",
            "hud.studio": "باز کردن استودیو",
            "hud.source": "صفحه‌نمایش",
            "export.title": "خروجی ویدیو یا GIF",
            "settings.title": "تنظیمات OpenScreen",
            "permissions.title": "مجوزهای macOS",
        ],
        "de": [
            "mode.media": "Medien",
            "mode.edit": "Bearbeiten",
            "mode.rec": "Aufnahme",
            "topbar.export": "Exportieren",
            "facet.effects": "Komposition",
            "facet.background": "Hintergrund",
            "facet.layout": "Layout",
            "facet.audio": "Audio",
            "facet.cursor": "Cursor",
            "facet.transcript": "Transkript",
        ],
        "es": [
            "mode.media": "Medios",
            "mode.edit": "Editar",
            "mode.rec": "Grabar",
            "topbar.export": "Exportar",
            "facet.effects": "Composición",
            "facet.background": "Fondo",
            "facet.layout": "Diseño",
            "facet.audio": "Audio",
            "facet.cursor": "Cursor",
            "facet.transcript": "Transcripción",
        ],
        "ja-JP": [
            "mode.media": "メディア",
            "mode.edit": "編集",
            "mode.rec": "録画",
            "topbar.export": "書き出し",
            "facet.effects": "コンポジション",
            "facet.background": "背景",
            "facet.layout": "レイアウト",
            "facet.audio": "オーディオ",
            "facet.cursor": "カーソル",
            "facet.transcript": "文字起こし",
        ],
        "zh-CN": [
            "mode.media": "媒体",
            "mode.edit": "编辑",
            "mode.rec": "录制",
            "topbar.export": "导出",
            "facet.effects": "合成",
            "facet.background": "背景",
            "facet.layout": "布局",
            "facet.audio": "音频",
            "facet.cursor": "光标",
            "facet.transcript": "字幕文稿",
        ],
        "zh-TW": [
            "mode.media": "媒體",
            "mode.edit": "編輯",
            "mode.rec": "錄製",
            "topbar.export": "匯出",
            "facet.effects": "合成",
            "facet.background": "背景",
            "facet.layout": "版面",
            "facet.audio": "音訊",
            "facet.cursor": "游標",
            "facet.transcript": "逐字稿",
        ],
    ]
}
