import AppKit
import AVFoundation
import CoreMedia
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
                        .osTextCursor()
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
                        .buttonStyle(.osBordered)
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
                        .buttonStyle(.osBorderedProminent)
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
                .buttonStyle(.osPlain)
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
                .buttonStyle(.osPlain)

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
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.currentLocale.hasPrefix("fr") ? "Actions du préréglage" : "Preset actions")
                }
            }

            if expandedPresetId == preset.id {
                VStack(alignment: .leading, spacing: 4) {
                    if renamingPresetId == preset.id {
                        TextField(i18n.string("presets.newName"), text: $nameDraft)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12))
                            .osTextCursor()
                        HStack {
                            Button(i18n.string("settings.cancel")) { renamingPresetId = nil }
                                .buttonStyle(.osBordered)
                                .controlSize(.mini)
                            Spacer()
                            Button(i18n.string("settings.save")) {
                                services.renameStylePreset(id: preset.id, newName: nameDraft)
                                renamingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.osBorderedProminent)
                            .tint(p.brand)
                            .controlSize(.mini)
                        }
                    } else if deletingPresetId == preset.id {
                        Text("\(i18n.string("presets.delete")) \"\(preset.name)\"?")
                            .font(.caption)
                            .foregroundStyle(p.fg2)
                        HStack {
                            Button(i18n.string("settings.cancel")) { deletingPresetId = nil }
                                .buttonStyle(.osBordered)
                                .controlSize(.mini)
                            Spacer()
                            Button(i18n.string("presets.delete")) {
                                services.deleteStylePreset(id: preset.id)
                                deletingPresetId = nil
                                expandedPresetId = nil
                            }
                            .buttonStyle(.osBorderedProminent)
                            .tint(p.danger)
                            .controlSize(.mini)
                        }
                    } else {
                        Button {
                            services.updateStylePreset(id: preset.id, appearance: controller.composition.toStylePresetAppearance())
                            expandedPresetId = nil
                        } label: {
                            Text(i18n.string("presets.updateCurrent"))
                                .font(.caption)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            services.setDefaultStylePreset(id: preset.defaultForNew ? nil : preset.id)
                            expandedPresetId = nil
                        } label: {
                            Text(preset.defaultForNew ? i18n.string("presets.clearDefault") : i18n.string("presets.useAsDefault"))
                                .font(.caption)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            nameDraft = preset.name
                            renamingPresetId = preset.id
                        } label: {
                            Text(i18n.string("presets.rename"))
                                .font(.caption)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            deletingPresetId = preset.id
                        } label: {
                            Text(i18n.string("presets.delete"))
                                .font(.caption)
                                .foregroundStyle(p.danger)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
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

private struct ShortcutConflictDraft: Equatable {
    let targetAction: ShortcutActionIdDTO
    let existingAction: ShortcutActionIdDTO
    let proposedBinding: ShortcutBindingDTO
}

@MainActor
public struct ShortcutsModalView: View {
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?

    @State private var initialShortcuts: ShortcutMapDTO
    @State private var draftShortcuts: ShortcutMapDTO
    @State private var capturingAction: ShortcutActionIdDTO?
    @State private var pendingConflict: ShortcutConflictDraft?
    @State private var fixedConflictMessage: String?
    @State private var keyMonitor: Any?

    @MainActor
    public init(
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.i18n = i18n
        self.services = services
        self.hostSize = hostSize
        self.onClose = onClose
        let normalized = Self.normalizedMap(from: services.shortcuts)
        self._initialShortcuts = State(initialValue: normalized)
        self._draftShortcuts = State(initialValue: normalized)
    }

    public static let configurableActions: [ShortcutActionIdDTO] = [
        .toggleRecording, .addZoom, .addTrim, .addSpeed, .splitClip,
        .addAnnotation, .addAudio, .volumeMode, .recordVoiceover, .duplicate,
        .playPause, .copy, .paste,
    ]

    public static func defaultBinding(for action: ShortcutActionIdDTO) -> ShortcutBindingDTO {
        switch action {
        case .toggleRecording: return ShortcutBindingDTO(vk: 0x4F, ctrl: true, shift: true)
        case .addZoom: return ShortcutBindingDTO(vk: 0x5A)
        case .addTrim: return ShortcutBindingDTO(vk: 0x54)
        case .addSpeed: return ShortcutBindingDTO(vk: 0x53)
        case .splitClip: return ShortcutBindingDTO(vk: 0x43)
        case .addAnnotation: return ShortcutBindingDTO(vk: 0x41)
        case .addAudio: return ShortcutBindingDTO(vk: 0x4D)
        case .volumeMode: return ShortcutBindingDTO(vk: 0x4C)
        case .recordVoiceover: return ShortcutBindingDTO(vk: 0x56)
        case .duplicate: return ShortcutBindingDTO(vk: 0x44, ctrl: true)
        case .playPause: return ShortcutBindingDTO(vk: 0x20)
        case .copy: return ShortcutBindingDTO(vk: 0x43, ctrl: true)
        case .paste: return ShortcutBindingDTO(vk: 0x56, ctrl: true)
        }
    }

    public static func defaultShortcutMap() -> ShortcutMapDTO {
        if let rustDefaults = try? OpenScreenAppServices.defaultShortcuts(),
           !rustDefaults.bindings.isEmpty {
            return rustDefaults
        }
        var map = ShortcutMapDTO()
        for action in configurableActions {
            setBinding(defaultBinding(for: action), for: action, in: &map)
        }
        return map
    }

    public static func binding(in map: ShortcutMapDTO, for action: ShortcutActionIdDTO) -> ShortcutBindingDTO? {
        if action == .splitClip {
            return map.bindings["changeLayout"] ?? map.bindings["splitClip"]
        }
        return map.bindings[action.rawValue]
    }

    public static func setBinding(_ binding: ShortcutBindingDTO, for action: ShortcutActionIdDTO, in map: inout ShortcutMapDTO) {
        if action == .splitClip {
            map.bindings.removeValue(forKey: "splitClip")
            map.bindings["changeLayout"] = binding
        } else {
            map.bindings[action.rawValue] = binding
        }
    }

    public static func normalizedMap(from source: ShortcutMapDTO) -> ShortcutMapDTO {
        var result = defaultShortcutMap()
        for action in configurableActions {
            if let existing = binding(in: source, for: action) {
                setBinding(existing, for: action, in: &result)
            }
        }
        return result
    }

    public static func fixedConflictLabel(for binding: ShortcutBindingDTO) -> String? {
        if let label = try? OpenScreenAppServices.fixedShortcutConflictLabel(for: binding) {
            return label.replacingOccurrences(of: "Ctrl + ", with: "Cmd + ")
        }
        switch (binding.ctrl, binding.shift, binding.alt, binding.vk) {
        case (true, false, false, 0x5A): return "Undo (Cmd + Z)"
        case (true, true, false, 0x5A), (true, false, false, 0x59): return "Redo (Cmd + Shift + Z / Cmd + Y)"
        case (true, false, false, 0x53): return "Save Project (Cmd + S)"
        case (true, true, false, 0x53): return "Save Project As (Cmd + Shift + S)"
        case (true, false, false, 0x4F): return "Open Project (Cmd + O)"
        case (false, false, false, 0x2E), (false, false, false, 0x08): return "Delete Selected (Delete / Backspace)"
        case (false, false, false, 0x1B): return "Cancel / Deselect (Esc)"
        case (false, false, false, 0x25), (false, false, false, 0x27): return "Step Frame (Left / Right)"
        default: return nil
        }
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var hasUnsavedDraftChanges: Bool {
        draftShortcuts != initialShortcuts
    }

    private func actionLabel(_ action: ShortcutActionIdDTO) -> String {
        switch action {
        case .addAudio:
            return isFr ? "Importer musique ou effets sonores" : "Import music or sound effects"
        case .volumeMode:
            return isFr ? "Régler le volume sur la timeline" : action.displayLabel
        case .recordVoiceover:
            return isFr ? "Enregistrer une voix dans la transcription" : "Record voice in Transcript"
        case .duplicate:
            return isFr ? "Dupliquer la sélection" : "Duplicate Selected"
        case .splitClip:
            return isFr ? "Changer la disposition ici" : "Change Layout Here"
        case .playPause:
            return isFr ? "Lecture / Pause" : "Play / Pause"
        case .copy:
            return i18n.string("menu.copy")
        case .paste:
            return i18n.string("menu.paste")
        default:
            return action.displayLabel
        }
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 470, idealHeight: 680, hostSize: hostSize)
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                LucideIconView("keyboard", size: 16, strokeWidth: 2.0, fallback: "keyboard")
                    .foregroundStyle(p.brand)
                Text(i18n.string("menu.shortcuts"))
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button {
                    stopCapturing()
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.osPlain)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)

            Divider().overlay(p.border)

            // Conflict Swap Banner or Fixed Shortcut Collision Error
            if let conflict = pendingConflict {
                HStack(alignment: .center, spacing: 10) {
                    LucideIconView("alert-triangle", size: 15, strokeWidth: 2.0, fallback: "exclamationmark.triangle")
                        .foregroundStyle(p.warn)
                    Text(isFr
                        ? "« \(conflict.proposedBinding.macOSKeycap) » est déjà attribué à « \(actionLabel(conflict.existingAction)) ». Échanger ?"
                        : "\"\(conflict.proposedBinding.macOSKeycap)\" is already used by \"\(actionLabel(conflict.existingAction))\". Swap bindings?")
                        .font(.system(size: 12))
                        .foregroundStyle(p.fgEmphasis)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 6)
                    Button(isFr ? "Échanger" : "Swap") {
                        performSwap(conflict)
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                    .controlSize(.small)
                    Button(i18n.string("settings.cancel")) {
                        pendingConflict = nil
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(p.warn.opacity(0.14))
                Divider().overlay(p.border)
            } else if let fixedMsg = fixedConflictMessage {
                HStack(spacing: 8) {
                    LucideIconView("alert-circle", size: 14, strokeWidth: 2.0, fallback: "exclamationmark.circle")
                        .foregroundStyle(p.danger)
                    Text(fixedMsg)
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button {
                        fixedConflictMessage = nil
                    } label: {
                        LucideIconView("close", size: 12, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 9)
                .background(p.danger.opacity(0.12))
                Divider().overlay(p.border)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text(i18n.string("shortcuts.configurable"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)

                    VStack(spacing: 6) {
                        ForEach(Self.configurableActions) { action in
                            let current = Self.binding(in: draftShortcuts, for: action)
                            let defaultVal = Self.defaultBinding(for: action)
                            let isCustomized = (current != defaultVal)
                            let isCapturing = capturingAction == action
                            let isConflictRow = pendingConflict?.targetAction == action || pendingConflict?.existingAction == action

                            HStack(spacing: 8) {
                                Text(actionLabel(action))
                                    .font(.system(size: 13))
                                    .foregroundStyle(isConflictRow ? p.warn : p.fg)
                                Spacer()
                                Button {
                                    startCapturing(action)
                                } label: {
                                    Text(isCapturing ? i18n.string("shortcuts.pressKey") : (current?.macOSKeycap ?? i18n.string("shortcuts.unbound")))
                                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                        .foregroundStyle(isCapturing ? p.brand : p.fg2)
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 5)
                                        .background(isCapturing ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 7)
                                                .stroke(isCapturing ? p.brand : (isConflictRow ? p.warn : p.border), lineWidth: 1)
                                        )
                                }
                                .buttonStyle(.osPlain)

                                Button {
                                    resetSingleAction(action)
                                } label: {
                                    LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                        .foregroundStyle(isCustomized ? p.fg2 : p.muted.opacity(0.3))
                                        .frame(width: 24, height: 24)
                                        .background(isCustomized ? p.surface2 : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                }
                                .buttonStyle(.osPlain)
                                .disabled(!isCustomized)
                                .help(osNative: isFr ? "Réinitialiser ce raccourci (\(defaultVal.macOSKeycap))" : "Reset to default (\(defaultVal.macOSKeycap))")
                            }
                            .padding(.vertical, 2)
                        }
                    }

                    Divider().overlay(p.border)

                    Text(i18n.string("shortcuts.fixed"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.muted)

                    VStack(spacing: 6) {
                        fixedShortcutRow(i18n.string("topbar.undo"), keycap: "Cmd + Z", palette: p)
                        fixedShortcutRow(i18n.string("topbar.redo"), keycap: "Cmd + Shift + Z / Cmd + Y", palette: p)
                        fixedShortcutRow(i18n.string("menu.saveProject"), keycap: "Cmd + S", palette: p)
                        fixedShortcutRow(isFr ? "Enregistrer sous…" : "Save Project As", keycap: "Cmd + Shift + S", palette: p)
                        fixedShortcutRow(i18n.string("menu.openProject"), keycap: "Cmd + O", palette: p)
                        fixedShortcutRow(isFr ? "Supprimer la sélection" : "Delete Selected", keycap: "Delete / Backspace", palette: p)
                        fixedShortcutRow(isFr ? "Annuler / Désélectionner" : "Cancel / Deselect", keycap: "Esc", palette: p)
                        fixedShortcutRow(isFr ? "Avancer / reculer d'une image" : "Step Frame", keycap: "Left / Right", palette: p)
                        fixedShortcutRow("Timeline \(i18n.string("timeline.pan"))", keycap: "Shift + Scroll", palette: p)
                        fixedShortcutRow("Timeline \(i18n.string("timeline.zoom"))", keycap: "Cmd + Scroll", palette: p)
                    }
                }
                .padding(18)
            }

            Divider().overlay(p.border)

            HStack {
                Button {
                    stopCapturing()
                    pendingConflict = nil
                    fixedConflictMessage = nil
                    draftShortcuts = Self.defaultShortcutMap()
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                        Text(i18n.string("shortcuts.resetDefaults"))
                    }
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.muted)
                }
                .buttonStyle(.osPlain)

                Spacer()

                Button {
                    stopCapturing()
                    draftShortcuts = initialShortcuts
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    Text(i18n.string("settings.cancel"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 34)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)

                Button {
                    stopCapturing()
                    commitDraftShortcuts()
                    closeEditorModal(onClose, fallback: dismiss)
                } label: {
                    Text(i18n.string("settings.save"))
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .padding(.horizontal, 16)
                        .frame(height: 34)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
        }
        .frame(width: bounds.width, height: bounds.height ?? 680)
        .background(p.surface1)
        .osDefaultCursor()
        .onAppear {
            let normalized = Self.normalizedMap(from: services.shortcuts)
            initialShortcuts = normalized
            draftShortcuts = normalized
            pendingConflict = nil
            fixedConflictMessage = nil
        }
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

    private func applyProposedBinding(_ binding: ShortcutBindingDTO, to action: ShortcutActionIdDTO) {
        if let fixed = Self.fixedConflictLabel(for: binding) {
            pendingConflict = nil
            fixedConflictMessage = isFr
                ? "Impossible d'utiliser « \(binding.macOSKeycap) » : réservé pour \(fixed)."
                : "Cannot bind \"\(binding.macOSKeycap)\" — reserved by fixed shortcut \(fixed)."
            return
        }
        if let existing = Self.configurableActions.first(where: { other in
            other != action && Self.binding(in: draftShortcuts, for: other) == binding
        }) {
            fixedConflictMessage = nil
            pendingConflict = ShortcutConflictDraft(
                targetAction: action,
                existingAction: existing,
                proposedBinding: binding
            )
            return
        }
        fixedConflictMessage = nil
        pendingConflict = nil
        Self.setBinding(binding, for: action, in: &draftShortcuts)
    }

    private func performSwap(_ conflict: ShortcutConflictDraft) {
        let previousTargetBinding = Self.binding(in: draftShortcuts, for: conflict.targetAction)
            ?? Self.defaultBinding(for: conflict.targetAction)
        Self.setBinding(conflict.proposedBinding, for: conflict.targetAction, in: &draftShortcuts)
        Self.setBinding(previousTargetBinding, for: conflict.existingAction, in: &draftShortcuts)
        pendingConflict = nil
        fixedConflictMessage = nil
    }

    private func resetSingleAction(_ action: ShortcutActionIdDTO) {
        stopCapturing()
        let def = Self.defaultBinding(for: action)
        applyProposedBinding(def, to: action)
    }

    private func commitDraftShortcuts() {
        guard hasUnsavedDraftChanges else { return }
        do {
            try OpenScreenAppServices.saveShortcuts(configDir: services.configDir, map: draftShortcuts)
            services.shortcuts = (try? OpenScreenAppServices.loadShortcuts(configDir: services.configDir)) ?? draftShortcuts
        } catch {
            services.lastStatusMessage = error.localizedDescription
        }
    }

    private func startCapturing(_ action: ShortcutActionIdDTO) {
        stopCapturing()
        pendingConflict = nil
        fixedConflictMessage = nil
        capturingAction = action
        services.isCapturingShortcut = true
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            MainActor.assumeIsolated {
                if event.keyCode == 53 { // Escape cancels capture without closing modal
                    stopCapturing()
                    return
                }
                let vk = Self.mapEventToVirtualKey(event)
                guard vk != 0 else { return }
                let mods = event.modifierFlags
                let binding = ShortcutBindingDTO(
                    vk: vk,
                    ctrl: mods.contains(.command) || mods.contains(.control),
                    shift: mods.contains(.shift),
                    alt: mods.contains(.option)
                )
                stopCapturing()
                applyProposedBinding(binding, to: action)
            }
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
        case 122: return 0x70 // F1
        case 120: return 0x71 // F2
        case 99: return 0x72  // F3
        case 118: return 0x73 // F4
        case 96: return 0x74  // F5
        case 97: return 0x75  // F6
        case 98: return 0x76  // F7
        case 100: return 0x77 // F8
        case 101: return 0x78 // F9
        case 109: return 0x79 // F10
        case 103: return 0x7A // F11
        case 111: return 0x7B // F12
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

// MARK: - Manage Recordings Modal (backed by `os_app_recordings_scan_json`)

@MainActor
public struct ManageRecordingsModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?

    @State private var selectedPaths: Set<String> = []
    @State private var openProjectFilePaths: Set<String> = []
    @State private var usedProjectFileNames: Set<String> = []
    @State private var usedProjectPaths: Set<String> = []
    @State private var unreadableProjects: [String] = []
    @State private var projectsByPath: [String: [String]] = [:]
    @State private var trashError: String?
    @State private var showDeleteConfirmation: Bool = false
    @State private var pendingOpenProjectURL: URL?

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.hostSize = hostSize
        self.onClose = onClose
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var totalSizeBytes: UInt64 {
        services.recordings.reduce(0) { $0 + $1.sizeBytes }
    }

    private var selectedSizeBytes: UInt64 {
        services.recordings
            .filter { selectedPaths.contains($0.path) }
            .reduce(0) { $0 + $1.sizeBytes }
    }

    private func normalizedPath(_ raw: String) -> String {
        URL(fileURLWithPath: raw).standardizedFileURL.path
    }

    private func isInOpenProject(_ entry: RecordingFolderEntryDTO) -> Bool {
        openProjectFilePaths.contains(normalizedPath(entry.path))
    }

    private func isUsedInAnyProject(_ entry: RecordingFolderEntryDTO) -> Bool {
        if isInOpenProject(entry) { return true }
        let norm = normalizedPath(entry.path)
        if usedProjectPaths.contains(norm) { return true }
        return usedProjectFileNames.contains(entry.name.lowercased())
    }

    private var selectableEntries: [RecordingFolderEntryDTO] {
        services.recordings.filter { !isInOpenProject($0) }
    }

    private var unusedEntries: [RecordingFolderEntryDTO] {
        services.recordings.filter { !$0.isProject && !isUsedInAnyProject($0) }
    }

    private var allSelectableSelected: Bool {
        !selectableEntries.isEmpty && selectableEntries.allSatisfy { selectedPaths.contains($0.path) }
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 820, idealHeight: 560, hostSize: hostSize)
        ZStack {
            VStack(spacing: 0) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(i18n.string("menu.manageRecordings"))
                            .font(.system(size: 18, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text("\(services.recordings.count) · \(ByteCountFormatter.string(fromByteCount: Int64(totalSizeBytes), countStyle: .file)) · \(services.recordingsDirectory.path)")
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    Spacer()
                    Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                        LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("settings.cancel"))
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 14)

                Divider().overlay(p.border)

                // Folder & Bulk Selection Toolbar
                HStack(spacing: 7) {
                    Button {
                        chooseRecordingsFolder()
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView("folder-pen", size: 12.5, strokeWidth: 2.0, fallback: "folder.badge.gearshape")
                            Text(isFr ? "Changer de dossier…" : "Change Folder…")
                        }
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)

                    Button {
                        NSWorkspace.shared.open(services.recordingsDirectory)
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView("folder-open", size: 12.5, strokeWidth: 2.0, fallback: "folder")
                            Text(isFr ? "Ouvrir le dossier" : "Open Folder")
                        }
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)

                    Button {
                        services.refreshRecordings()
                        recomputeReferencedFiles()
                    } label: {
                        HStack(spacing: 4) {
                            LucideIconView("refresh-cw", size: 12, strokeWidth: 2.0, fallback: "arrow.clockwise")
                            Text(i18n.string("recordings.refresh"))
                        }
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)

                    Spacer()

                    Button(isFr ? "Sélectionner inutilisés (\(unusedEntries.count))" : "Select Unused (\(unusedEntries.count))") {
                        selectedPaths = Set(unusedEntries.map(\.path))
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)
                    .disabled(unusedEntries.isEmpty)

                    Button(allSelectableSelected
                        ? (isFr ? "Tout désélectionner" : "Deselect All")
                        : (isFr ? "Tout sélectionner" : "Select All")) {
                        if allSelectableSelected {
                            selectedPaths.removeAll()
                        } else {
                            selectedPaths = Set(selectableEntries.map(\.path))
                        }
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)
                    .disabled(selectableEntries.isEmpty)

                    Button {
                        showDeleteConfirmation = true
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView("trash-2", size: 12, strokeWidth: 2.0, fallback: "trash")
                            Text("\(i18n.string("recordings.moveTrash")) (\(selectedPaths.count))")
                        }
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.danger)
                    .controlSize(.small)
                    .disabled(selectedPaths.isEmpty)
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 10)

                Divider().overlay(p.border)

                if let trashError {
                    Text(trashError)
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 18)
                        .padding(.top, 10)
                }
                if !unreadableProjects.isEmpty {
                    Text((isFr ? "Projets illisibles : " : "Unreadable projects: ") + unreadableProjects.joined(separator: ", "))
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 18)
                        .padding(.top, 10)
                }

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
                                let locked = isInOpenProject(entry)
                                let used = isUsedInAnyProject(entry)
                                let checked = selectedPaths.contains(entry.path)
                                HStack(spacing: 12) {
                                    Toggle("", isOn: Binding(
                                        get: { checked },
                                        set: { isOn in
                                            guard !locked else { return }
                                            if isOn { selectedPaths.insert(entry.path) } else { selectedPaths.remove(entry.path) }
                                        }
                                    ))
                                    .labelsHidden()
                                    .osInteractiveCursor()
                                    .disabled(locked)

                                    LucideIconView(entry.isProject ? "folder-open" : "film", size: 18, strokeWidth: 1.9, fallback: entry.isProject ? "doc" : "film")
                                        .foregroundStyle(entry.isProject ? p.brand : p.fg2)

                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(entry.name)
                                                .font(.system(size: 13, weight: .medium))
                                                .foregroundStyle(p.fg)
                                                .lineLimit(1)
                                            if locked {
                                                Text(isFr ? "Projet ouvert" : "In open project")
                                                    .font(.system(size: 10, weight: .semibold))
                                                    .foregroundStyle(p.brand)
                                                    .padding(.horizontal, 6)
                                                    .padding(.vertical, 2)
                                                    .background(p.accentSoft, in: Capsule())
                                            } else if !entry.isProject && !used {
                                                Text(isFr ? "Inutilisé" : "Unused")
                                                    .font(.system(size: 10, weight: .medium))
                                                    .foregroundStyle(p.muted)
                                                    .padding(.horizontal, 6)
                                                    .padding(.vertical, 2)
                                                    .background(p.surface2, in: Capsule())
                                            }
                                        }
                                        Text(ByteCountFormatter.string(fromByteCount: Int64(entry.sizeBytes), countStyle: .file))
                                            .font(.system(size: 11, design: .monospaced))
                                            .foregroundStyle(p.muted)
                                    }

                                    Spacer()

                                    Button(entry.isProject ? i18n.string("recordings.open") : i18n.string("recordings.import")) {
                                        let url = URL(fileURLWithPath: entry.path)
                                        if entry.isProject {
                                            if controller.dirty {
                                                pendingOpenProjectURL = url
                                            } else {
                                                _ = controller.loadProjectFile(url: url)
                                                closeEditorModal(onClose, fallback: dismiss)
                                            }
                                        } else {
                                            controller.importVideoAsset(url: url)
                                            closeEditorModal(onClose, fallback: dismiss)
                                        }
                                    }
                                    .buttonStyle(.osBordered)
                                    .controlSize(.small)
                                }
                                .padding(10)
                                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                                .overlay(RoundedRectangle(cornerRadius: 10).stroke(checked ? p.brand.opacity(0.6) : p.border, lineWidth: 1))
                            }
                        }
                        .padding(18)
                    }
                }
            }

            if let targetURL = pendingOpenProjectURL {
                Color.black.opacity(0.55)
                UnsavedChangesModalView(
                    projectTitle: controller.document.project.title,
                    i18n: i18n,
                    services: services,
                    onSaveAndContinue: {
                        controller.saveProject()
                        pendingOpenProjectURL = nil
                        _ = controller.loadProjectFile(url: targetURL)
                        closeEditorModal(onClose, fallback: dismiss)
                    },
                    onDiscard: {
                        pendingOpenProjectURL = nil
                        _ = controller.loadProjectFile(url: targetURL)
                        closeEditorModal(onClose, fallback: dismiss)
                    },
                    onCancel: {
                        pendingOpenProjectURL = nil
                    }
                )
            }
        }
        .frame(width: bounds.width, height: bounds.height ?? 560)
        .background(p.surface)
        .onAppear {
            services.refreshRecordings()
            recomputeReferencedFiles()
        }
        .alert(
            isFr ? "Déplacer vers la Corbeille ?" : "Move to Trash?",
            isPresented: $showDeleteConfirmation
        ) {
            Button(i18n.string("settings.cancel"), role: .cancel) {}
            Button(i18n.string("recordings.moveTrash"), role: .destructive) {
                let toTrash = selectedPaths.filter { path in
                    !openProjectFilePaths.contains(normalizedPath(path))
                }
                trashError = nil
                for path in toTrash {
                    do {
                        try FileManager.default.trashItem(at: URL(fileURLWithPath: path), resultingItemURL: nil)
                    } catch {
                        trashError = error.localizedDescription
                    }
                }
                services.refreshRecordings()
                selectedPaths.removeAll()
                recomputeReferencedFiles()
            }
        } message: {
            let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(selectedSizeBytes), countStyle: .file)
            let users = Set(selectedPaths.flatMap { projectsByPath[$0] ?? [] }).sorted().joined(separator: ", ")
            Text((isFr
                ? "Déplacer \(selectedPaths.count) élément(s) (\(sizeStr)) vers la Corbeille ?"
                : "Move \(selectedPaths.count) selected item(s) (\(sizeStr)) to Trash?")
                + (users.isEmpty ? "" : "\n" + (isFr ? "Utilisé par : " : "Used by: ") + users))
        }
    }

    private func chooseRecordingsFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.directoryURL = services.recordingsDirectory
        panel.title = isFr ? "Choisir le dossier des enregistrements" : "Choose Recordings Folder"
        if panel.runModal() == .OK, let dir = panel.url {
            services.settings.recordingsDir = dir.path
            services.saveSettings()
            selectedPaths.removeAll()
            services.refreshRecordings()
            recomputeReferencedFiles()
        }
    }

    private func recomputeReferencedFiles() {
        var openSet = Set<String>()
        var allPaths = Set<String>()
        var allNames = Set<String>()

        func recordPath(_ raw: String?, isOpen: Bool) {
            guard let raw = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else { return }
            let std = normalizedPath(raw)
            let name = URL(fileURLWithPath: std).lastPathComponent.lowercased()
            if isOpen { openSet.insert(std) }
            allPaths.insert(std)
            if !name.isEmpty { allNames.insert(name) }
            let sidecar1 = std + ".cursor.json"
            let sidecar2 = URL(fileURLWithPath: std).deletingPathExtension().appendingPathExtension("cursor.json").path
            if isOpen {
                openSet.insert(sidecar1)
                openSet.insert(sidecar2)
            }
            allPaths.insert(sidecar1)
            allPaths.insert(sidecar2)
            allNames.insert(URL(fileURLWithPath: sidecar1).lastPathComponent.lowercased())
            allNames.insert(URL(fileURLWithPath: sidecar2).lastPathComponent.lowercased())
        }

        if let openURL = controller.currentProjectURL {
            openSet.insert(openURL.standardizedFileURL.path)
            allPaths.insert(openURL.standardizedFileURL.path)
        }
        for asset in controller.document.assets {
            recordPath(asset.originalPath, isOpen: true)
            recordPath(asset.proxyPath, isOpen: true)
            recordPath(asset.waveformPath, isOpen: true)
            recordPath(asset.cameraTrack?.sourcePath, isOpen: true)
            recordPath(asset.cameraTrack?.recordedSourcePath, isOpen: true)
            recordPath(asset.cameraTrack?.avatarSourcePath, isOpen: true)
            recordPath(asset.cameraTrack?.avatarAudioPath, isOpen: true)
        }

        // Scan saved `.openscreen` projects so files used by other projects aren't flagged Unused
        var projectFiles = Set<URL>()
        for summary in controller.projects {
            projectFiles.insert(URL(fileURLWithPath: summary.filePath).standardizedFileURL)
        }
        for entry in services.recordings where entry.isProject {
            projectFiles.insert(URL(fileURLWithPath: entry.path).standardizedFileURL)
        }
        var unreadable: [String] = []
        var projectsUsing: [String: [String]] = [:]
        for projURL in projectFiles {
            guard let data = try? Data(contentsOf: projURL),
                  let rawText = String(data: data, encoding: .utf8),
                  (try? JSONSerialization.jsonObject(with: data)) != nil else {
                unreadable.append(projURL.lastPathComponent)
                continue
            }
            for entry in services.recordings where !entry.isProject {
                if rawText.contains(entry.name) {
                    allPaths.insert(normalizedPath(entry.path))
                    projectsUsing[entry.path, default: []].append(projURL.deletingPathExtension().lastPathComponent)
                    allNames.insert(entry.name.lowercased())
                }
            }
        }

        openProjectFilePaths = openSet
        usedProjectPaths = allPaths
        usedProjectFileNames = allNames
        unreadableProjects = unreadable.sorted()
        projectsByPath = projectsUsing
        selectedPaths = selectedPaths.filter { !openSet.contains(normalizedPath($0)) }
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

    func resized(
        leftEdge: Bool,
        topEdge: Bool,
        by delta: CGSize,
        in size: CGSize,
        source: CGSize
    ) -> Self {
        let dx = Double(delta.width / max(1, size.width))
        let dy = Double(delta.height / max(1, size.height))
        let minW = min(1.0, max(0.05, 32.0 / max(1.0, Double(source.width))))
        let minH = min(1.0, max(0.05, 32.0 / max(1.0, Double(source.height))))

        var left = x
        var right = x + width
        var top = y
        var bottom = y + height

        if leftEdge {
            left = max(0.0, min(right - minW, x + dx))
        } else {
            right = min(1.0, max(left + minW, x + width + dx))
        }
        if topEdge {
            top = max(0.0, min(bottom - minH, y + dy))
        } else {
            bottom = min(1.0, max(top + minH, y + height + dy))
        }

        return Self(
            x: left,
            y: top,
            width: max(minW, right - left),
            height: max(minH, bottom - top)
        )
    }
}

