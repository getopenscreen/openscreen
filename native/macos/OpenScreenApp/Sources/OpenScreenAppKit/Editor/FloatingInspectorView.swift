import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Floating Inspector Card (`316px`) + `52px` Right Facet Rail matching v2.5.0
/// (`09_inspector_composition_top.png` .. `17_selection_zoom.png`) + T-002 Audio AI / TTS / HeyGen controls.
public struct FloatingInspectorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onEditClip: (String) -> Void
    public var onOpenAiSettings: () -> Void

    @State private var showClipPickerMenu = false
    @State private var ttsScriptDraft: String = "Welcome to OpenScreen native macOS studio."
    @State private var ttsStatusNote: String?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        onEditClip: @escaping (String) -> Void = { _ in },
        onOpenAiSettings: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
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

    private let wallpaperNames: [String] = [
        "wallpaper1.jpg", "wallpaper2.jpg", "wallpaper3.jpg", "wallpaper4.jpg",
        "wallpaper5.jpg", "wallpaper6.jpg", "wallpaper7.jpg", "wallpaper8.jpg",
        "wallpaper9.jpg", "wallpaper10.jpg", "wallpaper11.jpg", "wallpaper12.jpg",
        "wallpaper13.jpg", "wallpaper14.jpg", "wallpaper15.jpg",
    ]

    private let cursorThemes: [String] = ["default", "macos", "dark", "glass", "neon"]
    private let camAnchors: [String] = ["TopLeft", "Top", "TopRight", "Left", "Right", "BottomLeft", "Bottom", "BottomRight"]

    public var body: some View {
        let p = services.palette
        HStack(alignment: .top, spacing: 10) {
            if controller.inspectorOpen {
                VStack(spacing: 0) {
                    if let selection = controller.selection {
                        selectionHeader(palette: p)
                        Divider().overlay(p.borderSoft)
                        ScrollView {
                            VStack(alignment: .leading, spacing: 14) {
                                selectionInspectorBody(selection, palette: p)
                            }
                            .padding(16)
                        }
                    } else {
                        facetHeader(palette: p)
                        Divider().overlay(p.borderSoft)
                        ScrollView {
                            VStack(alignment: .leading, spacing: 14) {
                                facetBody(controller.selectedFacet, palette: p)
                            }
                            .padding(16)
                        }
                    }
                }
                .frame(width: p.inspectorW)
                .frame(maxHeight: 409)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(p.border, lineWidth: 1))
                .shadow(color: .black.opacity(p.isDark ? 0.35 : 0.08), radius: 14, y: 6)
            }

            // Floating 52px Right Facet Rail
            VStack(spacing: 4) {
                railButton(icon: "sliders-horizontal", fallback: "slider.horizontal.3", facet: .effects, help: "Composition", palette: p)
                railButton(icon: "camera", fallback: "camera.viewfinder", facet: .layout, help: "Camera layout", palette: p)
                railButton(icon: "audio-lines", fallback: "waveform", facet: .audio, help: "Audio", palette: p)
                if controller.hasRecordedCursor || controller.composition.editableCursorEnabled {
                    railButton(icon: "mouse-pointer-2", fallback: "cursorarrow", facet: .cursor, help: "Cursor", palette: p)
                }
                railButton(icon: "file-text", fallback: "doc.text", facet: .transcript, help: "Transcript", palette: p)

                // Edit clip action button (multi-clip popover when >1 clip)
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
        .padding(.top, 16)
        .padding(.trailing, 18)
    }

    private func railButton(icon: String, fallback: String, facet: InspectorFacet, help: String, palette p: ResolvedThemePalette) -> some View {
        let active = controller.inspectorOpen && controller.selection == nil && (controller.selectedFacet == facet || (facet == .effects && controller.selectedFacet == .background))
        return Button {
            if active {
                controller.inspectorOpen = false
            } else {
                controller.selection = nil
                controller.selectedFacet = facet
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
        let title: String = {
            switch controller.selectedFacet {
            case .effects, .background: return "Composition"
            case .layout: return "Camera layout"
            case .audio: return "Audio"
            case .cursor: return "Cursor"
            case .transcript: return "Transcript"
            }
        }()
        let iconName: String = {
            switch controller.selectedFacet {
            case .effects, .background: return "sliders-horizontal"
            case .layout: return "camera"
            case .audio: return "audio-lines"
            case .cursor: return "mouse-pointer-click"
            case .transcript: return "file-text"
            }
        }()

        return HStack(spacing: 8) {
            LucideIconView(iconName, size: 16, strokeWidth: 2.0, fallback: "slider.horizontal.3")
                .foregroundStyle(p.fg2)
            Text(title)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(p.fgEmphasis)
            Spacer()
            Button {
                controller.inspectorOpen = false
            } label: {
                LucideIconView("chevron-right", size: 16, strokeWidth: 2.0, fallback: "chevron.right")
                    .foregroundStyle(p.muted)
                    .frame(width: 28, height: 28)
                    .background(p.surface2.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .help("Collapse inspector")
        }
        .padding(.horizontal, 16)
        .frame(height: 45)
    }

    private func selectionHeader(palette p: ResolvedThemePalette) -> some View {
        HStack {
            Button {
                controller.selection = nil
            } label: {
                HStack(spacing: 4) {
                    LucideIconView("chevron-left", size: 14, strokeWidth: 2.0, fallback: "chevron.left")
                    Text("Back")
                }
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(p.fg2)
            }
            .buttonStyle(.plain)
            Spacer()
            Text("Selection")
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(p.fgEmphasis)
            Spacer()
            Button {
                controller.deleteSelectedElement()
            } label: {
                LucideIconView("trash-2", size: 15, strokeWidth: 2.0, fallback: "trash")
                    .foregroundStyle(p.danger)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .frame(height: 45)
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
            TranscriptEditorView(controller: controller, i18n: i18n, services: services)
        }
    }

    // MARK: - Composition (Background + Frame + Motion)

    private func compositionPane(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            // Segmented Image | Gradient | Color subtabs
            HStack(spacing: 2) {
                bgTabButton("Image", kind: .image, palette: p)
                bgTabButton("Gradient", kind: .gradient, palette: p)
                bgTabButton("Color", kind: .solid, palette: p)
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 11))

            // 8-column swatch grid
            if controller.composition.backgroundKind == .image {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 8), spacing: 5) {
                    Button {
                        // Upload custom image
                    } label: {
                        LucideIconView("plus", size: 13, strokeWidth: 2.0, fallback: "plus")
                            .foregroundStyle(p.muted)
                            .frame(maxWidth: .infinity)
                            .aspectRatio(1, contentMode: .fit)
                            .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [3])))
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
                            .clipShape(RoundedRectangle(cornerRadius: 7))
                            .overlay(
                                RoundedRectangle(cornerRadius: 7)
                                    .stroke(active ? p.brand : Color.white.opacity(0.08), lineWidth: active ? 2 : 0.5)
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
                            RoundedRectangle(cornerRadius: 7)
                                .fill(Color(hex: hex))
                                .aspectRatio(1, contentMode: .fit)
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: active ? 2 : 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            // Motion choice row
            VStack(alignment: .leading, spacing: 6) {
                Text("Motion").font(.caption.weight(.medium)).foregroundStyle(p.muted)
                HStack(spacing: 4) {
                    ForEach(BackgroundMotion.allCases, id: \.self) { m in
                        let active = controller.composition.backgroundMotion == m
                        Button(m.rawValue.capitalized) {
                            controller.composition.backgroundMotion = m
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(active ? p.brand : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            sliderRow("Blur background", value: $controller.composition.backgroundBlur, range: 0...1, suffix: "%", scale: 100, palette: p)

            Divider().overlay(p.borderSoft)

            Picker("Frame", selection: $controller.composition.framePreset) {
                ForEach(FramePreset.allCases) { preset in
                    Text(preset.rawValue.capitalized).tag(preset)
                }
            }
            .controlSize(.small)

            Picker("Aspect ratio", selection: $controller.composition.aspectRatio) {
                Text("16:9").tag("16:9")
                Text("16:10").tag("16:10")
                Text("9:16").tag("9:16")
                Text("1:1").tag("1:1")
                Text("4:3").tag("4:3")
            }
            .controlSize(.small)

            sliderRow("Padding", value: $controller.composition.padding, range: 0...96, suffix: "%", scale: 1, palette: p)
            sliderRow("Rounded corners", value: $controller.composition.cornerRadius, range: 0...32, suffix: "px", scale: 1, palette: p)
            sliderRow("Shadow", value: $controller.composition.shadowIntensity, range: 0...1, suffix: "%", scale: 100, palette: p)
            sliderRow("Motion blur", value: $controller.composition.motionBlur, range: 0...1, suffix: "%", scale: 100, palette: p)
        }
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
            Text("Layout preset").font(.caption.weight(.medium)).foregroundStyle(p.muted)
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) {
                ForEach(LayoutPresetModel.allCases, id: \.self) { preset in
                    let active = controller.composition.layoutPreset == preset
                    Button(preset.rawValue.replacingOccurrences(of: "-", with: " ").capitalized) {
                        controller.composition.layoutPreset = preset
                    }
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(active ? p.brand : p.fg2)
                    .frame(maxWidth: .infinity, minHeight: 30)
                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                    .buttonStyle(.plain)
                }
            }

            Toggle("Mirror camera", isOn: $controller.composition.webcamMirror)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
            Toggle("Reactive webcam on zoom", isOn: $controller.composition.webcamReactiveZoom)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)

            Picker("Shape", selection: $controller.composition.webcamShape) {
                ForEach(WebcamShape.allCases, id: \.self) { s in
                    Text(s.rawValue.capitalized).tag(s)
                }
            }
            .pickerStyle(.segmented)

            sliderRow("Camera size", value: $controller.composition.webcamSize, range: 0.12...0.45, suffix: "%", scale: 100, palette: p)

            VStack(alignment: .leading, spacing: 5) {
                Text("Anchor position").font(.caption.weight(.medium)).foregroundStyle(p.muted)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 4), count: 4), spacing: 4) {
                    ForEach(camAnchors, id: \.self) { anchor in
                        let active = controller.composition.webcamAnchor == anchor
                        Button(anchor.replacingOccurrences(of: "Bottom", with: "B-").replacingOccurrences(of: "Top", with: "T-")) {
                            controller.composition.webcamAnchor = anchor
                        }
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(active ? p.brand : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 24)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 6))
                        .buttonStyle(.plain)
                    }
                }
            }

            VStack(alignment: .leading, spacing: 5) {
                Text("Background cutout").font(.caption.weight(.medium)).foregroundStyle(p.muted)
                Picker("Background", selection: $controller.composition.webcamBackgroundMode) {
                    Text("None").tag("None")
                    Text("Cutout").tag("Transparent")
                    Text("Blur").tag("Blur")
                    Text("Custom").tag("Custom")
                }
                .pickerStyle(.segmented)
                .controlSize(.small)
            }
        }
    }

    // MARK: - Audio & T-002 Audio AI / TTS / HeyGen Panel (`13_inspector_audio.png` + T-002)

    private func audioPane(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            sliderRow(
                "Output gain",
                value: Binding(
                    get: { Double(controller.outputGain) },
                    set: { controller.outputGain = Float($0); controller.refreshAudioMix() }
                ),
                range: 0...2.0,
                suffix: "%",
                scale: 100,
                palette: p
            )

            Toggle("Mute recording", isOn: Binding(
                get: { controller.muteRecording },
                set: {
                    controller.muteRecording = $0
                    controller.refreshAudioMix()
                }
            ))
            .toggleStyle(.switch).controlSize(.small).tint(p.brand)

            HStack(spacing: 8) {
                Button("Reset audio") {
                    controller.outputGain = 1.0
                    controller.muteRecording = false
                    controller.refreshAudioMix()
                }
                .buttonStyle(.bordered)
                .controlSize(.small)

                Button("+ Music") {
                    controller.addAudioTrack(kind: .music, label: "Background Music", path: "/tmp/music.mp3")
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }

            if !controller.document.audioTracks.isEmpty {
                ForEach(controller.document.audioTracks) { track in
                    HStack {
                        Text(track.label).font(.caption).foregroundStyle(p.fg)
                        Spacer()
                        Text("\(Int(track.gainDb)) dB")
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(p.muted)
                    }
                    .padding(8)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                    .onTapGesture {
                        controller.selection = .audioTrack(id: track.id)
                    }
                }
            }

            Divider().overlay(p.borderSoft)

            // T-002: Audio AI / TTS / HeyGen quick panel
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("AI Voiceover · TTS · HeyGen")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Spacer()
                    Button("Configure…", action: onOpenAiSettings)
                        .font(.caption2)
                        .buttonStyle(.plain)
                        .foregroundStyle(p.brand)
                }

                Text("Provider: \(services.settings.ttsAudioConfig.ttsProvider) · Voice: \(services.settings.ttsAudioConfig.ttsVoice)")
                    .font(.caption2)
                    .foregroundStyle(p.muted)

                TextField("Voiceover script…", text: $ttsScriptDraft, axis: .vertical)
                    .lineLimit(2...3)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)

                Button("Add AI Voiceover Track") {
                    let clean = ttsScriptDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                    let dur = max(2.0, Double(clean.split(separator: " ").count) * 0.45)
                    controller.addAudioTrack(
                        kind: .voiceover,
                        label: "TTS (\(services.settings.ttsAudioConfig.ttsVoice))",
                        path: services.recordingsDirectory.appendingPathComponent("voiceover_\(Int(Date().timeIntervalSince1970)).wav").path,
                        durationSec: dur
                    )
                    ttsStatusNote = "Added \(String(format: "%.1fs", dur)) AI voiceover lane at \(String(format: "%.1fs", controller.timelineSec))"
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)
                .controlSize(.small)

                if let ttsStatusNote {
                    Text(ttsStatusNote)
                        .font(.caption2)
                        .foregroundStyle(p.brand)
                }
            }
        }
    }

    // MARK: - Cursor Styling (`14_inspector_cursor.png`)

    private func cursorPane(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Toggle("Show cursor", isOn: $controller.composition.editableCursorEnabled)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)

            VStack(alignment: .leading, spacing: 5) {
                Text("Cursor theme").font(.caption.weight(.medium)).foregroundStyle(p.muted)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: 5), spacing: 5) {
                    ForEach(cursorThemes, id: \.self) { theme in
                        let active = controller.composition.cursorTheme == theme
                        Button(theme.capitalized) {
                            controller.composition.cursorTheme = theme
                        }
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(active ? p.brand : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                    }
                }
            }

            Toggle("3D perspective cursor", isOn: $controller.composition.cursor3D)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
            sliderRow("Size", value: $controller.composition.cursorScale, range: 0.8...3.0, suffix: "x", scale: 1, palette: p)
            sliderRow("Smoothing", value: $controller.composition.cursorSmoothing, range: 0...1, suffix: "%", scale: 100, palette: p)
            Toggle("Click bounce", isOn: $controller.composition.clickBounce)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
            Toggle("Click impact ring", isOn: $controller.composition.clickImpact)
                .toggleStyle(.switch).controlSize(.small).tint(p.brand)
        }
    }

    // MARK: - Selection Inspector (`17_selection_zoom.png`)

    @ViewBuilder
    private func selectionInspectorBody(_ selection: TimelineSelection, palette p: ResolvedThemePalette) -> some View {
        switch selection {
        case let .zoom(id):
            if let idx = controller.document.zoomRanges.firstIndex(where: { $0.id == id }) {
                let zoom = controller.document.zoomRanges[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("Zoom Region").font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
                    Stepper("Depth: \(zoom.depth) (\(String(format: "%.2fx", zoom.effectiveScale)))", value: Binding(
                        get: { Int(zoom.depth) },
                        set: { newVal in
                            controller.mutate { $0.zoomRanges[idx].depth = UInt8(min(6, max(1, newVal))) }
                        }
                    ), in: 1...6)
                    Button("Reset Focus Center") {
                        controller.mutate { $0.zoomRanges[idx].focus = ZoomFocusModel(cx: 0.5, cy: 0.5) }
                    }
                    .buttonStyle(.bordered)
                }
            }

        case let .annotation(id):
            if let idx = controller.document.annotations.firstIndex(where: { $0.id == id }) {
                let ann = controller.document.annotations[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("Annotation (\(ann.type.rawValue))").font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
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
                    Text("Cut Region").font(.subheadline.weight(.semibold)).foregroundStyle(p.fgEmphasis)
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
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(label).font(.system(size: 12)).foregroundStyle(p.fg2)
                Spacer()
                Text(String(format: scale == 1 && suffix == "x" ? "%.2f%@" : "%.0f%@", value.wrappedValue * scale, suffix))
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.muted)
            }
            Slider(value: value, in: range)
                .tint(p.brand)
        }
    }
}
