import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public struct EditorTopBar: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var onOpenExport: () -> Void
    public var onOpenSettings: () -> Void
    public var onOpenShortcuts: () -> Void
    public var onOpenRecordings: () -> Void
    public var onOpenProjectModal: () -> Void
    public var onOpenPermissions: () -> Void
    public var onImportVideo: () -> Void
    public var onSaveDiagnostics: () -> Void

    @State private var showPresetsPopover = false

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        onOpenExport: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onOpenShortcuts: @escaping () -> Void = {},
        onOpenRecordings: @escaping () -> Void = {},
        onOpenProjectModal: @escaping () -> Void = {},
        onOpenPermissions: @escaping () -> Void,
        onImportVideo: @escaping () -> Void,
        onSaveDiagnostics: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.onOpenExport = onOpenExport
        self.onOpenSettings = onOpenSettings
        self.onOpenShortcuts = onOpenShortcuts
        self.onOpenRecordings = onOpenRecordings
        self.onOpenProjectModal = onOpenProjectModal
        self.onOpenPermissions = onOpenPermissions
        self.onImportVideo = onImportVideo
        self.onSaveDiagnostics = onSaveDiagnostics
    }

    public var body: some View {
        let p = services.palette
        HStack(spacing: 10) {
            // Fixed-width lead slot (47px) so wordmark never shifts between modes
            HStack {
                if controller.mode == .edit {
                    Button {
                        withAnimation(.easeInOut(duration: 0.16)) {
                            controller.chatOpen.toggle()
                        }
                    } label: {
                        LucideIconView("panel-left", size: 17, strokeWidth: 2.0, fallback: "sidebar.left")
                            .foregroundStyle(controller.chatOpen ? p.brand : p.fg2)
                            .frame(width: 32, height: 32)
                            .background(
                                controller.chatOpen ? p.accentSoft : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8)
                            )
                    }
                    .buttonStyle(.plain)
                    .help("AI Chat")
                }
            }
            .frame(width: 36, alignment: .leading)

            // Wordmark App Menu (`03_wordmark_menu.png`)
            Menu {
                Button("New project") { controller.createProject(title: "Untitled project") }
                Button("Open project…", action: onOpenProjectModal)
                Button("Manage recordings…", action: onOpenRecordings)
                Button("Import video…", action: onImportVideo)
                Button(i18n.string("topbar.save")) { controller.saveProject() }
                    .keyboardShortcut("s", modifiers: .command)
                Button("Create checkpoint") { _ = controller.createCheckpoint() }
                Divider()
                Button("Keyboard Shortcuts…", action: onOpenShortcuts)
                Button("AI settings…", action: onOpenSettings)
                Button(services.darkMode ? "Switch to Light theme" : "Switch to Dark theme") {
                    services.darkMode.toggle()
                }
                Menu("Change language (\(i18n.descriptor.shortCode))") {
                    ForEach(LocalizationManager.supportedLocales) { loc in
                        Button {
                            i18n.currentLocale = loc.code
                        } label: {
                            Text("\(loc.nativeName) (\(loc.shortCode))\(i18n.currentLocale == loc.code ? " ✓" : "")")
                        }
                    }
                }
                Divider()
                Button(i18n.string("topbar.permissions"), action: onOpenPermissions)
                Button("Save Diagnostics ZIP…", action: onSaveDiagnostics)
                Button("About OpenScreen") {
                    NSApp.orderFrontStandardAboutPanel(nil)
                }
            } label: {
                HStack(spacing: 7) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 6)
                            .fill(p.brand)
                            .frame(width: 24, height: 24)
                        LucideIconView("clapperboard", size: 14, strokeWidth: 2.2, fallback: "film")
                            .foregroundStyle(p.accentOn)
                    }
                    Text("OpenScreen")
                        .font(.system(size: 14.5, weight: .semibold))
                        .foregroundStyle(p.fg)
                    LucideIconView("chevron-down", size: 13, strokeWidth: 2.0, fallback: "chevron.down")
                        .foregroundStyle(p.muted)
                }
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            // Inline Project Title + 7px save dot
            HStack(spacing: 6) {
                TextField("Project Title", text: Binding(
                    get: { controller.document.project.title },
                    set: { newTitle in
                        controller.mutate { $0.project.title = newTitle }
                    }
                ))
                .textFieldStyle(.plain)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.fg2)
                .frame(maxWidth: 180)

                Circle()
                    .fill(controller.dirty ? p.warn : p.brand)
                    .frame(width: 7, height: 7)
                    .help(controller.dirty ? i18n.string("topbar.unsaved") : i18n.string("topbar.saved"))
            }

            Spacer()

            // Centered 3-equal-column Mode Switch (`Media | Edit | Record`, h=36, r=11)
            HStack(spacing: 2) {
                ForEach(EditorMode.allCases, id: \.self) { m in
                    let active = controller.mode == m
                    Button {
                        controller.mode = m
                    } label: {
                        Text(i18n.modeLabel(m))
                            .font(.system(size: 12.5, weight: active ? .semibold : .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.muted)
                            .frame(width: 74, height: 30)
                            .background(
                                active ? p.surfaceHi : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8)
                            )
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(3)
            .background(p.fg.opacity(0.06), in: RoundedRectangle(cornerRadius: 11))

            Spacer()

            // Right cluster: Undo, Redo, Presets popover, solid mint Export CTA
            HStack(spacing: 6) {
                Button {
                    controller.undo()
                } label: {
                    LucideIconView("undo-2", size: 16, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                        .foregroundStyle(controller.canUndo ? p.fg2 : p.muted.opacity(0.4))
                        .frame(width: 32, height: 32)
                        .background(p.surface1.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .keyboardShortcut("z", modifiers: .command)
                .disabled(!controller.canUndo)
                .help(i18n.string("topbar.undo"))

                Button {
                    controller.redo()
                } label: {
                    LucideIconView("redo-2", size: 16, strokeWidth: 2.0, fallback: "arrow.uturn.forward")
                        .foregroundStyle(controller.canRedo ? p.fg2 : p.muted.opacity(0.4))
                        .frame(width: 32, height: 32)
                        .background(p.surface1.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .keyboardShortcut("z", modifiers: [.command, .shift])
                .disabled(!controller.canRedo)
                .help(i18n.string("topbar.redo"))

                // Presets Popover button (`04_presets_menu.png`)
                Button {
                    showPresetsPopover.toggle()
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("swatch-book", size: 15, strokeWidth: 2.0, fallback: "swatchpalette")
                        Text("Presets")
                            .font(.system(size: 13, weight: .medium))
                    }
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .background(showPresetsPopover ? p.surface2 : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .popover(isPresented: $showPresetsPopover, arrowEdge: .bottom) {
                    StylePresetsPopoverView(controller: controller, services: services) {
                        showPresetsPopover = false
                    }
                }

                // Sole solid mint CTA: Export (`w=93, h=32, r=9`)
                Button(action: onOpenExport) {
                    HStack(spacing: 6) {
                        LucideIconView("download", size: 15, strokeWidth: 2.2, fallback: "square.and.arrow.up")
                        Text(i18n.string("topbar.export"))
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundStyle(p.accentOn)
                    .padding(.horizontal, 12)
                    .frame(minWidth: 93, minHeight: 32, maxHeight: 32)
                    .background(p.brand, in: RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 58)
        .background(p.surface)
    }
}
