import Foundation
import SwiftUI

public struct FloatingInspectorView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager

    public init(controller: AppDocumentController, i18n: LocalizationManager) {
        self.controller = controller
        self.i18n = i18n
    }

    public var body: some View {
        HStack(spacing: 0) {
            if controller.inspectorOpen {
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if let selection = controller.selection {
                            selectionHeader
                            selectionInspectorBody(selection)
                        } else {
                            facetHeader
                            facetBody(controller.selectedFacet)
                        }
                    }
                    .padding(14)
                }
                .frame(width: 280)
                Divider()
            }

            // 6-facet vertical rail
            VStack(spacing: 8) {
                Button {
                    controller.inspectorOpen.toggle()
                } label: {
                    Image(systemName: controller.inspectorOpen ? "sidebar.right" : "sidebar.left")
                }
                .buttonStyle(.borderless)
                .padding(.top, 8)

                Divider().frame(width: 24)

                ForEach(InspectorFacet.allCases) { facet in
                    let active = controller.selection == nil && controller.selectedFacet == facet && controller.inspectorOpen
                    Button {
                        controller.selection = nil
                        controller.selectedFacet = facet
                        controller.inspectorOpen = true
                    } label: {
                        Image(systemName: facet.systemImage)
                            .frame(width: 32, height: 32)
                            .background(
                                active ? Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0).opacity(0.22) : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8)
                            )
                            .foregroundStyle(active ? Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0) : .secondary)
                    }
                    .buttonStyle(.plain)
                    .help(i18n.facetLabel(facet))
                }
                Spacer()
            }
            .frame(width: 46)
        }
    }

    private var facetHeader: some View {
        HStack {
            Text(i18n.facetLabel(controller.selectedFacet))
                .font(.headline)
            Spacer()
        }
    }

    private var selectionHeader: some View {
        HStack {
            Button {
                controller.selection = nil
            } label: {
                Label("Back", systemImage: "chevron.left")
            }
            .buttonStyle(.borderless)
            Spacer()
            Text("Selection")
                .font(.headline)
            Spacer()
            Button(role: .destructive) {
                controller.deleteSelectedElement()
            } label: {
                Image(systemName: "trash")
            }
            .buttonStyle(.borderless)
        }
    }

    @ViewBuilder
    private func facetBody(_ facet: InspectorFacet) -> some View {
        switch facet {
        case .effects:
            VStack(alignment: .leading, spacing: 12) {
                Picker("Frame", selection: $controller.composition.framePreset) {
                    ForEach(FramePreset.allCases) { preset in
                        Text(preset.rawValue.capitalized).tag(preset)
                    }
                }
                Picker("Aspect", selection: $controller.composition.aspectRatio) {
                    Text("16:9").tag("16:9")
                    Text("9:16").tag("9:16")
                    Text("1:1").tag("1:1")
                    Text("4:3").tag("4:3")
                }
                sliderRow("Padding", value: $controller.composition.padding, range: 0...96)
                sliderRow("Corner Radius", value: $controller.composition.cornerRadius, range: 0...32)
                sliderRow("Shadow", value: $controller.composition.shadowIntensity, range: 0...1)
                sliderRow("Motion Blur", value: $controller.composition.motionBlur, range: 0...1)
            }

        case .background:
            VStack(alignment: .leading, spacing: 12) {
                Picker("Style", selection: $controller.composition.backgroundKind) {
                    Text("Gradient").tag(BackgroundKind.gradient)
                    Text("Solid").tag(BackgroundKind.solid)
                    Text("Image").tag(BackgroundKind.image)
                }
                .pickerStyle(.segmented)

                if controller.composition.backgroundKind == .gradient {
                    Picker("Gradient Preset", selection: $controller.composition.backgroundGradientIndex) {
                        Text("Obsidian").tag(0)
                        Text("Deep Cobalt").tag(1)
                        Text("Emerald Night").tag(2)
                        Text("Ultraviolet").tag(3)
                    }
                } else if controller.composition.backgroundKind == .solid {
                    TextField("Hex Color", text: $controller.composition.backgroundColorHex)
                        .textFieldStyle(.roundedBorder)
                }

                Picker("Motion", selection: $controller.composition.backgroundMotion) {
                    ForEach(BackgroundMotion.allCases, id: \.self) { m in
                        Text(m.rawValue.capitalized).tag(m)
                    }
                }
                sliderRow("Blur", value: $controller.composition.backgroundBlur, range: 0...1)
            }

        case .layout:
            VStack(alignment: .leading, spacing: 12) {
                Picker("Camera Layout", selection: $controller.composition.layoutPreset) {
                    ForEach(LayoutPresetModel.allCases, id: \.self) { p in
                        Text(p.rawValue).tag(p)
                    }
                }
                Picker("Shape", selection: $controller.composition.webcamShape) {
                    ForEach(WebcamShape.allCases, id: \.self) { s in
                        Text(s.rawValue.capitalized).tag(s)
                    }
                }
                .pickerStyle(.segmented)

                sliderRow("Camera Size", value: $controller.composition.webcamSize, range: 0.12...0.45)
                Toggle("Mirror Camera", isOn: $controller.composition.webcamMirror)
                Toggle("Reactive Zoom", isOn: $controller.composition.webcamReactiveZoom)
            }

        case .audio:
            VStack(alignment: .leading, spacing: 12) {
                Toggle("Mute Recording Audio", isOn: Binding(
                    get: { controller.muteRecording },
                    set: {
                        controller.muteRecording = $0
                        controller.refreshAudioMix()
                    }
                ))
                Button("Add Music Track") {
                    controller.addAudioTrack(kind: .music, label: "Background Music", path: "/tmp/music.mp3")
                }
                .buttonStyle(.bordered)

                ForEach(controller.document.audioTracks) { track in
                    HStack {
                        Text(track.label).font(.caption)
                        Spacer()
                        Text("\(Int(track.gainDb)) dB")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(8)
                    .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 6))
                    .onTapGesture {
                        controller.selection = .audioTrack(id: track.id)
                    }
                }
            }

        case .cursor:
            VStack(alignment: .leading, spacing: 12) {
                Toggle("Editable Cursor", isOn: $controller.composition.editableCursorEnabled)
                sliderRow("Cursor Scale", value: $controller.composition.cursorScale, range: 0.8...3.0)
                sliderRow("Smoothing", value: $controller.composition.cursorSmoothing, range: 0...1)
                Toggle("Click Highlight", isOn: $controller.composition.clickHighlight)
            }

        case .transcript:
            TranscriptEditorView(controller: controller, i18n: i18n)
                .frame(minHeight: 320)
        }
    }

    @ViewBuilder
    private func selectionInspectorBody(_ selection: TimelineSelection) -> some View {
        switch selection {
        case let .zoom(id):
            if let idx = controller.document.zoomRanges.firstIndex(where: { $0.id == id }) {
                let zoom = controller.document.zoomRanges[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("Zoom Region").font(.subheadline.weight(.semibold))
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
                    Text("Annotation (\(ann.type.rawValue))").font(.subheadline.weight(.semibold))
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
                    sliderRow("Font Size", value: Binding(
                        get: { ann.style.fontSize },
                        set: { val in controller.mutate { $0.annotations[idx].style.fontSize = val } }
                    ), range: 12...96)
                }
            }

        case let .audioTrack(id):
            if let idx = controller.document.audioTracks.firstIndex(where: { $0.id == id }) {
                let track = controller.document.audioTracks[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text(track.label).font(.subheadline.weight(.semibold))
                    Toggle("Muted", isOn: Binding(
                        get: { track.muted },
                        set: { val in controller.mutate { $0.audioTracks[idx].muted = val } }
                    ))
                    sliderRow("Gain (dB)", value: Binding(
                        get: { track.gainDb },
                        set: { val in controller.mutate { $0.audioTracks[idx].gainDb = val } }
                    ), range: -30...12)
                }
            }

        case let .clip(id):
            if let idx = controller.document.timeline.clips.firstIndex(where: { $0.id == id }) {
                let clip = controller.document.timeline.clips[idx]
                VStack(alignment: .leading, spacing: 10) {
                    Text("Clip: \(clip.reason)").font(.subheadline.weight(.semibold))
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
                    Text("Cut Region").font(.subheadline.weight(.semibold))
                    Text(String(format: "%.2fs of source hidden", max(0, trim.endSec - trim.startSec)))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Button("Restore Segment") {
                        controller.deleteSelectedElement()
                    }
                    .buttonStyle(.borderedProminent)
                }
            }

        default:
            Text("Selected region properties")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func sliderRow(_ label: String, value: Binding<Double>, range: ClosedRange<Double>) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(label).font(.caption)
                Spacer()
                Text(String(format: "%.2f", value.wrappedValue))
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(.secondary)
            }
            Slider(value: value, in: range)
        }
    }
}
