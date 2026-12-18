import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Floating Inspector Card (`316px`, `maxHeight: 409`) + `52px` Right Facet Rail matching v2.5.0
/// (`09_inspector_composition_top.png` .. `17_selection_zoom.png`) + T-002 Audio AI / TTS / HeyGen controls.
public struct FloatingInspectorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var panelWidth: CGFloat?
    public var scrollToBottom: Bool
    @Binding var showCaptionsSubpane: Bool
    public var onEditClip: (String) -> Void
    public var onOpenAiSettings: () -> Void

    @State private var showClipPickerMenu = false
    @State private var webcamCropThumb: NSImage?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        panelWidth: CGFloat? = nil,
        scrollToBottom: Bool = false,
        showCaptionsSubpane: Binding<Bool> = .constant(false),
        onEditClip: @escaping (String) -> Void = { _ in },
        onOpenAiSettings: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.panelWidth = panelWidth
        self.scrollToBottom = scrollToBottom
        self._showCaptionsSubpane = showCaptionsSubpane
        self.onEditClip = onEditClip
        self.onOpenAiSettings = onOpenAiSettings
    }

    private let solidSwatches: [String] = [
        "#0f172a", "#18181b", "#1e1b4b", "#064e3b",
        "#7c2d12", "#881337", "#e2e8f0", "#ffffff",
    ]

    private let gradientLabels: [(Int, String, Color, Color)] = [
        (0, "Obsidian", Color(hex: "#0a0d12"), Color(hex: "#192030")),
        (1, "Cobalt", Color(hex: "#0f172a"), Color(hex: "#1e3a8a")),
        (2, "Emerald", Color(hex: "#064e3b"), Color(hex: "#0f172a")),
        (3, "Ultraviolet", Color(hex: "#3b0764"), Color(hex: "#0a0d12")),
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
        case nil, .clip, .trim: return true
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
        HStack(alignment: .top, spacing: 10) {
            if controller.inspectorOpen {
                VStack(spacing: 0) {
                    if let selection = controller.selection, !showingNarration {
                        selectionHeader(selection, palette: p)
                        Rectangle().fill(p.borderSoft).frame(height: 1)
                        ScrollView {
                            VStack(alignment: .leading, spacing: 14) {
                                selectionInspectorBody(selection, palette: p)
                            }
                            .padding(16)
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
                            }
                        }
                    }
                }
                .frame(width: panelWidth ?? (showingNarration ? 434 : p.inspectorW), alignment: .top)
                .frame(maxHeight: showingNarration ? .infinity : (isCompactAutoHeightPane ? nil : 409), alignment: .top)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).stroke(p.border, lineWidth: 1))
                .shadow(color: .black.opacity(p.isDark ? 0.35 : 0.08), radius: 14, y: 6)
            }

            // Floating 52px Right Facet Rail (`x=1366..1418, y=77..339`, 6 buttons, NO separate Captions rail button)
            VStack(spacing: 4) {
                railButton(icon: "sliders-horizontal", fallback: "slider.horizontal.3", facet: .effects, help: "Composition", palette: p)
                railButton(icon: "camera", fallback: "camera.viewfinder", facet: .layout, help: "Camera layout", palette: p)
                railButton(icon: "audio-lines", fallback: "waveform", facet: .audio, help: "Audio", palette: p)
                if controller.hasRecordedCursor || controller.composition.editableCursorEnabled {
                    railButton(icon: "mouse-pointer-2", fallback: "cursorarrow", facet: .cursor, help: "Cursor", palette: p)
                }
                railButton(icon: "file-text", fallback: "doc.text", facet: .transcript, help: "Transcript & captions", palette: p)

                Button {
                    let clips = controller.document.timeline.clips
                    if clips.count > 1 {
                        showClipPickerMenu.toggle()
                    } else if let first = clips.first {
                        onEditClip(first.id)
                    }
                } label: {
                    LucideIconView("pencil", size: 17, strokeWidth: 2.0, fallback: "pencil")
                        .foregroundStyle(p.muted)
                        .frame(width: 38, height: 38)
                        .background(Color.clear, in: RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .disabled(controller.document.timeline.clips.isEmpty)
                .help("Edit clip")
                .popover(isPresented: $showClipPickerMenu, arrowEdge: .leading) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Pick a clip to edit")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(p.muted)
                        ForEach(Array(controller.document.timeline.clips.enumerated()), id: \.element.id) { idx, clip in
                            Button {
                                showClipPickerMenu = false
                                onEditClip(clip.id)
                            } label: {
                                HStack {
                                    Text("Clip \(idx + 1)")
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
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(10)
                    .frame(width: 210)
                    .background(p.surface1)
                }
            }
            .padding(7)
            .frame(width: p.railW)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(p.border, lineWidth: 1))
            .shadow(color: .black.opacity(p.isDark ? 0.35 : 0.08), radius: 14, y: 6)
        }
        .padding(.top, 19)
        .padding(.trailing, 20)
        .onAppear { loadWebcamCropThumbIfNeeded() }
        .onChange(of: controller.previewClip?.camera) { _ in
            webcamCropThumb = nil
            loadWebcamCropThumbIfNeeded()
        }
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

    private func railButton(icon: String, fallback: String, facet: InspectorFacet, help: String, palette p: ResolvedThemePalette) -> some View {
        let active = controller.inspectorOpen && controller.selection == nil && (controller.selectedFacet == facet || (facet == .effects && controller.selectedFacet == .background))
        return Button {
            if active {
                controller.inspectorOpen = false
            } else {
                controller.selection = nil
                controller.selectedFacet = facet
                if facet != .transcript { showCaptionsSubpane = false }
                controller.inspectorOpen = true
            }
        } label: {
            LucideIconView(icon, size: 17, strokeWidth: 2.0, fallback: fallback)
                .foregroundStyle(active ? p.brand : p.muted)
                .frame(width: 38, height: 38)
                .background(active ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 10))
        }
        .buttonStyle(.plain)
        .help(help)
    }

    private func facetHeader(palette p: ResolvedThemePalette) -> some View {
        let isCaptions = controller.selectedFacet == .transcript && showCaptionsSubpane
        let title: String = {
            if isCaptions { return i18n.string("facet.captions") }
            switch controller.selectedFacet {
            case .effects, .background: return "Composition"
            case .layout: return "Camera layout"
            case .audio: return "Audio"
            case .cursor: return "Cursor"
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
                .buttonStyle(.plain)
                .fixedSize()
            }

            if isCaptions {
                Button {
                    showCaptionsSubpane = false
                } label: {
                    LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 26, height: 26)
                }
                .buttonStyle(.plain)
                .help("Back to transcript")
            } else {
                Image(systemName: "questionmark.circle")
                    .font(.system(size: 14))
                    .foregroundStyle(p.muted)
                    .frame(width: 24, height: 24)
            }

            Button {
                controller.inspectorOpen = false
            } label: {
                LucideIconView("chevron-right", size: 15, strokeWidth: 2.0, fallback: "chevron.right")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.plain)
            .help("Collapse inspector")
        }
        .padding(.horizontal, 16)
        .frame(height: 54)
    }

    private func selectionHeader(_ selection: TimelineSelection, palette p: ResolvedThemePalette) -> some View {
        let (icon, title): (String, String) = {
            switch selection {
            case .zoom: return ("zoom-in", "Zoom")
            case .annotation: return ("message-square", "Annotation")
            case .audioTrack: return ("music", "Audio Track")
            case .clip: return ("film", "Clip")
            case .trim: return ("scissors", "Trim")
            case .speed: return ("clock", i18n.currentLocale.hasPrefix("fr") ? "Vitesse" : "Speed")
            default: return ("sliders-horizontal", "Selection")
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
            .buttonStyle(.plain)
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
                openSettings: onOpenAiSettings
            )
        }
    }

    // MARK: - Composition (`09_inspector_composition_top.png` & `10_inspector_composition_bottom.png`)

    private func compositionPane(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 15) {
            Text("Background")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            HStack(spacing: 2) {
                bgTabButton("Image", kind: .image, palette: p)
                bgTabButton("Gradient", kind: .gradient, palette: p)
                bgTabButton("Color", kind: .solid, palette: p)
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 11))

            if controller.composition.backgroundKind == .image {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    Button {
                        // Upload custom image
                    } label: {
                        ZStack {
                            Color.clear
                                .aspectRatio(1, contentMode: .fit)
                            LucideIconView("image-plus", size: 13, strokeWidth: 1.9, fallback: "photo.badge.plus")
                                .foregroundStyle(p.muted)
                        }
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [3])))
                    }
                    .buttonStyle(.plain)

                    ForEach(Array(wallpaperNames.enumerated()), id: \.offset) { idx, wp in
                        let val = "/wallpapers/\(wp)"
                        let active = controller.composition.wallpaperValue == val
                        Button {
                            controller.composition.wallpaperValue = val
                            controller.composition.backgroundGradientIndex = idx % 4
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
                        .buttonStyle(.plain)
                    }
                }
            } else if controller.composition.backgroundKind == .gradient {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 4), spacing: 5) {
                    ForEach(gradientLabels, id: \.0) { idx, name, c1, c2 in
                        let active = controller.composition.backgroundGradientIndex == idx
                        Button {
                            controller.composition.backgroundGradientIndex = idx
                        } label: {
                            RoundedRectangle(cornerRadius: 8)
                                .fill(LinearGradient(colors: [c1, c2], startPoint: .topLeading, endPoint: .bottomTrailing))
                                .frame(height: 30)
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.plain)
                        .help(name)
                    }
                }
            } else {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    ForEach(solidSwatches, id: \.self) { hex in
                        let active = controller.composition.backgroundColorHex.lowercased() == hex.lowercased()
                        Button {
                            controller.composition.backgroundColorHex = hex
                        } label: {
                            RoundedRectangle(cornerRadius: 6)
                                .fill(Color(hex: hex))
                                .aspectRatio(1, contentMode: .fit)
                                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Animation").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    ForEach(BackgroundMotion.allCases, id: \.self) { m in
                        let active = controller.composition.backgroundMotion == m
                        Button(m.rawValue.capitalized) {
                            controller.composition.backgroundMotion = m
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            sliderRow("Blur background", value: $controller.composition.backgroundBlur, range: 0...1, suffix: "%", scale: 100, palette: p)

            Rectangle().fill(p.borderSoft).frame(height: 1)

            // Frame section (`10_inspector_composition_bottom.png`)
            VStack(alignment: .leading, spacing: 10) {
                Text("Frame").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)

                // Format row
                HStack(spacing: 4) {
                    ForEach(["16:9", "9:16", "1:1", "4:3"], id: \.self) { ratio in
                        let active = controller.composition.aspectRatio == ratio
                        Button(ratio) {
                            controller.composition.aspectRatio = ratio
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }

                // 5 Frame style tiles (`None`, `Window`, `Laptop`, `Phone`, `Monitor`)
                HStack(spacing: 6) {
                    frameTile(.none, icon: "square-dashed", fallback: "square.dashed", palette: p)
                    frameTile(.window, icon: "app-window", fallback: "macwindow", palette: p)
                    frameTile(.laptop, icon: "laptop", fallback: "laptopcomputer", palette: p)
                    frameTile(.phone, icon: "smartphone", fallback: "iphone", palette: p)
                    frameTile(.monitor, icon: "monitor", fallback: "display", palette: p)
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text("Shadow").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                    HStack(spacing: 5) {
                        ForEach(["None", "Light", "Medium", "Strong"], id: \.self) { lvl in
                            let active = controller.composition.shadowLevel == lvl
                            Button(lvl) {
                                controller.composition.shadowLevel = lvl
                                controller.composition.shadowIntensity = lvl == "None" ? 0 : (lvl == "Light" ? 0.3 : (lvl == "Strong" ? 0.9 : 0.6))
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 28)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.plain)
                        }
                    }
                }

                sliderRow("Padding", value: $controller.composition.padding, range: 0...100, suffix: "%", scale: 1, resetValue: 50, palette: p)
                sliderRow("Roundness", value: $controller.composition.cornerRadius, range: 0...64, suffix: "px", scale: 1, resetValue: 40, palette: p)
            }

            Rectangle().fill(p.borderSoft).frame(height: 1)

            VStack(alignment: .leading, spacing: 8) {
                Text("Motion").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                sliderRow("Motion blur", value: $controller.composition.motionBlur, range: 0...1, suffix: "%", scale: 100, resetValue: 0.2, palette: p)
            }
        }
    }

    private func frameTile(_ preset: FramePreset, icon: String, fallback: String, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.framePreset == preset
        return Button {
            controller.composition.framePreset = preset
        } label: {
            LucideIconView(icon, size: 16, strokeWidth: 1.9, fallback: fallback)
                .foregroundStyle(active ? p.brand : p.fg2)
                .frame(maxWidth: .infinity, minHeight: 36)
                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }

    private func bgTabButton(_ label: String, kind: BackgroundKind, palette p: ResolvedThemePalette) -> some View {
        let active = controller.composition.backgroundKind == kind
        return Button(label) {
            controller.composition.backgroundKind = kind
        }
        .font(.system(size: 12, weight: active ? .semibold : .medium))
        .foregroundStyle(active ? p.fgEmphasis : p.muted)
        .frame(maxWidth: .infinity, minHeight: 28)
        .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 8))
        .buttonStyle(.plain)
    }

    // MARK: - Camera Layout & Framing (`11_inspector_camera_top.png` & `12_inspector_camera_cutout_bottom.png`)

    private func cameraLayoutPane(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 6) {
                Text("Preset").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                Text(controller.composition.layoutPreset.rawValue.replacingOccurrences(of: "-", with: " ").capitalized)
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
            }
            Text("Entire video").font(.system(size: 11.5)).foregroundStyle(p.muted)

            // 5 visual layout preset tiles
            HStack(spacing: 6) {
                ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                    let active = controller.composition.layoutPreset == preset
                    Button {
                        controller.composition.layoutPreset = preset
                    } label: {
                        layoutMiniGlyph(preset, active: active, palette: p)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
            }

            Text("Webcam settings · entire video")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.fg2)

            Toggle("Mirror webcam", isOn: $controller.composition.webcamMirror)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
                .font(.system(size: 12.5)).foregroundStyle(p.fg)

            Toggle("Shrink on zoom", isOn: $controller.composition.webcamReactiveZoom)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
                .font(.system(size: 12.5)).foregroundStyle(p.fg)

            VStack(alignment: .leading, spacing: 6) {
                Text("Shadow").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 5) {
                    ForEach(["None", "Light", "Medium", "Strong"], id: \.self) { lvl in
                        let active = controller.composition.webcamShadow == lvl
                        Button(lvl) {
                            controller.composition.webcamShadow = lvl
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Camera shape").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    ForEach([WebcamShape.rounded, WebcamShape.square], id: \.self) { shape in
                        let active = controller.composition.webcamShape == shape
                        Button(shape == .rounded ? "Circle" : "Square") {
                            controller.composition.webcamShape = shape
                        }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            sliderRow("Camera size", value: $controller.composition.webcamSize, range: 0.12...0.45, suffix: "%", scale: 100, palette: p)

            // Camera background (`12_inspector_camera_cutout_bottom.png`)
            VStack(alignment: .leading, spacing: 6) {
                Text("Camera background").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 6) {
                    camBgTile("Original", tag: "None", icon: "square-dashed", fallback: "square.dashed", palette: p)
                    camBgTile("Cutout", tag: "Transparent", icon: "user", fallback: "person", palette: p)
                    camBgTile("Blur", tag: "Blur", icon: "sun", fallback: "aqi.medium", palette: p)
                    camBgTile("Custom", tag: "Custom", icon: "image", fallback: "photo", palette: p)
                }
            }

            // Webcam crop box (`12_inspector_camera_cutout_bottom.png`)
            VStack(alignment: .leading, spacing: 6) {
                Text("Webcam crop").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                ZStack(alignment: .bottomTrailing) {
                    if let thumb = webcamCropThumb {
                        Image(nsImage: thumb)
                            .resizable()
                            .scaledToFill()
                    } else {
                        Color(hex: "#263c5e")
                    }
                    // 4 white corner crop handles
                    CropCornerBracketsOverlay()
                    Text("100%")
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(Color.black.opacity(0.75), in: Capsule())
                        .padding(8)
                }
                .frame(height: 136)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color.white.opacity(0.65), lineWidth: 1.5))

                Text("Drag the frame to move it, or a corner to zoom.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
            }
        }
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
            controller.composition.webcamBackgroundMode = tag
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
        .buttonStyle(.plain)
    }

    // MARK: - Audio (`13_inspector_audio.png`)

    private func audioPane(palette p: ResolvedThemePalette) -> some View {
        let gainDb = controller.outputGain <= 0.001 ? -60.0 : 20.0 * log10(Double(controller.outputGain))
        return VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Output level").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Text(String(format: "%.1f dB", abs(gainDb) < 0.05 ? 0.0 : gainDb))
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                V4SliderView(
                    value: Binding(
                        get: { Double(controller.outputGain) },
                        set: { controller.outputGain = Float($0); controller.refreshAudioMix() }
                    ),
                    range: 0...2.0,
                    palette: p
                )
            }

            HStack {
                Text("Mute recording").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { controller.muteRecording },
                    set: { controller.muteRecording = $0; controller.refreshAudioMix() }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
            }

            HStack(spacing: 8) {
                Button {
                    controller.outputGain = 1.0
                    controller.muteRecording = false
                    controller.refreshAudioMix()
                } label: {
                    Text("Reset audio")
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 32)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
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
                Text("Show cursor").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: $controller.composition.editableCursorEnabled)
                    .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
            }

            HStack {
                Text("Auto-hide when inactive").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                Spacer()
                Toggle("", isOn: $controller.composition.cursorAutoHide)
                    .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("Cursor style").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 6) {
                    ForEach(catalog.themes) { theme in
                        let active = normalizedTheme == theme.id
                        Button {
                            controller.composition.cursorTheme = theme.id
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
                        .buttonStyle(.plain)
                        .help(theme.label)
                    }
                }
            }

            if controller.composition.editableCursorEnabled {
                HStack {
                    Text("3D cursor").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: $controller.composition.cursor3D)
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                }

                if !recordedTypes.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Cursor types").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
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
                            .help("Arrow")

                            ForEach(recordedTypes, id: \.self) { shape in
                                let shown = !controller.composition.cursorAsArrow.contains(shape)
                                Button {
                                    if shown {
                                        if !controller.composition.cursorAsArrow.contains(shape) {
                                            controller.composition.cursorAsArrow.append(shape)
                                        }
                                    } else {
                                        controller.composition.cursorAsArrow.removeAll { $0 == shape }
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
                                .buttonStyle(.plain)
                                .help(shown ? shape : "\(shape) (drawn as arrow)")
                            }
                        }
                    }
                }
            }

            sliderRow("Size", value: $controller.composition.cursorScale, range: 1.5...6.0, suffix: "×", scale: 1, resetValue: 3.6, palette: p)
            sliderRow("Smoothing", value: $controller.composition.cursorSmoothing, range: 0...1, suffix: "%", scale: 100, resetValue: 0.3, palette: p)
            sliderRow("Motion blur", value: $controller.composition.cursorMotionBlur, range: 0...1, suffix: "%", scale: 100, resetValue: 0.35, palette: p)

            VStack(alignment: .leading, spacing: 6) {
                Text("Click bounce").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                HStack(spacing: 5) {
                    ForEach([(0.0, "None"), (1.0, "Light"), (2.0, "Strong")], id: \.0) { level, label in
                        let active = abs(controller.composition.cursorClickBounce - level) < 0.05
                        Button(label) {
                            controller.composition.cursorClickBounce = level
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            if controller.composition.editableCursorEnabled {
                HStack {
                    Text("Click impact").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                    Spacer()
                    Toggle("", isOn: $controller.composition.clickImpact)
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                }

                if controller.hasRecordedClicks {
                    HStack {
                        Text("Mouse clicks").font(.system(size: 12.5, weight: .medium)).foregroundStyle(p.fg2)
                        Spacer()
                        Toggle("", isOn: $controller.composition.cursorClickSound)
                            .labelsHidden().toggleStyle(.switch).controlSize(.small).tint(p.brand)
                    }
                    if controller.composition.cursorClickSound {
                        sliderRow("Click volume", value: $controller.composition.cursorClickSoundGainDb, range: -24.0...0.0, suffix: " dB", scale: 1, resetValue: 0.0, palette: p)
                    }
                }
            }
        }
    }

    // MARK: - Selection Inspector (`17_selection_zoom.png`)

    @ViewBuilder
    private func selectionInspectorBody(_ selection: TimelineSelection, palette p: ResolvedThemePalette) -> some View {
        switch selection {
        case let .zoom(id):
            if let idx = controller.document.zoomRanges.firstIndex(where: { $0.id == id }) {
                let zoom = controller.document.zoomRanges[idx]
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Zoom level").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 6) {
                            ForEach([(UInt8(2), "1.5×"), (UInt8(3), "1.8×"), (UInt8(4), "2.2×"), (UInt8(5), "")], id: \.0) { depth, label in
                                let active = zoom.depth == depth
                                Button {
                                    controller.mutate { $0.zoomRanges[idx].depth = depth }
                                } label: {
                                    Text(label)
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                        .frame(maxWidth: .infinity, minHeight: 32)
                                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) {
                            Text("3D camera").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                            Text("Off").font(.system(size: 12)).foregroundStyle(p.muted)
                        }
                        HStack(spacing: 6) {
                            ForEach(0..<4, id: \.self) { tiltIdx in
                                let active = tiltIdx == 0
                                RoundedRectangle(cornerRadius: 8)
                                    .fill(active ? p.accentSoft : p.surface2)
                                    .frame(maxWidth: .infinity, minHeight: 34)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 8)
                                            .stroke(active ? p.brand : p.border, lineWidth: 1)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 2)
                                            .stroke(active ? p.fgEmphasis : p.muted, lineWidth: 1.4)
                                            .frame(width: 16, height: 10)
                                    )
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Focus mode").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 6) {
                            ForEach([("manual", "Manual"), ("auto", "Auto")], id: \.0) { modeVal, label in
                                let active = (zoom.focusMode ?? "manual") == modeVal
                                Button(label) {
                                    controller.mutate { $0.zoomRanges[idx].focusMode = modeVal }
                                }
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 32)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Cursor").font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                        HStack(spacing: 6) {
                            ForEach([(true, "Visible"), (false, "Hidden")], id: \.0) { vis, label in
                                let active = controller.composition.editableCursorEnabled == vis
                                Button(label) {
                                    controller.composition.editableCursorEnabled = vis
                                }
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 32)
                                .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    Button {
                        controller.mutate { $0.zoomRanges[idx].focus = ZoomFocusModel(cx: 0.5, cy: 0.5) }
                    } label: {
                        Text("Reset focus point")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                }
            }

        case let .annotation(id):
            if let idx = controller.document.annotations.firstIndex(where: { $0.id == id }) {
                let ann = controller.document.annotations[idx]
                VStack(alignment: .leading, spacing: 10) {
                    if ann.type == .text {
                        TextField("Text", text: Binding(
                            get: { ann.textContent ?? ann.content },
                            set: { val in
                                controller.mutate {
                                    $0.annotations[idx].textContent = val
                                    $0.annotations[idx].content = val
                                }
                            }
                        ))
                        .textFieldStyle(.roundedBorder)
                    }
                    sliderRow("Font size", value: Binding(
                        get: { ann.style.fontSize },
                        set: { val in controller.mutate { $0.annotations[idx].style.fontSize = val } }
                    ), range: 12...96, suffix: "px", scale: 1, palette: p)
                }
            }

        case let .speed(index):
            if controller.document.timeline.speedRanges.indices.contains(index) {
                SpeedInspector(
                    speed: controller.document.timeline.speedRanges[index].playbackSpeed,
                    french: i18n.currentLocale.hasPrefix("fr")
                ) { speed in
                    controller.setSpeed(at: index, speed: speed)
                }
                .id(index)
            }

        case let .audioTrack(id):
            if let idx = controller.document.audioTracks.firstIndex(where: { $0.id == id }) {
                let track = controller.document.audioTracks[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text(track.label).font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
                    Toggle("Muted", isOn: Binding(
                        get: { track.muted },
                        set: { val in controller.mutate { $0.audioTracks[idx].muted = val } }
                    ))
                    sliderRow("Gain", value: Binding(
                        get: { track.gainDb },
                        set: { val in controller.mutate { $0.audioTracks[idx].gainDb = val } }
                    ), range: -30...12, suffix: "dB", scale: 1, palette: p)
                }
            }

        case let .clip(id):
            if let idx = controller.document.timeline.clips.firstIndex(where: { $0.id == id }) {
                let clip = controller.document.timeline.clips[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("Clip: \(clip.reason)").font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
                    Button("Open Crop & Trim Editor…") {
                        onEditClip(clip.id)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(p.brand)
                    Picker("Rotation", selection: Binding(
                        get: { clip.rotation ?? 0 },
                        set: { val in controller.mutate { $0.timeline.clips[idx].rotation = (val == 180 ? 180 : nil) } }
                    )) {
                        Text("0°").tag(UInt16(0))
                        Text("180°").tag(UInt16(180))
                    }
                    .pickerStyle(.segmented)
                }
            }

        case let .trim(id):
            if let trim = controller.document.timeline.trimRanges.first(where: { $0.id == id }) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(String(format: "%.2fs of source hidden", max(0, trim.endSec - trim.startSec)))
                        .font(.caption)
                        .foregroundStyle(p.muted)
                    Button("Restore Segment") {
                        controller.deleteSelectedElement()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(p.brand)
                }
            }

        default:
            Text("Selected region properties")
                .font(.caption)
                .foregroundStyle(p.muted)
        }
    }

    private func sliderRow(
        _ label: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        suffix: String,
        scale: Double,
        resetValue: Double? = nil,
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
                        value.wrappedValue = resetValue
                    } label: {
                        LucideIconView("rotate-ccw", size: 11, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            .foregroundStyle(p.muted)
                            .frame(width: 18, height: 18)
                    }
                    .buttonStyle(.plain)
                    .help("Reset \(label.lowercased())")
                }
            }
            V4SliderView(value: value, range: range, palette: p)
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
                    .buttonStyle(.bordered)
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
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { val in
                        let f = max(0, min(1, Double((val.location.x - 8) / max(1, w - 16))))
                        value = range.lowerBound + f * span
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
