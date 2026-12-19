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
    @State private var webcamCropThumb: NSImage?
    @State private var camBgCustomTab: BackgroundKind = .solid
    @State private var webcamCropPanStart: WebcamCropNormalizedRect?
    @State private var webcamCropCornerStart: WebcamCropNormalizedRect?
    @State private var webcamCropPinchStartZoom: Double?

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

    private let solidSwatches: [String] = [
        "#0f172a", "#18181b", "#1e1b4b", "#064e3b",
        "#7c2d12", "#881337", "#e2e8f0", "#ffffff",
    ]

    private let annotationColorSwatches: [String] = [
        "#ffffff", "#0a0d12", "#10b981", "#3b82f6",
        "#f59e0b", "#ef4444", "#a855f7",
    ]

    private let gradientLabels: [(Int, String, Color, Color, String)] = [
        (0, "Obsidian", Color(hex: "#0a0d12"), Color(hex: "#192030"), "linear-gradient(135deg, #0a0d12 0%, #192030 100%)"),
        (1, "Cobalt", Color(hex: "#0f172a"), Color(hex: "#1e3a8a"), "linear-gradient(135deg, #0f172a 0%, #1e3a8a 100%)"),
        (2, "Emerald", Color(hex: "#064e3b"), Color(hex: "#0f172a"), "linear-gradient(135deg, #064e3b 0%, #0f172a 100%)"),
        (3, "Ultraviolet", Color(hex: "#3b0764"), Color(hex: "#0a0d12"), "linear-gradient(135deg, #3b0764 0%, #0a0d12 100%)"),
    ]

    private let webcamAnchors: [(id: String, symbol: String)] = [
        ("TopLeft", "↖"), ("TopCenter", "↑"), ("TopRight", "↗"),
        ("MiddleLeft", "←"), ("Center", "•"), ("MiddleRight", "→"),
        ("BottomLeft", "↙"), ("BottomCenter", "↓"), ("BottomRight", "↘"),
    ]

    // Exact `WALLPAPER_ORDER` from `src/lib/wallpaper.ts`:
    // [11, 1, 3, 4, 5, 6, 7, 8, 9, 10, 2, 12, 13, 14, 15, 16, 17, 18]
    private let wallpaperNames: [String] = [
        "wallpaper11.jpg", "wallpaper1.jpg", "wallpaper3.jpg", "wallpaper4.jpg",
        "wallpaper5.jpg", "wallpaper6.jpg", "wallpaper7.jpg", "wallpaper8.jpg",
        "wallpaper9.jpg", "wallpaper10.jpg", "wallpaper2.jpg", "wallpaper12.jpg",
        "wallpaper13.jpg", "wallpaper14.jpg", "wallpaper15.jpg", "wallpaper16.jpg",
        "wallpaper17.jpg", "wallpaper18.jpg",
    ]

    private var showingNarration: Bool {
        guard controller.selectedFacet == .transcript && !showCaptionsSubpane else { return false }
        switch controller.selection {
        case nil, .clip: return true
        default: return false
        }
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
            hasSelection: controller.selection != nil,
            selectedFacet: controller.selectedFacet,
            showCursorFacet: controller.hasRecordedCursor || controller.composition.editableCursorEnabled,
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
                            && controller.selection == nil
                            && (controller.selectedFacet == facet || (facet == .effects && controller.selectedFacet == .background))
                        if active {
                            controller.inspectorOpen = false
                        } else {
                            controller.selection = nil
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
            if let selection = controller.selection, !showingNarration {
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
                let fr = i18n.currentLocale.hasPrefix("fr")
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
                .help(osNative: fr ? "Aide du panneau" : "Panel help")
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
            return fr
                ? "Réglez le volume de sortie, coupez le son de la capture ou réinitialisez le mixage audio."
                : "Adjust output gain, mute recording audio, or reset the audio mix."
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
            case .speed: return ("clock", i18n.currentLocale.hasPrefix("fr") ? "Vitesse" : "Speed")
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
                                    LinearGradient(
                                        colors: [gradientLabels[idx % 4].2, gradientLabels[idx % 4].3],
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
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                    ForEach(gradientLabels, id: \.0) { idx, name, c1, c2, css in
                        let active = controller.composition.backgroundGradientIndex == idx
                            || controller.composition.wallpaperValue.caseInsensitiveCompare(css) == .orderedSame
                        Button {
                            controller.mutateComposition { comp in
                                comp.backgroundGradientIndex = idx
                                comp.wallpaperValue = css
                            }
                        } label: {
                            RoundedRectangle(cornerRadius: 8)
                                .fill(LinearGradient(colors: [c1, c2], startPoint: .topLeading, endPoint: .bottomTrailing))
                                .frame(height: 30)
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: name)
                    }
                }
            } else {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    ForEach(solidSwatches, id: \.self) { hex in
                        let active = controller.composition.backgroundColorHex.lowercased() == hex.lowercased()
                        Button {
                            controller.mutateComposition { $0.backgroundColorHex = hex }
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

            // Hide Animation and Blur background when solid Color background is active (P2-16)
            if controller.composition.backgroundKind != .solid {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.animation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach(BackgroundMotion.allCases, id: \.self) { m in
                            let active = controller.composition.backgroundMotion == m
                            let label = (m == .none) ? i18n.string("inspector.levelNone") : m.rawValue.capitalized
                            Button(label) {
                                controller.mutateComposition { $0.backgroundMotion = m }
                            }
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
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

                // Aspect ratio format selector (`Original` + `16:9` / `9:16` / `1:1` / `4:3`)
                VStack(alignment: .leading, spacing: 5) {
                    let isOriginal = controller.composition.isOriginalAspectRatio
                    let originalLabel = i18n.string("settings.effects.formatOriginal", fallback: "Original")
                    Button {
                        controller.mutateComposition { $0.aspectRatio = "native" }
                    } label: {
                        HStack(spacing: 6) {
                            Text(originalLabel)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(isOriginal ? p.fgEmphasis : p.fg2)
                            Spacer(minLength: 4)
                            if let summary = controller.sourceAspectSummary {
                                Text(summary)
                                    .font(.system(size: 10.5, design: .monospaced))
                                    .foregroundStyle(isOriginal ? p.brand : p.muted)
                            }
                        }
                        .padding(.horizontal, 10)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(isOriginal ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(isOriginal ? p.brand : p.border, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)

                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 4), count: 3), spacing: 4) {
                        ForEach(["16:9", "9:16", "1:1", "4:3", "4:5", "21:9"], id: \.self) { ratio in
                            let active = !isOriginal && controller.composition.aspectRatio == ratio
                            Button(ratio) {
                                controller.mutateComposition { $0.aspectRatio = ratio }
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                // Recording fill (`Fit` / `Fill`) wired to `composition.formatFollowCursor`
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        Text(i18n.string("settings.effects.recording", fallback: isFrench ? "Remplissage" : "Recording fill"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        if controller.composition.isOriginalAspectRatio {
                            Text(isFrench ? "Format fixe" : "Fixed format")
                                .font(.system(size: 10.5))
                                .foregroundStyle(p.muted)
                        }
                    }
                    HStack(spacing: 2) {
                        ForEach([
                            (RecordingFillMode.fit, i18n.string("settings.effects.recordingFit", fallback: isFrench ? "Ajuster" : "Fit")),
                            (RecordingFillMode.fill, i18n.string("settings.effects.recordingFill", fallback: isFrench ? "Remplir" : "Fill")),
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
                    .opacity(controller.composition.isOriginalAspectRatio ? 0.65 : 1.0)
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
                            Button(label) {
                                controller.mutateComposition { comp in
                                    comp.frameTheme = themeTag
                                    if comp.framePreset == .windowDark || comp.framePreset == .windowLight {
                                        comp.framePreset = .window
                                    }
                                }
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .padding(.horizontal, 12)
                            .frame(height: 26)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.shadow")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 5) {
                        ForEach(shadowLevels, id: \.tag) { item in
                            let active = controller.composition.shadowLevel == item.tag
                            Button(item.label) {
                                controller.mutateComposition { comp in
                                    comp.shadowLevel = item.tag
                                    comp.shadowIntensity = item.tag == "None" ? 0 : (item.tag == "Light" ? 0.3 : (item.tag == "Strong" ? 0.9 : 0.6))
                                }
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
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
                .foregroundStyle(active ? p.brand : p.fg2)
                .frame(maxWidth: .infinity, minHeight: 36)
                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
        .help(osNative: help)
    }

    private func bgTabButton(_ label: String, kind: BackgroundKind, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.backgroundKind == kind
        return Button(label) {
            controller.mutateComposition { comp in
                comp.backgroundKind = kind
                if kind == .gradient, !comp.wallpaperValue.contains("gradient") {
                    let idx = max(0, min(gradientLabels.count - 1, comp.backgroundGradientIndex))
                    comp.wallpaperValue = gradientLabels[idx].4
                } else if kind == .image,
                          comp.wallpaperValue.hasPrefix("#") || comp.wallpaperValue.contains("gradient") {
                    comp.wallpaperValue = comp.customBackgroundPath ?? "/wallpapers/wallpaper11.jpg"
                }
            }
        }
        .font(.system(size: 12, weight: active ? .semibold : .medium))
        .foregroundStyle(active ? p.fgEmphasis : p.muted)
        .frame(maxWidth: .infinity, minHeight: 28)
        .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 8))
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
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 6) {
                Text(i18n.string("inspector.preset")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                Text(i18n.layoutPresetLabel(controller.composition.layoutPreset))
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
            }
            Text(i18n.string("inspector.entireVideo")).font(.system(size: 11.5)).foregroundStyle(p.muted)

            // 5 visual layout preset tiles
            HStack(spacing: 6) {
                ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                    let active = controller.composition.layoutPreset == preset
                    Button {
                        controller.mutateComposition { $0.layoutPreset = preset }
                    } label: {
                        layoutMiniGlyph(preset, active: active, palette: p)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.layoutPresetLabel(preset))
                }
            }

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

            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("inspector.shadow")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 5) {
                    ForEach(shadowLevels, id: \.tag) { item in
                        let active = controller.composition.webcamShadow == item.tag
                        Button(item.label) {
                            controller.mutateComposition { $0.webcamShadow = item.tag }
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.osPlain)
                    }
                }
            }

            // Camera shape: Circle (50%), Rounded (32%), Square (0%)
            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("inspector.cameraShape")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    ForEach([
                        (WebcamShape.circle, i18n.string("inspector.shapeCircle")),
                        (WebcamShape.rounded, i18n.string("inspector.shapeRounded")),
                        (WebcamShape.square, i18n.string("inspector.shapeSquare")),
                    ], id: \.0) { shape, label in
                        let active = controller.composition.webcamShape == shape
                        Button(label) {
                            controller.mutateComposition { $0.webcamShape = shape }
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.osPlain)
                    }
                }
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

            // 9-Anchor Position grid when Picture in Picture is selected (P2-15)
            if controller.composition.layoutPreset == .pictureInPicture {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("inspector.cameraPosition"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 3), spacing: 5) {
                        ForEach(webcamAnchors, id: \.id) { anchor in
                            let active = controller.composition.webcamAnchor == anchor.id
                            Button(anchor.symbol) {
                                controller.mutateComposition { $0.webcamAnchor = anchor.id }
                            }
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(active ? p.brand : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 26)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6))
                            .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.osPlain)
                        }
                    }
                }
            }

            // Camera background (`Original`/`Cutout`/`Blur`/`Custom`): ONLY shown when ONNX Runtime + model are present (P1-12)
            if services.onnxSegmentationAvailable {
                VStack(alignment: .leading, spacing: 8) {
                    Text(i18n.string("inspector.cameraBackground")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        camBgTile(i18n.string("inspector.camBgOriginal"), tag: "None", icon: "square-dashed", fallback: "square.dashed", palette: p)
                        camBgTile(i18n.string("inspector.camBgCutout"), tag: "Transparent", icon: "user", fallback: "person", palette: p)
                        camBgTile(i18n.string("inspector.camBgBlur"), tag: "Blur", icon: "sun", fallback: "aqi.medium", palette: p)
                        camBgTile(i18n.string("inspector.camBgCustom"), tag: "Custom", icon: "image", fallback: "photo", palette: p)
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
            }

            // Interactive Webcam crop framing box (`lay.framing_crop_interactive`)
            webcamCropFramingSection(palette: p)
        }
    }

    @MainActor
    private func webcamCropFramingSection(palette p: ResolvedThemePalette) -> some View {
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        let comp = controller.composition
        let norm = WebcamCropMath.normalizedRect(
            cropX: comp.webcamCropX,
            cropY: comp.webcamCropY,
            zoom: comp.webcamCropZoom
        )
        let zoomPct = Int((min(3.0, max(1.0, comp.webcamCropZoom)) * 100.0).rounded())

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(i18n.string("inspector.webcamCrop"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg2)
                Spacer()
                Button {
                    webcamCropPanStart = nil
                    webcamCropCornerStart = nil
                    webcamCropPinchStartZoom = nil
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
                let rectX = CGFloat(norm.x) * boxW
                let rectY = CGFloat(norm.y) * boxH
                let rectW = CGFloat(norm.size) * boxW
                let rectH = CGFloat(norm.size) * boxH
                let cropCGRect = CGRect(x: rectX, y: rectY, width: rectW, height: rectH)

                ZStack(alignment: .topLeading) {
                    // Underlying webcam thumbnail or styled framing canvas (raw source coordinates).
                    // SwiftUI `.clipped()`/`.clipShape()` clip painting only, NOT hit-testing; keep
                    // hit-testing disabled on the aspect-filled image so its vertical overflow can
                    // never occlude the `Reset` button above the crop box.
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
                        // Subtle rule-of-thirds lines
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
                                    webcamCropPanStart = norm
                                    controller.beginCompositionDragUndo()
                                }
                                let start = webcamCropPanStart ?? norm
                                let dx = Double(value.translation.width / boxW)
                                let dy = Double(value.translation.height / boxH)
                                let updated = WebcamCropMath.panFromRect(start: start, deltaX: dx, deltaY: dy)
                                controller.composition.webcamCropX = updated.cropX
                                controller.composition.webcamCropY = updated.cropY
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

                    // Four interactive corner drag handles to zoom/scale the framing crop
                    ForEach(WebcamCropCorner.allCases) { corner in
                        let handlePos: CGPoint = {
                            switch corner {
                            case .topLeft: return CGPoint(x: rectX, y: rectY)
                            case .topRight: return CGPoint(x: rectX + rectW, y: rectY)
                            case .bottomLeft: return CGPoint(x: rectX, y: rectY + rectH)
                            case .bottomRight: return CGPoint(x: rectX + rectW, y: rectY + rectH)
                            }
                        }()
                        ZStack {
                            Circle()
                                .fill(Color.white)
                                .frame(width: 9, height: 9)
                                .overlay(Circle().stroke(p.brand, lineWidth: 1.5))
                                .shadow(color: .black.opacity(0.45), radius: 2, y: 1)
                        }
                        .frame(width: 18, height: 18)
                        .contentShape(Rectangle())
                        .osInteractiveCursor()
                        .gesture(
                            DragGesture(minimumDistance: 1, coordinateSpace: .named("webcamCropBox"))
                                .onChanged { value in
                                    if webcamCropCornerStart == nil {
                                        webcamCropCornerStart = norm
                                        controller.beginCompositionDragUndo()
                                    }
                                    let start = webcamCropCornerStart ?? norm
                                    let dx = Double(value.translation.width / boxW)
                                    let dy = Double(value.translation.height / boxH)
                                    let updated = WebcamCropMath.resizeFromCorner(
                                        start: start,
                                        corner: corner,
                                        deltaX: dx,
                                        deltaY: dy
                                    )
                                    controller.composition.webcamCropZoom = updated.zoom
                                    controller.composition.webcamCropX = updated.cropX
                                    controller.composition.webcamCropY = updated.cropY
                                }
                                .onEnded { _ in
                                    webcamCropCornerStart = nil
                                    controller.commitCompositionDragUndo()
                                }
                        )
                        .position(
                            x: min(boxW - 6, max(6, handlePos.x)),
                            y: min(boxH - 6, max(6, handlePos.y))
                        )
                    }

                    // Live zoom percentage badge
                    Text("\(zoomPct)%")
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(Color.black.opacity(0.75), in: Capsule())
                        .padding(8)
                        .frame(width: boxW, height: boxH, alignment: .bottomTrailing)
                        .allowsHitTesting(false)
                }
                .coordinateSpace(name: "webcamCropBox")
                .gesture(
                    MagnificationGesture()
                        .onChanged { scale in
                            if webcamCropPinchStartZoom == nil {
                                webcamCropPinchStartZoom = controller.composition.webcamCropZoom
                                controller.beginCompositionDragUndo()
                            }
                            let baseZoom = webcamCropPinchStartZoom ?? 1.0
                            let proposed = baseZoom * Double(scale)
                            let clamped = WebcamCropMath.clampedPanForZoom(
                                cropX: controller.composition.webcamCropX,
                                cropY: controller.composition.webcamCropY,
                                zoom: proposed
                            )
                            controller.composition.webcamCropZoom = clamped.zoom
                            controller.composition.webcamCropX = clamped.cropX
                            controller.composition.webcamCropY = clamped.cropY
                        }
                        .onEnded { _ in
                            webcamCropPinchStartZoom = nil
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

            // Crop zoom slider (`1.00×` .. `3.00×`)
            sliderRow(
                isFrench ? "Zoom du recadrage" : "Crop zoom",
                value: Binding(
                    get: { controller.composition.webcamCropZoom },
                    set: { newZoom in
                        let clamped = WebcamCropMath.clampedPanForZoom(
                            cropX: controller.composition.webcamCropX,
                            cropY: controller.composition.webcamCropY,
                            zoom: newZoom
                        )
                        controller.composition.webcamCropZoom = clamped.zoom
                        controller.composition.webcamCropX = clamped.cropX
                        controller.composition.webcamCropY = clamped.cropY
                    }
                ),
                range: WebcamCropMath.minZoom...WebcamCropMath.maxZoom,
                suffix: "×",
                scale: 1,
                resetValue: 1.0,
                undoComposition: true,
                palette: p
            )

            Text(i18n.string("inspector.webcamCropHint"))
                .font(.system(size: 11.5))
                .foregroundStyle(p.muted)
        }
    }

    private func zoom3DTiltGlyph(_ preset: Zoom3DTiltPreset, active: Bool, palette p: ResolvedThemePalette) -> some View {
        let strokeColor = active ? p.fgEmphasis : p.muted
        let angle: Double
        let axis: (x: CGFloat, y: CGFloat, z: CGFloat)
        switch preset {
        case .off:
            angle = 0
            axis = (0, 1, 0)
        case .orbit:
            angle = 24
            axis = (0.45, 1.0, 0)
        case .left:
            angle = -28
            axis = (0, 1, 0)
        case .right:
            angle = 28
            axis = (0, 1, 0)
        }
        return RoundedRectangle(cornerRadius: 2.5)
            .stroke(strokeColor, lineWidth: 1.5)
            .background(
                RoundedRectangle(cornerRadius: 2.5)
                    .fill(active ? p.brand.opacity(0.22) : Color.clear)
            )
            .frame(width: 18, height: 11)
            .rotation3DEffect(.degrees(angle), axis: axis, perspective: 0.6)
    }

    private func layoutMiniGlyph(_ preset: LayoutPresetModel, active: Bool, palette p: ResolvedThemePalette) -> some View {
        let accent = active ? p.brand : p.muted.opacity(0.75)
        return ZStack {
            RoundedRectangle(cornerRadius: 3)
                .stroke(accent, lineWidth: 1.2)
                .frame(width: 24, height: 15)
            switch preset {
            case .pictureInPicture:
                Circle().fill(accent).frame(width: 5, height: 5).offset(x: 7, y: 3)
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
    }

    private func camBgTile(_ label: String, tag: String, icon: String, fallback: String, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.webcamBackgroundMode == tag || (tag == "Transparent" && controller.composition.webcamBackgroundMode == "Cutout")
        return Button {
            controller.mutateComposition { $0.webcamBackgroundMode = tag }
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
                                    LinearGradient(
                                        colors: [gradientLabels[idx % 4].2, gradientLabels[idx % 4].3],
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
        return Button(label) {
            camBgCustomTab = kind
        }
        .font(.system(size: 11.5, weight: active ? .semibold : .medium))
        .foregroundStyle(active ? p.fgEmphasis : p.muted)
        .frame(maxWidth: .infinity, minHeight: 24)
        .background(active ? p.surface1 : Color.clear, in: RoundedRectangle(cornerRadius: 7))
        .buttonStyle(.osPlain)
    }

    // MARK: - Audio (`13_inspector_audio.png`)

    private func audioPane(palette p: ResolvedThemePalette) -> some View {
        let rawGainDb = controller.outputGain <= 0.001 ? -12.0 : 20.0 * log10(Double(controller.outputGain))
        let gainDb = min(12.0, max(-12.0, rawGainDb))
        let isFrench = i18n.currentLocale.hasPrefix("fr")
        return VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(i18n.string("inspector.outputLevel")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Text(String(format: "%+.1f dB", abs(gainDb) < 0.05 ? 0.0 : gainDb))
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                V4SliderView(
                    value: Binding(
                        get: { gainDb },
                        set: { db in
                            let clamped = min(12.0, max(-12.0, db))
                            controller.outputGain = Float(pow(10.0, clamped / 20.0))
                            controller.refreshAudioMix(force: true)
                        }
                    ),
                    range: -12.0...12.0,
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
                Text(i18n.string("inspector.muteRecording")).font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.muteRecording },
                    set: {
                        controller.recordUndoCheckpoint()
                        controller.muteRecording = $0
                        controller.refreshAudioMix(force: true)
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            HStack {
                Text(i18n.string("inspector.voiceEnhance", fallback: isFrench ? "Améliorer la voix" : "Voice enhance"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.composition.voiceEnhance },
                    set: { val in controller.mutateComposition { $0.voiceEnhance = val } }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            HStack(spacing: 8) {
                Button {
                    controller.recordUndoCheckpoint()
                    controller.outputGain = 1.0
                    controller.muteRecording = false
                    controller.mutateComposition { $0.voiceEnhance = false }
                    controller.refreshAudioMix(force: true)
                } label: {
                    Text(i18n.string("inspector.resetAudio"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 32)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                Spacer()
            }
        }
    }

    // MARK: - Cursor (`14_inspector_cursor.png`)

    private func cursorPane(palette p: ResolvedThemePalette) -> some View {
        let catalog = CursorAssetCatalog.shared
        let normalizedTheme = catalog.normalizedThemeId(controller.composition.cursorTheme)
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
                        .help(osNative: theme.label)
                    }
                }
            }

            if controller.composition.editableCursorEnabled {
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

                if !recordedTypes.isEmpty {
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
            }

            sliderRow(i18n.string("inspector.size"), value: $controller.composition.cursorScale, range: 1.5...6.0, suffix: "×", scale: 1, resetValue: 3.6, undoComposition: true, palette: p)
            sliderRow(i18n.string("inspector.smoothing"), value: $controller.composition.cursorSmoothing, range: 0...1, suffix: "%", scale: 100, resetValue: 0.3, undoComposition: true, palette: p)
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
                        Button(label) {
                            controller.mutateComposition { $0.cursorClickBounce = level }
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.osPlain)
                    }
                }
            }

            if controller.composition.editableCursorEnabled {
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
        }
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
                let ann = controller.document.annotations[idx]
                VStack(alignment: .leading, spacing: 12) {
                    liveSpanReadoutRow(
                        for: .annotation(id: id),
                        fallbackStartSec: ann.startMs / 1000.0,
                        fallbackEndSec: ann.endMs / 1000.0,
                        palette: p
                    )
                    annotationInspectorBody(index: idx, palette: p)
                }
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
                let isFrench = i18n.currentLocale.hasPrefix("fr")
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
                        Text(i18n.layoutPresetLabel(region.preset))
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                    }
                    HStack(spacing: 6) {
                        ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                            let active = region.preset == preset
                            Button {
                                controller.mutate { doc in
                                    guard var regions = doc.layoutRegions,
                                          let rIdx = regions.firstIndex(where: { $0.id == id }) else { return }
                                    regions[rIdx].preset = preset
                                    doc.layoutRegions = regions
                                }
                            } label: {
                                layoutMiniGlyph(preset, active: active, palette: p)
                                    .frame(maxWidth: .infinity, minHeight: 34)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.layoutPresetLabel(preset))
                        }
                    }
                    deleteElementButton(
                        isFrench ? "Supprimer la région de mise en page" : "Delete layout region",
                        palette: p
                    ) {
                        controller.deleteLayoutRegion(id: id)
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
                        Text(isFrench ? "Échelle personnalisée" : "Custom scale")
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
                        .help(osNative: isFrench ? "Diminuer le zoom" : "Decrease zoom scale")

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
                        .help(osNative: isFrench ? "Augmenter le zoom" : "Increase zoom scale")

                        if zoom.customScale != nil {
                            Button {
                                controller.updateZoomRegion(id: id) { $0.customScale = nil }
                            } label: {
                                LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                    .foregroundStyle(p.muted)
                                    .frame(width: 20, height: 20)
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: isFrench ? "Réinitialiser l’échelle personnalisée" : "Reset custom scale")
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
                            controller.updateZoomRegion(id: id) { $0.rotationPreset = preset.modelValue }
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
                        Button(label) {
                            controller.updateZoomRegion(id: id) { $0.focusMode = modeVal }
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 32)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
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
                        Button(label) {
                            controller.updateZoomRegion(id: id) { $0.hideCursor = shouldHide }
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 32)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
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
            ? (isFrench ? "Musique" : "Music")
            : (isFrench ? "Voix off" : "Voiceover")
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
                    .help(osNative: isFrench ? "Réinitialiser le gain" : "Reset gain")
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
                    Text(i18n.string("settings.audioTrack.fadeIn", fallback: isFrench ? "Fondu d’entrée" : "Fade in"))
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
                    .help(osNative: isFrench ? "Réinitialiser le fondu d’entrée" : "Reset fade in")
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
                    Text(i18n.string("settings.audioTrack.fadeOut", fallback: isFrench ? "Fondu de sortie" : "Fade out"))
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
                    .help(osNative: isFrench ? "Réinitialiser le fondu de sortie" : "Reset fade out")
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
                Text(i18n.string("settings.audioTrack.loop", fallback: isFrench ? "Boucle" : "Loop"))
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
                    Button(item.label) {
                        controller.mutate { doc in
                            doc.annotations[idx].type = item.type
                            if item.type == .figure && doc.annotations[idx].figureData == nil {
                                doc.annotations[idx].figureData = FigureDataModel()
                            }
                            if item.type == .blur && doc.annotations[idx].blurData == nil {
                                doc.annotations[idx].blurData = BlurDataModel()
                            }
                        }
                    }
                    .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                    .foregroundStyle(active ? p.fgEmphasis : p.muted)
                    .frame(maxWidth: .infinity, minHeight: 28)
                    .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 7))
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

                    // Font size presets (`24`, `32`, `48`, `72`)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.fontSize")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 5) {
                            ForEach([24.0, 32.0, 48.0, 72.0], id: \.self) { sz in
                                let active = abs(ann.style.fontSize - sz) < 0.5
                                Button("\(Int(sz))") {
                                    controller.mutate { $0.annotations[idx].style.fontSize = sz }
                                }
                                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 28)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .buttonStyle(.osPlain)
                            }
                        }
                        sliderRow(i18n.string("inspector.size"), value: Binding(
                            get: { ann.style.fontSize },
                            set: { val in controller.mutate { $0.annotations[idx].style.fontSize = val } }
                        ), range: 12...96, suffix: "px", scale: 1, palette: p)
                    }

                    // Bold / Italic / Alignment row
                    HStack(spacing: 5) {
                        let isBold = (ann.style.fontWeight ?? "bold").lowercased() == "bold"
                        let isItalic = (ann.style.fontStyle ?? "normal").lowercased() == "italic"
                        Button("B") {
                            controller.mutate { $0.annotations[idx].style.fontWeight = isBold ? "normal" : "bold" }
                        }
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(isBold ? p.fgEmphasis : p.fg2)
                        .frame(width: 32, height: 28)
                        .background(isBold ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(isBold ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.osPlain)

                        Button("I") {
                            controller.mutate { $0.annotations[idx].style.fontStyle = isItalic ? "normal" : "italic" }
                        }
                        .font(.system(size: 12).italic())
                        .foregroundStyle(isItalic ? p.fgEmphasis : p.fg2)
                        .frame(width: 32, height: 28)
                        .background(isItalic ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(isItalic ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.osPlain)

                        Spacer(minLength: 4)

                        let isFr = i18n.currentLocale.hasPrefix("fr")
                        ForEach([
                            ("left", "text.alignleft", isFr ? "Aligner à gauche" : "Align left"),
                            ("center", "text.aligncenter", isFr ? "Centrer" : "Align center"),
                            ("right", "text.alignright", isFr ? "Aligner à droite" : "Align right"),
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
                                    return !cur.isEmpty && cur != "none" && cur != "transparent" && !cur.contains("255,255,255") && cur != "#ffffff" && cur != "light"
                                }()
                                Button(label) {
                                    controller.mutate { $0.annotations[idx].style.backgroundColor = bgVal }
                                }
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 28)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .buttonStyle(.osPlain)
                            }
                        }
                    }

                    // Text animation (canonical `TextAnimationKind` kebab-case values)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(i18n.string("inspector.textAnimation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        let currentAnim = (ann.style.textAnimation ?? "none").lowercased()
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                            ForEach([
                                ("none", i18n.string("inspector.levelNone")),
                                ("fade", "Fade"),
                                ("rise", "Rise"),
                                ("pop", "Pop"),
                                ("slide-left", "Slide"),
                                ("typewriter", "Type"),
                                ("pulse", "Pulse"),
                            ], id: \.0) { animTag, label in
                                let active = currentAnim == animTag
                                    || (animTag == "slide-left" && currentAnim == "slide")
                                Button(label) {
                                    controller.mutate { $0.annotations[idx].style.textAnimation = animTag }
                                }
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 28)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .buttonStyle(.osPlain)
                            }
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
                            Button(item.glyph) {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].figureData ?? FigureDataModel()
                                    updated.arrowDirection = item.dir
                                    doc.annotations[idx].figureData = updated
                                }
                            }
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(active ? p.brand : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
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
                            Button(label) {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].blurData ?? BlurDataModel()
                                    updated.type = styleVal
                                    doc.annotations[idx].blurData = updated
                                }
                            }
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.osPlain)
                        }
                    }

                    Text(i18n.string("inspector.blurShape")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach([("rectangle", i18n.string("inspector.shapeRect")), ("oval", i18n.string("inspector.shapeOval"))], id: \.0) { shapeVal, label in
                            let active = blur.shape.lowercased() == shapeVal
                            Button(label) {
                                controller.mutate { doc in
                                    var updated = doc.annotations[idx].blurData ?? BlurDataModel()
                                    updated.shape = shapeVal
                                    doc.annotations[idx].blurData = updated
                                }
                            }
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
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

    public var body: some View {
        GeometryReader { geo in
            let w = max(16, geo.size.width)
            let span = max(1e-6, range.upperBound - range.lowerBound)
            let frac = max(0, min(1, (value - range.lowerBound) / span))
            let thumbX = CGFloat(frac) * (w - 16) + 8
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(palette.borderHi)
                    .frame(height: 5)
                Capsule()
                    .fill(palette.brand)
                    .frame(width: max(0, thumbX), height: 5)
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
                        let f = max(0, min(1, Double((val.location.x - 8) / max(1, w - 16))))
                        value = range.lowerBound + f * span
                    }
                    .onEnded { _ in
                        if isDragging {
                            isDragging = false
                            onEditingChanged?(false)
                        }
                    }
            )
        }
        .frame(height: 18)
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
