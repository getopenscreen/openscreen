import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Style Presets CRUD Popover (`04_presets_menu.png`, backed by `os_app_presets_*`)

public struct StylePresetsPopoverView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var services: AppServicesStore
    public var onDismiss: () -> Void

    @State private var expandedPresetId: String?
    @State private var isCreating: Bool = false
    @State private var renamingPresetId: String?
    @State private var deletingPresetId: String?
    @State private var nameDraft: String = ""
    @State private var errorMessage: String?

    public init(controller: AppDocumentController, services: AppServicesStore = .shared, onDismiss: @escaping () -> Void = {}) {
        self.controller = controller
        self.services = services
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 4) {
            ForEach(services.stylePresets) { preset in
                presetRow(preset, palette: p)
            }

            if !services.studioPresets.isEmpty {
                Divider().overlay(p.border).padding(.vertical, 3)
                Text("Studio Presets")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(p.muted)
                    .padding(.horizontal, 8)
                ForEach(services.studioPresets) { spec in
                    Button {
                        controller.applyStudioPreset(spec)
                        onDismiss()
                    } label: {
                        HStack(spacing: 8) {
                            Circle()
                                .fill(p.brand.opacity(0.6))
                                .frame(width: 6, height: 6)
                                .frame(width: 12)
                            Text(spec.label)
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(p.fg)
                                .lineLimit(1)
                            Spacer()
                            Text(spec.ratio)
                                .font(.system(size: 10, design: .monospaced))
                                .foregroundStyle(p.muted)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }

            Divider().overlay(p.border).padding(.vertical, 4)

            if isCreating {
                VStack(alignment: .leading, spacing: 6) {
                    TextField("Preset name", text: $nameDraft)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12))
                    if let errorMessage {
                        Text(errorMessage)
                            .font(.caption2)
                            .foregroundStyle(p.danger)
                    }
                    HStack(spacing: 6) {
                        Button("Cancel") {
                            isCreating = false
                            nameDraft = ""
                            errorMessage = nil
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        Spacer()
                        Button("Save") {
                            let clean = nameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !clean.isEmpty else {
                                errorMessage = "Preset name is required"
                                return
                            }
                            if let created = services.createStylePreset(
                                name: clean,
                                appearance: controller.composition.toStylePresetAppearance()
                            ) {
                                controller.activeStylePresetId = created.id
                                isCreating = false
                                nameDraft = ""
                                errorMessage = nil
                            } else {
                                errorMessage = services.lastStatusMessage ?? "Could not save preset"
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(p.brand)
                        .controlSize(.small)
                    }
                }
                .padding(6)
            } else {
                Button {
                    isCreating = true
                    nameDraft = ""
                    errorMessage = nil
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("plus", size: 14, strokeWidth: 2.0, fallback: "plus")
                        Text("Save current style…")
                            .font(.system(size: 12.5, weight: .medium))
                        Spacer()
                    }
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 6)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(6)
        .frame(width: 224)
        .background(p.surface1)
        .onAppear {
            services.refreshStylePresets()
        }
    }

    @ViewBuilder
    private func presetRow(_ preset: StylePresetEntryDTO, palette p: ResolvedThemePalette) -> some View {
        let isActive = controller.activeStylePresetId == preset.id
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 4) {
                Button {
                    controller.applyStylePreset(preset)
                    onDismiss()
                } label: {
                    HStack(spacing: 7) {
                        Group {
                            if isActive {
                                LucideIconView("check", size: 12, strokeWidth: 2.4, fallback: "checkmark")
                                    .foregroundStyle(p.brand)
                            } else {
                                Color.clear
                            }
                        }
                        .frame(width: 12, height: 12)

                        Text(preset.name)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.fg)
                            .lineLimit(1)

                        if preset.defaultForNew {
                            Text("Default")
                                .font(.system(size: 9.5, weight: .medium))
                                .foregroundStyle(p.brand)
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .background(p.accentSoft, in: Capsule())
                        }
                        Spacer(minLength: 4)
                    }
                    .padding(.horizontal, 6)
                    .padding(.vertical, 5)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                if !preset.builtin {
                    Button {
                        expandedPresetId = (expandedPresetId == preset.id) ? nil : preset.id
                        renamingPresetId = nil
                        deletingPresetId = nil
                    } label: {
                        Image(systemName: "ellipsis")
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                            .frame(width: 24, height: 24)
                    }
                    .buttonStyle(.plain)
                }
            }

            if expandedPresetId == preset.id {
                VStack(alignment: .leading, spacing: 4) {
                    if renamingPresetId == preset.id {
                        TextField("New name", text: $nameDraft)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12))
                        HStack {
                            Button("Cancel") { renamingPresetId = nil }.controlSize(.mini)
                            Spacer()
                            Button("Save") {
                                services.renameStylePreset(id: preset.id, newName: nameDraft)
                                renamingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(p.brand)
                            .controlSize(.mini)
                        }
                    } else if deletingPresetId == preset.id {
                        Text("Delete \"\(preset.name)\"?")
                            .font(.caption)
                            .foregroundStyle(p.fg2)
                        HStack {
                            Button("Cancel") { deletingPresetId = nil }.controlSize(.mini)
                            Spacer()
                            Button("Delete") {
                                services.deleteStylePreset(id: preset.id)
                                deletingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(p.danger)
                            .controlSize(.mini)
                        }
                    } else {
                        Button("Update with current style") {
                            services.updateStylePreset(id: preset.id, appearance: controller.composition.toStylePresetAppearance())
                            expandedPresetId = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button(preset.defaultForNew ? "Clear default for new" : "Use as default for new") {
                            services.setDefaultStylePreset(id: preset.defaultForNew ? nil : preset.id)
                            expandedPresetId = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button("Rename") {
                            nameDraft = preset.name
                            renamingPresetId = preset.id
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button("Delete") {
                            deletingPresetId = preset.id
                        }
                        .font(.caption)
                        .foregroundStyle(p.danger)
                        .buttonStyle(.plain)
                    }
                }
                .padding(.leading, 18)
                .padding(.vertical, 4)
                .overlay(alignment: .leading) {
                    Rectangle().fill(p.border).frame(width: 1).padding(.leading, 10)
                }
            }
        }
    }
}

// MARK: - Keyboard Shortcuts Modal (`22_dialog_shortcuts.png`, backed by `os_app_shortcuts_*`)

public struct ShortcutsModalView: View {
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var capturingAction: ShortcutActionIdDTO?
    @State private var keyMonitor: Any?

    public init(services: AppServicesStore = .shared, onClose: (() -> Void)? = nil) {
        self.services = services
        self.onClose = onClose
    }

    private let configurableActions: [ShortcutActionIdDTO] = [
        .addZoom, .addTrim, .addSpeed, .addAnnotation,
        .addAudio, .recordVoiceover, .splitClip, .duplicate, .toggleRecording,
    ]

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                LucideIconView("keyboard", size: 16, strokeWidth: 2.0, fallback: "keyboard")
                    .foregroundStyle(p.brand)
                Text("Keyboard Shortcuts")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button { onClose?(); dismiss() } label: {
                    LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)

            Divider().overlay(p.border)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text("Configurable")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)

                    VStack(spacing: 6) {
                        ForEach(configurableActions) { action in
                            let binding = services.shortcuts.binding(for: action)
                            let isCapturing = capturingAction == action
                            HStack {
                                Text(action.displayLabel)
                                    .font(.system(size: 13))
                                    .foregroundStyle(p.fg)
                                Spacer()
                                Button {
                                    startCapturing(action)
                                } label: {
                                    Text(isCapturing ? "Press a key…" : (binding?.macOSKeycap ?? "Unbound"))
                                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                        .foregroundStyle(isCapturing ? p.brand : p.fg2)
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 5)
                                        .background(isCapturing ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 7)
                                                .stroke(isCapturing ? p.brand : p.border, lineWidth: 1)
                                        )
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.vertical, 3)
                        }
                    }

                    Divider().overlay(p.border)

                    Text("Fixed")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)

                    VStack(spacing: 6) {
                        fixedShortcutRow("Play / Pause", keycap: "Space", palette: p)
                        fixedShortcutRow("Undo", keycap: "Cmd + Z", palette: p)
                        fixedShortcutRow("Redo", keycap: "Cmd + Shift + Z", palette: p)
                        fixedShortcutRow("Save Project", keycap: "Cmd + S", palette: p)
                        fixedShortcutRow("Timeline Zoom", keycap: "Cmd + Scroll", palette: p)
                        fixedShortcutRow("Timeline Pan", keycap: "Shift + Scroll", palette: p)
                    }
                }
                .padding(18)
            }

            Divider().overlay(p.border)

            HStack {
                Button {
                    stopCapturing()
                    services.resetShortcuts()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                        Text("Reset to Defaults")
                    }
                    .font(.system(size: 12.5, weight: .medium))
                }
                .buttonStyle(.bordered)

                Spacer()

                Button("Done") {
                    stopCapturing()
                    onClose?()
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 12)
        }
        .frame(width: 420, height: 640)
        .background(p.surface1)
        .onDisappear { stopCapturing() }
    }

    private func fixedShortcutRow(_ label: String, keycap: String, palette p: ResolvedThemePalette) -> some View {
        HStack {
            Text(label)
                .font(.system(size: 13))
                .foregroundStyle(p.muted)
            Spacer()
            Text(keycap)
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(p.muted)
                .padding(.horizontal, 9)
                .padding(.vertical, 4)
                .background(p.surface2.opacity(0.7), in: RoundedRectangle(cornerRadius: 6))
        }
        .padding(.vertical, 2)
    }

    private func startCapturing(_ action: ShortcutActionIdDTO) {
        stopCapturing()
        capturingAction = action
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == 53 { // Escape cancels
                stopCapturing()
                return nil
            }
            let vk = Self.mapEventToVirtualKey(event)
            guard vk != 0 else { return nil }
            let mods = event.modifierFlags
            let binding = ShortcutBindingDTO(
                vk: vk,
                ctrl: mods.contains(.command) || mods.contains(.control),
                shift: mods.contains(.shift),
                alt: mods.contains(.option)
            )
            services.rebindShortcut(action: action, binding: binding)
            stopCapturing()
            return nil
        }
    }

    private func stopCapturing() {
        capturingAction = nil
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }

    private static func mapEventToVirtualKey(_ event: NSEvent) -> UInt16 {
        switch event.keyCode {
        case 49: return 0x20 // Space
        case 51: return 0x08 // Backspace
        case 117: return 0x2E // Forward Delete
        case 36: return 0x0D // Return
        case 123: return 0x25 // Left
        case 126: return 0x26 // Up
        case 124: return 0x27 // Right
        case 125: return 0x28 // Down
        default:
            if let ch = event.charactersIgnoringModifiers?.uppercased().unicodeScalars.first {
                let v = ch.value
                if (0x30...0x39).contains(v) || (0x41...0x5A).contains(v) {
                    return UInt16(v)
                }
            }
            return 0
        }
    }
}

