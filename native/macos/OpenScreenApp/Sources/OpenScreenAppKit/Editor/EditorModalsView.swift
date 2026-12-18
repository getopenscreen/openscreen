import AppKit
import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

/// EditorShellView presents these controls as overlays. SwiftUI's dismiss
/// targets their enclosing window there, so reserve it for standalone sheets.
@MainActor
func closeEditorModal(_ onClose: (() -> Void)?, fallback dismiss: DismissAction) {
    if let onClose {
        onClose()
    } else {
        dismiss()
    }
}

// MARK: - Style Presets CRUD Popover (`04_presets_menu.png`, backed by `os_app_presets_*`)

public struct StylePresetsPopoverView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onDismiss: () -> Void

    @State private var expandedPresetId: String?
    @State private var isCreating: Bool = false
    @State private var renamingPresetId: String?
    @State private var deletingPresetId: String?
    @State private var nameDraft: String = ""
    @State private var errorMessage: String?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        onDismiss: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 2) {
            Text(i18n.string("presets.title"))
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.muted)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)

            ForEach(services.stylePresets) { preset in
                presetRow(preset, palette: p)
            }

            Divider().overlay(p.borderSoft).padding(.vertical, 5)

            if isCreating {
                VStack(alignment: .leading, spacing: 6) {
                    TextField(i18n.string("presets.namePlaceholder"), text: $nameDraft)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12))
                    if let errorMessage {
                        Text(errorMessage)
                            .font(.caption2)
                            .foregroundStyle(p.danger)
                    }
                    HStack(spacing: 6) {
                        Button(i18n.string("settings.cancel")) {
                            isCreating = false
                            nameDraft = ""
                            errorMessage = nil
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        Spacer()
                        Button(i18n.string("settings.save")) {
                            let clean = nameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !clean.isEmpty else {
                                errorMessage = i18n.string("presets.nameRequired")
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
                                errorMessage = services.lastStatusMessage ?? i18n.string("presets.couldNotSave")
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
                        Text(i18n.string("presets.createNew"))
                            .font(.system(size: 12.5, weight: .medium))
                        Spacer()
                    }
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(6)
        .frame(width: 228)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
        .shadow(color: .black.opacity(p.isDark ? 0.45 : 0.14), radius: 18, y: 8)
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
                            Text(i18n.string("presets.default"))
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
                        TextField(i18n.string("presets.newName"), text: $nameDraft)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12))
                        HStack {
                            Button(i18n.string("settings.cancel")) { renamingPresetId = nil }.controlSize(.mini)
                            Spacer()
                            Button(i18n.string("settings.save")) {
                                services.renameStylePreset(id: preset.id, newName: nameDraft)
                                renamingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(p.brand)
                            .controlSize(.mini)
                        }
                    } else if deletingPresetId == preset.id {
                        Text("\(i18n.string("presets.delete")) \"\(preset.name)\"?")
                            .font(.caption)
                            .foregroundStyle(p.fg2)
                        HStack {
                            Button(i18n.string("settings.cancel")) { deletingPresetId = nil }.controlSize(.mini)
                            Spacer()
                            Button(i18n.string("presets.delete")) {
                                services.deleteStylePreset(id: preset.id)
                                deletingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(p.danger)
                            .controlSize(.mini)
                        }
                    } else {
                        Button(i18n.string("presets.updateCurrent")) {
                            services.updateStylePreset(id: preset.id, appearance: controller.composition.toStylePresetAppearance())
                            expandedPresetId = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button(preset.defaultForNew ? i18n.string("presets.clearDefault") : i18n.string("presets.useAsDefault")) {
                            services.setDefaultStylePreset(id: preset.defaultForNew ? nil : preset.id)
                            expandedPresetId = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button(i18n.string("presets.rename")) {
                            nameDraft = preset.name
                            renamingPresetId = preset.id
                        }
                        .font(.caption)
                        .buttonStyle(.plain)

                        Button(i18n.string("presets.delete")) {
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
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var capturingAction: ShortcutActionIdDTO?
    @State private var keyMonitor: Any?

    public init(i18n: LocalizationManager = .shared, services: AppServicesStore = .shared, onClose: (() -> Void)? = nil) {
        self.i18n = i18n
        self.services = services
        self.onClose = onClose
    }

    private let configurableActions: [ShortcutActionIdDTO] = [
        .toggleRecording, .addZoom, .addTrim, .addSpeed, .splitClip,
        .addAnnotation, .addAudio, .recordVoiceover, .duplicate,
    ]

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                LucideIconView("keyboard", size: 16, strokeWidth: 2.0, fallback: "keyboard")
                    .foregroundStyle(p.brand)
                Text(i18n.string("menu.shortcuts"))
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button { closeEditorModal(onClose, fallback: dismiss) } label: {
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
                    Text(i18n.string("shortcuts.configurable"))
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
                                    Text(isCapturing ? i18n.string("shortcuts.pressKey") : (binding?.macOSKeycap ?? i18n.string("shortcuts.unbound")))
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
                        fixedShortcutRow("Play / Pause", keycap: "Space", palette: p)
                        fixedShortcutRow(i18n.string("menu.copy"), keycap: "Cmd + C", palette: p)
                        fixedShortcutRow(i18n.string("menu.paste"), keycap: "Cmd + V", palette: p)
                    }

                    Divider().overlay(p.border)

                    Text(i18n.string("shortcuts.fixed"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)

                    VStack(spacing: 6) {
                        fixedShortcutRow(i18n.string("topbar.undo"), keycap: "Cmd + Z", palette: p)
                        fixedShortcutRow(i18n.string("topbar.redo"), keycap: "Cmd + Shift + Z", palette: p)
                        fixedShortcutRow(i18n.string("menu.saveProject"), keycap: "Cmd + S", palette: p)
                        fixedShortcutRow("Timeline \(i18n.string("timeline.zoom"))", keycap: "Cmd + Scroll", palette: p)
                        fixedShortcutRow("Timeline \(i18n.string("timeline.pan"))", keycap: "Shift + Scroll", palette: p)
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
                    HStack(spacing: 6) {
                        LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                        Text(i18n.string("shortcuts.resetDefaults"))
                    }
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)

                Spacer()

                Button(i18n.string("settings.cancel")) {
                    stopCapturing()
                    closeEditorModal(onClose, fallback: dismiss)
                }
                .buttonStyle(.plain)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.fg2)
                .padding(.horizontal, 12)
                .frame(height: 34)

                Button(i18n.string("settings.save")) {
                    stopCapturing()
                    closeEditorModal(onClose, fallback: dismiss)
                }
                .buttonStyle(.plain)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(p.accentOn)
                .padding(.horizontal, 16)
                .frame(height: 34)
                .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
        }
        .frame(width: 420, height: 748)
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
        services.isCapturingShortcut = true
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == 53 { // Escape cancels capture without closing modal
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
        services.isCapturingShortcut = false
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
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var selectedPaths: Set<String> = []

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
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
                    Text(i18n.string("menu.manageRecordings"))
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text("\(services.recordings.count) · \(ByteCountFormatter.string(fromByteCount: Int64(totalSizeBytes), countStyle: .file)) · \(services.recordingsDirectory.path)")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .lineLimit(1)
                }
                Spacer()
                Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(18)

            Divider().overlay(p.border)

            HStack(spacing: 8) {
                Button(i18n.string("recordings.refresh")) { services.refreshRecordings() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button(i18n.string("recordings.revealFolder")) {
                    NSWorkspace.shared.open(services.recordingsDirectory)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                Spacer()
                Button("\(i18n.string("recordings.moveTrash")) (\(selectedPaths.count))") {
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
                    Text(i18n.string("recordings.empty"))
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

                                Button(entry.isProject ? i18n.string("recordings.open") : i18n.string("recordings.import")) {
                                    let url = URL(fileURLWithPath: entry.path)
                                    if entry.isProject {
                                        _ = controller.loadProjectFile(url: url)
                                    } else {
                                        controller.importVideoAsset(url: url)
                                    }
                                    closeEditorModal(onClose, fallback: dismiss)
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

extension AxcutClipCropRegionModel {
    static let fullFrame = Self(x: 0, y: 0, width: 1, height: 1)

    /// A half-turn is its own inverse. The project always stores the source box.
    func oriented(_ turned: Bool) -> Self {
        guard turned else { return self }
        return Self(x: max(0, 1 - width - x), y: max(0, 1 - height - y), width: width, height: height)
    }

    func moved(by delta: CGSize, in size: CGSize) -> Self {
        let nx = x + Double(delta.width / max(1, size.width))
        let ny = y + Double(delta.height / max(1, size.height))
        return Self(x: max(0, min(1 - width, nx)), y: max(0, min(1 - height, ny)),
                    width: width, height: height)
    }

    func fitted(to ratio: Double, source: CGSize) -> Self {
        let aspect = ratio * Double(source.height / max(1, source.width))
        let w = min(1, aspect)
        let h = min(1, 1 / aspect)
        return Self(x: max(0, min(1 - w, x + (width - w) / 2)),
                    y: max(0, min(1 - h, y + (height - h) / 2)), width: w, height: h)
    }
}

// MARK: - Edit Clip Crop / Trim / Rotate Modal (`18_edit_clip_open.png`)

public struct EditClipModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public let clipId: String
    public var initialDraggedDemo: Bool
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var sourceStartSec: Double = 0
    @State private var sourceEndSec: Double = 6
    @State private var maxDurationSec: Double = 12
    @State private var crop = AxcutClipCropRegionModel.fullFrame
    @GestureState private var cropDrag: CGSize = .zero
    @State private var rotated180: Bool = false
    @State private var previewImage: NSImage?

    private let ratios = ["Free", "16:9", "9:16", "1:1", "4:3", "3:4", "21:9"]

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        clipId: String,
        initialDraggedDemo: Bool = false,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.clipId = clipId
        self.initialDraggedDemo = initialDraggedDemo
        self.onClose = onClose
    }

    private var clip: AxcutClipModel? {
        controller.document.timeline.clips.first { $0.id == clipId }
    }

    private var asset: AxcutAssetModel? {
        controller.document.assets.first { $0.id == clip?.assetId }
    }

    private var sourceSize: CGSize {
        if let video = asset?.video, video.width > 0, video.height > 0 {
            return CGSize(width: Int(video.width), height: Int(video.height))
        }
        return previewImage?.size ?? CGSize(width: 1920, height: 1080)
    }

    private var isDirty: Bool {
        guard let clip else { return false }
        let original = clip.cropRegion ?? .fullFrame
        return abs(original.x - crop.x) > 1e-9 || abs(original.y - crop.y) > 1e-9 ||
            abs(original.width - crop.width) > 1e-9 || abs(original.height - crop.height) > 1e-9 ||
            abs(clip.sourceStartSec - sourceStartSec) > 1e-9 ||
            abs((clip.sourceEndSec ?? clip.timelineEndSec) - sourceEndSec) > 1e-9 ||
            rotated180 != (clip.rotation == 180)
    }

    private func reset() {
        guard let clip else { return }
        sourceStartSec = clip.sourceStartSec
        sourceEndSec = clip.sourceEndSec ?? clip.timelineEndSec
        crop = clip.cropRegion ?? .fullFrame
        rotated180 = (clip.rotation == 180)
    }

    private func ratioValue(_ label: String) -> Double? {
        let parts = label.split(separator: ":").compactMap { Double($0) }
        return parts.count == 2 ? parts[0] / parts[1] : nil
    }

    private var selectedRatio: String {
        let value = crop.width * sourceSize.width / (crop.height * sourceSize.height)
        return ratios.first { abs((ratioValue($0) ?? 0) - value) < 0.001 } ?? "Free"
    }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 18) {
            // Header (`18_edit_clip_open.png` & `19_edit_clip_dragged.png`)
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(i18n.string("inspector.editClip"))
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(asset?.label ?? "screen.mp4")
                        .font(.system(size: 13))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                    LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.plain)
            }

            GeometryReader { geo in
                let size = AVMakeRect(aspectRatio: sourceSize, insideRect: CGRect(origin: .zero, size: geo.size)).size
                let w = size.width
                let h = size.height
                let displayed = crop.oriented(rotated180).moved(by: cropDrag, in: size)
                let rx = displayed.x * w
                let ry = displayed.y * h
                let rw = displayed.width * w
                let rh = displayed.height * h

                ZStack(alignment: .topLeading) {
                    if let previewImage {
                        Image(nsImage: previewImage)
                            .resizable()
                            .frame(width: w, height: h)
                            .rotationEffect(.degrees(rotated180 ? 180 : 0))
                    } else {
                        Color.black.frame(width: w, height: h)
                    }

                    // Dimmed exterior outside crop rect
                    Path { path in
                        path.addRect(CGRect(x: 0, y: 0, width: w, height: h))
                        path.addRect(CGRect(x: rx, y: ry, width: rw, height: rh))
                    }
                    .fill(Color.black.opacity(0.55), style: FillStyle(eoFill: true))

                    // Crop box with white border + 4 corner L-brackets + 4 edge grips
                    ZStack {
                        Rectangle()
                            .stroke(Color.white.opacity(0.85), lineWidth: 1.5)
                        CropCornerBracketsOverlay()
                        // Edge midpoint bars
                        Rectangle().fill(Color.white).frame(width: 24, height: 3).offset(y: -rh * 0.5)
                        Rectangle().fill(Color.white).frame(width: 24, height: 3).offset(y: rh * 0.5)
                        Rectangle().fill(Color.white).frame(width: 3, height: 24).offset(x: -rw * 0.5)
                        Rectangle().fill(Color.white).frame(width: 3, height: 24).offset(x: rw * 0.5)
                    }
                    .frame(width: rw, height: rh)
                    .offset(x: rx, y: ry)
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(coordinateSpace: .global)
                            .updating($cropDrag) { value, state, _ in state = value.translation }
                            .onEnded { value in
                                crop = crop.oriented(rotated180)
                                    .moved(by: value.translation, in: size)
                                    .oriented(rotated180)
                            }
                    )
                }
                .frame(width: w, height: h)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .position(x: geo.size.width / 2, y: geo.size.height / 2)
            }
            .frame(height: 360)

            // Duration / Trim Range / Final Duration readout row
            HStack(spacing: 32) {
                statBlock(formatTime(maxDurationSec), label: i18n.string("clip.originalDuration"), palette: p)
                statBlock("\(formatTime(sourceStartSec))–\(formatTime(sourceEndSec))", label: i18n.string("clip.trimRange"), palette: p)
                statBlock(formatTime(max(0, sourceEndSec - sourceStartSec)), label: i18n.string("clip.finalDuration"), palette: p)
                Spacer()
            }

            // Source-range trim track (`h=32`, dark groove + mint candy range + notches + violet needle)
            VStack(spacing: 5) {
                HStack {
                    Text("0:00.0").font(.system(size: 10.5)).foregroundStyle(p.muted)
                    Spacer()
                    Text(formatTime(maxDurationSec)).font(.system(size: 10.5)).foregroundStyle(p.muted)
                }
                GeometryReader { geo in
                    let tw = geo.size.width
                    let startFrac = max(0, min(1, sourceStartSec / max(0.1, maxDurationSec)))
                    let endFrac = max(startFrac + 0.05, min(1, sourceEndSec / max(0.1, maxDurationSec)))
                    let x0 = CGFloat(startFrac) * tw
                    let bw = max(24, CGFloat(endFrac - startFrac) * tw)
                    ZStack(alignment: .leading) {
                        RoundedRectangle(cornerRadius: 8)
                            .fill(p.surface2)
                            .frame(height: 32)
                        RoundedRectangle(cornerRadius: 8)
                            .fill(LinearGradient(colors: [Color(hex: "#4ade9e"), Color(hex: "#10b981")], startPoint: .top, endPoint: .bottom))
                            .frame(width: bw, height: 32)
                            .overlay(
                                HStack {
                                    RoundedRectangle(cornerRadius: 1).fill(Color(hex: "#0b1220")).frame(width: 2, height: 12).padding(.leading, 5)
                                    Spacer()
                                    RoundedRectangle(cornerRadius: 1).fill(Color(hex: "#0b1220")).frame(width: 2, height: 12).padding(.trailing, 5)
                                }
                            )
                            .offset(x: x0)
                        Rectangle()
                            .fill(p.playhead)
                            .frame(width: 2, height: 36)
                            .offset(x: x0)
                    }
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 0)
                            .onChanged { val in
                                let t = max(0, min(sourceEndSec - 0.5, Double(val.location.x / max(1, tw)) * maxDurationSec))
                                sourceStartSec = (t * 10).rounded() / 10
                            }
                    )
                }
                .frame(height: 34)
            }

            // Ratio + Rotation row
            HStack(spacing: 8) {
                Text(i18n.string("clip.ratio")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                ForEach(ratios, id: \.self) { r in
                    let active = selectedRatio == r
                    Button(r) {
                        if let ratio = ratioValue(r) {
                            crop = crop.fitted(to: ratio, source: sourceSize)
                        } else {
                            crop = .fullFrame
                        }
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                    .buttonStyle(.plain)
                }

                Spacer()

                Text(i18n.string("clip.rotation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                ForEach([false, true], id: \.self) { is180 in
                    let active = rotated180 == is180
                    Button(is180 ? "180°" : "0°") { rotated180 = is180 }
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                        .padding(.horizontal, 10)
                        .frame(height: 32)
                        .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
                }
            }

            let displayed = crop.oriented(rotated180)
            HStack(spacing: 12) {
                pxField("X (px)", value: Int((displayed.x * sourceSize.width).rounded()), palette: p)
                pxField("Y (px)", value: Int((displayed.y * sourceSize.height).rounded()), palette: p)
                pxField("Width (px)", value: Int((displayed.width * sourceSize.width).rounded()), palette: p)
                pxField("Height (px)", value: Int((displayed.height * sourceSize.height).rounded()), palette: p)
            }

            HStack(spacing: 10) {
                Button(i18n.string("clip.reset"), action: reset)
                .disabled(!isDirty)
                .buttonStyle(.plain)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.muted)
                .padding(.horizontal, 14)
                .frame(height: 36)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))

                Spacer()

                Button(i18n.string("settings.cancel")) { closeEditorModal(onClose, fallback: dismiss) }
                    .buttonStyle(.plain)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 14)
                    .frame(height: 36)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))

                Button {
                    controller.updateClipEdit(
                        clipId: clipId,
                        sourceStartSec: sourceStartSec,
                        sourceEndSec: sourceEndSec,
                        cropRegion: crop == .fullFrame ? nil : crop,
                        rotation: rotated180 ? 180 : nil
                    )
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("pencil", size: 13, strokeWidth: 2.0, fallback: "pencil")
                        Text(i18n.string("clip.apply"))
                    }
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(isDirty ? p.accentOn : p.muted)
                    .padding(.horizontal, 16)
                    .frame(height: 36)
                    .background(isDirty ? p.brand : p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(isDirty ? Color.clear : p.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(!isDirty)
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 18)
        .padding(.bottom, 20)
        .frame(width: 706, height: 774)
        .background(p.surface)
        .onAppear {
            if let clip {
                maxDurationSec = max(1.0, asset?.durationSec ?? clip.timelineEndSec)
                reset()
                if initialDraggedDemo {
                    sourceStartSec = 1.0
                    sourceEndSec = 6.0
                    crop = AxcutClipCropRegionModel(x: 267.0 / 1920.0, y: 150.0 / 1080.0,
                                                     width: 1653.0 / 1920.0, height: 930.0 / 1080.0)
                }
                if let videoPath = asset?.originalPath, FileManager.default.fileExists(atPath: videoPath) {
                    let avAsset = AVURLAsset(url: URL(fileURLWithPath: videoPath))
                    let gen = AVAssetImageGenerator(asset: avAsset)
                    gen.appliesPreferredTrackTransform = true
                    let t = CMTime(seconds: sourceStartSec, preferredTimescale: 600)
                    if let cg = try? gen.copyCGImage(at: t, actualTime: nil) {
                        previewImage = NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
                    }
                }
            }
        }
    }

    private func statBlock(_ value: String, label: String, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.system(size: 13.5, weight: .semibold)).monospacedDigit().foregroundStyle(p.fgEmphasis)
            Text(label).font(.system(size: 11.5)).foregroundStyle(p.muted)
        }
    }

    private func pxField(_ label: String, value: Int, palette p: ResolvedThemePalette) -> some View {
        HStack(spacing: 6) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(p.fg2)
            Text("\(value)")
                .font(.system(size: 12.5, design: .monospaced))
                .foregroundStyle(p.fg)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
        }
    }

    private func formatTime(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

// MARK: - Open Project Modal

public struct OpenProjectModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.onClose = onClose
    }

    public static func formatProjectTimestamp(_ iso: String, localeCode: String) -> String {
        let isoFrac = ISO8601DateFormatter()
        isoFrac.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let isoPlain = ISO8601DateFormatter()
        isoPlain.formatOptions = [.withInternetDateTime]
        guard let date = isoFrac.date(from: iso) ?? isoPlain.date(from: iso) else {
            return iso
        }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: localeCode)
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        return formatter.string(from: date)
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            HStack {
                Text(i18n.string("menu.openProject"))
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button(i18n.string("projects.browse")) {
                    let panel = NSOpenPanel()
                    panel.allowedContentTypes = [UTType(filenameExtension: "openscreen") ?? .json, .json]
                    panel.allowsMultipleSelection = false
                    if panel.runModal() == .OK, let url = panel.url {
                        _ = controller.loadProjectFile(url: url)
                        closeEditorModal(onClose, fallback: dismiss)
                    }
                }
                .buttonStyle(.bordered)
                Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(18)

            Divider().overlay(p.border)

            if controller.projects.isEmpty {
                VStack(spacing: 8) {
                    Text(i18n.string("projects.empty"))
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(controller.projects) { proj in
                            Button {
                                controller.loadProject(id: proj.id)
                                closeEditorModal(onClose, fallback: dismiss)
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(proj.title)
                                            .font(.system(size: 13.5, weight: .semibold))
                                            .foregroundStyle(p.fg)
                                        Text("\(proj.clipCount) clip(s) · \(Self.formatProjectTimestamp(proj.updatedAt, localeCode: i18n.currentLocale))")
                                            .font(.caption)
                                            .foregroundStyle(p.muted)
                                    }
                                    Spacer()
                                    Text(i18n.string("recordings.open"))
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
