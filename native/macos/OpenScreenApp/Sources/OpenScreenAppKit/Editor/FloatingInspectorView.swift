import AppKit
import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

/// Floating Inspector Card (`316px`, `maxHeight: 409`) + `52px` Right Facet Rail matching v2.5.0
/// (`09_inspector_composition_top.png` .. `17_selection_zoom.png`) + Wave 3 parity upgrades.
public struct FloatingInspectorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var panelWidth: CGFloat?
    public var maxAvailableHeight: CGFloat?
    public var scrollToBottom: Bool
    @Binding var showCaptionsSubpane: Bool
    public var onEditClip: (String) -> Void
    public var onOpenAiSettings: () -> Void
    public var onOpenVoiceSettings: (() -> Void)?

    @State private var showClipPickerMenu = false
    @State private var showFacetHelpPopover = false
    @State private var showCustomGradientPopover = false
    @State private var webcamCropThumb: NSImage?
    @State private var camBgCustomTab: BackgroundKind = .solid
    @State private var webcamCropPanStart: WebcamCropRect?
    @State private var webcamCropHandleStart: WebcamCropRect?
    @State private var webcamCropPinchStart: WebcamCropRect?
    @State private var lutImportError: String?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        panelWidth: CGFloat? = nil,
        maxAvailableHeight: CGFloat? = nil,
        scrollToBottom: Bool = false,
        showCaptionsSubpane: Binding<Bool> = .constant(false),
        onEditClip: @escaping (String) -> Void = { _ in },
        onOpenAiSettings: @escaping () -> Void = {},
        onOpenVoiceSettings: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.panelWidth = panelWidth
        self.maxAvailableHeight = maxAvailableHeight
        self.scrollToBottom = scrollToBottom
        self._showCaptionsSubpane = showCaptionsSubpane
        self.onEditClip = onEditClip
        self.onOpenAiSettings = onOpenAiSettings
        self.onOpenVoiceSettings = onOpenVoiceSettings
    }

    public static func formattedSelectionReadout(startSec: Double, endSec: Double) -> String {
        let s = max(0.0, startSec)
        let e = max(s, endSec)
        return String(format: "%.2fs – %.2fs · %.2fs", s, e, max(0.0, e - s))
    }

    private let annotationColorSwatches: [String] = [
        "#ffffff", "#0a0d12", "#10b981", "#3b82f6",
        "#f59e0b", "#ef4444", "#a855f7",
    ]

    private struct WebcamAnchorSpec: Identifiable {
        let id: String
        let fx: CGFloat
        let fy: CGFloat
        let tooltipKey: String
        let tooltipFallback: String
    }

    // Exact v2.5 8-position grid with an empty center cell (`RightPanes.tsx` `WEBCAM_ANCHOR_GRID`).
    private static let webcamAnchorGrid: [WebcamAnchorSpec?] = [
        WebcamAnchorSpec(id: "TopLeft", fx: 0.0, fy: 0.0, tooltipKey: "settings.layout.anchors.topLeft", tooltipFallback: "Top left"),
        WebcamAnchorSpec(id: "TopCenter", fx: 0.5, fy: 0.0, tooltipKey: "settings.layout.anchors.top", tooltipFallback: "Top"),
        WebcamAnchorSpec(id: "TopRight", fx: 1.0, fy: 0.0, tooltipKey: "settings.layout.anchors.topRight", tooltipFallback: "Top right"),
        WebcamAnchorSpec(id: "MiddleLeft", fx: 0.0, fy: 0.5, tooltipKey: "settings.layout.anchors.left", tooltipFallback: "Left"),
        nil,
        WebcamAnchorSpec(id: "MiddleRight", fx: 1.0, fy: 0.5, tooltipKey: "settings.layout.anchors.right", tooltipFallback: "Right"),
        WebcamAnchorSpec(id: "BottomLeft", fx: 0.0, fy: 1.0, tooltipKey: "settings.layout.anchors.bottomLeft", tooltipFallback: "Bottom left"),
        WebcamAnchorSpec(id: "BottomCenter", fx: 0.5, fy: 1.0, tooltipKey: "settings.layout.anchors.bottom", tooltipFallback: "Bottom"),
        WebcamAnchorSpec(id: "BottomRight", fx: 1.0, fy: 1.0, tooltipKey: "settings.layout.anchors.bottomRight", tooltipFallback: "Bottom right"),
    ]

    // Exact `WALLPAPER_ORDER` from `openscreen-app::catalogs::WALLPAPER_ORDER` via `os_app_ui_catalogs_json`.
    private static let canonicalWallpaperNames: [String] = {
        let fallback: [UInt8] = [11, 1, 3, 4, 5, 6, 7, 8, 9, 10, 2, 12, 13, 14, 15, 16, 17, 18]
        let order = (try? OpenScreenAppServices.uiCatalogs().wallpaperOrder) ?? fallback
        let resolved = order.count == 18 ? order : fallback
        return resolved.map { "wallpaper\($0).jpg" }
    }()

    private var wallpaperNames: [String] {
        Self.canonicalWallpaperNames
    }

    private var showingNarration: Bool {
        guard controller.selectedFacet == .transcript && !showCaptionsSubpane else { return false }
        switch controller.selection {
        case nil, .clip: return true
        default: return false
        }
    }

    /// The selected item that replaces the tab.
    private var paneSelection: TimelineSelection? {
        controller.clipSoundPanel == nil ? controller.selection : nil
    }

    private var isCompactAutoHeightPane: Bool {
        if controller.selection != nil { return false }
        if controller.selectedFacet == .audio && controller.document.audioTracks.isEmpty {
            return true
        }
        if controller.selectedFacet == .transcript && !showCaptionsSubpane && controller.document.transcripts.isEmpty {
            return true
        }
        return false
    }

    public var body: some View {
        let p = services.palette
        let cardHeightBudget = maxAvailableHeight.map { max(160, $0 - 31) }
        let compactRail = (cardHeightBudget ?? 409) < 276
        let railSnapshot = FloatingFacetRailSnapshot(
            inspectorOpen: controller.inspectorOpen,
            hasSelection: paneSelection != nil,
            selectedFacet: controller.selectedFacet,
            showCursorFacet: controller.hasRecordedCursor || controller.composition.editableCursorEnabled || controller.hasRecordedKeystrokes,
            clips: controller.document.timeline.clips,
            showClipPickerMenu: showClipPickerMenu,
            compactRail: compactRail,
            palette: p,
            locale: i18n.currentLocale
        )
        let cardKey = InspectorGlassCardKey(
            selection: controller.selection,
            livePillPreview: controller.livePillPreview,
            selectedFacet: controller.selectedFacet,
            showCaptionsSubpane: showCaptionsSubpane,
            composition: controller.composition,
            outputGain: controller.outputGain,
            muteRecording: controller.muteRecording,
            hasRecordedCursor: controller.hasRecordedCursor,
            hasRecordedClicks: controller.hasRecordedClicks,
            recordedCursorTypes: controller.recordedCursorTypes,
            sourceAspectSummary: controller.sourceAspectSummary,
            recordingFillMode: controller.recordingFillMode,
            previewClipCamera: controller.previewClip?.camera,
            totalDurationSec: controller.totalDurationSec,
            timeline: controller.document.timeline,
            annotations: controller.document.annotations,
            zoomRanges: controller.document.zoomRanges,
            audioTracks: controller.document.audioTracks,
            layoutRegions: controller.document.layoutRegions,
            assets: controller.document.assets,
            legacyEditor: controller.document.legacyEditor,
            transcriptsEmpty: controller.document.transcripts.isEmpty,
            panelWidth: panelWidth,
            maxAvailableHeight: maxAvailableHeight,
            scrollToBottom: scrollToBottom,
            palette: p,
            locale: i18n.currentLocale,
            onnxSegmentationAvailable: services.onnxSegmentationAvailable,
            hasWebcamCropThumb: webcamCropThumb != nil,
            camBgCustomTab: camBgCustomTab,
            showFacetHelpPopover: showFacetHelpPopover
        )

        OpenScreenGlassContainer(spacing: 10) {
            HStack(alignment: .top, spacing: 10) {
                if controller.inspectorOpen {
                    if showingNarration {
                        // Transcript/Narration text editor stays 100% opaque solid for dense reading & live word sync.
                        inspectorCardInner(palette: p)
                            .background(p.surface1, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(p.border, lineWidth: 1))
                            .shadow(color: .black.opacity(p.isDark ? 0.35 : 0.08), radius: 14, y: 6)
                    } else {
                        EquatableInspectorGlassCard(
                            key: cardKey,
                            isDark: p.isDark,
                            solidFill: p.surface1,
                            solidBorder: p.border
                        ) {
                            inspectorCardInner(palette: p)
                        }
                        .equatable()
                    }
                }

                // Floating 52px Right Facet Rail (exact concentric geometry: r=16, pad=6, 40x40 buttons r=10)
                FloatingFacetRailView(
                    snapshot: railSnapshot,
                    i18n: i18n,
                    showClipPickerMenu: $showClipPickerMenu,
                    onSelectFacet: { facet in
                        let active = controller.inspectorOpen
                            && paneSelection == nil
                            && (controller.selectedFacet == facet || (facet == .effects && controller.selectedFacet == .background))
                        if active {
                            controller.inspectorOpen = false
                        } else {
                            if facet == .audio, case .clip? = controller.selection {} else { controller.selection = nil }
                            controller.selectedFacet = facet
                            if facet != .transcript { showCaptionsSubpane = false }
                            controller.inspectorOpen = true
                        }
                    },
                    onEditClip: onEditClip
                )
                .equatable()
            }
        }
        .padding(.top, 19)
        .padding(.trailing, 20)
        .padding(.bottom, 12)
        .osDefaultCursor()
        .onAppear { loadWebcamCropThumbIfNeeded() }
        .onChange(of: controller.selectedFacet) { _ in
            showFacetHelpPopover = false
        }
        .onChange(of: controller.selection) { _ in
            showFacetHelpPopover = false
        }
        .onChange(of: controller.previewClip?.camera) { _ in
            webcamCropThumb = nil
            loadWebcamCropThumbIfNeeded()
        }
    }

    @ViewBuilder
    private func inspectorCardInner(palette p: ResolvedThemePalette) -> some View {
        let cardHeightBudget = maxAvailableHeight.map { max(160, $0 - 31) }
        let resolvedMaxHeight: CGFloat? = {
            if showingNarration {
                return cardHeightBudget ?? .infinity
            }
            if isCompactAutoHeightPane {
                return cardHeightBudget
            }
            if let cardHeightBudget {
                return min(409, cardHeightBudget)
            }
            return 409
        }()
        return VStack(spacing: 0) {
            if let selection = paneSelection, !showingNarration {
                selectionHeader(selection, palette: p)
                Rectangle().fill(p.borderSoft).frame(height: 1)
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 14) {
                            Color.clear.frame(height: 1).id("selection_top_anchor")
                            selectionInspectorBody(selection, palette: p)
                        }
                        .padding(16)
                    }
                    .onChange(of: controller.selection) { _ in
                        proxy.scrollTo("selection_top_anchor", anchor: .top)
                    }
                }
            } else {
                facetHeader(palette: p)
                Rectangle().fill(p.borderSoft).frame(height: 1)
                if showingNarration {
                    facetBody(.transcript, palette: p).padding(.top, 6)
                } else if isCompactAutoHeightPane {
                    VStack(alignment: .leading, spacing: 14) {
                        facetBody(controller.selectedFacet, palette: p)
                    }
                    .padding(16)
                } else {
                    ScrollViewReader { proxy in
                        ScrollView {
                            VStack(alignment: .leading, spacing: 14) {
                                Color.clear.frame(height: 1).id("inspector_top_anchor")
                                facetBody(controller.selectedFacet, palette: p)
                                Color.clear.frame(height: 1).id("inspector_bottom_anchor")
                            }
                            .padding(.leading, 22)
                            .padding(.trailing, 34)
                            .padding(.top, 16)
                            .padding(.bottom, 16)
                        }
                        .onAppear {
                            if scrollToBottom {
                                DispatchQueue.main.async {
                                    proxy.scrollTo("inspector_bottom_anchor", anchor: .bottom)
                                }
                            }
                        }
                        .onChange(of: controller.selectedFacet) { _ in
                            proxy.scrollTo("inspector_top_anchor", anchor: .top)
                        }
                        .onChange(of: showCaptionsSubpane) { _ in
                            proxy.scrollTo("inspector_top_anchor", anchor: .top)
                        }
                    }
                }
            }
        }
        .frame(width: panelWidth ?? (showingNarration ? 434 : p.inspectorW), alignment: .top)
        .frame(maxHeight: resolvedMaxHeight, alignment: .top)
    }

    private func loadWebcamCropThumbIfNeeded() {
        guard webcamCropThumb == nil,
              let path = controller.previewClip?.camera,
              FileManager.default.fileExists(atPath: path) else { return }
        DispatchQueue.global(qos: .userInitiated).async {
            let asset = AVURLAsset(url: URL(fileURLWithPath: path))
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true
            gen.maximumSize = CGSize(width: 480, height: 270)
            if let cg = try? gen.copyCGImage(at: .zero, actualTime: nil) {
                let img = NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
                DispatchQueue.main.async {
                    if controller.previewClip?.camera == path { webcamCropThumb = img }
                }
            }
        }
    }

    private func facetHeader(palette p: ResolvedThemePalette) -> some View {
        let isCaptions = controller.selectedFacet == .transcript && showCaptionsSubpane
        let title: String = {
            if isCaptions { return i18n.string("facet.captions") }
            switch controller.selectedFacet {
            case .effects, .background: return i18n.string("facet.effects")
            case .layout: return i18n.string("facet.layout")
            case .audio: return i18n.string("facet.audio")
            case .cursor: return i18n.string("facet.cursor")
            case .transcript: return i18n.string("facet.transcript")
            }
        }()
        let iconName: String = {
            if isCaptions { return "captions" }
            switch controller.selectedFacet {
            case .effects, .background: return "sliders-horizontal"
            case .layout: return "camera"
            case .audio: return "audio-lines"
            case .cursor: return "mouse-pointer-click"
            case .transcript: return "file-text"
            }
        }()

        return HStack(spacing: 8) {
            LucideIconView(iconName, size: 15, strokeWidth: 2.0, fallback: "slider.horizontal.3")
                .foregroundStyle(p.muted)
            Text(title)
                .font(.system(size: 13.5, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)
            Spacer()

            if controller.selectedFacet == .transcript && !showCaptionsSubpane {
                Button {
                    showCaptionsSubpane = true
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("captions", size: 13, strokeWidth: 2.0, fallback: "captions.bubble")
                        Text(i18n.string("facet.captions"))
                            .font(.system(size: 12, weight: .medium))
                    }
                    .foregroundStyle(p.fg2)
                    .fixedSize()
                    .padding(.horizontal, 9)
                    .frame(height: 28)
                    .background(p.fg.opacity(0.07), in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
                .fixedSize()
                .help(osNative: i18n.string("facet.captions"))

                Button {
                    if let onOpenVoiceSettings {
                        onOpenVoiceSettings()
                    } else {
                        onOpenAiSettings()
                    }
                } label: {
                    LucideIconView("settings", size: 14, strokeWidth: 2.0, fallback: "gearshape")
                        .foregroundStyle(p.muted)
                        .frame(width: 26, height: 26)
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.pick(en: "AI Settings · Voice & Lip-Sync", fr: "Paramètres IA · Voix & Synchro labiale", fa: "تنظیمات هوش مصنوعی · صدا و همگام‌سازی لب"))
            }

            if isCaptions {
                Button {
                    showCaptionsSubpane = false
                } label: {
                    LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 26, height: 26)
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.string("inspector.backToTranscript"))
            } else {
                Button {
                    showFacetHelpPopover.toggle()
                } label: {
                    Image(systemName: "questionmark.circle")
                        .font(.system(size: 14))
                        .foregroundStyle(showFacetHelpPopover ? p.brand : p.muted)
                        .frame(width: 26, height: 26)
                        .background(showFacetHelpPopover ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.pick(en: "Panel help", fr: "Aide du panneau", fa: "راهنمای پنل"))
                .popover(isPresented: $showFacetHelpPopover, arrowEdge: .bottom) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(facetHelpTitle(for: controller.selectedFacet))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(facetHelpDescription(for: controller.selectedFacet))
                            .font(.system(size: 12))
                            .foregroundStyle(p.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(12)
                    .frame(width: 264, alignment: .leading)
                    .openScreenNativePopoverBackground(solidFill: p.surface1)
                    .osDefaultCursor()
                }
            }

            Button {
                controller.inspectorOpen = false
            } label: {
                LucideIconView("chevron-right", size: 15, strokeWidth: 2.0, fallback: "chevron.right")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("inspector.collapse"))
        }
        .padding(.horizontal, 16)
        .frame(height: 54)
    }

    func facetHelpTitle(for facet: InspectorFacet) -> String {
        switch facet {
        case .effects, .background: return i18n.string("facet.effects")
        case .layout: return i18n.string("facet.layout")
        case .audio: return i18n.string("facet.audio")
        case .cursor: return i18n.string("facet.cursor")
        case .transcript: return i18n.string("facet.transcript")
        }
    }

    func facetHelpDescription(for facet: InspectorFacet) -> String {
        let fr = i18n.currentLocale.hasPrefix("fr")
        switch facet {
        case .effects, .background:
            return fr
                ? "Personnalisez l’arrière-plan, le format, le style de cadre, l’ombre et le flou de mouvement."
                : "Customize wallpaper, aspect ratio, frame style, shadow, and motion blur."
        case .layout:
            return fr
                ? "Choisissez la disposition caméra, l’ancrage, l’arrondi, le cadrage et le flou d’arrière-plan."
                : "Choose camera layout, corner anchor, roundness, framing crop, and background blur."
        case .audio:
            return i18n.string(
                "settings.audio.mixHelp",
                fallback: fr
                    ? "Réglez les volumes du clip sélectionné et améliorez votre voix."
                    : "Adjust the volumes of the selected clip and enhance your voice."
            )
        case .cursor:
            return fr
                ? "Configurez la visibilité du curseur, son style, sa taille, le lissage, l’effet 3D et les clics."
                : "Configure cursor visibility, theme, size, smoothing, 3D tilt, and click effects."
        case .transcript:
            return fr
                ? "Modifiez le texte de la transcription, coupez les silences, ajoutez voix ou caméra et gérez les sous-titres."
                : "Edit transcript words, trim silences, insert voice or camera, and manage captions."
        }
    }

    private func selectionHeader(_ selection: TimelineSelection, palette p: ResolvedThemePalette) -> some View {
        let (icon, title): (String, String) = {
            switch selection {
            case .zoom: return ("zoom-in", i18n.string("inspector.zoom"))
            case .annotation: return ("message-square", i18n.string("inspector.annotation"))
            case .audioTrack: return ("music", i18n.string("inspector.audioTrack"))
            case .clip: return ("film", i18n.string("inspector.clip"))
            case .trim: return ("scissors", i18n.string("inspector.trim"))
            case .speed: return ("clock", i18n.pick(en: "Speed", fr: "Vitesse", fa: "سرعت"))
            case .layoutRegion: return ("camera", i18n.string("facet.layout"))
            }
        }()
        return HStack(spacing: 8) {
            LucideIconView(icon, size: 15, strokeWidth: 2.0, fallback: "plus.magnifyingglass")
                .foregroundStyle(p.muted)
            Text(title)
                .font(.system(size: 13.5, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)
            Spacer()
            Button {
                controller.selection = nil
            } label: {
                LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("inspector.collapse"))
        }
        .padding(.horizontal, 16)
        .frame(height: 54)
    }

    @ViewBuilder
    private func facetBody(_ facet: InspectorFacet, palette p: ResolvedThemePalette) -> some View {
        switch facet {
        case .effects, .background:
            compositionPane(palette: p)
        case .layout:
            cameraLayoutPane(palette: p)
        case .audio:
            audioPane(palette: p)
        case .cursor:
            cursorPane(palette: p)
        case .transcript:
            TranscriptEditorView(
                controller: controller,
                i18n: i18n,
                services: services,
                showCaptionsSubpane: $showCaptionsSubpane,
                openSettings: onOpenAiSettings,
                openVoiceSettings: onOpenVoiceSettings
            )
        }
    }

    // MARK: - Composition (`09_inspector_composition_top.png` & `10_inspector_composition_bottom.png`)

    private func compositionPane(palette p: ResolvedThemePalette) -> some View {
        let shadowLevels: [(tag: String, label: String)] = [
            ("None", i18n.string("inspector.levelNone")),
            ("Light", i18n.string("inspector.levelLight")),
            ("Medium", i18n.string("inspector.levelMedium")),
            ("Strong", i18n.string("inspector.levelStrong")),
        ]
        return VStack(alignment: .leading, spacing: 15) {
            Text(i18n.string("inspector.background"))
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            HStack(spacing: 2) {
                bgTabButton(i18n.string("inspector.bgImage"), kind: .image, palette: p)
                bgTabButton(i18n.string("inspector.bgGradient"), kind: .gradient, palette: p)
                bgTabButton(i18n.string("inspector.bgColor"), kind: .solid, palette: p)
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 11))

            if controller.composition.backgroundKind == .image {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    Button {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.png, .jpeg, .image]
                        panel.allowsMultipleSelection = false
                        if panel.runModal() == .OK, let url = panel.url {
                            controller.mutateComposition { comp in
                                comp.backgroundKind = .image
                                comp.wallpaperValue = url.path
                                comp.customBackgroundPath = url.path
                            }
                        }
                    } label: {
                        ZStack {
                            Color.clear
                                .aspectRatio(1, contentMode: .fit)
                            LucideIconView("image-plus", size: 13, strokeWidth: 1.9, fallback: "photo.badge.plus")
                                .foregroundStyle(p.muted)
                        }
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [3])))
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("inspector.chooseImage"))

                    ForEach(Array(wallpaperNames.enumerated()), id: \.offset) { idx, wp in
                        let val = "/wallpapers/\(wp)"
                        let active = controller.composition.wallpaperValue == val
                        Button {
                            controller.mutateComposition { comp in
                                comp.wallpaperValue = val
                                comp.backgroundGradientIndex = idx % 4
                            }
                        } label: {
                            Group {
                                if let nsImg = WallpaperAssetLoader.shared.image(for: val, thumbnail: true) {
                                    Image(nsImage: nsImg)
                                        .resizable()
                                        .scaledToFill()
                                } else {
                                    let stops = BackgroundPaletteCatalog.gradientStops(
                                        BackgroundPaletteCatalog.gradPresets[idx % BackgroundPaletteCatalog.gradPresets.count]
                                    )
                                    LinearGradient(
                                        colors: [Color(hex: stops.startHex), Color(hex: stops.endHex)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    )
                                }
                            }
                            .frame(minWidth: 0, maxWidth: .infinity)
                            .aspectRatio(1, contentMode: .fit)
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                            .overlay(
                                RoundedRectangle(cornerRadius: 6)
                                    .stroke(active ? p.brand : Color.white.opacity(0.06), lineWidth: active ? 2 : 0.5)
                            )
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            } else if controller.composition.backgroundKind == .gradient {
                let presets = BackgroundPaletteCatalog.gradPresets
                let currentGradCss = controller.composition.wallpaperValue
                let seedHex = (try? OpenScreenEngine.gradientSeedColor(css: currentGradCss))
                    ?? BackgroundPaletteCatalog.gradientSeedColor(currentGradCss)
                VStack(alignment: .leading, spacing: 8) {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                        ForEach(Array(presets.enumerated()), id: \.offset) { idx, css in
                            let stops = BackgroundPaletteCatalog.gradientStops(css)
                            let active = controller.composition.wallpaperValue.caseInsensitiveCompare(css) == .orderedSame
                                || (!controller.composition.wallpaperValue.contains("gradient") && controller.composition.backgroundGradientIndex == idx)
                            Button {
                                controller.mutateComposition { comp in
                                    comp.backgroundGradientIndex = idx
                                    comp.wallpaperValue = css
                                }
                            } label: {
                                RoundedRectangle(cornerRadius: 8)
                                    .fill(LinearGradient(
                                        colors: [Color(hex: stops.startHex), Color(hex: stops.endHex)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    ))
                                    .frame(height: 28)
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: "\(stops.startHex) → \(stops.endHex)")
                        }
                    }

                    // Dedicated 2-stop + angle custom gradient creator popover (matching Windows & Linux)
                    let parsedGrad = Self.parseGradientSpec(currentGradCss)
                    let displayStart = parsedGrad?.startHex ?? seedHex
                    let displayEnd = parsedGrad?.endHex ?? BackgroundPaletteCatalog.gradientStops(currentGradCss).endHex
                    let displayAngle = parsedGrad?.angleDeg ?? 135.0
                    Button {
                        showCustomGradientPopover.toggle()
                    } label: {
                        HStack(spacing: 8) {
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                .fill(Self.linearGradient(startHex: displayStart, endHex: displayEnd, angleDeg: displayAngle))
                                .frame(width: 28, height: 18)
                                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(p.border, lineWidth: 1))
                            Text(i18n.string("inspector.customGradient", fallback: i18n.currentLocale.hasPrefix("fr") ? "Dégradé sur mesure" : "Custom gradient"))
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(p.fg2)
                            Spacer()
                            Text("\(Int(displayAngle.rounded()))°")
                                .font(.system(size: 10.5, design: .monospaced))
                                .foregroundStyle(p.muted)
                            Image(systemName: "chevron.right")
                                .font(.system(size: 9.5, weight: .semibold))
                                .foregroundStyle(p.muted)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(showCustomGradientPopover ? p.brand : p.border, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .osInteractiveCursor()
                    .popover(isPresented: $showCustomGradientPopover, arrowEdge: .leading) {
                        CustomGradientPopoverView(
                            startHex: displayStart,
                            endHex: displayEnd,
                            angleDeg: displayAngle,
                            i18n: i18n,
                            p: p,
                            onChange: { newStart, newEnd, newAngle in
                                let css = "linear-gradient(\(Int(newAngle.rounded()))deg, \(newStart) 0%, \(newEnd) 100%)"
                                controller.mutateComposition { comp in
                                    comp.backgroundKind = .gradient
                                    comp.wallpaperValue = css
                                }
                            }
                        )
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                        ForEach(BackgroundPaletteCatalog.colorPalette, id: \.self) { hex in
                            let active = controller.composition.backgroundColorHex.lowercased() == hex.lowercased()
                            Button {
                                controller.mutateComposition { comp in
                                    comp.backgroundColorHex = hex
                                    comp.wallpaperValue = hex
                                }
                            } label: {
                                RoundedRectangle(cornerRadius: 6)
                                    .fill(Color(hex: hex))
                                    .aspectRatio(1, contentMode: .fit)
                                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }

                    // Custom solid color picker
                    HStack(spacing: 8) {
                        Text(i18n.string("inspector.customColor", fallback: i18n.currentLocale.hasPrefix("fr") ? "Couleur personnalisée" : "Custom color"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Text(controller.composition.backgroundColorHex.uppercased())
                            .font(.system(size: 10.5, design: .monospaced))
                            .foregroundStyle(p.muted)
                        ColorPicker(
                            "",
                            selection: Binding(
                                get: { BackgroundPaletteCatalog.swiftUIColor(hex: controller.composition.backgroundColorHex) },
                                set: { newColor in
                                    let nsColor = NSColor(newColor)
                                    let hex = BackgroundPaletteCatalog.hexString(from: nsColor)
                                    controller.mutateComposition { comp in
                                        comp.backgroundKind = .solid
                                        comp.backgroundColorHex = hex
                                        comp.wallpaperValue = hex
                                    }
                                }
                            ),
                            supportsOpacity: false
                        )
                        .labelsHidden()
                        .frame(width: 28, height: 22)
                        .osInteractiveCursor()
                    }
                }
            }

            // Hide Animation and Blur background when solid Color background is active (P2-16)
            if controller.composition.backgroundKind != .solid {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.animation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach(BackgroundMotion.allCases, id: \.self) { m in
                            let active = controller.composition.backgroundMotion == m
                            let label = (m == .none) ? i18n.string("inspector.levelNone") : m.rawValue.capitalized
                            Button {
                                controller.mutateComposition { $0.backgroundMotion = m }
                            } label: {
                                Text(label)
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                sliderRow(
                    i18n.string("inspector.blurBg"),
                    value: $controller.composition.backgroundBlur,
                    range: 0...1,
                    suffix: "%",
                    scale: 100,
                    resetValue: 0.0,
                    undoComposition: true,
                    palette: p
                )
            }

            Rectangle().fill(p.borderSoft).frame(height: 1)

            // Frame section (`10_inspector_composition_bottom.png`)
            VStack(alignment: .leading, spacing: 10) {
                let isFrench = i18n.currentLocale.hasPrefix("fr")
                Text(i18n.string("inspector.frame")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)

                // Aspect ratio format selector (`Auto` + exact 7 fixed presets + dynamic `Original` row)
                VStack(alignment: .leading, spacing: 5) {
                    let isAuto = controller.composition.isOriginalAspectRatio
                    let autoAvailable = controller.isAutoFormatAvailable
                    let nativeFormats = controller.nativeFormatOptions
                    let autoLabel = i18n.string("settings.effects.formatAuto", fallback: "Auto")
                    let fillAvail = controller.formatFillAvailability
                    let fillEnabled = (fillAvail == .available)

                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 4), count: 4), spacing: 4) {
                        Button {
                            controller.selectAspectRatio("auto")
                        } label: {
                            Text(autoLabel)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(isAuto ? p.fgEmphasis : (autoAvailable ? p.fg2 : p.muted.opacity(0.6)))
                                .frame(maxWidth: .infinity, minHeight: 28)
                                .background(isAuto ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(isAuto ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .disabled(!autoAvailable && !isAuto)
                        .help(osNative: controller.autoFormatDimensionsLabel ?? autoLabel)

                        ForEach(["16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"], id: \.self) { ratio in
                            let active = !isAuto && controller.composition.aspectRatio == ratio
                            Button {
                                controller.selectAspectRatio(ratio)
                            } label: {
                                Text(ratio)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }

                    // Dynamic `Original` native clip ratio row
                    if !nativeFormats.isEmpty {
                        HStack(spacing: 5) {
                            Text(i18n.string("settings.effects.formatOriginal", fallback: "Original"))
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(p.muted)
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 4) {
                                    ForEach(nativeFormats) { option in
                                        let active = !isAuto && controller.composition.aspectRatio == option.token
                                        Button {
                                            controller.selectAspectRatio(option.token)
                                        } label: {
                                            Text(option.label)
                                                .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                                .padding(.horizontal, 8)
                                                .frame(height: 24)
                                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6))
                                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: 1))
                                                .contentShape(Rectangle())
                                        }
                                        .buttonStyle(.osPlain)
                                    }
                                }
                            }
                        }
                    }

                    // Recording: Whole | Follow cursor (strictly hidden when `formatFillAvailability` is not `.available`)
                    if fillEnabled {
                        VStack(alignment: .leading, spacing: 5) {
                            Text(i18n.string("settings.effects.recording", fallback: isFrench ? "Enregistrement" : "Recording"))
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(p.fg2)
                            HStack(spacing: 2) {
                                ForEach([
                                    (RecordingFillMode.fit, i18n.string("settings.effects.recordingWhole", fallback: isFrench ? "Entier" : "Whole")),
                                    (RecordingFillMode.fill, i18n.string("settings.effects.recordingFollow", fallback: isFrench ? "Suivre le curseur" : "Follow cursor")),
                                ], id: \.0) { mode, label in
                                    let active = controller.recordingFillMode == mode
                                    Button {
                                        controller.setRecordingFillMode(mode)
                                    } label: {
                                        Text(label)
                                            .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                                            .foregroundStyle(active ? p.fgEmphasis : p.muted)
                                            .frame(maxWidth: .infinity, minHeight: 26)
                                            .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 7))
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.osPlain)
                                }
                            }
                            .padding(3)
                            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 10))
                        }
                    }
                }

                // 5 Frame style tiles (`None`, `Window`, `Laptop`, `Phone`, `Screen`)
                HStack(spacing: 6) {
                    frameTile(.none, icon: "square-dashed", fallback: "square.dashed", help: i18n.string("inspector.levelNone"), palette: p)
                    frameTile(.window, icon: "app-window", fallback: "macwindow", help: "Window", palette: p)
                    frameTile(.laptop, icon: "laptop", fallback: "laptopcomputer", help: "Laptop", palette: p)
                    frameTile(.phone, icon: "smartphone", fallback: "iphone", help: "Phone", palette: p)
                    frameTile(.monitor, icon: "monitor", fallback: "display", help: "Screen", palette: p)
                }

                // Light | Dark device frame theme picker whenever a device frame is active (P1-10)
                if controller.composition.framePreset != .none {
                    HStack(spacing: 6) {
                        Text(i18n.string("inspector.frameTheme"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.muted)
                        Spacer()
                        ForEach([
                            ("Light", i18n.string("inspector.themeLight")),
                            ("Dark", i18n.string("inspector.themeDark")),
                        ], id: \.0) { themeTag, label in
                            let isLight = controller.composition.framePreset == .windowLight
                                || controller.composition.frameTheme.lowercased() == "light"
                            let active = (themeTag == "Light") ? isLight : !isLight
                            Button {
                                controller.mutateComposition { comp in
                                    comp.frameTheme = themeTag
                                    if comp.framePreset == .windowDark || comp.framePreset == .windowLight {
                                        comp.framePreset = .window
                                    }
                                }
                            } label: {
                                Text(label)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .padding(.horizontal, 12)
                                    .frame(height: 26)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.shadow")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 5) {
                        ForEach(shadowLevels, id: \.tag) { item in
                            let active = controller.composition.shadowLevel == item.tag
                            Button {
                                controller.mutateComposition { comp in
                                    comp.shadowLevel = item.tag
                                    comp.shadowIntensity = item.tag == "None" ? 0 : (item.tag == "Light" ? 0.3 : (item.tag == "Strong" ? 0.9 : 0.6))
                                }
                            } label: {
                                Text(item.label)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                sliderRow(
                    i18n.string("inspector.padding"),
                    value: $controller.composition.padding,
                    range: 0...100,
                    suffix: "%",
                    scale: 1,
                    resetValue: 50,
                    undoComposition: true,
                    palette: p
                )
                sliderRow(
                    i18n.string("inspector.roundness"),
                    value: $controller.composition.cornerRadius,
                    range: 0...64,
                    suffix: "px",
                    scale: 1,
                    resetValue: 40,
                    undoComposition: true,
                    palette: p
                )
            }

            Rectangle().fill(p.borderSoft).frame(height: 1)

            VStack(alignment: .leading, spacing: 8) {
                Text(i18n.string("inspector.motion")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                sliderRow(
                    i18n.string("inspector.motionBlur"),
                    value: $controller.composition.motionBlur,
                    range: 0...1,
                    suffix: "%",
                    scale: 100,
                    resetValue: 0.2,
                    undoComposition: true,
                    palette: p
                )
            }

            Rectangle().fill(p.borderSoft).frame(height: 1)

            colorLutSection(palette: p)
        }
    }

    private func colorLutSection(palette p: ResolvedThemePalette) -> some View {
        let builtinPresets: [(id: String, label: String)] = [
            ("none", i18n.string("inspector.lutNone", fallback: "None")),
            ("crisp-studio", i18n.string("inspector.lutCrispStudio", fallback: "Crisp Studio")),
            ("cinematic-warm", i18n.string("inspector.lutCinematicWarm", fallback: "Cinematic Warm")),
            ("teal-orange", i18n.string("inspector.lutTealOrange", fallback: "Teal & Orange")),
            ("moody-film", i18n.string("inspector.lutMoodyFilm", fallback: "Moody Film")),
            ("kodak-2383", i18n.string("inspector.lutKodak2383", fallback: "Film 2383")),
            ("fuji-classic", i18n.string("inspector.lutFujiClassic", fallback: "Classic Chrome")),
            ("clean-bw", i18n.string("inspector.lutCleanBw", fallback: "Clean B&W")),
        ]
        let customPath = controller.composition.lutCustomPath
        let isActive = controller.composition.lutPreset != "none" || (customPath != nil && !(customPath?.isEmpty ?? true))
        let currentLabel: String = {
            if let cp = customPath, !cp.isEmpty, controller.composition.lutPreset == "custom" {
                return URL(fileURLWithPath: cp).lastPathComponent
            }
            return builtinPresets.first(where: { $0.id == controller.composition.lutPreset })?.label
                ?? i18n.string("inspector.lutNone", fallback: "None")
        }()

        return VStack(alignment: .leading, spacing: 8) {
            Text(i18n.string("inspector.colorGrade", fallback: "Color grade (LUT)"))
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            Menu {
                ForEach(builtinPresets, id: \.id) { item in
                    Button {
                        lutImportError = nil
                        controller.mutateComposition { comp in
                            comp.lutPreset = item.id
                            comp.lutCustomPath = nil
                        }
                    } label: {
                        HStack {
                            Text(item.label)
                            if controller.composition.lutPreset == item.id && customPath == nil {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
                if let cp = customPath, !cp.isEmpty {
                    Divider()
                    Button {
                        lutImportError = nil
                        controller.mutateComposition { comp in
                            comp.lutPreset = "custom"
                        }
                    } label: {
                        HStack {
                            Text(URL(fileURLWithPath: cp).lastPathComponent)
                            if controller.composition.lutPreset == "custom" {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            } label: {
                HStack(spacing: 6) {
                    Text(currentLabel)
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fgEmphasis)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 4)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 30)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(isActive ? p.brand : p.border, lineWidth: 1))
            }
            .buttonStyle(.osPlain)
            .accessibilityIdentifier("fx.color_lut")

            HStack(spacing: 6) {
                Button {
                    let panel = NSOpenPanel()
                    panel.allowsMultipleSelection = false
                    panel.canChooseDirectories = false
                    if let cubeType = UTType(filenameExtension: "cube") {
                        panel.allowedContentTypes = [cubeType]
                    }
                    if panel.runModal() == .OK, let url = panel.url {
                        do {
                            _ = try OpenScreenEngine.validateCubeFile(path: url.path)
                            lutImportError = nil
                            controller.mutateComposition { comp in
                                comp.lutPreset = "custom"
                                comp.lutCustomPath = url.path
                            }
                        } catch {
                            lutImportError = i18n.string("inspector.lutInvalidFile", fallback: "Invalid .cube LUT file")
                        }
                    }
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("upload", size: 12, strokeWidth: 1.8, fallback: "square.and.arrow.down")
                        Text(i18n.string("inspector.lutImportCube", fallback: "Import .cube…"))
                            .font(.system(size: 11.5, weight: .medium))
                            .lineLimit(1)
                    }
                    .foregroundStyle(p.fg2)
                    .frame(maxWidth: .infinity, minHeight: 28)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                if isActive {
                    Button {
                        lutImportError = nil
                        controller.mutateComposition { comp in
                            comp.lutPreset = "none"
                            comp.lutCustomPath = nil
                            comp.lutIntensity = 1.0
                        }
                    } label: {
                        Text(i18n.string("inspector.lutReset", fallback: "Reset"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 10)
                            .frame(minHeight: 28)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                }
            }

            if let err = lutImportError {
                Text(err)
                    .font(.system(size: 11))
                    .foregroundStyle(Color.red)
            }

            if isActive {
                sliderRow(
                    i18n.string("inspector.lutIntensity", fallback: "Intensity"),
                    value: $controller.composition.lutIntensity,
                    range: 0...1,
                    suffix: "%",
                    scale: 100,
                    resetValue: 1.0,
                    undoComposition: true,
                    palette: p
                )
            }
        }
    }

    private func frameTile(_ preset: FramePreset, icon: String, fallback: String, help: String, palette p: ResolvedThemePalette) -> some View {
        let active: Bool = {
            if preset == .window {
                return controller.composition.framePreset == .window
                    || controller.composition.framePreset == .windowDark
                    || controller.composition.framePreset == .windowLight
            }
            return controller.composition.framePreset == preset
        }()
        return Button {
            controller.mutateComposition { $0.framePreset = preset }
        } label: {
            LucideIconView(icon, size: 16, strokeWidth: 1.9, fallback: fallback)
                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                .frame(maxWidth: .infinity, minHeight: 36)
                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
        .help(osNative: help)
    }

    private func bgTabButton(_ label: String, kind: BackgroundKind, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.backgroundKind == kind
        return Button {
            // Non-mutating tab switch: only switch the visible background picker tab
            controller.mutateComposition { comp in
                comp.backgroundKind = kind
            }
        } label: {
            Text(label)
                .font(.system(size: 12, weight: active ? .semibold : .medium))
                .foregroundStyle(active ? p.fgEmphasis : p.muted)
                .frame(maxWidth: .infinity, minHeight: 28)
                .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(Rectangle())
        }
        .buttonStyle(.osPlain)
    }

    // MARK: - Camera Layout & Framing (`11_inspector_camera_top.png` & `12_inspector_camera_cutout_bottom.png`)

    private func cameraLayoutPane(palette p: ResolvedThemePalette) -> some View {
        let shadowLevels: [(tag: String, label: String)] = [
            ("None", i18n.string("inspector.levelNone")),
            ("Light", i18n.string("inspector.levelLight")),
            ("Medium", i18n.string("inspector.levelMedium")),
            ("Strong", i18n.string("inspector.levelStrong")),
        ]
        let hasWebcamTrack = controller.document.assets.contains { asset in
            if let cam = asset.cameraTrack {
                return cam.visible && !cam.sourcePath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }
            return false
        }
        return VStack(alignment: .leading, spacing: 12) {
            if !hasWebcamTrack {
                HStack(spacing: 8) {
                    LucideIconView("video-off", size: 14, strokeWidth: 1.8, fallback: "video.slash")
                        .foregroundStyle(p.muted)
                    Text(i18n.string(
                        "inspector.noWebcamTrack",
                        fallback: i18n.currentLocale.hasPrefix("fr")
                            ? "Aucune piste webcam dans ce projet."
                            : "No webcam track found in this project."
                    ))
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.borderSoft, lineWidth: 1))
                .accessibilityIdentifier("no-webcam-notice")
            }

            let defaultAnchorKebab = AppDocumentController.webcamAnchorKebab(from: controller.composition.webcamAnchor)
            let activeTile = LayoutTileChoice.from(
                preset: controller.composition.layoutPreset,
                pipAnchorKebab: controller.composition.layoutPreset == .pictureInPicture ? defaultAnchorKebab : nil
            )
            HStack(spacing: 6) {
                Text(i18n.string("inspector.preset")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                Text(i18n.layoutRegionLabel(
                    preset: controller.composition.layoutPreset,
                    pipAnchorKebab: controller.composition.layoutPreset == .pictureInPicture ? defaultAnchorKebab : nil
                ))
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
            }
            Text(i18n.string("inspector.entireVideo")).font(.system(size: 11.5)).foregroundStyle(p.muted)

            // 8 first-class layout tiles (`lay.pip_positioned_presets`: 4 positioned PiP corners + 4 layout modes)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 4), spacing: 6) {
                ForEach(LayoutTileChoice.allCases) { tile in
                    let active = activeTile == tile
                    Button {
                        controller.selectDefaultLayoutTile(tile)
                    } label: {
                        layoutMiniGlyph(tile.preset, pipAnchorKebab: tile.pipAnchorKebab, active: active, palette: p)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.layoutTileLabel(tile))
                }
            }

            let layoutPreset = controller.composition.layoutPreset
            let showWebcamControls = layoutPreset != .noWebcam
            let isPip = layoutPreset == .pictureInPicture
            let isCutout = controller.composition.webcamBackgroundMode == "Transparent"
                || controller.composition.webcamBackgroundMode == "Cutout"

            if showWebcamControls {
                Text(i18n.string("inspector.webcamSettings"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)

                HStack {
                    Text(i18n.string("inspector.mirrorWebcam"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg)
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { controller.composition.webcamMirror },
                        set: { val in controller.mutateComposition { $0.webcamMirror = val } }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch).controlSize(.small).tint(p.brand)
                    .osInteractiveCursor()
                    .accessibilityLabel(i18n.string("inspector.mirrorWebcam"))
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack {
                        Text(i18n.string("inspector.shrinkOnZoom"))
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg)
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { controller.composition.webcamReactiveZoom },
                            set: { val in controller.mutateComposition { $0.webcamReactiveZoom = val } }
                        ))
                        .labelsHidden()
                        .toggleStyle(.switch).controlSize(.small).tint(p.brand)
                        .osInteractiveCursor()
                        .accessibilityLabel(i18n.string("inspector.shrinkOnZoom"))
                    }
                    Text(i18n.string("inspector.shrinkOnZoomHint"))
                        .font(.system(size: 10.5))
                        .foregroundStyle(p.fg2)
                }

                if isPip {
                    if !isCutout {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(i18n.string("inspector.shadow")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                            HStack(spacing: 5) {
                                ForEach(shadowLevels, id: \.tag) { item in
                                    let active = controller.composition.webcamShadow == item.tag
                                    Button {
                                        controller.mutateComposition { $0.webcamShadow = item.tag }
                                    } label: {
                                        Text(item.label)
                                            .font(.system(size: 11.5, weight: .medium))
                                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                            .frame(maxWidth: .infinity, minHeight: 28)
                                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.osPlain)
                                }
                            }
                        }
                    }

                    // Camera shape: canonical v2.5 `Square` | `Original` (`WebcamMaskProportion` + `Roundness 0..100%`)
                    VStack(alignment: .leading, spacing: 6) {
                        let isFrench = i18n.currentLocale.hasPrefix("fr")
                        Text(i18n.string("inspector.cameraShape")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 6) {
                            ForEach([
                                (WebcamMaskProportion.square, i18n.string("inspector.shapeSquare", fallback: isFrench ? "Carré" : "Square")),
                                (WebcamMaskProportion.rectangle, i18n.string("inspector.shapeOriginal", fallback: isFrench ? "Original" : "Original")),
                            ], id: \.0) { proportion, label in
                                let active = controller.composition.webcamMaskProportion == proportion
                                Button {
                                    controller.mutateComposition { $0.selectWebcamMaskProportion(proportion) }
                                } label: {
                                    Text(label)
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                        .frame(maxWidth: .infinity, minHeight: 30)
                                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.osPlain)
                            }
                        }

                        sliderRow(
                            i18n.string("inspector.roundness"),
                            value: Binding(
                                get: { controller.composition.resolvedWebcamRoundness },
                                set: { val in controller.composition.setWebcamRoundness(val) }
                            ),
                            range: 0...1,
                            suffix: "%",
                            scale: 100,
                            resetValue: controller.composition.webcamMaskProportion.defaultRoundness,
                            undoComposition: true,
                            palette: p
                        )
                    }

                    sliderRow(
                        i18n.string("inspector.cameraSize"),
                        value: $controller.composition.webcamSize,
                        range: 0.12...0.45,
                        suffix: "%",
                        scale: 100,
                        resetValue: 0.24,
                        undoComposition: true,
                        palette: p
                    )

                    // 8-Position mini-screen + webcam square grid matching v2.5 (`RightPanes.tsx` `WEBCAM_ANCHOR_GRID`)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.cameraPosition"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 3), spacing: 5) {
                            ForEach(Array(Self.webcamAnchorGrid.enumerated()), id: \.offset) { _, maybeAnchor in
                                if let anchor = maybeAnchor {
                                    let active = controller.composition.webcamAnchor == anchor.id
                                    Button {
                                        controller.mutateComposition { $0.webcamAnchor = anchor.id }
                                    } label: {
                                        webcamAnchorMiniGlyph(fx: anchor.fx, fy: anchor.fy, active: active, palette: p)
                                            .frame(maxWidth: .infinity, minHeight: 34)
                                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.osPlain)
                                    .help(osNative: i18n.string(anchor.tooltipKey, fallback: anchor.tooltipFallback))
                                    .accessibilityLabel(i18n.string(anchor.tooltipKey, fallback: anchor.tooltipFallback))
                                } else {
                                    Color.clear
                                        .frame(maxWidth: .infinity, minHeight: 34)
                                        .accessibilityHidden(true)
                                }
                            }
                        }
                    }
                }

                // Camera background (`Original`/`Cutout`/`Blur`/`Custom`) with AI | Green screen keying (#1321)
                VStack(alignment: .leading, spacing: 8) {
                    Text(i18n.string("inspector.cameraBackground")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        camBgTile(i18n.string("inspector.camBgOriginal"), tag: "None", icon: "square-dashed", fallback: "square.dashed", palette: p)
                        camBgTile(i18n.string("inspector.camBgCutout"), tag: "Transparent", icon: "user", fallback: "person", palette: p)
                        camBgTile(i18n.string("inspector.camBgBlur"), tag: "Blur", icon: "sun", fallback: "aqi.medium", palette: p)
                        camBgTile(i18n.string("inspector.camBgCustom"), tag: "Custom", icon: "image", fallback: "photo", palette: p)
                    }

                    if controller.composition.webcamBackgroundMode != "None" {
                        let isChromaKey = !services.onnxSegmentationAvailable
                            || controller.composition.webcamKeyingMethod.lowercased() == "chromakey"
                            || controller.composition.webcamKeyingMethod.lowercased() == "greenscreen"
                        HStack(spacing: 6) {
                            Text(i18n.string("settings.layout.keyingMethod", fallback: "Keying"))
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(p.muted)
                            Spacer(minLength: 6)
                            HStack(spacing: 2) {
                                Button {
                                    guard services.onnxSegmentationAvailable else { return }
                                    controller.mutateComposition { $0.webcamKeyingMethod = "ai" }
                                } label: {
                                    Text(i18n.string("settings.layout.keyingAi", fallback: "AI"))
                                        .font(.system(size: 11, weight: !isChromaKey ? .semibold : .medium))
                                        .foregroundStyle(!isChromaKey ? p.fgEmphasis : p.muted)
                                        .padding(.horizontal, 9)
                                        .frame(minHeight: 22)
                                        .background(!isChromaKey ? p.surface1 : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                }
                                .buttonStyle(.osPlain)
                                .disabled(!services.onnxSegmentationAvailable)
                                .opacity(services.onnxSegmentationAvailable ? 1.0 : 0.45)

                                Button {
                                    controller.mutateComposition { $0.webcamKeyingMethod = "chromakey" }
                                } label: {
                                    Text(i18n.string("settings.layout.keyingGreenScreen", fallback: "Green screen"))
                                        .font(.system(size: 11, weight: isChromaKey ? .semibold : .medium))
                                        .foregroundStyle(isChromaKey ? p.fgEmphasis : p.muted)
                                        .padding(.horizontal, 9)
                                        .frame(minHeight: 22)
                                        .background(isChromaKey ? p.surface1 : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                }
                                .buttonStyle(.osPlain)
                            }
                            .padding(2)
                            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 8))
                        }

                        if isChromaKey {
                            HStack(spacing: 8) {
                                Text(i18n.string("settings.layout.webcamChromaKeyColor", fallback: "Key color"))
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(p.muted)
                                Spacer(minLength: 6)
                                HStack(spacing: 6) {
                                    ForEach(["#00FF00", "#0000FF", "#FF00FF"], id: \.self) { hex in
                                        let active = controller.composition.webcamChromaKeyColor.caseInsensitiveCompare(hex) == .orderedSame
                                        Button {
                                            controller.mutateComposition { $0.webcamChromaKeyColor = hex }
                                        } label: {
                                            Circle()
                                                .fill(Color(hex: hex))
                                                .frame(width: 18, height: 18)
                                                .overlay(
                                                    Circle().stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1)
                                                )
                                        }
                                        .buttonStyle(.osPlain)
                                        .help(osNative: hex)
                                    }
                                }
                            }

                            sliderRow(
                                i18n.string("settings.layout.webcamChromaKeySensitivity", fallback: "Sensitivity"),
                                value: $controller.composition.webcamChromaKeySimilarity,
                                range: 0.05...0.95,
                                suffix: "%",
                                scale: 100,
                                resetValue: 0.40,
                                undoComposition: true,
                                palette: p
                            )
                        }
                    }

                    if controller.composition.webcamBackgroundMode == "Blur" {
                        sliderRow(
                            i18n.string("inspector.blurIntensity"),
                            value: $controller.composition.webcamBlurIntensity,
                            range: 0...1,
                            suffix: "%",
                            scale: 100,
                            resetValue: 0.5,
                            undoComposition: true,
                            palette: p
                        )
                    } else if controller.composition.webcamBackgroundMode == "Custom" {
                        camCustomBgPicker(palette: p)
                    }
                }
                .onAppear {
                    syncCamBgCustomTab(from: controller.composition.webcamWallpaper)
                }
                .onChange(of: controller.composition.webcamWallpaper) { newValue in
                    syncCamBgCustomTab(from: newValue)
                }

                // Interactive Webcam crop framing box (`lay.framing_crop_interactive`)
                webcamCropFramingSection(palette: p)
            }
        }
    }

    private static func resizeFreeCropRect(
        start: WebcamCropRect,
        handle: WebcamCropHandle,
        dx: Double,
        dy: Double,
        minSide: Double = 0.15
    ) -> WebcamCropRect {
        var left = start.x
        var top = start.y
        var right = start.x + start.width
        var bottom = start.y + start.height
        switch handle {
        case .topLeft: left += dx; top += dy
        case .top: top += dy
        case .topRight: right += dx; top += dy
        case .right: right += dx
        case .bottomRight: right += dx; bottom += dy
        case .bottom: bottom += dy
        case .bottomLeft: left += dx; bottom += dy
        case .left: left += dx
        }
        switch handle {
        case .topLeft, .bottomLeft, .left:
            left = min(right - minSide, max(0.0, left))
        case .topRight, .bottomRight, .right:
            right = max(left + minSide, min(1.0, right))
        case .top, .bottom:
            break
        }
        switch handle {
        case .topLeft, .top, .topRight:
            top = min(bottom - minSide, max(0.0, top))
        case .bottomLeft, .bottom, .bottomRight:
            bottom = max(top + minSide, min(1.0, bottom))
        case .left, .right:
            break
        }
        return WebcamCropRect(x: left, y: top, width: right - left, height: bottom - top)
    }

    @MainActor
    private func webcamCropFramingSection(palette p: ResolvedThemePalette) -> some View {
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        let comp = controller.composition
        let activeCrop = comp.webcamCropRegion.map {
            WebcamCropRect(x: $0.x, y: $0.y, width: $0.width, height: $0.height)
        } ?? .full

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(i18n.string("inspector.webcamCrop"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                Spacer()
                Button {
                    webcamCropPanStart = nil
                    webcamCropHandleStart = nil
                    webcamCropPinchStart = nil
                    controller.mutateComposition { $0.resetWebcamCrop() }
                } label: {
                    HStack(spacing: 4) {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                        Text(i18n.string("clip.reset", fallback: isFrench ? "Réinitialiser" : "Reset"))
                            .font(.system(size: 11, weight: .medium))
                    }
                    .foregroundStyle(comp.hasCustomWebcamCrop ? p.fg2 : p.muted.opacity(0.6))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .stroke(p.border, lineWidth: 1)
                            .allowsHitTesting(false)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: 6))
                }
                .buttonStyle(.osPlain)
                .disabled(!comp.hasCustomWebcamCrop)
            }
            .zIndex(2)

            GeometryReader { geo in
                let boxW = max(1, geo.size.width)
                let boxH = max(1, geo.size.height)
                let rectX = CGFloat(activeCrop.x) * boxW
                let rectY = CGFloat(activeCrop.y) * boxH
                let rectW = CGFloat(activeCrop.width) * boxW
                let rectH = CGFloat(activeCrop.height) * boxH
                let cropCGRect = CGRect(x: rectX, y: rectY, width: rectW, height: rectH)

                ZStack(alignment: .topLeading) {
                    Color.clear
                        .frame(width: boxW, height: boxH)
                        .overlay {
                            if let thumb = webcamCropThumb {
                                Image(nsImage: thumb)
                                    .resizable()
                                    .scaledToFill()
                            } else {
                                LinearGradient(
                                    colors: [Color(hex: "#263c5e"), Color(hex: "#16243b")],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                            }
                        }
                        .clipped()
                        .allowsHitTesting(false)

                    // Darkened scrim outside the active framing rect
                    Path { path in
                        path.addRect(CGRect(x: 0, y: 0, width: boxW, height: boxH))
                        path.addRect(cropCGRect)
                    }
                    .fill(Color.black.opacity(0.50), style: FillStyle(eoFill: true))
                    .allowsHitTesting(false)

                    // Framing rectangle: rule-of-thirds guides, border, corner brackets + pan gesture
                    ZStack {
                        Path { path in
                            path.move(to: CGPoint(x: rectW / 3.0, y: 0))
                            path.addLine(to: CGPoint(x: rectW / 3.0, y: rectH))
                            path.move(to: CGPoint(x: rectW * 2.0 / 3.0, y: 0))
                            path.addLine(to: CGPoint(x: rectW * 2.0 / 3.0, y: rectH))
                            path.move(to: CGPoint(x: 0, y: rectH / 3.0))
                            path.addLine(to: CGPoint(x: rectW, y: rectH / 3.0))
                            path.move(to: CGPoint(x: 0, y: rectH * 2.0 / 3.0))
                            path.addLine(to: CGPoint(x: rectW, y: rectH * 2.0 / 3.0))
                        }
                        .stroke(Color.white.opacity(0.22), lineWidth: 0.75)

                        CropCornerBracketsOverlay()
                    }
                    .frame(width: max(16, rectW), height: max(16, rectH))
                    .overlay(Rectangle().stroke(p.brand.opacity(0.92), lineWidth: 1.5))
                    .contentShape(Rectangle())
                    .osGrabCursor(active: webcamCropPanStart != nil)
                    .gesture(
                        DragGesture(minimumDistance: 1, coordinateSpace: .named("webcamCropBox"))
                            .onChanged { value in
                                if webcamCropPanStart == nil {
                                    webcamCropPanStart = activeCrop
                                    controller.beginCompositionDragUndo()
                                }
                                let start = webcamCropPanStart ?? activeCrop
                                let dx = Double(value.translation.width / boxW)
                                let dy = Double(value.translation.height / boxH)
                                controller.composition.setWebcamCropRect(
                                    x: start.x + dx,
                                    y: start.y + dy,
                                    width: start.width,
                                    height: start.height
                                )
                            }
                            .onEnded { _ in
                                webcamCropPanStart = nil
                                controller.commitCompositionDragUndo()
                            }
                    )
                    .onTapGesture(count: 2) {
                        controller.mutateComposition { $0.resetWebcamCrop() }
                    }
                    .offset(x: rectX, y: rectY)

                    // Free-aspect drag handles (4 corners + 4 edges, min side 0.15)
                    ForEach(WebcamCropHandle.allCases) { handle in
                        let isCorner = handle == .topLeft || handle == .topRight || handle == .bottomLeft || handle == .bottomRight
                        let handlePos: CGPoint = {
                            switch handle {
                            case .topLeft: return CGPoint(x: rectX, y: rectY)
                            case .top: return CGPoint(x: rectX + rectW * 0.5, y: rectY)
                            case .topRight: return CGPoint(x: rectX + rectW, y: rectY)
                            case .right: return CGPoint(x: rectX + rectW, y: rectY + rectH * 0.5)
                            case .bottomRight: return CGPoint(x: rectX + rectW, y: rectY + rectH)
                            case .bottom: return CGPoint(x: rectX + rectW * 0.5, y: rectY + rectH)
                            case .bottomLeft: return CGPoint(x: rectX, y: rectY + rectH)
                            case .left: return CGPoint(x: rectX, y: rectY + rectH * 0.5)
                            }
                        }()
                        ZStack {
                            if isCorner {
                                Circle()
                                    .fill(Color.white)
                                    .frame(width: 9, height: 9)
                                    .overlay(Circle().stroke(p.brand, lineWidth: 1.5))
                                    .shadow(color: .black.opacity(0.45), radius: 2, y: 1)
                            } else {
                                let isHorizontal = (handle == .top || handle == .bottom)
                                RoundedRectangle(cornerRadius: 2)
                                    .fill(Color.white.opacity(0.95))
                                    .frame(width: isHorizontal ? 14 : 4, height: isHorizontal ? 4 : 14)
                                    .overlay(RoundedRectangle(cornerRadius: 2).stroke(p.brand.opacity(0.85), lineWidth: 1))
                            }
                        }
                        .frame(width: 18, height: 18)
                        .contentShape(Rectangle())
                        .osInteractiveCursor()
                        .gesture(
                            DragGesture(minimumDistance: 1, coordinateSpace: .named("webcamCropBox"))
                                .onChanged { value in
                                    if webcamCropHandleStart == nil {
                                        webcamCropHandleStart = activeCrop
                                        controller.beginCompositionDragUndo()
                                    }
                                    let start = webcamCropHandleStart ?? activeCrop
                                    let dx = Double(value.translation.width / boxW)
                                    let dy = Double(value.translation.height / boxH)
                                    let updated = Self.resizeFreeCropRect(start: start, handle: handle, dx: dx, dy: dy)
                                    controller.composition.setWebcamCropRect(
                                        x: updated.x,
                                        y: updated.y,
                                        width: updated.width,
                                        height: updated.height
                                    )
                                }
                                .onEnded { _ in
                                    webcamCropHandleStart = nil
                                    controller.commitCompositionDragUndo()
                                }
                        )
                        .position(
                            x: min(boxW - 6, max(6, handlePos.x)),
                            y: min(boxH - 6, max(6, handlePos.y))
                        )
                    }
                }
                .coordinateSpace(name: "webcamCropBox")
                .gesture(
                    MagnificationGesture()
                        .onChanged { scale in
                            if webcamCropPinchStart == nil {
                                webcamCropPinchStart = activeCrop
                                controller.beginCompositionDragUndo()
                            }
                            let start = webcamCropPinchStart ?? activeCrop
                            let factor = max(0.15, Double(scale))
                            let nw = min(1.0, max(0.15, start.width / factor))
                            let nh = min(1.0, max(0.15, start.height / factor))
                            let cx = start.x + start.width * 0.5
                            let cy = start.y + start.height * 0.5
                            controller.composition.setWebcamCropRect(
                                x: cx - nw * 0.5,
                                y: cy - nh * 0.5,
                                width: nw,
                                height: nh
                            )
                        }
                        .onEnded { _ in
                            webcamCropPinchStart = nil
                            controller.commitCompositionDragUndo()
                        }
                )
            }
            .frame(height: 136)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .contentShape(RoundedRectangle(cornerRadius: 10))
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .stroke(Color.white.opacity(0.55), lineWidth: 1.25)
                    .allowsHitTesting(false)
            )
            .zIndex(1)
            .environment(\.layoutDirection, .leftToRight)

            Text(i18n.string("inspector.webcamCropHint"))
                .font(.system(size: 11.5))
                .foregroundStyle(p.muted)
        }
    }

    /// Exact v2.5 `32×22` mini-screen + webcam square pictogram (`RightPanes.tsx:2709-2733`).
    private func webcamAnchorMiniGlyph(
        fx: CGFloat,
        fy: CGFloat,
        active: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let strokeColor = active ? p.brand : p.muted.opacity(0.85)
        let fillColor = active ? p.fgEmphasis : p.fg2.opacity(0.85)
        return ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .stroke(strokeColor, lineWidth: 1.75)
                .frame(width: 29, height: 19)
                .offset(x: 1.5, y: 1.5)
            RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                .fill(fillColor)
                .frame(width: 8, height: 6)
                .offset(x: 4 + fx * 16, y: 4 + fy * 8)
        }
        .frame(width: 32, height: 22, alignment: .topLeading)
        .environment(\.layoutDirection, .leftToRight)
    }

    @ViewBuilder
    private func zoom3DTiltGlyph(_ preset: Zoom3DTiltPreset, active: Bool, palette p: ResolvedThemePalette) -> some View {
        // Pure 2D SwiftUI vector geometry matching v2.5 `FloatingInspector.tsx:222-233` (`32×22` viewBox).
        // Avoids `.rotation3DEffect` so CoreAnimation/AppKit `cacheDisplay` always renders Left/Right trapezoids.
        let strokeColor = active ? p.fgEmphasis : p.muted
        let activeFill = active ? p.brand.opacity(0.22) : Color.clear
        let style = StrokeStyle(lineWidth: 1.75, lineCap: .round, lineJoin: .round)
        switch preset {
        case .off:
            RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                .fill(activeFill)
                .overlay(RoundedRectangle(cornerRadius: 1.5, style: .continuous).stroke(strokeColor, style: style))
                .frame(width: 19, height: 11)
                .frame(width: 32, height: 22)
        case .orbit:
            ZStack {
                Ellipse()
                    .strokeBorder(
                        strokeColor.opacity(0.85),
                        style: StrokeStyle(lineWidth: 1.5, lineCap: .round, dash: [2.0, 2.5])
                    )
                    .frame(width: 28, height: 15)
                RoundedRectangle(cornerRadius: 1.0, style: .continuous)
                    .fill(activeFill)
                    .overlay(RoundedRectangle(cornerRadius: 1.0, style: .continuous).stroke(strokeColor, style: style))
                    .frame(width: 11, height: 7)
                Circle()
                    .fill(active ? p.brand : strokeColor)
                    .frame(width: 4.0, height: 4.0)
                    .offset(x: 10.5, y: -4.2)
            }
            .frame(width: 32, height: 22)
        case .left:
            let trap = Path { path in
                path.move(to: CGPoint(x: 6.1, y: 6.2))
                path.addLine(to: CGPoint(x: 25.9, y: 4.7))
                path.addLine(to: CGPoint(x: 24.7, y: 17.3))
                path.addLine(to: CGPoint(x: 7.2, y: 15.1))
                path.closeSubpath()
            }
            ZStack {
                trap.fill(activeFill)
                trap.stroke(strokeColor, style: style)
            }
            .frame(width: 32, height: 22)
        case .right:
            let trap = Path { path in
                path.move(to: CGPoint(x: 6.1, y: 4.7))
                path.addLine(to: CGPoint(x: 25.9, y: 6.2))
                path.addLine(to: CGPoint(x: 24.8, y: 15.1))
                path.addLine(to: CGPoint(x: 7.3, y: 17.3))
                path.closeSubpath()
            }
            ZStack {
                trap.fill(activeFill)
                trap.stroke(strokeColor, style: style)
            }
            .frame(width: 32, height: 22)
        }
    }

    private func layoutMiniGlyph(
        _ preset: LayoutPresetModel,
        pipAnchorKebab: String? = nil,
        active: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let accent = active ? p.brand : p.muted.opacity(0.75)
        let anc = (pipAnchorKebab ?? "bottom-right").lowercased()
        let pipOx: CGFloat = anc.hasSuffix("left") ? -7.0 : (anc.hasSuffix("right") ? 7.0 : 0.0)
        let pipOy: CGFloat = anc.hasPrefix("top") ? -3.0 : (anc.hasPrefix("bottom") ? 3.0 : 0.0)
        return ZStack {
            RoundedRectangle(cornerRadius: 3)
                .stroke(accent, lineWidth: 1.2)
                .frame(width: 24, height: 15)
            switch preset {
            case .pictureInPicture:
                Circle().fill(accent).frame(width: 5, height: 5).offset(x: pipOx, y: pipOy)
            case .dualFrame:
                HStack(spacing: 2) {
                    Rectangle().fill(accent.opacity(0.35)).frame(width: 11, height: 11)
                    Rectangle().fill(accent).frame(width: 7, height: 11)
                }
            case .verticalStack:
                VStack(spacing: 1.5) {
                    Rectangle().fill(accent.opacity(0.35)).frame(width: 18, height: 6)
                    Rectangle().fill(accent).frame(width: 18, height: 4)
                }
            case .cameraOnly:
                Rectangle().fill(accent).frame(width: 18, height: 11)
            case .noWebcam:
                Rectangle().fill(accent.opacity(0.25)).frame(width: 18, height: 11)
            }
        }
        .environment(\.layoutDirection, .leftToRight)
    }

    private func camBgTile(_ label: String, tag: String, icon: String, fallback: String, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.webcamBackgroundMode == tag || (tag == "Transparent" && controller.composition.webcamBackgroundMode == "Cutout")
        return Button {
            controller.mutateComposition { comp in
                comp.webcamBackgroundMode = tag
                if tag != "None" && !services.onnxSegmentationAvailable {
                    comp.webcamKeyingMethod = "chromakey"
                }
            }
        } label: {
            VStack(spacing: 4) {
                LucideIconView(icon, size: 15, strokeWidth: 1.9, fallback: fallback)
                    .foregroundStyle(active ? p.fgEmphasis : p.muted)
                Text(label)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(active ? p.fgEmphasis : p.muted)
            }
            .frame(maxWidth: .infinity, minHeight: 50)
            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
    }

    private func syncCamBgCustomTab(from value: String) {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("linear-gradient(") {
            camBgCustomTab = .gradient
        } else if trimmed.hasPrefix("#") || trimmed.isEmpty {
            camBgCustomTab = .solid
        } else {
            camBgCustomTab = .image
        }
    }

    private func camCustomBgPicker(palette p: ResolvedThemePalette) -> some View {
        let camGradients: [(css: String, name: String, c1: Color, c2: Color)] = [
            ("linear-gradient(135deg, #10b981 0%, #0f766e 100%)", "Emerald", Color(hex: "#10b981"), Color(hex: "#0f766e")),
            ("linear-gradient(135deg, #0f172a 0%, #1e3a8a 100%)", "Cobalt", Color(hex: "#0f172a"), Color(hex: "#1e3a8a")),
            ("linear-gradient(135deg, #3b0764 0%, #0a0d12 100%)", "Ultraviolet", Color(hex: "#3b0764"), Color(hex: "#0a0d12")),
            ("linear-gradient(135deg, #0a0d12 0%, #192030 100%)", "Obsidian", Color(hex: "#0a0d12"), Color(hex: "#192030")),
        ]
        let camColors: [String] = [
            "#10b981", "#0f172a", "#18181b", "#1e1b4b",
            "#064e3b", "#7c2d12", "#881337", "#ffffff",
        ]
        let current = controller.composition.webcamWallpaper
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 2) {
                camBgTabButton(i18n.string("inspector.bgImage"), kind: .image, palette: p)
                camBgTabButton(i18n.string("inspector.bgGradient"), kind: .gradient, palette: p)
                camBgTabButton(i18n.string("inspector.bgColor"), kind: .solid, palette: p)
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 10))

            if camBgCustomTab == .image {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 6), spacing: 5) {
                    Button {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.png, .jpeg, .image]
                        panel.allowsMultipleSelection = false
                        if panel.runModal() == .OK, let url = panel.url {
                            controller.mutateComposition { $0.webcamWallpaper = url.path }
                        }
                    } label: {
                        ZStack {
                            Color.clear.aspectRatio(1, contentMode: .fit)
                            LucideIconView("image-plus", size: 13, strokeWidth: 1.9, fallback: "photo.badge.plus")
                                .foregroundStyle(p.muted)
                        }
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [3])))
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("inspector.chooseImage"))

                    ForEach(Array(wallpaperNames.prefix(11).enumerated()), id: \.offset) { idx, wp in
                        let val = "/wallpapers/\(wp)"
                        let active = current == val
                        Button {
                            controller.mutateComposition { $0.webcamWallpaper = val }
                        } label: {
                            Group {
                                if let nsImg = WallpaperAssetLoader.shared.image(for: val, thumbnail: true) {
                                    Image(nsImage: nsImg)
                                        .resizable()
                                        .scaledToFill()
                                } else {
                                    let stops = BackgroundPaletteCatalog.gradientStops(
                                        BackgroundPaletteCatalog.gradPresets[idx % BackgroundPaletteCatalog.gradPresets.count]
                                    )
                                    LinearGradient(
                                        colors: [Color(hex: stops.startHex), Color(hex: stops.endHex)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    )
                                }
                            }
                            .frame(minWidth: 0, maxWidth: .infinity)
                            .aspectRatio(1, contentMode: .fit)
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                            .overlay(
                                RoundedRectangle(cornerRadius: 6)
                                    .stroke(active ? p.brand : Color.white.opacity(0.06), lineWidth: active ? 2 : 0.5)
                            )
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            } else if camBgCustomTab == .gradient {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                    ForEach(camGradients, id: \.css) { item in
                        let active = current == item.css
                        Button {
                            controller.mutateComposition { $0.webcamWallpaper = item.css }
                        } label: {
                            RoundedRectangle(cornerRadius: 8)
                                .fill(LinearGradient(colors: [item.c1, item.c2], startPoint: .topLeading, endPoint: .bottomTrailing))
                                .frame(height: 28)
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: item.name)
                    }
                }
            } else {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    ForEach(camColors, id: \.self) { hex in
                        let active = current.lowercased() == hex.lowercased()
                        Button {
                            controller.mutateComposition { $0.webcamWallpaper = hex }
                        } label: {
                            RoundedRectangle(cornerRadius: 6)
                                .fill(Color(hex: hex))
                                .aspectRatio(1, contentMode: .fit)
                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            }
        }
    }

    private func camBgTabButton(_ label: String, kind: BackgroundKind, palette p: ResolvedThemePalette) -> some View {
        let active = camBgCustomTab == kind
        return Button {
            camBgCustomTab = kind
        } label: {
            Text(label)
                .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                .foregroundStyle(active ? p.fgEmphasis : p.muted)
                .frame(maxWidth: .infinity, minHeight: 24)
                .background(active ? p.surface1 : Color.clear, in: RoundedRectangle(cornerRadius: 7))
                .contentShape(Rectangle())
        }
        .buttonStyle(.osPlain)
    }

    // MARK: - Audio (`13_inspector_audio.png`)

    private func audioPane(palette p: ResolvedThemePalette) -> some View {
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        return VStack(alignment: .leading, spacing: 16) {
            if let clipId = controller.clipSoundPanel {
                ClipVolumePanel(controller: controller, i18n: i18n, clipId: clipId, palette: p)
            }

            HStack {
                Text(i18n.string("settings.audio.voiceEnhance", fallback: isFrench ? "Amélioration voix IA" : "AI voice enhancement"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.composition.voiceEnhance },
                    set: { val in
                        controller.mutateComposition { $0.voiceEnhance = val }
                        LiveAudioEngine.shared.setVoiceEnhanceEnabled(val)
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
                    Text(i18n.string("settings.audio.echoCancellation", fallback: isFrench ? "Annulation d’écho haut-parleur" : "Speaker echo cancellation"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    if controller.aecComputing {
                        ProgressView().controlSize(.mini)
                    }
                    Toggle("", isOn: Binding(
                        get: { controller.composition.echoCancellation },
                        set: { val in
                            controller.mutateComposition { $0.echoCancellation = val }
                        }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(p.brand)
                    .accessibilityIdentifier("insp.audio.echo_cancellation")
                    .osInteractiveCursor()
                }
                .help(i18n.string("settings.audio.echoCancellationHint", fallback: "Remove speaker bleed from your microphone without ducking system audio"))

                if !controller.hasAecReference {
                    Text(i18n.string("settings.audio.echoCancellationNoRef", fallback: isFrench ? "Aucune référence audio système dans cet enregistrement" : "No system audio reference in this recording"))
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                } else if controller.aecComputing {
                    Text(i18n.string("settings.audio.echoCancellationProcessing", fallback: isFrench ? "Suppression de l’écho…" : "Removing speaker echo…"))
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                }
            }

            HStack {
                Text(i18n.string("settings.audio.mixToMono", fallback: isFrench ? "Mixer stéréo en mono" : "Mix stereo to mono"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.composition.mixToMono },
                    set: { val in
                        controller.mutateComposition { $0.mixToMono = val }
                        LiveAudioEngine.shared.setMixToMonoEnabled(val)
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .accessibilityIdentifier("aud.mix_to_mono")
                .osInteractiveCursor()
            }
            .help(i18n.string("settings.audio.mixToMonoHint", fallback: "Combines left and right channels equally — fixes single-channel XLR or audio interface microphones"))

            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("settings.audio.loudnessPreset", fallback: isFrench ? "Normalisation du volume" : "Loudness normalization"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Picker("", selection: Binding(
                    get: { controller.composition.loudnessPreset },
                    set: { val in
                        controller.mutateComposition { $0.loudnessPreset = val }
                    }
                )) {
                    Text(i18n.string("settings.audio.loudnessOff", fallback: isFrench ? "Désactivée" : "Off")).tag("off")
                    Text(i18n.string("settings.audio.loudnessBroadcast", fallback: "Broadcast (−23 LUFS)")).tag("broadcast")
                    Text(i18n.string("settings.audio.loudnessPodcast", fallback: "Podcast (−16 LUFS)")).tag("podcast")
                    Text(i18n.string("settings.audio.loudnessYouTube", fallback: "YouTube (−14 LUFS)")).tag("youtube")
                    Text(i18n.string("settings.audio.loudnessLoud", fallback: isFrench ? "Fort (−12 LUFS)" : "Loud (−12 LUFS)")).tag("loud")
                }
                .labelsHidden()
                .pickerStyle(.menu)
                .controlSize(.small)
                .accessibilityIdentifier("aud.loudness_preset")
                .osInteractiveCursor()
            }
            .help(i18n.string("settings.audio.loudnessPresetHint", fallback: "Target integrated loudness for voice playback and export"))

            // An older project can still mute its whole recording. The switch only shows there,
            // to be turned off, and then it is gone.
            if controller.muteRecording {
                HStack {
                    Text(i18n.string("settings.audio.muteRecording", fallback: "Mute recording"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { controller.muteRecording },
                        set: {
                            controller.recordUndoCheckpoint()
                            controller.muteRecording = $0
                        }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(p.brand)
                    .osInteractiveCursor()
                }
            }
        }
    }

    // MARK: - Cursor (`14_inspector_cursor.png`)

    private func cursorPane(palette p: ResolvedThemePalette) -> some View {
        let catalog = CursorAssetCatalog.shared
        let normalizedTheme = catalog.normalizedThemeId(controller.composition.cursorTheme)
        let isTouchCursor = (normalizedTheme == "touch")
        let recordedTypes = controller.recordedCursorTypes
        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(i18n.string("inspector.showCursor")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.composition.editableCursorEnabled },
                    set: { val in controller.mutateComposition { $0.editableCursorEnabled = val } }
                ))
                .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                .osInteractiveCursor()
            }

            if controller.composition.editableCursorEnabled {
                HStack {
                    Text(i18n.string("inspector.autoHideCursor")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { controller.composition.cursorAutoHide },
                        set: { val in controller.mutateComposition { $0.cursorAutoHide = val } }
                    ))
                    .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                    .osInteractiveCursor()
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text(i18n.string("inspector.cursorStyle")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 6) {
                        ForEach(catalog.themes) { theme in
                            let active = normalizedTheme == theme.id
                            let tooltip = theme.id == "touch"
                                ? i18n.string("settings.cursor.themeTouch", fallback: "Touch")
                                : theme.label
                            Button {
                                controller.mutateComposition { $0.cursorTheme = theme.id }
                            } label: {
                                Group {
                                    if let sprite = catalog.sprite(theme: theme.id, state: "arrow") {
                                        Image(nsImage: sprite.image)
                                            .resizable()
                                            .interpolation(.high)
                                            .antialiased(true)
                                            .scaledToFit()
                                            .frame(width: 22, height: 22)
                                    } else if theme.id == "touch" {
                                        Circle()
                                            .fill(Color.white.opacity(0.68))
                                            .overlay(Circle().stroke(Color.black.opacity(0.28), lineWidth: 1.0))
                                            .frame(width: 17, height: 17)
                                    } else {
                                        StageCursorArrowShape()
                                            .fill(Color.black)
                                            .overlay(StageCursorArrowShape().stroke(Color.white, lineWidth: 1.0))
                                            .frame(width: 11, height: 17)
                                    }
                                }
                                .frame(maxWidth: .infinity, minHeight: 38)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: active ? 1.5 : 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: tooltip)
                        }
                    }
                }

                if isTouchCursor {
                    HStack {
                        Text(i18n.string("settings.cursor.touchTrail", fallback: "Drag trail"))
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { controller.composition.cursorTouchTrail },
                            set: { val in controller.mutateComposition { $0.cursorTouchTrail = val } }
                        ))
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                        .osInteractiveCursor()
                    }
                } else {
                    HStack {
                        Text(i18n.string("inspector.cursor3d")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { controller.composition.cursor3D },
                            set: { val in controller.mutateComposition { $0.cursor3D = val } }
                        ))
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                        .osInteractiveCursor()
                    }
                }

                if !isTouchCursor && !recordedTypes.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(i18n.string("inspector.cursorTypes")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 6) {
                            Group {
                                if let arrow = catalog.sprite(theme: normalizedTheme, state: "arrow") {
                                    Image(nsImage: arrow.image)
                                        .resizable()
                                        .interpolation(.high)
                                        .scaledToFit()
                                        .frame(width: 20, height: 20)
                                } else {
                                    StageCursorArrowShape()
                                        .fill(Color.black)
                                        .overlay(StageCursorArrowShape().stroke(Color.white, lineWidth: 1.0))
                                        .frame(width: 10, height: 16)
                                }
                            }
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.brand, lineWidth: 1))
                            .help(osNative: "Arrow")

                            ForEach(recordedTypes, id: \.self) { shape in
                                let shown = !controller.composition.cursorAsArrow.contains(shape)
                                Button {
                                    controller.mutateComposition { comp in
                                        if shown {
                                            if !comp.cursorAsArrow.contains(shape) {
                                                comp.cursorAsArrow.append(shape)
                                            }
                                        } else {
                                            comp.cursorAsArrow.removeAll { $0 == shape }
                                        }
                                    }
                                } label: {
                                    Group {
                                        if let sp = catalog.sprite(theme: normalizedTheme, state: shape) {
                                            Image(nsImage: sp.image)
                                                .resizable()
                                                .interpolation(.high)
                                                .scaledToFit()
                                                .frame(width: 20, height: 20)
                                        } else {
                                            Text(shape.prefix(3).uppercased())
                                                .font(.system(size: 10, weight: .semibold))
                                                .foregroundStyle(p.fg2)
                                        }
                                    }
                                    .opacity(shown ? 1.0 : 0.42)
                                    .frame(maxWidth: .infinity, minHeight: 34)
                                    .background(shown ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(shown ? p.brand : p.border, lineWidth: 1))
                                }
                                .buttonStyle(.osPlain)
                                .help(osNative: shown ? shape : "\(shape) (drawn as arrow)")
                            }
                        }
                    }
                }

                sliderRow(i18n.string("inspector.size"), value: $controller.composition.cursorScale, range: 0.5...6.0, suffix: "×", scale: 1, resetValue: 3.6, undoComposition: true, palette: p)
                sliderRow(i18n.string("inspector.smoothing"), value: $controller.composition.cursorSmoothing, range: 0...1, suffix: "%", scale: 100, resetValue: 0.3, undoComposition: true, palette: p)
                if !isTouchCursor {
                    sliderRow(i18n.string("inspector.motionBlur"), value: $controller.composition.cursorMotionBlur, range: 0...1, suffix: "%", scale: 100, resetValue: 0.35, undoComposition: true, palette: p)

                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.clickBounce")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 5) {
                            ForEach([
                                (0.0, i18n.string("inspector.levelNone")),
                                (1.0, i18n.string("inspector.levelLight")),
                                (2.0, i18n.string("inspector.levelStrong")),
                            ], id: \.0) { level, label in
                                let active = abs(controller.composition.cursorClickBounce - level) < 0.05
                                Button {
                                    controller.mutateComposition { $0.cursorClickBounce = level }
                                } label: {
                                    Text(label)
                                        .font(.system(size: 11.5, weight: .medium))
                                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                        .frame(maxWidth: .infinity, minHeight: 28)
                                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.osPlain)
                            }
                        }
                    }
                }

                HStack {
                    Text(i18n.string("inspector.clickImpact")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: Binding(
                        get: { controller.composition.clickImpact },
                        set: { val in controller.mutateComposition { $0.clickImpact = val } }
                    ))
                    .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                    .osInteractiveCursor()
                }

                if controller.hasRecordedClicks {
                    HStack {
                        Text(i18n.string("inspector.mouseClicks")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                        Spacer()
                        Toggle("", isOn: Binding(
                            get: { controller.composition.cursorClickSound },
                            set: { val in controller.mutateComposition { $0.cursorClickSound = val } }
                        ))
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                        .osInteractiveCursor()
                    }
                    if controller.composition.cursorClickSound {
                        sliderRow(i18n.string("inspector.clickVolume"), value: $controller.composition.cursorClickSoundGainDb, range: -24.0...0.0, suffix: " dB", scale: 1, resetValue: 0.0, undoComposition: true, palette: p)
                    }
                }
            }

            Divider().overlay(p.borderSoft)

            // Non-destructive Keystroke Overlay section (`cur.keystrokes`, PR #1633)
            keystrokesInspectorSection(palette: p)
        }
    }

    private func keystrokesInspectorSection(palette p: ResolvedThemePalette) -> some View {
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let ks = controller.keystrokeSettings

        let positionRows: [[(KeystrokePositionDTO, String)]] = [
            [
                (.topLeft, isFr ? "Haut G." : "Top L"),
                (.topCenter, isFr ? "Haut C." : "Top C"),
                (.topRight, isFr ? "Haut D." : "Top R"),
            ],
            [
                (.bottomLeft, isFr ? "Bas G." : "Bot L"),
                (.bottomCenter, isFr ? "Bas C." : "Bot C"),
                (.bottomRight, isFr ? "Bas D." : "Bot R"),
            ],
        ]

        let sizeOptions: [(KeystrokeSizeDTO, String)] = [
            (.small, i18n.string("export.sizeSmall")),
            (.medium, i18n.string("export.sizeMedium")),
            (.large, i18n.string("export.sizeLarge")),
        ]

        let themeOptions: [(KeystrokeThemeDTO, String)] = [
            (.dark, i18n.string("inspector.themeDark")),
            (.light, i18n.string("inspector.themeLight")),
            (.glass, isFr ? "Verre" : "Glass"),
        ]

        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 6) {
                LucideIconView("keyboard", size: 13.5, strokeWidth: 2.0, fallback: "keyboard")
                    .foregroundStyle(p.muted)
                Text(i18n.string("inspector.keystrokes"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { ks.showKeystrokes },
                    set: { enabled in
                        var next = ks
                        next.showKeystrokes = enabled
                        controller.setKeystrokeSettings(next)
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            if ks.showKeystrokes {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.keystrokePosition"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                    VStack(spacing: 5) {
                        ForEach(Array(positionRows.enumerated()), id: \.offset) { _, row in
                            HStack(spacing: 5) {
                                ForEach(row, id: \.0) { pos, label in
                                    let active = ks.position == pos
                                    Button {
                                        var next = ks
                                        next.position = pos
                                        controller.setKeystrokeSettings(next)
                                    } label: {
                                        Text(label)
                                            .font(.system(size: 11, weight: active ? .semibold : .medium))
                                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                            .frame(maxWidth: .infinity, minHeight: 26)
                                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.osPlain)
                                }
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.keystrokeSize"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                    HStack(spacing: 5) {
                        ForEach(sizeOptions, id: \.0) { size, label in
                            let active = ks.size == size
                            Button {
                                var next = ks
                                next.size = size
                                controller.setKeystrokeSettings(next)
                            } label: {
                                Text(label)
                                    .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.keystrokeTheme"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                    HStack(spacing: 5) {
                        ForEach(themeOptions, id: \.0) { theme, label in
                            let active = ks.theme == theme
                            Button {
                                var next = ks
                                next.theme = theme
                                controller.setKeystrokeSettings(next)
                            } label: {
                                Text(label)
                                    .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                if !controller.hasRecordedKeystrokes {
                    Text(isFr
                        ? "Activez « Afficher les raccourcis » avant d’enregistrer pour capturer vos raccourcis clavier."
                        : "Enable Show keystrokes before recording to capture keyboard shortcuts.")
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .accessibilityIdentifier("cur.keystrokes")
    }

    // MARK: - Selection Inspector (`17_selection_zoom.png` + full Annotation, Speed, Trim)

    private func liveSpanReadoutRow(
        for selection: TimelineSelection,
        fallbackStartSec: Double,
        fallbackEndSec: Double,
        palette p: ResolvedThemePalette
    ) -> some View {
        let span = controller.liveSpan(
            for: selection,
            fallbackStartSec: fallbackStartSec,
            fallbackEndSec: fallbackEndSec
        )
        let isLive = controller.livePillPreview?.selection == selection
        let dur = max(0.0, span.endSec - span.startSec)
        return HStack(spacing: 6) {
            Text(String(format: "%.2fs – %.2fs", max(0.0, span.startSec), max(span.startSec, span.endSec)))
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(isLive ? p.brand : p.fg2)
            Spacer()
            Text(String(format: "%.2fs", dur))
                .font(.system(size: 11.5, weight: .semibold, design: .monospaced))
                .foregroundStyle(isLive ? p.accentOn : p.fgEmphasis)
                .padding(.horizontal, 7)
                .padding(.vertical, 2)
                .background(isLive ? p.brand : p.surface2, in: Capsule())
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(isLive ? p.accentSoft : p.surface2.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(isLive ? p.brand.opacity(0.55) : p.borderSoft, lineWidth: 1)
        )
        .accessibilityLabel(Self.formattedSelectionReadout(startSec: span.startSec, endSec: span.endSec))
    }

    @ViewBuilder
    private func selectionInspectorBody(_ selection: TimelineSelection, palette p: ResolvedThemePalette) -> some View {
        switch selection {
        case let .zoom(id):
            if let zoom = controller.document.zoomRanges.first(where: { $0.id == id }) {
                zoomSelectionInspectorBody(id: id, zoom: zoom, palette: p)
            }

        case let .annotation(id):
            if let idx = controller.document.annotations.firstIndex(where: { $0.id == id }) {
                annotationInspectorBody(index: idx, palette: p)
            }

        case let .speed(index):
            if controller.document.timeline.speedRanges.indices.contains(index) {
                let speedRange = controller.document.timeline.speedRanges[index]
                VStack(alignment: .leading, spacing: 14) {
                    liveSpanReadoutRow(
                        for: .speed(index: index),
                        fallbackStartSec: speedRange.startSec,
                        fallbackEndSec: speedRange.endSec,
                        palette: p
                    )
                    SpeedInspector(
                        speed: speedRange.playbackSpeed,
                        french: i18n.currentLocale.hasPrefix("fr")
                    ) { speed in
                        controller.setSpeed(at: index, speed: speed)
                    }
                    .id(index)

                    deleteElementButton(i18n.string("inspector.deleteSpeed"), palette: p) {
                        controller.deleteSelectedElement()
                    }
                }
            }

        case let .audioTrack(id):
            if let track = controller.document.audioTracks.first(where: { $0.id == id }) {
                audioTrackSelectionInspectorBody(id: id, track: track, palette: p)
            }

        case let .clip(id):
            if let idx = controller.document.timeline.clips.firstIndex(where: { $0.id == id }) {
                let clip = controller.document.timeline.clips[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("\(i18n.string("inspector.clip")): \(clip.reason)").font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
                    Button(i18n.string("inspector.openCropTrim")) {
                        onEditClip(clip.id)
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                    Picker(i18n.string("clip.rotation"), selection: Binding(
                        get: { clip.rotation ?? 0 },
                        set: { val in controller.mutate { $0.timeline.clips[idx].rotation = (val == 180 ? 180 : nil) } }
                    )) {
                        Text("0°").tag(UInt16(0))
                        Text("180°").tag(UInt16(180))
                    }
                    .pickerStyle(.segmented)
                    .osInteractiveCursor()
                }
            }

        case let .trim(id):
            let projected = controller.projectedTrims()
            if let projIdx = projected.firstIndex(where: { $0.id == id }) {
                let trim = projected[projIdx]
                VStack(alignment: .leading, spacing: 12) {
                    liveSpanReadoutRow(
                        for: .trim(id: id),
                        fallbackStartSec: trim.startSec,
                        fallbackEndSec: trim.endSec,
                        palette: p
                    )
                    Button {
                        controller.changeTrim(projIdx)
                        controller.selection = nil
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                            Text(i18n.string("inspector.bringBack"))
                        }
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
            } else if let trim = controller.document.timeline.trimRanges.first(where: { $0.id == id }) {
                VStack(alignment: .leading, spacing: 12) {
                    liveSpanReadoutRow(
                        for: .trim(id: id),
                        fallbackStartSec: trim.startSec,
                        fallbackEndSec: trim.endSec,
                        palette: p
                    )
                    Button {
                        controller.deleteSelectedElement()
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                            Text(i18n.string("inspector.bringBack"))
                        }
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
            }

        case let .layoutRegion(id):
            if let region = (controller.document.layoutRegions ?? []).first(where: { $0.id == id }) {
                let defaultAnchorKebab = AppDocumentController.webcamAnchorKebab(from: controller.composition.webcamAnchor)
                let effectiveAnchor = region.preset == .pictureInPicture ? (region.pipAnchor ?? defaultAnchorKebab) : nil
                let activeTile = LayoutTileChoice.from(preset: region.preset, pipAnchorKebab: effectiveAnchor)
                let segIdx = controller.coalescedLayoutPills.firstIndex(where: { $0.contains(id: id) }) ?? 0
                let canDelete = segIdx > 0
                VStack(alignment: .leading, spacing: 14) {
                    liveSpanReadoutRow(
                        for: .layoutRegion(id: id),
                        fallbackStartSec: region.startMs / 1000.0,
                        fallbackEndSec: region.endMs / 1000.0,
                        palette: p
                    )
                    HStack(spacing: 6) {
                        Text(i18n.string("inspector.preset"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Text(i18n.layoutRegionLabel(preset: region.preset, pipAnchorKebab: effectiveAnchor))
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                    }
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 4), spacing: 6) {
                        ForEach(LayoutTileChoice.allCases) { tile in
                            let active = activeTile == tile
                            Button {
                                controller.setLayoutRegionPreset(
                                    id: id,
                                    preset: tile.preset,
                                    pipAnchor: tile.pipAnchorKebab
                                )
                            } label: {
                                layoutMiniGlyph(tile.preset, pipAnchorKebab: tile.pipAnchorKebab, active: active, palette: p)
                                    .frame(maxWidth: .infinity, minHeight: 34)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.layoutTileLabel(tile))
                        }
                    }
                    if canDelete {
                        deleteElementButton(
                            i18n.pick(en: "Remove this change", fr: "Retirer ce changement", fa: "حذف این تغییر"),
                            palette: p
                        ) {
                            controller.deleteLayoutRegion(id: id)
                        }
                    }
                }
            }
        }
    }

    @MainActor
    private func zoomSelectionInspectorBody(
        id: String,
        zoom: AxcutZoomRegionModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        let activeTilt = Zoom3DTiltPreset.from(rotationPreset: zoom.rotationPreset)
        let cursorHidden = zoom.hideCursor ?? false

        return VStack(alignment: .leading, spacing: 14) {
            liveSpanReadoutRow(
                for: .zoom(id: id),
                fallbackStartSec: zoom.startMs / 1000.0,
                fallbackEndSec: zoom.endMs / 1000.0,
                palette: p
            )

            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text(i18n.string("inspector.zoomLevel"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text(String(format: "%.2f×", zoom.effectiveScale))
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(zoom.customScale != nil ? p.brand : p.muted)
                }

                // Preset depth buttons (`1.25×`..`3.5×`)
                HStack(spacing: 4) {
                    ForEach([
                        (UInt8(1), "1.25×"),
                        (UInt8(2), "1.5×"),
                        (UInt8(3), "1.8×"),
                        (UInt8(4), "2.2×"),
                        (UInt8(5), "3.5×"),
                    ], id: \.0) { depth, label in
                        let active = zoom.customScale == nil && zoom.depth == depth
                        Button {
                            controller.updateZoomRegion(id: id) { region in
                                region.depth = depth
                                region.customScale = nil
                            }
                        } label: {
                            Text(label)
                                .font(.system(size: 11, weight: .medium))
                                .lineLimit(1)
                                .minimumScaleFactor(0.8)
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 30)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)
                    }
                }

                // Custom scale slider + stepper (`1.00×`..`5.00×`)
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        Text(i18n.pick(en: "Custom scale", fr: "Échelle personnalisée", fa: "مقیاس سفارشی"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Button {
                            let stepped = max(1.0, ((zoom.effectiveScale - 0.10) * 20.0).rounded() / 20.0)
                            controller.updateZoomRegion(id: id) { $0.customScale = stepped }
                        } label: {
                            Image(systemName: "minus")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundStyle(p.fg2)
                                .frame(width: 22, height: 22)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.border, lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: i18n.pick(en: "Decrease zoom scale", fr: "Diminuer le zoom", fa: "کاهش مقیاس بزرگ‌نمایی"))

                        Button {
                            let stepped = min(5.0, ((zoom.effectiveScale + 0.10) * 20.0).rounded() / 20.0)
                            controller.updateZoomRegion(id: id) { $0.customScale = stepped }
                        } label: {
                            Image(systemName: "plus")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundStyle(p.fg2)
                                .frame(width: 22, height: 22)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.border, lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: i18n.pick(en: "Increase zoom scale", fr: "Augmenter le zoom", fa: "افزایش مقیاس بزرگ‌نمایی"))

                        if zoom.customScale != nil {
                            Button {
                                controller.updateZoomRegion(id: id) { $0.customScale = nil }
                            } label: {
                                LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                    .foregroundStyle(p.muted)
                                    .frame(width: 20, height: 20)
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.pick(en: "Reset custom scale", fr: "Réinitialiser l’échelle personnalisée", fa: "بازنشانی مقیاس سفارشی"))
                        }
                    }

                    V4SliderView(
                        value: Binding(
                            get: { zoom.effectiveScale },
                            set: { rawVal in
                                let snapped = min(5.0, max(1.0, (rawVal * 20.0).rounded() / 20.0))
                                controller.updateZoomRegion(id: id, recordUndo: false) {
                                    $0.customScale = snapped
                                }
                            }
                        ),
                        range: 1.0...5.0,
                        palette: p
                    ) { editing in
                        if editing {
                            controller.beginCompositionDragUndo()
                        } else {
                            controller.commitCompositionDragUndo()
                        }
                    }
                }
            }

            // Real 3D camera tilt presets (`Off` | `Orbit` | `Left` | `Right`)
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Text(i18n.string("inspector.camera3d"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    Text(activeTilt.label(french: isFrench))
                        .font(.system(size: 12))
                        .foregroundStyle(activeTilt == .off ? p.muted : p.brand)
                }
                HStack(spacing: 6) {
                    ForEach(Zoom3DTiltPreset.allCases) { preset in
                        let active = activeTilt == preset
                        Button {
                            controller.updateZoomRegion(id: id) {
                                $0.rotationPreset = preset.modelValue
                                // Approved V3 refinement: selecting Orbit auto-switches focus mode to Auto.
                                if preset == .orbit {
                                    $0.focusMode = "auto"
                                }
                            }
                        } label: {
                            VStack(spacing: 4) {
                                zoom3DTiltGlyph(preset, active: active, palette: p)
                                Text(preset.label(french: isFrench))
                                    .font(.system(size: 10, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.muted)
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, minHeight: 42)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8)
                                    .stroke(active ? p.brand : p.border, lineWidth: 1)
                            )
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: preset.label(french: isFrench))
                    }
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("inspector.focusMode")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    ForEach([("manual", i18n.string("inspector.manual")), ("auto", i18n.string("inspector.auto"))], id: \.0) { modeVal, label in
                        let active = (zoom.focusMode ?? "manual").lowercased() == modeVal
                        Button {
                            controller.updateZoomRegion(id: id) { $0.focusMode = modeVal }
                        } label: {
                            Text(label)
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 32)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            }

            // Per-region cursor visibility (`zoom.hideCursor`), NEVER mutating global cursor settings
            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("facet.cursor")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    ForEach([(false, i18n.string("inspector.visible")), (true, i18n.string("inspector.hidden"))], id: \.0) { shouldHide, label in
                        let active = cursorHidden == shouldHide
                        Button {
                            controller.updateZoomRegion(id: id) { $0.hideCursor = shouldHide }
                        } label: {
                            Text(label)
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 32)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            }

            Button {
                controller.updateZoomRegion(id: id) { $0.focus = ZoomFocusModel(cx: 0.5, cy: 0.5) }
            } label: {
                Text(i18n.string("inspector.resetFocus"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .frame(maxWidth: .infinity, minHeight: 34)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
            }
            .buttonStyle(.osPlain)

            deleteElementButton(i18n.string("inspector.deleteZoom"), palette: p) {
                controller.deleteSelectedElement()
            }
        }
    }

    @MainActor
    private func audioTrackSelectionInspectorBody(
        id: String,
        track: AxcutAudioTrackModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        let kindLabel = track.kind == .music
            ? i18n.pick(en: "Music", fr: "Musique", fa: "موسیقی")
            : i18n.pick(en: "Voiceover", fr: "Voix off", fa: "صداگذاری")
        let fadeInSec = min(5.0, Double(track.fadeInMs) / 1000.0)
        let fadeOutSec = min(5.0, Double(track.fadeOutMs) / 1000.0)
        let shownGain = abs(track.gainDb) < 0.05 ? 0.0 : track.gainDb

        return VStack(alignment: .leading, spacing: 14) {
            liveSpanReadoutRow(
                for: .audioTrack(id: id),
                fallbackStartSec: track.startMs / 1000.0,
                fallbackEndSec: track.endMs / 1000.0,
                palette: p
            )

            HStack(spacing: 8) {
                Text(track.label)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .lineLimit(1)
                Spacer()
                Text(kindLabel)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(p.audioPill)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(p.audioPill.opacity(0.14), in: Capsule())
            }

            // Gain (`-36 dB` .. `+12 dB`)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(i18n.string("inspector.gain"))
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text(shownGain == 0.0 ? "0.0 dB" : String(format: "%+.1f dB", shownGain))
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(p.muted)
                    Button {
                        controller.updateAudioTrack(id: id) { $0.gainDb = 0.0 }
                    } label: {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            .foregroundStyle(p.muted)
                            .frame(width: 18, height: 18)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.pick(en: "Reset gain", fr: "Réinitialiser le gain", fa: "بازنشانی تقویت صدا"))
                }
                V4SliderView(
                    value: Binding(
                        get: { min(12.0, max(-36.0, track.gainDb)) },
                        set: { rawDb in
                            let snapped = (min(12.0, max(-36.0, rawDb)) * 2.0).rounded() / 2.0
                            controller.updateAudioTrack(id: id, recordUndo: false) { $0.gainDb = snapped }
                        }
                    ),
                    range: -36.0...12.0,
                    palette: p
                ) { editing in
                    if editing {
                        controller.beginCompositionDragUndo()
                    } else {
                        controller.commitCompositionDragUndo()
                    }
                }
            }

            // Fade In (`0.0s` .. `5.0s`)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(i18n.string("settings.audioTrack.fadeIn", fallback: i18n.pick(en: "Fade in", fr: "Fondu d’entrée", fa: "محو شدن ورودی")))
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text(String(format: "%.1fs", fadeInSec))
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(p.muted)
                    Button {
                        controller.updateAudioTrack(id: id) { $0.fadeInMs = 0 }
                    } label: {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            .foregroundStyle(p.muted)
                            .frame(width: 18, height: 18)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.pick(en: "Reset fade in", fr: "Réinitialiser le fondu d’entrée", fa: "بازنشانی محو شدن ورودی"))
                }
                V4SliderView(
                    value: Binding(
                        get: { fadeInSec },
                        set: { rawSec in
                            let clamped = min(5.0, max(0.0, rawSec))
                            let snappedMs = UInt64((clamped * 20.0).rounded()) * 50
                            controller.updateAudioTrack(id: id, recordUndo: false) { $0.fadeInMs = snappedMs }
                        }
                    ),
                    range: 0.0...5.0,
                    palette: p
                ) { editing in
                    if editing {
                        controller.beginCompositionDragUndo()
                    } else {
                        controller.commitCompositionDragUndo()
                    }
                }
            }

            // Fade Out (`0.0s` .. `5.0s`)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(i18n.string("settings.audioTrack.fadeOut", fallback: i18n.pick(en: "Fade out", fr: "Fondu de sortie", fa: "محو شدن خروجی")))
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text(String(format: "%.1fs", fadeOutSec))
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(p.muted)
                    Button {
                        controller.updateAudioTrack(id: id) { $0.fadeOutMs = 0 }
                    } label: {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            .foregroundStyle(p.muted)
                            .frame(width: 18, height: 18)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.pick(en: "Reset fade out", fr: "Réinitialiser le fondu de sortie", fa: "بازنشانی محو شدن خروجی"))
                }
                V4SliderView(
                    value: Binding(
                        get: { fadeOutSec },
                        set: { rawSec in
                            let clamped = min(5.0, max(0.0, rawSec))
                            let snappedMs = UInt64((clamped * 20.0).rounded()) * 50
                            controller.updateAudioTrack(id: id, recordUndo: false) { $0.fadeOutMs = snappedMs }
                        }
                    ),
                    range: 0.0...5.0,
                    palette: p
                ) { editing in
                    if editing {
                        controller.beginCompositionDragUndo()
                    } else {
                        controller.commitCompositionDragUndo()
                    }
                }
            }

            HStack {
                Text(i18n.string("inspector.muted"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { track.muted },
                    set: { val in controller.updateAudioTrack(id: id) { $0.muted = val } }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            HStack {
                Text(i18n.string("settings.audioTrack.loop", fallback: i18n.pick(en: "Loop", fr: "Boucle", fa: "تکرار حلقه")))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { track.loopEnabled },
                    set: { enabled in
                        let totalEndMs = controller.totalDurationSec * 1000.0
                        controller.updateAudioTrack(id: id) { region in
                            region.loopEnabled = enabled
                            if enabled && totalEndMs > region.endMs {
                                region.endMs = totalEndMs
                            }
                        }
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            Button {
                controller.resetAudioTrack(id: id)
            } label: {
                HStack(spacing: 6) {
                    LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                    Text(i18n.string("inspector.resetAudio"))
                }
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(p.fg2)
                .frame(maxWidth: .infinity, minHeight: 34)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
            }
            .buttonStyle(.osPlain)

            deleteElementButton(
                i18n.string("settings.audioTrack.delete", fallback: isFrench ? "Supprimer la piste audio" : "Delete audio track"),
                palette: p
            ) {
                controller.deleteAudioTrack(id: id)
            }
        }
    }

    /// How the annotation appears and disappears. The tags are the core's `TextAnimationKind` names,
    /// and each type offers the core's `TextAnimationKind::choices`: the typewriter needs letters,
    /// and a blur may only fade.
    private func annotationAnimationPicker(
        _ ann: AxcutAnnotationRegionModel,
        palette p: ResolvedThemePalette
    ) -> some View {
        let all: [(tag: String, label: String)] = [
            ("none", i18n.string("settings.textAnimation.none", fallback: "None")),
            ("fade", i18n.string("settings.textAnimation.fade", fallback: "Fade")),
            ("rise", i18n.string("settings.textAnimation.rise", fallback: "Rise")),
            ("pop", i18n.string("settings.textAnimation.pop", fallback: "Pop")),
            ("slide-left", i18n.string("settings.textAnimation.slideLeft", fallback: "Slide")),
            ("typewriter", i18n.string("settings.textAnimation.typewriter", fallback: "Typewriter")),
            ("pulse", i18n.string("settings.textAnimation.pulse", fallback: "Pulse")),
        ]
        let choices = all.filter { choice in
            switch ann.type {
            case .text: return true
            case .image, .figure: return choice.tag != "typewriter"
            case .blur: return choice.tag == "none" || choice.tag == "fade"
            }
        }
        let stored = (ann.style.textAnimation ?? "none").lowercased()
        let current = choices.contains { $0.tag == stored } ? stored : "none"
        return VStack(alignment: .leading, spacing: 6) {
            Text(i18n.string("inspector.animation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                ForEach(choices, id: \.tag) { choice in
                    let active = current == choice.tag
                    Button {
                        controller.updateAnnotationRegion(id: ann.id) { $0.style.textAnimation = choice.tag }
                    } label: {
                        Text(choice.label)
                            .font(.system(size: 11.5, weight: .medium))
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                }
            }
        }
    }

    /// Any colour for an annotation: a hex field and the system colour picker.
    private func customAnnotationColorRow(
        hex css: String,
        palette p: ResolvedThemePalette,
        onPick: @escaping (String) -> Void
    ) -> some View {
        HStack(spacing: 8) {
            Text(i18n.string("inspector.customColor", fallback: i18n.currentLocale.hasPrefix("fr") ? "Couleur personnalisée" : "Custom color"))
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(p.fg2)
            Spacer()
            HexColorField(hex: BackgroundPaletteCatalog.opaqueHex(css: css), onPick: onPick)
            ColorPicker(
                "",
                selection: Binding(
                    get: { BackgroundPaletteCatalog.opaqueHex(css: css).map { BackgroundPaletteCatalog.swiftUIColor(hex: $0) } ?? .clear },
                    set: { newColor in
                        let picked = BackgroundPaletteCatalog.hexString(from: NSColor(newColor))
                        if picked != BackgroundPaletteCatalog.opaqueHex(css: css) { onPick(picked) }
                    }
                ),
                supportsOpacity: false
            )
            .labelsHidden()
            .frame(width: 28, height: 22)
            .osInteractiveCursor()
        }
    }

    // MARK: - Full Annotation Inspector (`Text` | `Arrow` | `Blur` | `Image`, P1-9)

    private func annotationInspectorBody(index idx: Int, palette p: ResolvedThemePalette) -> some View {
        let ann = controller.document.annotations[idx]
        let typeTabs: [(type: AnnotationTypeModel, label: String)] = [
            (.text, i18n.string("inspector.annTypeText")),
            (.figure, i18n.string("inspector.annTypeArrow")),
            (.blur, i18n.string("inspector.annTypeBlur")),
            (.image, i18n.string("inspector.annTypeImage")),
        ]
        let arrowDirs: [(dir: String, glyph: String)] = [
            ("up-left", "↖"), ("up", "↑"), ("up-right", "↗"),
            ("left", "←"), ("right", "→"),
            ("down-left", "↙"), ("down", "↓"), ("down-right", "↘"),
        ]

        return VStack(alignment: .leading, spacing: 12) {
            // 4-tab Annotation Type Selector
            HStack(spacing: 3) {
                ForEach(typeTabs, id: \.type) { item in
                    let active = ann.type == item.type
                    Button {
                        controller.mutate { doc in
                            doc.annotations[idx].type = item.type
                            if item.type == .figure && doc.annotations[idx].figureData == nil {
                                doc.annotations[idx].figureData = FigureDataModel()
                            }
                            if item.type == .blur && doc.annotations[idx].blurData == nil {
                                doc.annotations[idx].blurData = BlurDataModel()
                            }
                        }
                        controller.reanchorAnnotation(id: ann.id, at: ann.startMs / 1000.0)
                    } label: {
                        Text(item.label)
                            .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.muted)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 7))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                }
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 10))

            switch ann.type {
            case .text:
                VStack(alignment: .leading, spacing: 10) {
                    Text(i18n.string("inspector.text")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    TextField(i18n.string("inspector.text"), text: Binding(
                        get: { ann.textContent ?? ann.content },
                        set: { val in
                            controller.mutate {
                                $0.annotations[idx].textContent = val
                                $0.annotations[idx].content = val
                            }
                        }
                    ))
                    .textFieldStyle(.roundedBorder)
                    .osTextCursor()

                    // Bold / Italic / Alignment row
                    HStack(spacing: 5) {
                        let isBold = (ann.style.fontWeight ?? "bold").lowercased() == "bold"
                        let isItalic = (ann.style.fontStyle ?? "normal").lowercased() == "italic"
                        Button {
                            controller.mutate { $0.annotations[idx].style.fontWeight = isBold ? "normal" : "bold" }
                        } label: {
                            Text("B")
                                .font(.system(size: 12, weight: .bold))
                                .foregroundStyle(isBold ? p.fgEmphasis : p.fg2)
                                .frame(width: 32, height: 28)
                                .background(isBold ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(isBold ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            controller.mutate { $0.annotations[idx].style.fontStyle = isItalic ? "normal" : "italic" }
                        } label: {
                            Text("I")
                                .font(.system(size: 12).italic())
                                .foregroundStyle(isItalic ? p.fgEmphasis : p.fg2)
                                .frame(width: 32, height: 28)
                                .background(isItalic ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(isItalic ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)

                        Spacer(minLength: 4)

                        ForEach([
                            ("left", "text.alignleft", i18n.pick(en: "Align left", fr: "Aligner à gauche", fa: "چپ‌چین")),
                            ("center", "text.aligncenter", i18n.pick(en: "Align center", fr: "Centrer", fa: "وسط‌چین")),
                            ("right", "text.alignright", i18n.pick(en: "Align right", fr: "Aligner à droite", fa: "راست‌چین")),
                        ], id: \.0) { align, sym, alignHelp in
                            let active = (ann.style.textAlign ?? "center") == align
                            Button {
                                controller.mutate { $0.annotations[idx].style.textAlign = align }
                            } label: {
                                Image(systemName: sym)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(width: 30, height: 28)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: alignHelp)
                        }
                    }

                    // Text colors
                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.textColor")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 6) {
                            ForEach(annotationColorSwatches, id: \.self) { hex in
                                let active = ann.style.color.lowercased() == hex.lowercased()
                                Button {
                                    controller.mutate { $0.annotations[idx].style.color = hex }
                                } label: {
                                    Circle()
                                        .fill(Color(hex: hex))
                                        .frame(width: 22, height: 22)
                                        .overlay(Circle().stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                                }
                                .buttonStyle(.osPlain)
                            }
                        }
                        customAnnotationColorRow(hex: ann.style.color, palette: p) { hex in
                            controller.updateAnnotationRegion(id: ann.id) { $0.style.color = hex }
                        }
                    }

                    // Background plate (`None` | `Dark` | `Light`)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.backgroundPlate")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 5) {
                            ForEach([
                                ("transparent", i18n.string("inspector.levelNone")),
                                ("rgba(10,13,18,0.76)", i18n.string("inspector.themeDark")),
                                ("rgba(255,255,255,0.88)", i18n.string("inspector.themeLight")),
                            ], id: \.0) { bgVal, label in
                                let cur = ann.style.backgroundColor.lowercased()
                                let active: Bool = {
                                    if bgVal == "transparent" { return cur.isEmpty || cur == "none" || cur == "transparent" }
                                    if bgVal.contains("255,255,255") { return cur.contains("255,255,255") || cur == "#ffffff" || cur == "light" }
                                    // A colour of the user's own is a hex value, and none of the three.
                                    return (cur.hasPrefix("rgb") && !cur.contains("255,255,255")) || cur == "dark"
                                }()
                                Button {
                                    controller.mutate { $0.annotations[idx].style.backgroundColor = bgVal }
                                } label: {
                                    Text(label)
                                        .font(.system(size: 11.5, weight: .medium))
                                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                        .frame(maxWidth: .infinity, minHeight: 28)
                                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.osPlain)
                            }
                        }
                        customAnnotationColorRow(hex: ann.style.backgroundColor, palette: p) { hex in
                            controller.updateAnnotationRegion(id: ann.id) { $0.style.backgroundColor = hex }
                        }
                    }
                }

            case .figure:
                let fig = ann.figureData ?? FigureDataModel()
                VStack(alignment: .leading, spacing: 10) {
                    Text(i18n.string("inspector.arrowDirection")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                        ForEach(arrowDirs, id: \.dir) { item in
                            let active = fig.arrowDirection == item.dir
                            Button {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].figureData ?? FigureDataModel()
                                    updated.arrowDirection = item.dir
                                    doc.annotations[idx].figureData = updated
                                }
                            } label: {
                                Text(item.glyph)
                                    .font(.system(size: 14, weight: .semibold))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }

                    Text(i18n.string("inspector.arrowColor")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach(annotationColorSwatches, id: \.self) { hex in
                            let active = fig.color.lowercased() == hex.lowercased()
                            Button {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].figureData ?? FigureDataModel()
                                    updated.color = hex
                                    doc.annotations[idx].figureData = updated
                                }
                            } label: {
                                Circle()
                                    .fill(Color(hex: hex))
                                    .frame(width: 22, height: 22)
                                    .overlay(Circle().stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                    customAnnotationColorRow(hex: fig.color, palette: p) { hex in
                        controller.updateAnnotationRegion(id: ann.id) { region in
                            var updated = region.figureData ?? FigureDataModel()
                            updated.color = hex
                            region.figureData = updated
                        }
                    }

                    sliderRow(i18n.string("inspector.thickness"), value: Binding(
                        get: { fig.strokeWidth },
                        set: { val in
                            controller.mutate { doc in
                                var updated = doc.annotations[idx].figureData ?? FigureDataModel()
                                updated.strokeWidth = val
                                doc.annotations[idx].figureData = updated
                            }
                        }
                    ), range: 2...16, suffix: "px", scale: 1, palette: p)
                }

            case .blur:
                let blur = ann.blurData ?? BlurDataModel()
                VStack(alignment: .leading, spacing: 10) {
                    Text(i18n.string("inspector.blurStyle")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach([("blur", i18n.string("inspector.blurSmooth")), ("mosaic", i18n.string("inspector.blurMosaic"))], id: \.0) { styleVal, label in
                            let currentType = blur.type.lowercased()
                            let active = currentType == styleVal || (styleVal == "blur" && currentType == "smooth")
                            Button {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].blurData ?? BlurDataModel()
                                    updated.type = styleVal
                                    doc.annotations[idx].blurData = updated
                                }
                            } label: {
                                Text(label)
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }

                    Text(i18n.string("inspector.blurShape")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach([("rectangle", i18n.string("inspector.shapeRect")), ("oval", i18n.string("inspector.shapeOval"))], id: \.0) { shapeVal, label in
                            let active = blur.shape.lowercased() == shapeVal
                            Button {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].blurData ?? BlurDataModel()
                                    updated.shape = shapeVal
                                    doc.annotations[idx].blurData = updated
                                }
                            } label: {
                                Text(label)
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }

                    sliderRow(i18n.string("inspector.blurIntensity"), value: Binding(
                        get: {
                            let raw = blur.intensity
                            let px = raw <= 1.0 ? (raw * 32.0) : raw
                            return min(32.0, max(4.0, px))
                        },
                        set: { val in
                            controller.mutate { doc in
                                var updated = doc.annotations[idx].blurData ?? BlurDataModel()
                                updated.intensity = min(32.0, max(4.0, val))
                                doc.annotations[idx].blurData = updated
                            }
                        }
                    ), range: 4.0...32.0, suffix: "px", scale: 1, resetValue: 12.0, palette: p)
                }

            case .image:
                VStack(alignment: .leading, spacing: 10) {
                    if let path = ann.imageContent, !path.isEmpty,
                       FileManager.default.fileExists(atPath: path),
                       let nsImg = NSImage(contentsOfFile: path) {
                        Image(nsImage: nsImg)
                            .resizable()
                            .scaledToFit()
                            .frame(maxHeight: 110)
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                    }
                    Button {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.png, .jpeg, .image]
                        panel.allowsMultipleSelection = false
                        if panel.runModal() == .OK, let url = panel.url {
                            controller.mutate { doc in
                                doc.annotations[idx].imageContent = url.path
                                doc.annotations[idx].content = url.lastPathComponent
                            }
                        }
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("image-plus", size: 14, strokeWidth: 2.0, fallback: "photo.badge.plus")
                            Text(i18n.string("inspector.chooseImage"))
                        }
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                }
            }

            annotationAnimationPicker(ann, palette: p)

            Divider().overlay(p.borderSoft)

            deleteElementButton(i18n.string("inspector.deleteAnnotation"), palette: p) {
                controller.deleteSelectedElement()
            }
        }
    }

    private func deleteElementButton(_ title: String, palette p: ResolvedThemePalette, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 6) {
                LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                Text(title)
            }
            .font(.system(size: 12.5, weight: .semibold))
            .foregroundStyle(p.danger)
            .frame(maxWidth: .infinity, minHeight: 34)
            .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.35), lineWidth: 1))
        }
        .buttonStyle(.osPlain)
    }

    private func sliderRow(
        _ label: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        suffix: String,
        scale: Double,
        resetValue: Double? = nil,
        undoComposition: Bool = false,
        palette p: ResolvedThemePalette
    ) -> some View {
        let formatted: String = {
            if scale == 1 && (suffix == "x" || suffix == "×") {
                return String(format: "%.2f%@", value.wrappedValue, suffix)
            }
            if scale == 1 && suffix == " dB" {
                return String(format: "%.1f%@", abs(value.wrappedValue) < 0.05 ? 0.0 : value.wrappedValue, suffix)
            }
            return String(format: "%.0f%@", value.wrappedValue * scale, suffix)
        }()
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Text(formatted)
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.muted)
                if let resetValue {
                    Button {
                        if undoComposition {
                            controller.recordUndoCheckpoint()
                        }
                        value.wrappedValue = resetValue
                    } label: {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            .foregroundStyle(p.muted)
                            .frame(width: 18, height: 18)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: "Reset \(label.lowercased())")
                }
            }
            V4SliderView(value: value, range: range, palette: p) { editing in
                guard undoComposition else { return }
                if editing {
                    controller.beginCompositionDragUndo()
                } else {
                    controller.commitCompositionDragUndo()
                }
            }
        }
    }
}

private struct SpeedInspector: View {
    let speed: Double
    let french: Bool
    let onCommit: (Double) -> Void
    @State private var draft = ""
    @FocusState private var editing: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(french ? "Vitesse de lecture" : "Playback speed")
                .font(.subheadline.weight(.semibold))
            HStack(spacing: 4) {
                ForEach([0.5, 1, 1.5, 2, 4], id: \.self) { value in
                    Button {
                        draft = ""
                        editing = false
                        onCommit(value)
                    } label: {
                        Text(AxcutRangeModel.speedLabel(value))
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.osBordered)
                    .tint(speed == value ? Color.accentColor : Color.secondary)
                    .controlSize(.small)
                }
            }
            HStack {
                Text(french ? "Personnalisée" : "Custom speed")
                Spacer()
                TextField(AxcutRangeModel.speedLabel(speed), text: $draft)
                    .multilineTextAlignment(.trailing)
                    .textFieldStyle(.roundedBorder)
                    .osTextCursor()
                    .frame(width: 86)
                    .focused($editing)
                    .onSubmit { editing = false }
                    .onChange(of: editing) { focused in
                        guard !focused else { return }
                        if let value = AxcutRangeModel.parseCustomSpeed(draft) { onCommit(value) }
                        draft = ""
                    }
            }
            Text(french ? "De 0,25× à 16×" : "From 0.25× to 16×")
                .font(.caption)
                .foregroundStyle(!draft.isEmpty && AxcutRangeModel.parseCustomSpeed(draft) == nil
                    ? Color.orange : Color.secondary)
        }
    }
}

public struct V4SliderView: View {
    @Environment(\.layoutDirection) private var layoutDirection
    @Binding var value: Double
    let range: ClosedRange<Double>
    let palette: ResolvedThemePalette
    var onEditingChanged: ((Bool) -> Void)?

    @State private var isDragging: Bool = false

    public init(
        value: Binding<Double>,
        range: ClosedRange<Double>,
        palette: ResolvedThemePalette,
        onEditingChanged: ((Bool) -> Void)? = nil
    ) {
        self._value = value
        self.range = range
        self.palette = palette
        self.onEditingChanged = onEditingChanged
    }

    public static func normalizedFraction(
        locationX: CGFloat,
        width: CGFloat,
        isRTL: Bool = false
    ) -> Double {
        let w = max(16, width)
        let raw = max(0, min(1, Double((locationX - 8) / max(1, w - 16))))
        return isRTL ? (1.0 - raw) : raw
    }

    public static func thumbCenterX(
        value: Double,
        range: ClosedRange<Double>,
        width: CGFloat,
        isRTL: Bool = false
    ) -> CGFloat {
        let w = max(16, width)
        let span = max(1e-6, range.upperBound - range.lowerBound)
        let frac = max(0, min(1, (value - range.lowerBound) / span))
        let visualFrac = isRTL ? (1.0 - frac) : frac
        return CGFloat(visualFrac) * (w - 16) + 8
    }

    public var body: some View {
        let isRTL = (layoutDirection == .rightToLeft)
        GeometryReader { geo in
            let w = max(16, geo.size.width)
            let span = max(1e-6, range.upperBound - range.lowerBound)
            let frac = max(0, min(1, (value - range.lowerBound) / span))
            let thumbX = Self.thumbCenterX(value: value, range: range, width: w, isRTL: isRTL)
            let fillWidth = max(0, CGFloat(frac) * (w - 16) + 8)
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(palette.borderHi)
                    .frame(height: 5)
                Capsule()
                    .fill(palette.brand)
                    .frame(width: fillWidth, height: 5)
                    .offset(x: isRTL ? (w - fillWidth) : 0)
                Circle()
                    .fill(Color.white)
                    .frame(width: 16, height: 16)
                    .shadow(color: .black.opacity(0.35), radius: 2, y: 1)
                    .offset(x: thumbX - 8)
            }
            .frame(height: 18)
            .contentShape(Rectangle())
            .osCursor(isDragging ? .grabActive : .interactive)
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { val in
                        if !isDragging {
                            isDragging = true
                            onEditingChanged?(true)
                        }
                        let f = Self.normalizedFraction(locationX: val.location.x, width: w, isRTL: isRTL)
                        value = range.lowerBound + f * span
                    }
                    .onEnded { _ in
                        if isDragging {
                            isDragging = false
                            onEditingChanged?(false)
                        }
                    }
            )
            // Keep geometry and DragGesture coordinates in one physical LTR space
            // so RTL mirroring always matches pointer hit-testing across macOS versions.
            .environment(\.layoutDirection, .leftToRight)
        }
        .frame(height: 18)
        .accessibilityElement(children: .ignore)
        .accessibilityValue(String(format: "%.2f", value))
    }
}

public struct CropCornerBracketsOverlay: View {
    public init() {}
    public var body: some View {
        GeometryReader { geo in
            let w = geo.size.width
            let h = geo.size.height
            let len: CGFloat = 14
            Path { p in
                // Top-left
                p.move(to: CGPoint(x: 1, y: len)); p.addLine(to: CGPoint(x: 1, y: 1)); p.addLine(to: CGPoint(x: len, y: 1))
                // Top-right
                p.move(to: CGPoint(x: w - len, y: 1)); p.addLine(to: CGPoint(x: w - 1, y: 1)); p.addLine(to: CGPoint(x: w - 1, y: len))
                // Bottom-left
                p.move(to: CGPoint(x: 1, y: h - len)); p.addLine(to: CGPoint(x: 1, y: h - 1)); p.addLine(to: CGPoint(x: len, y: h - 1))
                // Bottom-right
                p.move(to: CGPoint(x: w - len, y: h - 1)); p.addLine(to: CGPoint(x: w - 1, y: h - 1)); p.addLine(to: CGPoint(x: w - 1, y: h - len))
            }
            .stroke(Color.white, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
        }
        .allowsHitTesting(false)
    }
}

/// Non-`timelineSec` value snapshot isolating the floating Inspector glass card from 60Hz playback ticks.
private struct InspectorGlassCardKey: Equatable, Sendable {
    let selection: TimelineSelection?
    let livePillPreview: LiveTimelineSpanPreview?
    let selectedFacet: InspectorFacet
    let showCaptionsSubpane: Bool
    let composition: EditorCompositionSettings
    let outputGain: Float
    let muteRecording: Bool
    let hasRecordedCursor: Bool
    let hasRecordedClicks: Bool
    let recordedCursorTypes: [String]
    let sourceAspectSummary: String?
    let recordingFillMode: RecordingFillMode
    let previewClipCamera: String?
    let totalDurationSec: Double
    let timeline: AxcutTimelineModel
    let annotations: [AxcutAnnotationRegionModel]
    let zoomRanges: [AxcutZoomRegionModel]
    let audioTracks: [AxcutAudioTrackModel]
    let layoutRegions: [LayoutRegionModel]?
    let assets: [AxcutAssetModel]
    let legacyEditor: [String: AnyCodableValue]?
    let transcriptsEmpty: Bool
    let panelWidth: CGFloat?
    let maxAvailableHeight: CGFloat?
    let scrollToBottom: Bool
    let palette: ResolvedThemePalette
    let locale: String
    let onnxSegmentationAvailable: Bool
    let hasWebcamCropThumb: Bool
    let camBgCustomTab: BackgroundKind
    let showFacetHelpPopover: Bool
}

private struct EquatableInspectorGlassCard<Content: View>: View, Equatable {
    let key: InspectorGlassCardKey
    let isDark: Bool
    let solidFill: Color
    let solidBorder: Color
    let content: @MainActor () -> Content

    init(
        key: InspectorGlassCardKey,
        isDark: Bool,
        solidFill: Color,
        solidBorder: Color,
        @ViewBuilder content: @escaping @MainActor () -> Content
    ) {
        self.key = key
        self.isDark = isDark
        self.solidFill = solidFill
        self.solidBorder = solidBorder
        self.content = content
    }

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.key == rhs.key
            && lhs.isDark == rhs.isDark
            && lhs.solidFill == rhs.solidFill
            && lhs.solidBorder == rhs.solidBorder
    }

    var body: some View {
        content()
            .openScreenGlassSurface(
                .popoverChrome,
                cornerRadius: 16,
                isDark: isDark,
                solidFill: solidFill,
                solidBorder: solidBorder,
                shadowRadius: 14,
                shadowY: 6
            )
    }
}

/// Non-`timelineSec` value snapshot isolating the 52px Facet Rail from 60Hz playback ticks.
private struct FloatingFacetRailSnapshot: Equatable, Sendable {
    let inspectorOpen: Bool
    let hasSelection: Bool
    let selectedFacet: InspectorFacet
    let showCursorFacet: Bool
    let clips: [AxcutClipModel]
    let showClipPickerMenu: Bool
    let compactRail: Bool
    let palette: ResolvedThemePalette
    let locale: String
}

private struct FloatingFacetRailView: View, Equatable {
    let snapshot: FloatingFacetRailSnapshot
    let i18n: LocalizationManager
    @Binding var showClipPickerMenu: Bool
    let onSelectFacet: @MainActor (InspectorFacet) -> Void
    let onEditClip: @MainActor (String) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.snapshot == rhs.snapshot
    }

    var body: some View {
        let p = snapshot.palette
        let buttonSide: CGFloat = snapshot.compactRail ? 34 : 40
        let iconSize: CGFloat = snapshot.compactRail ? 15.5 : 17
        let spacing: CGFloat = snapshot.compactRail ? 3 : 4
        VStack(spacing: spacing) {
            railButton(icon: "sliders-horizontal", fallback: "slider.horizontal.3", facet: .effects, help: i18n.string("facet.effects"), buttonSide: buttonSide, iconSize: iconSize, palette: p)
            railButton(icon: "camera", fallback: "camera.viewfinder", facet: .layout, help: i18n.string("facet.layout"), buttonSide: buttonSide, iconSize: iconSize, palette: p)
            railButton(icon: "audio-lines", fallback: "waveform", facet: .audio, help: i18n.string("facet.audio"), buttonSide: buttonSide, iconSize: iconSize, palette: p)
            if snapshot.showCursorFacet {
                railButton(icon: "mouse-pointer-2", fallback: "cursorarrow", facet: .cursor, help: i18n.string("facet.cursor"), buttonSide: buttonSide, iconSize: iconSize, palette: p)
            }
            railButton(icon: "file-text", fallback: "doc.text", facet: .transcript, help: i18n.string("facet.transcript"), buttonSide: buttonSide, iconSize: iconSize, palette: p)

            Button {
                if snapshot.clips.count > 1 {
                    showClipPickerMenu.toggle()
                } else if let first = snapshot.clips.first {
                    onEditClip(first.id)
                }
            } label: {
                LucideIconView("pencil", size: iconSize, strokeWidth: 2.0, fallback: "pencil")
                    .foregroundStyle(p.muted)
                    .frame(width: buttonSide, height: buttonSide)
                    .background(Color.clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.osPlain)
            .disabled(snapshot.clips.isEmpty)
            .help(osNative: i18n.string("inspector.editClip"))
            .popover(isPresented: $showClipPickerMenu, arrowEdge: .leading) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.pickClip"))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(p.muted)
                    ForEach(Array(snapshot.clips.enumerated()), id: \.element.id) { idx, clip in
                        Button {
                            showClipPickerMenu = false
                            onEditClip(clip.id)
                        } label: {
                            HStack {
                                Text("\(i18n.string("inspector.clip")) \(idx + 1)")
                                    .font(.system(size: 12.5, weight: .semibold))
                                    .foregroundStyle(p.fg)
                                Spacer()
                                Text(String(format: "%.1fs–%.1fs", clip.timelineStartSec, clip.timelineEndSec))
                                    .font(.system(size: 11, design: .monospaced))
                                    .foregroundStyle(p.muted)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                    }
                }
                .padding(10)
                .frame(width: 210)
                .openScreenNativePopoverBackground(solidFill: p.surface1)
            }
        }
        .padding(snapshot.compactRail ? 5 : 6)
        .frame(width: p.railW)
        .openScreenGlassSurface(
            .popoverChrome,
            cornerRadius: 16,
            isDark: p.isDark,
            solidFill: p.surface1,
            solidBorder: p.border,
            shadowRadius: 14,
            shadowY: 6
        )
    }

    private func railButton(
        icon: String,
        fallback: String,
        facet: InspectorFacet,
        help: String,
        buttonSide: CGFloat,
        iconSize: CGFloat,
        palette p: ResolvedThemePalette
    ) -> some View {
        let active = snapshot.inspectorOpen
            && !snapshot.hasSelection
            && (snapshot.selectedFacet == facet || (facet == .effects && snapshot.selectedFacet == .background))
        return Button {
            onSelectFacet(facet)
        } label: {
            LucideIconView(icon, size: iconSize, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(active ? p.brand : p.muted)
                .frame(width: buttonSide, height: buttonSide)
                .background(
                    active ? p.accentSoft : Color.clear,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
        }
        .buttonStyle(.osPlain)
        .help(osNative: help)
    }
}

private extension FloatingInspectorView {
    static func parseGradientSpec(_ css: String) -> (angleDeg: Double, startHex: String, endHex: String)? {
        let lower = css.lowercased()
        guard lower.contains("gradient") else { return nil }
        var angle = 135.0
        if let range = lower.range(of: #"(-?\d+(?:\.\d+)?)\s*deg"#, options: .regularExpression),
           let num = Double(lower[range].replacingOccurrences(of: "deg", with: "").trimmingCharacters(in: .whitespaces)) {
            angle = num.truncatingRemainder(dividingBy: 360.0)
            if angle < 0 { angle += 360.0 }
        }
        guard let regex = try? NSRegularExpression(pattern: "#[0-9a-fA-F]{6}") else { return nil }
        let ns = css as NSString
        let matches = regex.matches(in: css, range: NSRange(location: 0, length: ns.length))
        guard let first = matches.first else { return nil }
        let start = ns.substring(with: first.range).uppercased()
        let end = matches.count >= 2 ? ns.substring(with: matches.last!.range).uppercased() : start
        return (angle, start, end)
    }

    static func linearGradient(startHex: String, endHex: String, angleDeg: Double) -> LinearGradient {
        let rad = (angleDeg - 90.0) * .pi / 180.0
        let dx = cos(rad) * 0.5
        let dy = sin(rad) * 0.5
        return LinearGradient(
            colors: [
                BackgroundPaletteCatalog.swiftUIColor(hex: startHex),
                BackgroundPaletteCatalog.swiftUIColor(hex: endHex),
            ],
            startPoint: UnitPoint(x: 0.5 - dx, y: 0.5 - dy),
            endPoint: UnitPoint(x: 0.5 + dx, y: 0.5 + dy)
        )
    }
}

private struct CustomGradientPopoverView: View {
    let startHex: String
    let endHex: String
    let angleDeg: Double
    @ObservedObject var i18n: LocalizationManager
    let p: ResolvedThemePalette
    let onChange: (String, String, Double) -> Void

    private static let quickSwatches: [String] = [
        "#6366F1", "#EC4899", "#0EA5E9", "#10B981", "#F59E0B", "#EF4444", "#8B5CF6", "#111827",
    ]
    private static let quickAngles: [Double] = [90, 135, 180, 270]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(i18n.pick(en: "Gradient creator", fr: "Créateur de dégradé", fa: "سازندهٔ طیف رنگی"))
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(p.fg)
                Spacer()
                Button {
                    onChange(endHex, startHex, angleDeg)
                } label: {
                    Label(i18n.pick(en: "Swap", fr: "Inverser", fa: "جابه‌جایی"), systemImage: "arrow.left.arrow.right")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(p.border, lineWidth: 1))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .osInteractiveCursor()
            }

            // Live gradient preview
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(FloatingInspectorView.linearGradient(startHex: startHex, endHex: endHex, angleDeg: angleDeg))
                .frame(height: 54)
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(p.border, lineWidth: 1))

            // Start color stop
            stopRow(
                label: i18n.pick(en: "Start", fr: "Début", fa: "شروع"),
                hex: startHex,
                onPick: { onChange($0, endHex, angleDeg) }
            )

            // End color stop
            stopRow(
                label: i18n.pick(en: "End", fr: "Fin", fa: "پایان"),
                hex: endHex,
                onPick: { onChange(startHex, $0, angleDeg) }
            )

            // Angle control + quick pills
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(i18n.pick(en: "Angle", fr: "Angle", fa: "زاویه"))
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(p.fg2)
                    Spacer()
                    Text("\(Int(angleDeg.rounded()))°")
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                Slider(
                    value: Binding(
                        get: { angleDeg },
                        set: { onChange(startHex, endHex, $0) }
                    ),
                    in: 0...360,
                    step: 5
                )
                HStack(spacing: 5) {
                    ForEach(Self.quickAngles, id: \.self) { a in
                        let active = abs(angleDeg - a) < 1.0
                        Button {
                            onChange(startHex, endHex, a)
                        } label: {
                            Text("\(Int(a))°")
                                .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 4)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .osInteractiveCursor()
                    }
                }
            }
        }
        .padding(14)
        .frame(width: 268)
        .environment(\.layoutDirection, i18n.layoutDirection)
    }

    private func stopRow(label: String, hex: String, onPick: @escaping (String) -> Void) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                Text(label)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Text(hex.uppercased())
                    .font(.system(size: 10.5, design: .monospaced))
                    .foregroundStyle(p.muted)
                ColorPicker(
                    "",
                    selection: Binding(
                        get: { BackgroundPaletteCatalog.swiftUIColor(hex: hex) },
                        set: { newColor in
                            onPick(BackgroundPaletteCatalog.hexString(from: NSColor(newColor)).uppercased())
                        }
                    ),
                    supportsOpacity: false
                )
                .labelsHidden()
                .frame(width: 26, height: 20)
                .osInteractiveCursor()
            }
            HStack(spacing: 5) {
                ForEach(Self.quickSwatches, id: \.self) { swatch in
                    let active = swatch.caseInsensitiveCompare(hex) == .orderedSame
                    Button {
                        onPick(swatch)
                    } label: {
                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                            .fill(BackgroundPaletteCatalog.swiftUIColor(hex: swatch))
                            .frame(maxWidth: .infinity)
                            .frame(height: 18)
                            .overlay(
                                RoundedRectangle(cornerRadius: 5, style: .continuous)
                                    .stroke(active ? p.brand : Color.white.opacity(0.12), lineWidth: active ? 2 : 0.75)
                            )
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .osInteractiveCursor()
                }
            }
        }
    }
}