// MARK: - Manage Recordings Modal (backed by `os_app_recordings_scan_json` & `os_app_recordings_trash`)

public struct ManageRecordingsModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var selectedPaths: Set<String> = []

    public init(controller: AppDocumentController, services: AppServicesStore = .shared, onClose: (() -> Void)? = nil) {
        self.controller = controller
        self.services = services
        self.onClose = onClose
    }

    private var totalSizeBytes: UInt64 {
        services.recordings.reduce(0) { $0 + $1.sizeBytes }
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Manage recordings")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text("\(services.recordings.count) items · \(ByteCountFormatter.string(fromByteCount: Int64(totalSizeBytes), countStyle: .file)) · \(services.recordingsDirectory.path)")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .lineLimit(1)
                }
                Spacer()
                Button { onClose?(); dismiss() } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(18)

            Divider().overlay(p.border)

            HStack(spacing: 8) {
                Button("Refresh") { services.refreshRecordings() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button("Reveal Folder") {
                    NSWorkspace.shared.open(services.recordingsDirectory)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                Spacer()
                Button("Move Selected to Trash (\(selectedPaths.count))") {
                    for path in selectedPaths {
                        services.trashRecording(at: URL(fileURLWithPath: path))
                    }
                    selectedPaths.removeAll()
                }
                .buttonStyle(.borderedProminent)
                .tint(p.danger)
                .controlSize(.small)
                .disabled(selectedPaths.isEmpty)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 10)

            Divider().overlay(p.border)

            if services.recordings.isEmpty {
                VStack(spacing: 10) {
                    LucideIconView("hard-drive", size: 28, strokeWidth: 1.8, fallback: "internaldrive")
                        .foregroundStyle(p.muted)
                    Text("No recordings found in \(services.recordingsDirectory.lastPathComponent).")
                        .font(.subheadline)
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(services.recordings) { entry in
                            let checked = selectedPaths.contains(entry.path)
                            HStack(spacing: 12) {
                                Toggle("", isOn: Binding(
                                    get: { checked },
                                    set: { isOn in
                                        if isOn { selectedPaths.insert(entry.path) } else { selectedPaths.remove(entry.path) }
                                    }
                                ))
                                .labelsHidden()

                                LucideIconView(entry.isProject ? "folder-open" : "film", size: 18, strokeWidth: 1.9, fallback: entry.isProject ? "doc" : "film")
                                    .foregroundStyle(entry.isProject ? p.brand : p.fg2)

                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.name)
                                        .font(.system(size: 13, weight: .medium))
                                        .foregroundStyle(p.fg)
                                        .lineLimit(1)
                                    Text(ByteCountFormatter.string(fromByteCount: Int64(entry.sizeBytes), countStyle: .file))
                                        .font(.system(size: 11, design: .monospaced))
                                        .foregroundStyle(p.muted)
                                }

                                Spacer()

                                Button(entry.isProject ? "Open" : "Import") {
                                    let url = URL(fileURLWithPath: entry.path)
                                    if entry.isProject {
                                        _ = controller.loadProjectFile(url: url)
                                    } else {
                                        controller.importVideoAsset(url: url)
                                    }
                                    dismiss()
                                }
                                .buttonStyle(.bordered)
                                .controlSize(.small)
                            }
                            .padding(10)
                            .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                        }
                    }
                    .padding(18)
                }
            }
        }
        .frame(width: 720, height: 540)
        .background(p.surface)
        .onAppear { services.refreshRecordings() }
    }
}