// MARK: - Edit Clip Crop / Trim / Rotate Modal (`18_edit_clip_open.png`, `dlg.edit_clip.full`)

private struct StagedClipEdit: Equatable {
    var sourceStartSec: Double
    var sourceEndSec: Double
    var crop: AxcutClipCropRegionModel
    var rotated180: Bool
}

private enum CropNumericField: Hashable {
    case x
    case y
    case width
    case height
}

@MainActor
public struct EditClipModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public let clipId: String
    public var initialDraggedDemo: Bool
    public var initialRatio: String?
    public var initialRotation: Int?
    public var hostSize: CGSize?
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @State private var activeClipId: String
    @State private var stagedEdits: [String: StagedClipEdit] = [:]
    @State private var sourceStartSec: Double = 0
    @State private var sourceEndSec: Double = 6
    @State private var maxDurationSec: Double = 12
    @State private var crop = AxcutClipCropRegionModel.fullFrame
    @GestureState private var cropDrag: CGSize = .zero
    @State private var resizeOriginDisplayed: AxcutClipCropRegionModel?
    @State private var rotated180: Bool = false
    @State private var previewImage: NSImage?
    @State private var previewPlayer: AVPlayer?
    @State private var previewTimeSec: Double = 0
    @State private var isPlaying: Bool = false
    @State private var isMuted: Bool = true
    @State private var playbackTask: Task<Void, Never>?
    @State private var trimInDragOrigin: Double?
    @State private var trimOutDragOrigin: Double?

    @State private var xFieldText: String = "0"
    @State private var yFieldText: String = "0"
    @State private var widthFieldText: String = "1920"
    @State private var heightFieldText: String = "1080"
    @FocusState private var focusedCropField: CropNumericField?

    private let ratios = ["Free", "16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"]
    @State private var selectedRatioLabel: String = "Free"
    @State private var appliedInitialOverrides: Bool = false

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        clipId: String,
        initialDraggedDemo: Bool = false,
        initialRatio: String? = nil,
        initialRotation: Int? = nil,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.clipId = clipId
        self.initialDraggedDemo = initialDraggedDemo
        self.initialRatio = initialRatio
        self.initialRotation = initialRotation
        self.hostSize = hostSize
        self.onClose = onClose
        self._activeClipId = State(initialValue: clipId)
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var orderedClips: [AxcutClipModel] {
        controller.document.timeline.clips.sorted { $0.timelineStartSec < $1.timelineStartSec }
    }

    private var clip: AxcutClipModel? {
        controller.document.timeline.clips.first { $0.id == activeClipId }
            ?? controller.document.timeline.clips.first { $0.id == clipId }
            ?? orderedClips.first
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

    private var minTrimDurationSec: Double {
        min(0.5, max(0.1, maxDurationSec * 0.25))
    }

    nonisolated public static func resolvedSourceEndSec(for clip: AxcutClipModel, asset: AxcutAssetModel? = nil) -> Double {
        if let explicitEnd = clip.sourceEndSec, explicitEnd.isFinite, explicitEnd > clip.sourceStartSec {
            return explicitEnd
        }
        let clipSpan = max(0.0, clip.timelineEndSec - clip.timelineStartSec)
        let assetDur = (asset?.durationSec).flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? 0.0
        if clipSpan > 0 {
            return clip.sourceStartSec + clipSpan
        }
        return assetDur > 0 ? assetDur : max(clip.sourceStartSec + 1.0, 1.0)
    }

    nonisolated public static func resolvedOriginalDurationSec(for clip: AxcutClipModel, asset: AxcutAssetModel? = nil) -> Double {
        let clipSpan = max(0.0, clip.timelineEndSec - clip.timelineStartSec)
        let assetDur = (asset?.durationSec).flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? 0.0
        let explicitEnd = (clip.sourceEndSec).flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? 0.0
        let baseDur = assetDur > 0 ? assetDur : (clip.sourceStartSec + clipSpan)
        return max(1.0, baseDur, explicitEnd)
    }

    private func clipDiffers(_ targetClip: AxcutClipModel, edit: StagedClipEdit) -> Bool {
        let original = targetClip.cropRegion ?? .fullFrame
        let targetAsset = controller.document.assets.first(where: { $0.id == targetClip.assetId })
        let origSourceEnd = Self.resolvedSourceEndSec(for: targetClip, asset: targetAsset)
        return abs(original.x - edit.crop.x) > 1e-6 || abs(original.y - edit.crop.y) > 1e-6 ||
            abs(original.width - edit.crop.width) > 1e-6 || abs(original.height - edit.crop.height) > 1e-6 ||
            abs(targetClip.sourceStartSec - edit.sourceStartSec) > 1e-4 ||
            abs(origSourceEnd - edit.sourceEndSec) > 1e-4 ||
            edit.rotated180 != (targetClip.rotation == 180)
    }

    private var currentClipEdit: StagedClipEdit {
        StagedClipEdit(
            sourceStartSec: sourceStartSec,
            sourceEndSec: sourceEndSec,
            crop: crop,
            rotated180: rotated180
        )
    }

    private var isActiveClipDirty: Bool {
        guard let clip else { return false }
        return clipDiffers(clip, edit: currentClipEdit)
    }

    private var isDirty: Bool {
        if isActiveClipDirty { return true }
        for (cid, edit) in stagedEdits where cid != clip?.id {
            if let target = controller.document.timeline.clips.first(where: { $0.id == cid }),
               clipDiffers(target, edit: edit) {
                return true
            }
        }
        return false
    }

    private func isClipModifiedInSession(_ targetClip: AxcutClipModel) -> Bool {
        if targetClip.id == clip?.id {
            return isActiveClipDirty
        }
        if let staged = stagedEdits[targetClip.id] {
            return clipDiffers(targetClip, edit: staged)
        }
        return false
    }

    private func reset() {
        guard let clip else { return }
        maxDurationSec = Self.resolvedOriginalDurationSec(for: clip, asset: asset)
        sourceStartSec = max(0, min(maxDurationSec - 0.1, clip.sourceStartSec))
        sourceEndSec = max(sourceStartSec + 0.1, min(maxDurationSec, Self.resolvedSourceEndSec(for: clip, asset: asset)))
        crop = clip.cropRegion ?? .fullFrame
        selectedRatioLabel = "Free"
        rotated180 = (clip.rotation == 180)
        stagedEdits.removeValue(forKey: clip.id)
        syncNumericFieldsFromCrop()
        seekPreview(to: sourceStartSec)
    }

    private func ratioValue(_ label: String) -> Double? {
        let parts = label.split(separator: ":").compactMap { Double($0) }
        return parts.count == 2 ? parts[0] / parts[1] : nil
    }

    private func normalizedRatioLabel(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return ratios.first { $0.caseInsensitiveCompare(trimmed) == .orderedSame }
    }

    private var selectedRatio: String {
        selectedRatioLabel
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 760, idealHeight: nil, hostSize: hostSize)
        let compactHeight = (bounds.maxHeight ?? 800) < 700
        let previewHeight: CGFloat = compactHeight ? 210 : 280

        CappedModalHeightLayout(maxHeight: bounds.maxHeight) {
            VStack(alignment: .leading, spacing: compactHeight ? 10 : 12) {
                // Pinned Header (`18_edit_clip_open.png` & `19_edit_clip_dragged.png`)
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(i18n.string("inspector.editClip"))
                            .font(.system(size: 19, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(asset?.label ?? "screen.mp4")
                            .font(.system(size: 12.5))
                            .foregroundStyle(p.muted)
                    }
                    Spacer()
                    Button {
                        stopPlayback()
                        closeEditorModal(onClose, fallback: dismiss)
                    } label: {
                        LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("settings.cancel"))
                }

                if hostSize != nil {
                    ViewThatFits(in: .vertical) {
                        editClipMiddleContent(previewHeight: previewHeight, palette: p)
                            .fixedSize(horizontal: false, vertical: true)
                        ScrollView(.vertical) {
                            editClipMiddleContent(previewHeight: previewHeight, palette: p)
                                .padding(.trailing, 4)
                        }
                    }
                } else {
                    editClipMiddleContent(previewHeight: previewHeight, palette: p)
                }

                // Pinned Footer
                HStack(spacing: 10) {
                    Button(action: reset) {
                        Text(i18n.string("clip.reset"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(isActiveClipDirty ? p.fg2 : p.muted)
                            .padding(.horizontal, 14)
                            .frame(height: 36)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                            .contentShape(RoundedRectangle(cornerRadius: 9))
                    }
                    .buttonStyle(.osPlain)
                    .disabled(!isActiveClipDirty)

                    Spacer()

                    Button {
                        stopPlayback()
                        closeEditorModal(onClose, fallback: dismiss)
                    } label: {
                        Text(i18n.string("settings.cancel"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 14)
                            .frame(height: 36)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                            .contentShape(RoundedRectangle(cornerRadius: 9))
                    }
                    .buttonStyle(.osPlain)

                    Button {
                        applyAllEditsAndClose()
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
                    .buttonStyle(.osPlain)
                    .disabled(!isDirty)
                }
            }
            .padding(.horizontal, 22)
            .padding(.top, 10)
            .padding(.bottom, 14)
            .frame(width: bounds.width, alignment: .top)
        }
        .background(p.surface)
        .osDefaultCursor()
        .onAppear {
            loadClipState(clipId: activeClipId, applyDemo: initialDraggedDemo)
        }
        .onDisappear {
            stopPlayback()
        }
        .onChange(of: focusedCropField) { newFocus in
            if newFocus == nil {
                commitNumericFields()
            }
        }
    }

    private func editClipMiddleContent(previewHeight: CGFloat, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            // Multi-clip switcher strip when project has > 1 clip
            if orderedClips.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(Array(orderedClips.enumerated()), id: \.element.id) { idx, item in
                            let selected = item.id == clip?.id
                            let modified = isClipModifiedInSession(item)
                            let label = controller.document.assets.first(where: { $0.id == item.assetId })?.label ?? "Clip \(idx + 1)"
                            Button {
                                switchToClip(item.id)
                            } label: {
                                HStack(spacing: 6) {
                                    Text("\(idx + 1). \(label)")
                                        .font(.system(size: 11.5, weight: selected ? .semibold : .medium))
                                        .lineLimit(1)
                                    if modified {
                                        Circle()
                                            .fill(p.brand)
                                            .frame(width: 6, height: 6)
                                    }
                                }
                                .foregroundStyle(selected ? p.fgEmphasis : p.fg2)
                                .padding(.horizontal, 10)
                                .frame(height: 28)
                                .background(selected ? p.accentSoft : p.surface2, in: Capsule())
                                .overlay(Capsule().stroke(selected ? p.brand : p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
            }

            // Live video preview + interactive crop box with body drag & 4 corner resize handles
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
                    if let previewPlayer {
                        NativeVideoPlayerLayerView(player: previewPlayer, videoGravity: .resizeAspect, rotated180: rotated180)
                            .frame(width: w, height: h)
                    } else if let previewImage {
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
                    .allowsHitTesting(false)

                    // Crop box with white border + 4 corner L-brackets + 4 edge grips
                    ZStack {
                        Rectangle()
                            .stroke(Color.white.opacity(0.9), lineWidth: 1.5)
                        CropCornerBracketsOverlay()
                        // Edge midpoint bars
                        Rectangle().fill(Color.white).frame(width: 24, height: 3).offset(y: -rh * 0.5)
                        Rectangle().fill(Color.white).frame(width: 24, height: 3).offset(y: rh * 0.5)
                        Rectangle().fill(Color.white).frame(width: 3, height: 24).offset(x: -rw * 0.5)
                        Rectangle().fill(Color.white).frame(width: 3, height: 24).offset(x: rw * 0.5)
                    }
                    .frame(width: rw, height: rh)
                    .contentShape(Rectangle())
                    .osGrabCursor(active: cropDrag != .zero)
                    .gesture(
                        DragGesture(coordinateSpace: .global)
                            .updating($cropDrag) { value, state, _ in state = value.translation }
                            .onEnded { value in
                                crop = crop.oriented(rotated180)
                                    .moved(by: value.translation, in: size)
                                    .oriented(rotated180)
                                syncNumericFieldsFromCrop()
                            }
                    )
                    .offset(x: rx, y: ry)

                    // 4 Corner resize drag handles
                    cropCornerHandle(leftEdge: true, topEdge: true, x: rx, y: ry, size: size)
                    cropCornerHandle(leftEdge: false, topEdge: true, x: rx + rw, y: ry, size: size)
                    cropCornerHandle(leftEdge: true, topEdge: false, x: rx, y: ry + rh, size: size)
                    cropCornerHandle(leftEdge: false, topEdge: false, x: rx + rw, y: ry + rh, size: size)
                }
                .frame(width: w, height: h)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .position(x: geo.size.width / 2, y: geo.size.height / 2)
            }
            .frame(height: previewHeight)

            // Live Preview Transport Bar: Play/Pause + Scrubber + Timecode + Mute
            HStack(spacing: 10) {
                Button {
                    togglePlayback()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView(isPlaying ? "pause" : "play", size: 12.5, strokeWidth: 2.2, fallback: isPlaying ? "pause.fill" : "play.fill")
                        Text(isPlaying ? (isFr ? "Pause" : "Pause") : (isFr ? "Lire" : "Play"))
                    }
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(isPlaying ? p.accentOn : p.fgEmphasis)
                    .padding(.horizontal, 11)
                    .frame(height: 28)
                    .background(isPlaying ? p.brand : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(isPlaying ? Color.clear : p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                Slider(
                    value: Binding(
                        get: { max(sourceStartSec, min(sourceEndSec, previewTimeSec)) },
                        set: { newTime in
                            if isPlaying { stopPlayback() }
                            seekPreview(to: newTime)
                        }
                    ),
                    in: sourceStartSec...max(sourceStartSec + 0.1, sourceEndSec)
                )
                .tint(p.brand)
                .osInteractiveCursor()

                Text("\(formatTime(previewTimeSec)) / \(formatTime(sourceEndSec))")
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(p.fg2)
                    .frame(minWidth: 94, alignment: .trailing)

                Button {
                    isMuted.toggle()
                    previewPlayer?.isMuted = isMuted
                } label: {
                    LucideIconView(isMuted ? "volume-x" : "volume-2", size: 13.5, strokeWidth: 2.0, fallback: isMuted ? "speaker.slash" : "speaker.wave.2")
                        .foregroundStyle(isMuted ? p.muted : p.fgEmphasis)
                        .frame(width: 28, height: 28)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)
                .help(osNative: isMuted ? (isFr ? "Activer le son" : "Unmute preview") : (isFr ? "Couper le son" : "Mute preview"))
            }

            // Duration / Trim Range / Final Duration readout row
            HStack(spacing: 28) {
                statBlock(formatTime(maxDurationSec), label: i18n.string("clip.originalDuration"), palette: p)
                statBlock("\(formatTime(sourceStartSec))–\(formatTime(sourceEndSec))", label: i18n.string("clip.trimRange"), palette: p)
                statBlock(formatTime(max(0, sourceEndSec - sourceStartSec)), label: i18n.string("clip.finalDuration"), palette: p)
                Spacer()
                Text(isFr ? "Glissez les poignées Début / Fin pour rogner" : "Drag In & Out handles to trim")
                    .font(.system(size: 11))
                    .foregroundStyle(p.muted)
                    .lineLimit(1)
            }

            // Dual-handle Source-range trim track (In handle + Scrubbable Kept Range + Out handle + Playhead)
            VStack(spacing: 4) {
                HStack {
                    Text("0:00.0").font(.system(size: 10.5, design: .monospaced)).foregroundStyle(p.muted)
                    Spacer()
                    Text(formatTime(maxDurationSec)).font(.system(size: 10.5, design: .monospaced)).foregroundStyle(p.muted)
                }
                GeometryReader { geo in
                    let tw = max(1, geo.size.width)
                    let dur = max(0.1, maxDurationSec)
                    let startFrac = max(0, min(1, sourceStartSec / dur))
                    let endFrac = max(startFrac, min(1, sourceEndSec / dur))
                    let playFrac = max(0, min(1, previewTimeSec / dur))
                    let x0 = CGFloat(startFrac) * tw
                    let x1 = CGFloat(endFrac) * tw
                    let bw = max(28, x1 - x0)
                    let handleW: CGFloat = 14

                    ZStack(alignment: .leading) {
                        // Full source groove (click/drag scrubs playhead within kept range)
                        RoundedRectangle(cornerRadius: 8)
                            .fill(p.surface2)
                            .frame(height: 34)
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            .contentShape(Rectangle())
                            .osInteractiveCursor()
                            .gesture(
                                DragGesture(minimumDistance: 0)
                                    .onChanged { val in
                                        if isPlaying { stopPlayback() }
                                        let raw = Double(val.location.x / tw) * dur
                                        let clamped = max(sourceStartSec, min(sourceEndSec, raw))
                                        seekPreview(to: (clamped * 10).rounded() / 10)
                                    }
                            )

                        // Kept range fill
                        RoundedRectangle(cornerRadius: 8)
                            .fill(LinearGradient(colors: [Color(hex: "#4ade9e"), Color(hex: "#10b981")], startPoint: .top, endPoint: .bottom))
                            .frame(width: bw, height: 34)
                            .offset(x: x0)
                            .allowsHitTesting(false)

                        // Left In trim handle
                        ZStack {
                            RoundedRectangle(cornerRadius: 5)
                                .fill(Color.white.opacity(0.92))
                                .frame(width: handleW, height: 34)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 1)
                                        .fill(Color(hex: "#0b1220"))
                                        .frame(width: 2.5, height: 14)
                                )
                                .overlay(RoundedRectangle(cornerRadius: 5).stroke(Color(hex: "#0b1220").opacity(0.35), lineWidth: 1))
                        }
                        .frame(width: handleW + 8, height: 36)
                        .contentShape(Rectangle())
                        .osResizeCursor(horizontal: true)
                        .gesture(
                            DragGesture(minimumDistance: 0, coordinateSpace: .global)
                                .onChanged { val in
                                    if isPlaying { stopPlayback() }
                                    if trimInDragOrigin == nil { trimInDragOrigin = sourceStartSec }
                                    let origin = trimInDragOrigin ?? sourceStartSec
                                    let delta = Double(val.translation.width / tw) * dur
                                    let maxAllowed = max(0, sourceEndSec - minTrimDurationSec)
                                    let next = max(0, min(maxAllowed, ((origin + delta) * 10).rounded() / 10))
                                    sourceStartSec = next
                                    seekPreview(to: next)
                                }
                                .onEnded { _ in trimInDragOrigin = nil }
                        )
                        .help(osNative: isFr ? "Poignée de début (In)" : "Trim In handle")
                        .offset(x: x0 - 4)

                        // Right Out trim handle
                        ZStack {
                            RoundedRectangle(cornerRadius: 5)
                                .fill(Color.white.opacity(0.92))
                                .frame(width: handleW, height: 34)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 1)
                                        .fill(Color(hex: "#0b1220"))
                                        .frame(width: 2.5, height: 14)
                                )
                                .overlay(RoundedRectangle(cornerRadius: 5).stroke(Color(hex: "#0b1220").opacity(0.35), lineWidth: 1))
                        }
                        .frame(width: handleW + 8, height: 36)
                        .contentShape(Rectangle())
                        .osResizeCursor(horizontal: true)
                        .gesture(
                            DragGesture(minimumDistance: 0, coordinateSpace: .global)
                                .onChanged { val in
                                    if isPlaying { stopPlayback() }
                                    if trimOutDragOrigin == nil { trimOutDragOrigin = sourceEndSec }
                                    let origin = trimOutDragOrigin ?? sourceEndSec
                                    let delta = Double(val.translation.width / tw) * dur
                                    let minAllowed = min(maxDurationSec, sourceStartSec + minTrimDurationSec)
                                    let next = max(minAllowed, min(maxDurationSec, ((origin + delta) * 10).rounded() / 10))
                                    sourceEndSec = next
                                    seekPreview(to: next)
                                }
                                .onEnded { _ in trimOutDragOrigin = nil }
                        )
                        .help(osNative: isFr ? "Poignée de fin (Out)" : "Trim Out handle")
                        .offset(x: max(x0 + handleW, x0 + bw - handleW) - 4)

                        // Playhead needle
                        Rectangle()
                            .fill(p.playhead)
                            .frame(width: 2, height: 38)
                            .offset(x: CGFloat(playFrac) * tw)
                            .allowsHitTesting(false)
                    }
                }
                .frame(height: 38)
            }

            // Ratio + Rotation row
            HStack(spacing: 8) {
                Text(i18n.string("clip.ratio")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                ForEach(ratios, id: \.self) { r in
                    let active = selectedRatio == r
                    Button {
                        selectedRatioLabel = r
                        if let ratio = ratioValue(r) {
                            crop = crop.fitted(to: ratio, source: sourceSize)
                        } else {
                            crop = .fullFrame
                        }
                        syncNumericFieldsFromCrop()
                    } label: {
                        Text(r)
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .padding(.horizontal, 10)
                            .frame(height: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }

                Spacer()

                Text(i18n.string("clip.rotation")).font(.system(size: 12, weight: .semibold)).foregroundStyle(p.fg2)
                ForEach([false, true], id: \.self) { is180 in
                    let active = rotated180 == is180
                    Button {
                        rotated180 = is180
                        syncNumericFieldsFromCrop()
                    } label: {
                        Text(is180 ? "180°" : "0°")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .padding(.horizontal, 10)
                            .frame(height: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
            }

            // Editable X / Y / Width / Height numeric inputs synced bidirectionally with crop box
            HStack(spacing: 10) {
                editablePxField("X (px)", text: $xFieldText, field: .x, palette: p)
                editablePxField("Y (px)", text: $yFieldText, field: .y, palette: p)
                editablePxField("Width (px)", text: $widthFieldText, field: .width, palette: p)
                editablePxField("Height (px)", text: $heightFieldText, field: .height, palette: p)
            }
        }
    }

    private func cropCornerHandle(
        leftEdge: Bool,
        topEdge: Bool,
        x: CGFloat,
        y: CGFloat,
        size: CGSize
    ) -> some View {
        ZStack {
            Circle()
                .fill(Color.white)
                .frame(width: 11, height: 11)
                .overlay(Circle().stroke(Color.black.opacity(0.65), lineWidth: 1.5))
        }
        .frame(width: 24, height: 24)
        .contentShape(Rectangle())
        .osInteractiveCursor()
        .gesture(
            DragGesture(minimumDistance: 0, coordinateSpace: .global)
                .onChanged { val in
                    if resizeOriginDisplayed == nil {
                        resizeOriginDisplayed = crop.oriented(rotated180)
                    }
                    guard let origin = resizeOriginDisplayed else { return }
                    let resizedDisplayed = origin.resized(
                        leftEdge: leftEdge,
                        topEdge: topEdge,
                        by: val.translation,
                        in: size,
                        source: sourceSize
                    )
                    crop = resizedDisplayed.oriented(rotated180)
                    syncNumericFieldsFromCrop()
                }
                .onEnded { _ in
                    resizeOriginDisplayed = nil
                    syncNumericFieldsFromCrop()
                }
        )
        .position(x: x, y: y)
    }

    private func switchToClip(_ targetId: String) {
        guard targetId != activeClipId else { return }
        commitNumericFields()
        if let cur = clip {
            stagedEdits[cur.id] = currentClipEdit
        }
        stopPlayback()
        activeClipId = targetId
        loadClipState(clipId: targetId, applyDemo: false)
    }

    private func loadClipState(clipId targetId: String, applyDemo: Bool) {
        guard let target = controller.document.timeline.clips.first(where: { $0.id == targetId }) ?? orderedClips.first else {
            return
        }
        activeClipId = target.id
        let targetAsset = controller.document.assets.first(where: { $0.id == target.assetId })
        maxDurationSec = Self.resolvedOriginalDurationSec(for: target, asset: targetAsset)

        if let staged = stagedEdits[target.id] {
            sourceStartSec = max(0, min(maxDurationSec - 0.1, staged.sourceStartSec))
            sourceEndSec = max(sourceStartSec + 0.1, min(maxDurationSec, staged.sourceEndSec))
            crop = staged.crop
            rotated180 = staged.rotated180
        } else {
            let defaultSourceEnd = Self.resolvedSourceEndSec(for: target, asset: targetAsset)
            sourceStartSec = max(0, min(maxDurationSec - 0.1, target.sourceStartSec))
            sourceEndSec = max(sourceStartSec + 0.1, min(maxDurationSec, defaultSourceEnd))
            crop = target.cropRegion ?? .fullFrame
            rotated180 = (target.rotation == 180)
            if applyDemo {
                sourceStartSec = 1.0
                sourceEndSec = min(maxDurationSec, max(1.5, 6.0))
                crop = AxcutClipCropRegionModel(
                    x: 267.0 / 1920.0,
                    y: 150.0 / 1080.0,
                    width: 1653.0 / 1920.0,
                    height: 930.0 / 1080.0
                )
            }
        }

        previewImage = nil
        if let videoPath = targetAsset?.originalPath, !videoPath.isEmpty, FileManager.default.fileExists(atPath: videoPath) {
            let url = URL(fileURLWithPath: videoPath)
            let player = AVPlayer(url: url)
            player.isMuted = isMuted
            previewPlayer = player

            let avAsset = AVURLAsset(url: url)
            let gen = AVAssetImageGenerator(asset: avAsset)
            gen.appliesPreferredTrackTransform = true
            let t = CMTime(seconds: sourceStartSec, preferredTimescale: 600)
            if let cg = try? gen.copyCGImage(at: t, actualTime: nil) {
                previewImage = NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
            }
        } else {
            previewPlayer = nil
        }

        if !appliedInitialOverrides {
            appliedInitialOverrides = true
            if let rawRatio = initialRatio, let matched = normalizedRatioLabel(rawRatio) {
                selectedRatioLabel = matched
                if let ratio = ratioValue(matched) {
                    crop = crop.fitted(to: ratio, source: sourceSize)
                } else {
                    crop = .fullFrame
                }
            } else {
                selectedRatioLabel = "Free"
            }
            if let rot = initialRotation {
                rotated180 = (rot == 180)
            }
        }

        syncNumericFieldsFromCrop()
        seekPreview(to: sourceStartSec)
    }

    private func syncNumericFieldsFromCrop() {
        let displayed = crop.oriented(rotated180)
        xFieldText = "\(Int((displayed.x * sourceSize.width).rounded()))"
        yFieldText = "\(Int((displayed.y * sourceSize.height).rounded()))"
        widthFieldText = "\(Int((displayed.width * sourceSize.width).rounded()))"
        heightFieldText = "\(Int((displayed.height * sourceSize.height).rounded()))"
    }

    private func commitNumericFields() {
        let srcW = max(1, Int(sourceSize.width.rounded()))
        let srcH = max(1, Int(sourceSize.height.rounded()))
        let displayed = crop.oriented(rotated180)

        let curX = Int((displayed.x * sourceSize.width).rounded())
        let curY = Int((displayed.y * sourceSize.height).rounded())
        let curW = Int((displayed.width * sourceSize.width).rounded())
        let curH = Int((displayed.height * sourceSize.height).rounded())

        let parsedX = Int(xFieldText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? curX
        let parsedY = Int(yFieldText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? curY
        let parsedW = Int(widthFieldText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? curW
        let parsedH = Int(heightFieldText.trimmingCharacters(in: .whitespacesAndNewlines)) ?? curH

        let minPxW = min(srcW, 32)
        let minPxH = min(srcH, 32)
        let w = max(minPxW, min(srcW, parsedW))
        let h = max(minPxH, min(srcH, parsedH))
        let x = max(0, min(srcW - w, parsedX))
        let y = max(0, min(srcH - h, parsedY))

        let nextDisplayed = AxcutClipCropRegionModel(
            x: Double(x) / Double(srcW),
            y: Double(y) / Double(srcH),
            width: Double(w) / Double(srcW),
            height: Double(h) / Double(srcH)
        )
        crop = nextDisplayed.oriented(rotated180)
        syncNumericFieldsFromCrop()
    }

    private func togglePlayback() {
        if isPlaying {
            stopPlayback()
            return
        }
        if previewTimeSec < sourceStartSec || previewTimeSec >= sourceEndSec - 0.05 {
            seekPreview(to: sourceStartSec)
        }
        isPlaying = true
        previewPlayer?.isMuted = isMuted
        previewPlayer?.play()
        playbackTask?.cancel()
        playbackTask = Task { @MainActor in
            while !Task.isCancelled && isPlaying {
                try? await Task.sleep(nanoseconds: 33_333_333)
                guard !Task.isCancelled, isPlaying else { break }
                if let player = previewPlayer {
                    let cur = player.currentTime().seconds
                    if cur.isFinite {
                        if cur >= sourceEndSec - 0.02 {
                            previewTimeSec = sourceStartSec
                            stopPlayback()
                            seekPreview(to: sourceStartSec)
                            break
                        } else {
                            previewTimeSec = max(sourceStartSec, min(sourceEndSec, cur))
                        }
                        continue
                    }
                }
                let next = previewTimeSec + (1.0 / 30.0)
                if next >= sourceEndSec {
                    previewTimeSec = sourceStartSec
                    stopPlayback()
                    break
                } else {
                    previewTimeSec = next
                }
            }
        }
    }

    private func stopPlayback() {
        isPlaying = false
        playbackTask?.cancel()
        playbackTask = nil
        previewPlayer?.pause()
    }

    private func seekPreview(to seconds: Double) {
        let clamped = max(0, min(maxDurationSec, seconds))
        previewTimeSec = clamped
        guard let previewPlayer else { return }
        let cm = CMTime(seconds: clamped, preferredTimescale: 600)
        previewPlayer.seek(
            to: cm,
            toleranceBefore: CMTime(seconds: 0.03, preferredTimescale: 600),
            toleranceAfter: CMTime(seconds: 0.03, preferredTimescale: 600)
        )
    }

    private func applyAllEditsAndClose() {
        commitNumericFields()
        stopPlayback()
        var allToApply = stagedEdits
        if let cur = clip {
            allToApply[cur.id] = currentClipEdit
        }
        for targetClip in orderedClips {
            guard let edit = allToApply[targetClip.id], clipDiffers(targetClip, edit: edit) else { continue }
            controller.updateClipEdit(
                clipId: targetClip.id,
                sourceStartSec: edit.sourceStartSec,
                sourceEndSec: edit.sourceEndSec,
                cropRegion: edit.crop == .fullFrame ? nil : edit.crop,
                rotation: edit.rotated180 ? 180 : nil
            )
        }
        closeEditorModal(onClose, fallback: dismiss)
    }

    private func statBlock(_ value: String, label: String, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.system(size: 13.5, weight: .semibold)).monospacedDigit().foregroundStyle(p.fgEmphasis)
            Text(label).font(.system(size: 11.5)).foregroundStyle(p.muted)
        }
    }

    private func editablePxField(
        _ label: String,
        text: Binding<String>,
        field: CropNumericField,
        palette p: ResolvedThemePalette
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(p.muted)
            TextField("0", text: text)
                .textFieldStyle(.plain)
                .font(.system(size: 12.5, design: .monospaced))
                .foregroundStyle(p.fg)
                .focused($focusedCropField, equals: field)
                .onSubmit {
                    commitNumericFields()
                    focusedCropField = nil
                }
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 32)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(focusedCropField == field ? p.brand : p.border, lineWidth: 1)
                )
                .osTextCursor()
        }
        .frame(maxWidth: .infinity)
    }

    private func formatTime(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }
}

// MARK: - Unsaved Changes Confirmation Modal (`dlg.projects.full`)

@MainActor
public struct UnsavedChangesModalView: View {
    public let projectTitle: String
    public var isExportBusy: Bool
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onSaveAndContinue: () -> Void
    public var onDiscard: () -> Void
    public var onCancel: () -> Void

    @MainActor
    public init(
        projectTitle: String,
        isExportBusy: Bool = false,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        onSaveAndContinue: @escaping () -> Void,
        onDiscard: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.projectTitle = projectTitle
        self.isExportBusy = isExportBusy
        self.i18n = i18n
        self.services = services
        self.onSaveAndContinue = onSaveAndContinue
        self.onDiscard = onDiscard
        self.onCancel = onCancel
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    public var body: some View {
        let p = services.palette
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 10) {
                LucideIconView("alert-triangle", size: 20, strokeWidth: 2.0, fallback: "exclamationmark.triangle.fill")
                    .foregroundStyle(p.warn)
                Text(isFr ? "Modifications non enregistrées" : "Unsaved Changes")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(isFr
                    ? "Enregistrer les modifications apportées à « \(projectTitle) » avant de continuer ?"
                    : "Save changes to \"\(projectTitle)\" before continuing?")
                    .font(.system(size: 13.5))
                    .foregroundStyle(p.fg)
                    .fixedSize(horizontal: false, vertical: true)
                if isExportBusy {
                    Text(isFr
                        ? "Un export est en cours — abandonner le projet interrompra l'opération."
                        : "An export is currently in progress — discarding will cancel it.")
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(isFr
                        ? "Vos modifications non enregistrées seront perdues si vous continuez sans enregistrer."
                        : "Your unsaved changes will be lost if you continue without saving.")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Divider().overlay(p.border)

            HStack(spacing: 8) {
                Button {
                    onDiscard()
                } label: {
                    Text(isFr ? "Ne pas enregistrer" : "Discard")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.danger)
                        .padding(.horizontal, 12)
                        .frame(height: 34)
                        .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.35), lineWidth: 1))
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)

                Spacer()

                Button {
                    onCancel()
                } label: {
                    Text(i18n.string("settings.cancel"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 34)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)

                Button {
                    onSaveAndContinue()
                } label: {
                    Text(isFr ? "Enregistrer et continuer" : "Save & Continue")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .padding(.horizontal, 16)
                        .frame(height: 34)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(20)
        .frame(width: 460)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(p.border, lineWidth: 1))
        .shadow(color: .black.opacity(0.45), radius: 24, y: 10)
    }
}

// MARK: - New Project Modal (`dlg.projects.full`)

private enum NewProjectStartAction: String, CaseIterable, Identifiable {
    case empty
    case importMedia
    case recordScreen

    var id: String { rawValue }
}

@MainActor
public struct NewProjectModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var hostSize: CGSize?
    public var onImportMedia: (() -> Void)?
    public var onStartRecording: (() -> Void)?
    public var onClose: (() -> Void)?
    @Environment(\.dismiss) private var dismiss

    @State private var projectTitleDraft: String = ""
    @State private var startAction: NewProjectStartAction = .empty
    @State private var showUnsavedGuard: Bool = false
    @FocusState private var titleFieldFocused: Bool

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        hostSize: CGSize? = nil,
        onImportMedia: (() -> Void)? = nil,
        onStartRecording: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.hostSize = hostSize
        self.onImportMedia = onImportMedia
        self.onStartRecording = onStartRecording
        self.onClose = onClose
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var resolvedTitle: String {
        let trimmed = projectTitleDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? (isFr ? "Projet sans titre" : "Untitled project") : trimmed
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 540, idealHeight: 348, hostSize: hostSize)
        ZStack {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 10) {
                    LucideIconView("file-plus", size: 18, strokeWidth: 2.0, fallback: "doc.badge.plus")
                        .foregroundStyle(p.brand)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(isFr ? "Nouveau projet" : "New Project")
                            .font(.system(size: 18, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(isFr ? "Nommez votre projet et choisissez comment commencer." : "Name your project and pick how to get started.")
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                    }
                    Spacer()
                    Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                        LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("settings.cancel"))
                }

                Divider().overlay(p.borderSoft)

                VStack(alignment: .leading, spacing: 6) {
                    Text(isFr ? "Nom du projet" : "Project Name")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    TextField(isFr ? "Projet sans titre" : "Untitled project", text: $projectTitleDraft)
                        .textFieldStyle(.plain)
                        .font(.system(size: 13.5))
                        .foregroundStyle(p.fgEmphasis)
                        .focused($titleFieldFocused)
                        .onSubmit { requestCreate() }
                        .padding(.horizontal, 12)
                        .frame(height: 36)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                        .overlay(
                            RoundedRectangle(cornerRadius: 9)
                                .stroke(titleFieldFocused ? p.brand : p.border, lineWidth: 1)
                        )
                        .osTextCursor()
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text(isFr ? "Point de départ" : "Starting Point")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fg2)

                    HStack(spacing: 8) {
                        startOptionCard(
                            action: .empty,
                            icon: "folder-plus",
                            fallback: "doc",
                            title: isFr ? "Projet vide" : "Empty Project",
                            subtitle: isFr ? "Ouvrir l'éditeur vide" : "Blank editor workspace",
                            palette: p
                        )
                        startOptionCard(
                            action: .importMedia,
                            icon: "upload",
                            fallback: "film",
                            title: isFr ? "Importer un média" : "Import Media",
                            subtitle: isFr ? "Choisir une vidéo" : "Pick a video file",
                            palette: p
                        )
                        startOptionCard(
                            action: .recordScreen,
                            icon: "video",
                            fallback: "record.circle",
                            title: isFr ? "Enregistrer l'écran" : "Screen Recording",
                            subtitle: isFr ? "Ouvrir l'onglet Enregistrer" : "Open Record mode",
                            palette: p
                        )
                    }
                }

                Divider().overlay(p.borderSoft)

                HStack {
                    Spacer()
                    Button {
                        closeEditorModal(onClose, fallback: dismiss)
                    } label: {
                        Text(i18n.string("settings.cancel"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 14)
                            .frame(height: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)

                    Button {
                        requestCreate()
                    } label: {
                        Text(isFr ? "Créer le projet" : "Create Project")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.accentOn)
                            .padding(.horizontal, 16)
                            .frame(height: 34)
                            .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
            }
            .padding(22)

            if showUnsavedGuard {
                Color.black.opacity(0.55)
                UnsavedChangesModalView(
                    projectTitle: controller.document.project.title,
                    i18n: i18n,
                    services: services,
                    onSaveAndContinue: {
                        controller.saveProject()
                        showUnsavedGuard = false
                        finalizeCreate()
                    },
                    onDiscard: {
                        showUnsavedGuard = false
                        finalizeCreate()
                    },
                    onCancel: {
                        showUnsavedGuard = false
                    }
                )
            }
        }
        .frame(width: bounds.width, height: bounds.height ?? 348)
        .background(p.surface1)
        .onAppear {
            projectTitleDraft = isFr ? "Projet sans titre" : "Untitled project"
            titleFieldFocused = true
        }
    }

    private func startOptionCard(
        action: NewProjectStartAction,
        icon: String,
        fallback: String,
        title: String,
        subtitle: String,
        palette p: ResolvedThemePalette
    ) -> some View {
        let selected = startAction == action
        return Button {
            startAction = action
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                LucideIconView(icon, size: 16, strokeWidth: 2.0, fallback: fallback)
                    .foregroundStyle(selected ? p.brand : p.muted)
                Text(title)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(selected ? p.fgEmphasis : p.fg2)
                    .lineLimit(1)
                Text(subtitle)
                    .font(.system(size: 10.5))
                    .foregroundStyle(p.muted)
                    .lineLimit(2)
            }
            .padding(11)
            .frame(maxWidth: .infinity, minHeight: 86, alignment: .topLeading)
            .background(selected ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(selected ? p.brand : p.border, lineWidth: selected ? 1.5 : 1))
        }
        .buttonStyle(.osPlain)
    }

    private func requestCreate() {
        if controller.dirty {
            showUnsavedGuard = true
        } else {
            finalizeCreate()
        }
    }

    private func finalizeCreate() {
        controller.createProject(title: resolvedTitle)
        let nextAction = startAction
        closeEditorModal(onClose, fallback: dismiss)
        switch nextAction {
        case .empty:
            controller.mode = .edit
        case .importMedia:
            onImportMedia?()
        case .recordScreen:
            if let onStartRecording {
                onStartRecording()
            } else {
                controller.mode = .rec
            }
        }
    }
}

// MARK: - Open Project Modal (`dlg.projects.full`)

private enum PendingOpenProjectTarget: Equatable {
    case projectId(String)
    case fileURL(URL)
}

@MainActor
public struct OpenProjectModalView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @Environment(\.dismiss) private var dismiss
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?

    @State private var searchQuery: String = ""
    @State private var projectPendingDelete: ProjectSummaryDTO?
    @State private var pendingOpenTarget: PendingOpenProjectTarget?

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.hostSize = hostSize
        self.onClose = onClose
    }

    private var isFr: Bool { i18n.currentLocale.hasPrefix("fr") }

    private var filteredProjects: [ProjectSummaryDTO] {
        let term = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty else { return controller.projects }
        return controller.projects.filter {
            $0.title.localizedStandardContains(term) || $0.filePath.localizedStandardContains(term)
        }
    }

    private func isCurrentProject(_ proj: ProjectSummaryDTO) -> Bool {
        if proj.id == controller.document.project.id { return true }
        if let curURL = controller.currentProjectURL {
            return curURL.standardizedFileURL.path == URL(fileURLWithPath: proj.filePath).standardizedFileURL.path
        }
        return false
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
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 700, idealHeight: 500, hostSize: hostSize)
        ZStack {
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Text(i18n.string("menu.openProject"))
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Spacer()
                    Button(i18n.string("projects.browse")) {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [UTType(filenameExtension: "openscreen") ?? .json, .json]
                        panel.allowsMultipleSelection = false
                        if panel.runModal() == .OK, let url = panel.url {
                            requestOpen(.fileURL(url))
                        }
                    }
                    .buttonStyle(.osBordered)
                    Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                        LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("settings.cancel"))
                }
                .padding(.horizontal, 18)
                .padding(.top, 16)
                .padding(.bottom, 12)

                // Search Filter Bar
                HStack(spacing: 8) {
                    LucideIconView("search", size: 13.5, strokeWidth: 2.0, fallback: "magnifyingglass")
                        .foregroundStyle(p.muted)
                    TextField(isFr ? "Rechercher un projet…" : "Search projects…", text: $searchQuery)
                        .textFieldStyle(.plain)
                        .font(.system(size: 13))
                        .foregroundStyle(p.fg)
                        .osTextCursor()
                    if !searchQuery.isEmpty {
                        Button {
                            searchQuery = ""
                        } label: {
                            LucideIconView("close", size: 12, strokeWidth: 2.0, fallback: "xmark.circle.fill")
                                .foregroundStyle(p.muted)
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: isFr ? "Effacer la recherche" : "Clear search")
                    }
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                .padding(.horizontal, 18)
                .padding(.bottom, 12)

                Divider().overlay(p.border)

                if controller.projects.isEmpty {
                    VStack(spacing: 8) {
                        Text(i18n.string("projects.empty"))
                            .foregroundStyle(p.muted)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if filteredProjects.isEmpty {
                    VStack(spacing: 8) {
                        Text(isFr ? "Aucun projet ne correspond à « \(searchQuery) »." : "No projects matching \"\(searchQuery)\".")
                            .foregroundStyle(p.muted)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 8) {
                            ForEach(filteredProjects) { proj in
                                let current = isCurrentProject(proj)
                                HStack(spacing: 10) {
                                    Button {
                                        requestOpen(.projectId(proj.id))
                                    } label: {
                                        HStack {
                                            VStack(alignment: .leading, spacing: 3) {
                                                HStack(spacing: 6) {
                                                    Text(proj.title)
                                                        .font(.system(size: 13.5, weight: .semibold))
                                                        .foregroundStyle(p.fg)
                                                        .lineLimit(1)
                                                    if current {
                                                        Text(isFr ? "Ouvert" : "Current")
                                                            .font(.system(size: 10, weight: .semibold))
                                                            .foregroundStyle(p.brand)
                                                            .padding(.horizontal, 6)
                                                            .padding(.vertical, 2)
                                                            .background(p.accentSoft, in: Capsule())
                                                    }
                                                }
                                                Text("\(proj.clipCount) clip(s) · \(Self.formatProjectTimestamp(proj.updatedAt, localeCode: i18n.currentLocale))")
                                                    .font(.caption)
                                                    .foregroundStyle(p.muted)
                                            }
                                            Spacer()
                                            Text(i18n.string("recordings.open"))
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(p.brand)
                                        }
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.osPlain)

                                    Button {
                                        projectPendingDelete = proj
                                    } label: {
                                        LucideIconView("trash-2", size: 13.5, strokeWidth: 2.0, fallback: "trash")
                                            .foregroundStyle(current ? p.muted.opacity(0.35) : p.danger)
                                            .frame(width: 28, height: 28)
                                            .background(current ? Color.clear : p.danger.opacity(0.1), in: RoundedRectangle(cornerRadius: 7))
                                    }
                                    .buttonStyle(.osPlain)
                                    .disabled(current)
                                    .help(osNative: current
                                        ? (isFr ? "Impossible de supprimer le projet ouvert" : "Cannot delete the currently open project")
                                        : (isFr ? "Supprimer le projet" : "Delete project"))
                                }
                                .padding(12)
                                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                                .overlay(RoundedRectangle(cornerRadius: 10).stroke(current ? p.brand.opacity(0.45) : p.border, lineWidth: 1))
                            }
                        }
                        .padding(18)
                    }
                }
            }

            if let target = pendingOpenTarget {
                Color.black.opacity(0.55)
                UnsavedChangesModalView(
                    projectTitle: controller.document.project.title,
                    i18n: i18n,
                    services: services,
                    onSaveAndContinue: {
                        controller.saveProject()
                        pendingOpenTarget = nil
                        executeOpen(target)
                    },
                    onDiscard: {
                        pendingOpenTarget = nil
                        executeOpen(target)
                    },
                    onCancel: {
                        pendingOpenTarget = nil
                    }
                )
            }
        }
        .frame(width: bounds.width, height: bounds.height ?? 500)
        .background(p.surface)
        .onAppear {
            controller.refreshProjects()
        }
        .alert(
            isFr ? "Supprimer le projet ?" : "Delete project?",
            isPresented: Binding(
                get: { projectPendingDelete != nil },
                set: { if !$0 { projectPendingDelete = nil } }
            ),
            presenting: projectPendingDelete
        ) { target in
            Button(i18n.string("settings.cancel"), role: .cancel) {
                projectPendingDelete = nil
            }
            Button(i18n.string("presets.delete"), role: .destructive) {
                _ = controller.deleteProject(id: target.id)
                projectPendingDelete = nil
            }
        } message: { target in
            Text(isFr
                ? "Supprimer définitivement le fichier projet « \(target.title) » ? Vos fichiers vidéo sources ne seront pas supprimés."
                : "Permanently delete project \"\(target.title)\"? Your source recording files will not be deleted.")
        }
    }

    private func requestOpen(_ target: PendingOpenProjectTarget) {
        if controller.dirty {
            pendingOpenTarget = target
        } else {
            executeOpen(target)
        }
    }

    private func executeOpen(_ target: PendingOpenProjectTarget) {
        switch target {
        case let .projectId(id):
            controller.loadProject(id: id)
        case let .fileURL(url):
            _ = controller.loadProjectFile(url: url)
        }
        closeEditorModal(onClose, fallback: dismiss)
    }
}
