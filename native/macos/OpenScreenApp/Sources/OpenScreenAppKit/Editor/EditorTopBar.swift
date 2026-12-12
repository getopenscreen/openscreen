import AppKit
import Foundation
import SwiftUI

public struct EditorTopBar: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @Binding var themeMode: AppThemeMode
    public var onOpenExport: () -> Void
    public var onOpenSettings: () -> Void
    public var onOpenPermissions: () -> Void
    public var onImportVideo: () -> Void

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        themeMode: Binding<AppThemeMode>,
        onOpenExport: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onOpenPermissions: @escaping () -> Void,
        onImportVideo: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self._themeMode = themeMode
        self.onOpenExport = onOpenExport
        self.onOpenSettings = onOpenSettings
        self.onOpenPermissions = onOpenPermissions
        self.onImportVideo = onImportVideo
    }

    public var body: some View {
        HStack(spacing: 10) {
            if controller.mode == .edit {
                Button {
                    withAnimation(.easeInOut(duration: 0.16)) {
                        controller.chatOpen.toggle()
                    }
                } label: {
                    Image(systemName: "sidebar.left")
                }
                .buttonStyle(.bordered)
                .help("Toggle AI Assistant")
            }

            Menu {
                Button("New Project") { controller.createProject(title: "Untitled Recording") }
                Button("Import Video…", action: onImportVideo)
                Button(i18n.string("topbar.save")) { controller.saveProject() }
                    .keyboardShortcut("s", modifiers: .command)
                Button("Create Checkpoint") { _ = controller.createCheckpoint() }
                Divider()
                Button(i18n.string("topbar.permissions"), action: onOpenPermissions)
                Button(i18n.string("topbar.settings"), action: onOpenSettings)
            } label: {
                Label("OpenScreen", systemImage: "sparkles.tv")
                    .font(.subheadline.weight(.semibold))
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            TextField("Project Title", text: Binding(
                get: { controller.document.project.title },
                set: { newTitle in
                    controller.mutate { $0.project.title = newTitle }
                }
            ))
            .textFieldStyle(.plain)
            .font(.subheadline.weight(.medium))
            .frame(maxWidth: 190)

            Circle()
                .fill(controller.dirty ? Color.orange : Color.green)
                .frame(width: 7, height: 7)
                .help(controller.dirty ? i18n.string("topbar.unsaved") : i18n.string("topbar.saved"))

            Spacer()

            Picker("", selection: $controller.mode) {
                ForEach(EditorMode.allCases, id: \.self) { m in
                    Text(i18n.modeLabel(m)).tag(m)
                }
            }
            .pickerStyle(.segmented)
            .frame(width: 240)

            Spacer()

            HStack(spacing: 6) {
                Button {
                    controller.undo()
                } label: {
                    Image(systemName: "arrow.uturn.backward")
                }
                .keyboardShortcut("z", modifiers: .command)
                .disabled(!controller.canUndo)
                .help(i18n.string("topbar.undo"))

                Button {
                    controller.redo()
                } label: {
                    Image(systemName: "arrow.uturn.forward")
                }
                .keyboardShortcut("z", modifiers: [.command, .shift])
                .disabled(!controller.canRedo)
                .help(i18n.string("topbar.redo"))

                Button {
                    themeMode = (themeMode == .dark) ? .light : .dark
                } label: {
                    Image(systemName: themeMode == .dark ? "sun.max" : "moon")
                }
                .help("Toggle Theme")

                Menu {
                    ForEach(LocalizationManager.supportedLocales) { loc in
                        Button {
                            i18n.currentLocale = loc.code
                        } label: {
                            HStack {
                                Text("\(loc.nativeName) (\(loc.shortCode))")
                                if i18n.currentLocale == loc.code {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    Text(i18n.descriptor.shortCode)
                        .font(.caption.weight(.semibold))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(Color.secondary.opacity(0.16), in: RoundedRectangle(cornerRadius: 6))
                }
                .menuStyle(.borderlessButton)
                .fixedSize()

                Button {
                    onOpenSettings()
                } label: {
                    Image(systemName: "gearshape")
                }

                Button(action: onOpenExport) {
                    Label(i18n.string("topbar.export"), systemImage: "square.and.arrow.up")
                }
                .buttonStyle(.borderedProminent)
                .tint(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
            }
            .buttonStyle(.bordered)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}