// MARK: - Edit Clip Crop / Trim / Rotate Modal (`18_edit_clip_open.png`)

public struct EditClipModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var services: AppServicesStore
    public let clipId: String
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var sourceStartSec: Double = 0
    @State private var sourceEndSec: Double = 6
    @State private var maxDurationSec: Double = 12
    @State private var cropX: Double = 0
    @State private var cropY: Double = 0
    @State private var cropW: Double = 1
    @State private var cropH: Double = 1
    @State private var rotated180: Bool = false

    public init(controller: AppDocumentController, services: AppServicesStore = .shared, clipId: String, onClose: (() -> Void)? = nil) {
        self.controller = controller
        self.services = services
        self.clipId = clipId
        self.onClose = onClose
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack {
                Text("Edit clip")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button { onClose?(); dismiss() } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(18)

            Divider().overlay(p.border)

            VStack(alignment: .leading, spacing: 16) {
                // Interactive 16:9 Visual Crop Box
                GeometryReader { geo in
                    let w = geo.size.width
                    let h = geo.size.height
                    let rect = CGRect(x: cropX * w, y: cropY * h, width: cropW * w, height: cropH * h)
                    ZStack(alignment: .topLeading) {
                        RoundedRectangle(cornerRadius: 10)
                            .fill(Color.black)
                        // Dimmed outside crop
                        Rectangle()
                            .fill(Color.black.opacity(0.45))
                        // Highlighted crop region
                        Rectangle()
                            .fill(p.brand.opacity(0.14))
                            .overlay(Rectangle().stroke(p.brand, lineWidth: 2))
                            .frame(width: max(24, rect.width), height: max(24, rect.height))
                            .offset(x: rect.minX, y: rect.minY)
                            .gesture(
                                DragGesture()
                                    .onChanged { val in
                                        let nx = max(0, min(1.0 - cropW, Double(val.location.x / max(1, w)) - cropW * 0.5))
                                        let ny = max(0, min(1.0 - cropH, Double(val.location.y / max(1, h)) - cropH * 0.5))
                                        cropX = nx
                                        cropY = ny
                                    }
                            )
                        Text(String(format: "Crop %.0f%% × %.0f%%", cropW * 100, cropH * 100))
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(Color.black.opacity(0.65), in: Capsule())
                            .padding(10)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                }
                .frame(height: 290)

                // Crop aspect & sliders
                HStack(spacing: 8) {
                    Text("Crop:").font(.caption.weight(.semibold)).foregroundStyle(p.muted)
                    Button("Full") { cropX = 0; cropY = 0; cropW = 1; cropH = 1 }
                    Button("16:9") { cropX = 0.05; cropY = 0.05; cropW = 0.9; cropH = 0.9 }
                    Button("4:3") { cropX = 0.12; cropY = 0.0; cropW = 0.75; cropH = 1.0 }
                    Button("1:1") { cropX = 0.22; cropY = 0.0; cropW = 0.56; cropH = 1.0 }
                    Spacer()
                    Toggle("Rotate 180°", isOn: $rotated180)
                        .toggleStyle(.switch)
                        .controlSize(.small)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)

                // Trim In / Out sliders
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("Trim In: \(String(format: "%.2fs", sourceStartSec))")
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Text("Trim Out: \(String(format: "%.2fs", sourceEndSec))")
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(p.fg2)
                    }
                    Slider(value: $sourceStartSec, in: 0...max(0.2, sourceEndSec - 0.1))
                    Slider(value: $sourceEndSec, in: min(maxDurationSec, sourceStartSec + 0.1)...max(sourceStartSec + 0.2, maxDurationSec))
                }
            }
            .padding(18)

            Divider().overlay(p.border)

            HStack {
                Button("Reset") {
                    cropX = 0; cropY = 0; cropW = 1; cropH = 1
                    rotated180 = false
                }
                .buttonStyle(.bordered)

                Spacer()

                Button("Cancel") { onClose?(); dismiss() }
                    .buttonStyle(.bordered)

                Button("Apply") {
                    let isFull = cropX < 0.005 && cropY < 0.005 && cropW > 0.995 && cropH > 0.995
                    let crop = isFull ? nil : AxcutClipCropRegionModel(x: cropX, y: cropY, width: cropW, height: cropH)
                    controller.updateClipEdit(
                        clipId: clipId,
                        sourceStartSec: sourceStartSec,
                        sourceEndSec: sourceEndSec,
                        cropRegion: crop,
                        rotation: rotated180 ? 180 : nil
                    )
                    onClose?()
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)
            }
            .padding(16)
        }
        .frame(width: 720, height: 590)
        .background(p.surface)
        .onAppear {
            if let clip = controller.document.timeline.clips.first(where: { $0.id == clipId }) {
                let assetDur = controller.document.assets.first(where: { $0.id == clip.assetId })?.durationSec ?? clip.timelineEndSec
                maxDurationSec = max(1.0, assetDur)
                sourceStartSec = clip.sourceStartSec
                sourceEndSec = clip.sourceEndSec ?? clip.timelineEndSec
                if let c = clip.cropRegion {
                    cropX = c.x; cropY = c.y; cropW = c.width; cropH = c.height
                }
                rotated180 = (clip.rotation == 180)
            }
        }
    }
}

