import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Transcript & Captions Inspector pane backed by Rust `os_app_transcript_*`
/// (`15_inspector_transcript.png` & `16_inspector_captions.png`).
public struct TranscriptEditorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore

    @Binding var showCaptionsSubpane: Bool
    @State private var customizeCaptionsExpanded: Bool = true
    @State private var targetLanguageCode: String = "fr"
    @State private var didInitTargetLanguage: Bool = false
    @State private var isTranslatingCaptions: Bool = false
    @State private var translationTask: Task<Void, Never>?
    @State private var translationError: String?
    @State private var translationNeedsSettings: Bool = false
    @State private var captionStatusNotice: String?
    private var openSettings: () -> Void
    private var openVoiceSettings: (() -> Void)?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        showCaptionsSubpane: Binding<Bool> = .constant(false),
        openSettings: @escaping () -> Void = {},
        openVoiceSettings: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._showCaptionsSubpane = showCaptionsSubpane
        self.openSettings = openSettings
        self.openVoiceSettings = openVoiceSettings
    }

    private var hasV9Transcripts: Bool {
        !controller.document.transcripts.isEmpty || controller.document.transcript != nil
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 12) {
            if showCaptionsSubpane {
                captionsSubpane(palette: p)
            } else {
                TranscriptWritingView(
                    controller: controller, narration: controller.narration, i18n: i18n,
                    services: services, openSettings: openSettings, openVoiceSettings: openVoiceSettings
                )
            }
        }
    }

    private var fr: Bool { i18n.currentLocale.hasPrefix("fr") }

    @MainActor
    private func captionsSubpane(palette p: ResolvedThemePalette) -> some View {
        let hasTranscript = hasV9Transcripts
        let cap = controller.captionSettings

        return VStack(alignment: .leading, spacing: 14) {
            captionsHeaderAndStyleSection(cap: cap, hasTranscript: hasTranscript, palette: p)
            Rectangle().fill(p.borderSoft).frame(height: 1)
            captionsPositionSection(cap: cap, palette: p)
            Rectangle().fill(p.borderSoft).frame(height: 1)
            captionsCustomizeSection(cap: cap, palette: p)
            Rectangle().fill(p.borderSoft).frame(height: 1)
            captionsTranslationSection(cap: cap, hasTranscript: hasTranscript, palette: p)
            Rectangle().fill(p.borderSoft).frame(height: 1)
            captionsExportSection(hasTranscript: hasTranscript, palette: p)
        }
        .onAppear {
            initializeTargetLanguageIfNeeded()
        }
        .onDisappear {
            translationTask?.cancel()
            translationTask = nil
        }
    }

    @MainActor
    private func captionsHeaderAndStyleSection(
        cap: CaptionSettingsModel,
        hasTranscript: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let activeStyleId = cap.activeStyleId
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(i18n.string("settings.captions.show", fallback: fr ? "Afficher les sous-titres" : "Show captions"))
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { cap.enabled },
                    set: { enabled in
                        controller.updateCaptionSettings { $0.enabled = enabled }
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor(enabled: hasTranscript)
                .disabled(!hasTranscript)
                .help(osNative: fr ? "Afficher ou masquer les sous-titres" : "Show or hide captions")
            }

            if !hasTranscript {
                Text(fr ? "Transcrivez la vidéo pour afficher les sous-titres." : "Transcribe this video to turn on captions.")
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .lineSpacing(2)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [4]))
                    )
            } else if cap.enabled {
                let cueCount = controller.previewPlan?.cues.count ?? controller.captionExportCues().count
                Text(fr ? "\(cueCount) lignes de sous-titres synchronisées avec la transcription." : "\(cueCount) caption lines derived live from transcript.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
            }

            VStack(alignment: .leading, spacing: 8) {
                Text(i18n.string("settings.captions.style", fallback: "Style"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) {
                    ForEach([
                        ("classic", fr ? "Classique" : "Classic"),
                        ("bold", fr ? "Gras" : "Bold"),
                        ("minimal", "Minimal"),
                        ("light", fr ? "Clair" : "Light"),
                    ], id: \.0) { styleId, styleLabel in
                        let active = activeStyleId == styleId
                        Button {
                            controller.updateCaptionSettings { settings in
                                settings.applyNamedStyle(styleId)
                                if hasTranscript {
                                    settings.enabled = true
                                }
                            }
                        } label: {
                            Text(styleLabel)
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 34)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8)
                                        .stroke(active ? p.brand : p.border, lineWidth: 1)
                                        .allowsHitTesting(false)
                                )
                                .contentShape(Rectangle())
                        }
                        .accessibilityAddTraits(active ? .isSelected : [])
                        .buttonStyle(.osPlain)
                        .help(osNative: styleLabel)
                    }
                }
            }
        }
    }

    @MainActor
    private func captionsPositionSection(
        cap: CaptionSettingsModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(fr ? "Position" : "Position")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 3), spacing: 5) {
                ForEach(CaptionTranslationCatalog.anchors) { item in
                    let active = cap.anchorV.lowercased() == item.anchorV
                        && cap.anchorH.lowercased() == item.anchorH
                    Button {
                        controller.updateCaptionSettings { settings in
                            settings.anchorV = item.anchorV
                            settings.anchorH = item.anchorH
                        }
                    } label: {
                        Text(item.label(french: fr))
                            .font(.system(size: 11, weight: .medium))
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: item.label(french: fr))
                }
            }

            captionSliderRow(
                cap.anchorV.lowercased() == "top"
                    ? (fr ? "Marge supérieure" : "Vertical inset (top)")
                    : (fr ? "Marge inférieure" : "Vertical inset (bottom)"),
                value: Binding(
                    get: { cap.insetY },
                    set: { val in
                        let snapped = (val * 2.0).rounded() / 2.0
                        controller.updateCaptionSettingsLive { $0.insetY = snapped }
                    }
                ),
                range: 0.0...50.0,
                valueLabel: String(format: "%.1f%%", cap.insetY),
                resetAction: { controller.updateCaptionSettings { $0.insetY = 1.5 } },
                palette: p
            )

            captionSliderRow(
                fr ? "Marge horizontale" : "Horizontal inset",
                value: Binding(
                    get: { cap.insetX },
                    set: { val in
                        let snapped = (val * 2.0).rounded() / 2.0
                        controller.updateCaptionSettingsLive { $0.insetX = snapped }
                    }
                ),
                range: 0.0...25.0,
                valueLabel: String(format: "%.1f%%", cap.insetX),
                resetAction: { controller.updateCaptionSettings { $0.insetX = 10.0 } },
                palette: p
            )
        }
    }

    @MainActor
    private func captionsCustomizeSection(
        cap: CaptionSettingsModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        let isBold = cap.fontWeight.lowercased() == "bold"
        return VStack(alignment: .leading, spacing: 10) {
            Button {
                customizeCaptionsExpanded.toggle()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: customizeCaptionsExpanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                    Text(i18n.string("settings.captions.customize", fallback: fr ? "Personnaliser" : "Customize"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text(cap.fontFamily)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .help(osNative: fr ? "Afficher ou masquer les options de style" : "Show or hide style options")

            if customizeCaptionsExpanded {
                VStack(alignment: .leading, spacing: 6) {
                    Text(fr ? "Police" : "Font family")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 5), GridItem(.flexible(), spacing: 5)], spacing: 5) {
                        ForEach(CaptionTranslationCatalog.fontFamilies, id: \.self) { fontName in
                            let active = cap.fontFamily.caseInsensitiveCompare(fontName) == .orderedSame
                            Button {
                                controller.updateCaptionSettings { $0.fontFamily = fontName }
                            } label: {
                                Text(fontName)
                                    .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                captionSliderRow(
                    i18n.string("inspector.fontSize", fallback: fr ? "Taille de police" : "Font size"),
                    value: Binding(
                        get: { cap.fontSize },
                        set: { val in
                            controller.updateCaptionSettingsLive { $0.fontSize = val.rounded() }
                        }
                    ),
                    range: 16.0...140.0,
                    valueLabel: "\(Int(cap.fontSize.rounded()))px",
                    resetAction: { controller.updateCaptionSettings { $0.fontSize = 48.0 } },
                    palette: p
                )

                HStack {
                    Text(i18n.string("settings.captions.bold", fallback: fr ? "Texte en gras" : "Bold text"))
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { isBold },
                        set: { bold in
                            controller.updateCaptionSettings { $0.fontWeight = bold ? "bold" : "normal" }
                        }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(p.brand)
                    .osInteractiveCursor()
                }

                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(i18n.string("inspector.textColor", fallback: fr ? "Couleur du texte" : "Text color"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Text(cap.color.uppercased())
                            .font(.system(size: 10.5, design: .monospaced))
                            .foregroundStyle(p.muted)
                    }
                    HStack(spacing: 6) {
                        ForEach(CaptionTranslationCatalog.textColorSwatches, id: \.self) { hex in
                            let active = cap.color.caseInsensitiveCompare(hex) == .orderedSame
                            Button {
                                controller.updateCaptionSettings { $0.color = hex }
                            } label: {
                                Circle()
                                    .fill(Color(hex: hex))
                                    .frame(width: 22, height: 22)
                                    .overlay(
                                        Circle().stroke(active ? p.brand : p.borderHi, lineWidth: active ? 2 : 1)
                                    )
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: hex)
                        }
                        Spacer()
                    }
                }

                captionsPlateControls(cap: cap, palette: p)

                captionSliderRow(
                    i18n.string("settings.captions.minWords", fallback: fr ? "Mots min. par ligne" : "Min words"),
                    value: Binding(
                        get: { Double(cap.minWordsPerLine) },
                        set: { val in
                            let n = min(12, max(1, Int(val.rounded())))
                            controller.updateCaptionSettingsLive { settings in
                                settings.minWordsPerLine = n
                                if settings.maxWordsPerLine < n {
                                    settings.maxWordsPerLine = n
                                }
                            }
                        }
                    ),
                    range: 1.0...12.0,
                    valueLabel: "\(cap.minWordsPerLine)",
                    resetAction: { controller.updateCaptionSettings { $0.minWordsPerLine = 2 } },
                    palette: p
                )

                captionSliderRow(
                    i18n.string("settings.captions.maxWords", fallback: fr ? "Mots max. par ligne" : "Max words"),
                    value: Binding(
                        get: { Double(cap.maxWordsPerLine) },
                        set: { val in
                            let n = min(12, max(1, Int(val.rounded())))
                            controller.updateCaptionSettingsLive { settings in
                                settings.maxWordsPerLine = n
                                if settings.minWordsPerLine > n {
                                    settings.minWordsPerLine = n
                                }
                            }
                        }
                    ),
                    range: 1.0...12.0,
                    valueLabel: "\(cap.maxWordsPerLine)",
                    resetAction: { controller.updateCaptionSettings { $0.maxWordsPerLine = 7 } },
                    palette: p
                )
            }
        }
    }

    @MainActor
    private func captionsPlateControls(
        cap: CaptionSettingsModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(i18n.string("inspector.backgroundPlate", fallback: fr ? "Fond" : "Background plate"))
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { cap.backgroundEnabled },
                    set: { enabled in
                        controller.updateCaptionSettings { $0.backgroundEnabled = enabled }
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            if cap.backgroundEnabled {
                HStack(spacing: 6) {
                    Text(fr ? "Couleur du fond" : "Plate color")
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                    Spacer()
                    ForEach(CaptionTranslationCatalog.plateColorSwatches, id: \.self) { hex in
                        let active = cap.backgroundColor.caseInsensitiveCompare(hex) == .orderedSame
                        Button {
                            controller.updateCaptionSettings { settings in
                                settings.backgroundEnabled = true
                                settings.backgroundColor = hex
                                if hex.caseInsensitiveCompare("#ffffff") == .orderedSame
                                    && settings.color.caseInsensitiveCompare("#ffffff") == .orderedSame {
                                    settings.color = "#111111"
                                } else if hex.caseInsensitiveCompare("#000000") == .orderedSame
                                    && settings.color.caseInsensitiveCompare("#111111") == .orderedSame {
                                    settings.color = "#ffffff"
                                }
                            }
                        } label: {
                            Circle()
                                .fill(Color(hex: hex))
                                .frame(width: 20, height: 20)
                                .overlay(
                                    Circle().stroke(active ? p.brand : p.borderHi, lineWidth: active ? 2 : 1)
                                )
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: hex)
                    }
                }

                captionSliderRow(
                    i18n.string("settings.captions.backgroundOpacity", fallback: fr ? "Opacité du fond" : "Plate opacity"),
                    value: Binding(
                        get: { cap.backgroundOpacity },
                        set: { val in
                            let snapped = (val * 20.0).rounded() / 20.0
                            controller.updateCaptionSettingsLive { $0.backgroundOpacity = snapped }
                        }
                    ),
                    range: 0.40...0.90,
                    valueLabel: "\(Int((cap.backgroundOpacity * 100.0).rounded()))%",
                    resetAction: { controller.updateCaptionSettings { $0.backgroundOpacity = 0.55 } },
                    palette: p
                )
            }
        }
    }

    @MainActor
    private func captionsTranslationSection(
        cap: CaptionSettingsModel,
        hasTranscript: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let translations = controller.captionTranslations()
        let savedTranslationCodes = translations.keys.sorted()
        let activeLangLabel: String = {
            if let code = cap.language {
                return translations[code]?.label ?? CaptionTranslationCatalog.label(forCode: code)
            }
            return "Original"
        }()

        return VStack(alignment: .leading, spacing: 8) {
            Text(fr ? "Langue et traduction" : "Language & Translation")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            HStack(spacing: 6) {
                Menu {
                    ForEach(CaptionTranslationCatalog.languages) { option in
                        Button {
                            targetLanguageCode = option.code
                            translationError = nil
                        } label: {
                            HStack {
                                Text(option.label)
                                if option.code == targetLanguageCode {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        Text(CaptionTranslationCatalog.label(forCode: targetLanguageCode))
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(p.fg)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        LucideIconView("chevron-down", size: 12, strokeWidth: 2.0, fallback: "chevron.down")
                            .foregroundStyle(p.muted)
                    }
                    .padding(.horizontal, 9)
                    .frame(height: 32)
                    .frame(maxWidth: .infinity)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .menuStyle(.borderlessButton)
                .osInteractiveCursor(enabled: !isTranslatingCaptions)
                .disabled(isTranslatingCaptions)

                Button {
                    startCaptionTranslation()
                } label: {
                    HStack(spacing: 5) {
                        if isTranslatingCaptions {
                            ProgressView()
                                .controlSize(.mini)
                            Text(fr ? "Traduction…" : "Translating…")
                                .font(.system(size: 11.5, weight: .semibold))
                        } else {
                            LucideIconView("languages", size: 13, strokeWidth: 1.9, fallback: "globe")
                            Text(fr ? "Traduire" : "Translate")
                                .font(.system(size: 12, weight: .semibold))
                        }
                    }
                    .foregroundStyle(hasTranscript && !isTranslatingCaptions ? p.accentOn : p.muted)
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .background(
                        hasTranscript && !isTranslatingCaptions ? p.brand : p.surface2,
                        in: RoundedRectangle(cornerRadius: 8)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 8)
                            .stroke(hasTranscript && !isTranslatingCaptions ? p.brand : p.border, lineWidth: 1)
                    )
                }
                .buttonStyle(.osPlain)
                .disabled(!hasTranscript || isTranslatingCaptions)
                .help(osNative: fr ? "Traduire les sous-titres vers la langue sélectionnée" : "Translate captions into the selected language")
            }

            if !savedTranslationCodes.isEmpty || cap.language != nil {
                HStack(spacing: 6) {
                    Text(fr ? "Affichée :" : "Showing:")
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                    Menu {
                        Button {
                            controller.revertCaptionTranslation()
                            captionStatusNotice = fr ? "Sous-titres revenus à l’original." : "Reverted captions to original transcript."
                        } label: {
                            HStack {
                                Text(fr ? "Original (transcription)" : "Original (transcript)")
                                if cap.language == nil {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                        if !savedTranslationCodes.isEmpty {
                            Divider()
                            ForEach(savedTranslationCodes, id: \.self) { code in
                                let lbl = translations[code]?.label ?? CaptionTranslationCatalog.label(forCode: code)
                                Button {
                                    controller.updateCaptionSettings { settings in
                                        settings.language = code
                                        settings.enabled = true
                                    }
                                } label: {
                                    HStack {
                                        Text(lbl)
                                        if cap.language == code {
                                            Image(systemName: "checkmark")
                                        }
                                    }
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Text(activeLangLabel)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(cap.language == nil ? p.fg2 : p.brand)
                                .lineLimit(1)
                            LucideIconView("chevron-down", size: 11, strokeWidth: 2.0, fallback: "chevron.down")
                                .foregroundStyle(p.muted)
                        }
                        .padding(.horizontal, 8)
                        .frame(height: 26)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                    }
                    .menuStyle(.borderlessButton)
                    .osInteractiveCursor()

                    Spacer()

                    if let activeCode = cap.language {
                        Button {
                            controller.deleteCaptionTranslation(language: activeCode)
                            captionStatusNotice = fr ? "Traduction supprimée." : "Deleted translation."
                        } label: {
                            LucideIconView("trash-2", size: 12, strokeWidth: 2.0, fallback: "trash")
                                .foregroundStyle(p.danger)
                                .frame(width: 26, height: 26)
                                .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: 7))
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: fr ? "Supprimer cette traduction" : "Delete this translation")
                    }
                }

                if cap.language != nil {
                    Button {
                        controller.revertCaptionTranslation()
                        translationError = nil
                        captionStatusNotice = fr ? "Sous-titres revenus à l’original." : "Reverted captions to original transcript."
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                            Text(fr ? "Revenir à l’original" : "Revert to Original")
                                .font(.system(size: 11.5, weight: .medium))
                        }
                        .foregroundStyle(p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: fr ? "Revenir aux sous-titres originaux" : "Revert to original captions")
                }
            }

            if let err = translationError {
                VStack(alignment: .leading, spacing: 6) {
                    Text(err)
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                    if translationNeedsSettings {
                        Button {
                            openSettings()
                        } label: {
                            Text(i18n.string("menu.aiSettings", fallback: fr ? "Ouvrir les réglages IA" : "Open AI Settings"))
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(p.brand)
                        }
                        .buttonStyle(.osPlain)
                    }
                }
                .padding(9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.danger.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.35), lineWidth: 1))
            } else if let notice = captionStatusNotice {
                Text(notice)
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.brand)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Text(fr ? "Les traductions conservent le texte original et ses repères temporels." : "Translations preserve the original words and timings.")
                .font(.system(size: 11))
                .foregroundStyle(p.muted)
                .lineSpacing(2)
        }
    }

    @MainActor
    private func captionsExportSection(
        hasTranscript: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(fr ? "Exporter les sous-titres" : "Export subtitles")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            HStack(spacing: 6) {
                Button {
                    exportSubtitles(format: .srt)
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("download", size: 12, strokeWidth: 2.0, fallback: "arrow.down.doc")
                        Text(fr ? "Exporter SRT" : "Export SRT")
                            .font(.system(size: 11.5, weight: .medium))
                    }
                    .foregroundStyle(hasTranscript ? p.fg : p.muted)
                    .frame(maxWidth: .infinity, minHeight: 32)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(!hasTranscript)
                .help(osNative: fr ? "Exporter les sous-titres au format SRT" : "Export subtitles as SRT")

                Button {
                    exportSubtitles(format: .vtt)
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("download", size: 12, strokeWidth: 2.0, fallback: "arrow.down.doc")
                        Text(fr ? "Exporter WebVTT" : "Export WebVTT")
                            .font(.system(size: 11.5, weight: .medium))
                    }
                    .foregroundStyle(hasTranscript ? p.fg : p.muted)
                    .frame(maxWidth: .infinity, minHeight: 32)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(!hasTranscript)
                .help(osNative: fr ? "Exporter les sous-titres au format WebVTT" : "Export subtitles as WebVTT")
            }
        }
    }

    @MainActor
    private func captionSliderRow(
        _ label: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        valueLabel: String,
        resetAction: @escaping () -> Void,
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(label)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Text(valueLabel)
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.muted)
                Button(action: resetAction) {
                    LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                        .foregroundStyle(p.muted)
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.osPlain)
                .help(osNative: "Reset \(label.lowercased())")
            }
            V4SliderView(value: value, range: range, palette: p) { editing in
                if editing {
                    controller.beginCompositionDragUndo()
                } else {
                    controller.commitCompositionDragUndo()
                }
            }
        }
    }

    @MainActor
    private func initializeTargetLanguageIfNeeded() {
        guard !didInitTargetLanguage else { return }
        didInitTargetLanguage = true
        if let activeLang = controller.captionSettings.language, !activeLang.isEmpty {
            targetLanguageCode = activeLang
            return
        }
        let sourceLang = (controller.document.transcripts.first?.language
            ?? controller.document.transcript?.language
            ?? "en").lowercased()
        if sourceLang.hasPrefix("fr") {
            targetLanguageCode = "en"
        } else {
            targetLanguageCode = "fr"
        }
    }

    @MainActor
    private func startCaptionTranslation() {
        guard !isTranslatingCaptions else { return }
        translationTask?.cancel()
        translationError = nil
        translationNeedsSettings = false
        captionStatusNotice = nil

        let code = targetLanguageCode
        let label = CaptionTranslationCatalog.label(forCode: code)
        let collection = CaptionLLMTranslationService.collectUntranslatedSegments(
            document: controller.document,
            existingTranslations: controller.captionTranslations(),
            targetLanguageCode: code
        )

        if collection.batches.isEmpty {
            if collection.alreadyTranslatedCount > 0 {
                controller.updateCaptionSettings { settings in
                    settings.language = code
                    settings.enabled = true
                }
                captionStatusNotice = fr
                    ? "Traduction \(label) activée (\(collection.alreadyTranslatedCount) segments)."
                    : "Activated existing \(label) translation (\(collection.alreadyTranslatedCount) segments)."
            } else {
                translationError = fr
                    ? "Aucun segment transcrit à traduire."
                    : "No transcript segments available to translate."
            }
            return
        }

        let llmConfig = services.settings.llmConfig
        let providers = (try? OpenScreenEngine.aiProviders()) ?? []
        let secretStore = services.secretStore

        isTranslatingCaptions = true
        translationTask = Task { @MainActor in
            defer {
                isTranslatingCaptions = false
                translationTask = nil
            }
            do {
                let translatedByAsset = try await CaptionLLMTranslationService.translateBatches(
                    batches: collection.batches,
                    targetLanguageLabel: label,
                    llmConfig: llmConfig,
                    providers: providers,
                    secretStore: secretStore
                )
                guard !Task.isCancelled else { return }
                let count = translatedByAsset.values.reduce(0) { $0 + $1.count }
                controller.saveCaptionTranslation(
                    language: code,
                    label: label,
                    byAsset: translatedByAsset,
                    model: llmConfig.model.isEmpty ? nil : llmConfig.model
                )
                captionStatusNotice = fr
                    ? "\(count) segments traduits en \(label)."
                    : "Translated \(count) segments into \(label)."
            } catch is CancellationError {
                return
            } catch let err as CaptionTranslationError {
                translationError = err.localizedDescription
                switch err {
                case .missingApiKey, .missingEndpoint, .unknownProvider:
                    translationNeedsSettings = true
                case .noTranscriptSegments, .httpError, .invalidResponse:
                    translationNeedsSettings = false
                }
            } catch {
                translationError = error.localizedDescription
                translationNeedsSettings = false
            }
        }
    }

    @MainActor
    private func exportSubtitles(format: CaptionFileExportService.SubtitleFormat) {
        translationError = nil
        translationNeedsSettings = false
        let cues = controller.captionExportCues()
        let result = CaptionFileExportService.exportWithSavePanel(
            cues: cues,
            projectTitle: controller.document.project.title,
            languageCode: controller.captionSettings.language,
            format: format
        )
        switch result {
        case let .success(url):
            if let url {
                captionStatusNotice = fr
                    ? "Sous-titres exportés : \(url.lastPathComponent)"
                    : "Exported \(url.lastPathComponent)"
            }
        case let .failure(error):
            translationError = error.localizedDescription
        }
    }
}