// MARK: - Open Project Modal

public struct OpenProjectModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    public init(controller: AppDocumentController, services: AppServicesStore = .shared, onClose: (() -> Void)? = nil) {
        self.controller = controller
        self.services = services
        self.onClose = onClose
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack {
                Text("Open project")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button("Browse .openscreen file…") {
                    let panel = NSOpenPanel()
                    panel.allowedContentTypes = [UTType(filenameExtension: "openscreen") ?? .json, .json]
                    panel.allowsMultipleSelection = false
                    if panel.runModal() == .OK, let url = panel.url {
                        _ = controller.loadProjectFile(url: url)
                        dismiss()
                    }
                }
                .buttonStyle(.bordered)
                Button { onClose?(); dismiss() } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(18)

            Divider().overlay(p.border)

            if controller.projects.isEmpty {
                VStack(spacing: 8) {
                    Text("No saved projects in workspace yet.")
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(controller.projects) { proj in
                            Button {
                                controller.loadProject(id: proj.id)
                                dismiss()
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(proj.title)
                                            .font(.system(size: 13.5, weight: .semibold))
                                            .foregroundStyle(p.fg)
                                        Text("\(proj.clipCount) clip(s) · \(proj.updatedAt)")
                                            .font(.caption)
                                            .foregroundStyle(p.muted)
                                    }
                                    Spacer()
                                    Text("Open")
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(p.brand)
                                }
                                .padding(12)
                                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(18)
                }
            }
        }
        .frame(width: 680, height: 460)
        .background(p.surface)
    }
}
