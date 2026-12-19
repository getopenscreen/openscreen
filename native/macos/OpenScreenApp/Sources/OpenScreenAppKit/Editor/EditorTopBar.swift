import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum TopBarMenuKind: Equatable, Sendable {
    case none
    case wordmark
    case presets
}

public struct EditorTopBar: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared
    @ObservedObject var capture: NativeScreenCaptureManager = .shared
    @Binding var openMenu: TopBarMenuKind
    public var onOpenExport: () -> Void
    public var onOpenSettings: () -> Void
    public var onOpenShortcuts: () -> Void
    public var onOpenRecordings: () -> Void
    public var onOpenProjectModal: () -> Void
    public var onOpenPermissions: () -> Void
    public var onImportVideo: () -> Void
    public var onSaveDiagnostics: () -> Void

    @State private var isEditingTitle = false
    @State private var draftTitle = ""

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        openMenu: Binding<TopBarMenuKind> = .constant(.none),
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
        self._openMenu = openMenu
        self.onOpenExport = onOpenExport
        self.onOpenSettings = onOpenSettings
        self.onOpenShortcuts = onOpenShortcuts
        self.onOpenRecordings = onOpenRecordings
        self.onOpenProjectModal = onOpenProjectModal
        self.onOpenPermissions = onOpenPermissions
        self.onImportVideo = onImportVideo
        self.onSaveDiagnostics = onSaveDiagnostics
    }

    static func modeTabWidth(_ i18n: LocalizationManager) -> CGFloat {
        let font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        let widest = EditorMode.allCases.map { mode in
            (i18n.modeLabel(mode) as NSString).size(withAttributes: [.font: font]).width
        }.max() ?? 0
        return max(74, ceil(widest) + 24)
    }

    public var body: some View {
        let p = services.palette
        let tabWidth = Self.modeTabWidth(i18n)
        ZStack {
            // Truly centered 3-equal-column Mode Switch (`Media | Edit | Record`, h=36, r=11)
            HStack(spacing: 2) {
                ForEach(EditorMode.allCases, id: \.self) { m in
                    let active = controller.mode == m
                    Button {
                        openMenu = .none
                        controller.mode = m
                    } label: {
                        Text(i18n.modeLabel(m))
                            .font(.system(size: 13, weight: active ? .semibold : .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.muted)
                            .lineLimit(1)
                            .frame(width: tabWidth, height: 30)
                            .contentShape(Rectangle())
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

            HStack(spacing: 0) {
                // Fixed-width lead slot (`47px`, x=18..65) so wordmark locks to exact x across modes
                HStack(spacing: 10) {
                    Button {
                        openMenu = .none
                        withAnimation(.easeInOut(duration: 0.16)) {
                            controller.chatOpen.toggle()
                        }
                    } label: {
                        LucideIconView("panel-left", size: 17, strokeWidth: 2.0, fallback: "sidebar.left")
                            .foregroundStyle(controller.chatOpen ? p.brand : p.muted)
                            .frame(width: 32, height: 32)
                            .contentShape(Rectangle())
                            .background(
                                controller.chatOpen ? p.accentSoft : Color.clear,
                                in: RoundedRectangle(cornerRadius: 8)
                            )
                    }
                    .buttonStyle(.plain)
                    .help(i18n.string("topbar.aiChat"))

                    Rectangle()
                        .fill(p.border)
                        .frame(width: 1, height: 18)
                }
                .frame(width: 44, alignment: .leading)
                .opacity(controller.mode == .edit ? 1 : 0)
                .allowsHitTesting(controller.mode == .edit)

                // Wordmark App Menu Trigger (`03_wordmark_menu.png`)
                Button {
                    openMenu = (openMenu == .wordmark) ? .none : .wordmark
                } label: {
                    HStack(spacing: 8) {
                        OpenScreenBrandMark(size: 24)
                        Text("OpenScreen")
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        LucideIconView("chevron-down", size: 13, strokeWidth: 2.0, fallback: "chevron.down")
                            .foregroundStyle(p.muted)
                    }
                    .padding(.horizontal, 8)
                    .frame(height: 34)
                    .contentShape(Rectangle())
                    .background(openMenu == .wordmark ? p.fg.opacity(0.07) : Color.clear, in: RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(.plain)
                .padding(.leading, 2)

                // Inline Project Title (plain text until clicked) + 7px save dot
                HStack(spacing: 7) {
                    if isEditingTitle {
                        TextField(i18n.string("topbar.projectTitle"), text: $draftTitle, onCommit: {
                            let trimmed = draftTitle.trimmingCharacters(in: .whitespacesAndNewlines)
                            if !trimmed.isEmpty {
                                controller.mutate { $0.project.title = trimmed }
                            }
                            isEditingTitle = false
                        })
                        .onExitCommand {
                            isEditingTitle = false
                        }
                        .textFieldStyle(.plain)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .frame(width: 148)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
                    } else {
                        Text(controller.document.project.title)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .onTapGesture {
                                draftTitle = controller.document.project.title
                                isEditingTitle = true
                            }
                    }

                    Circle()
                        .fill(controller.dirty ? p.warn : p.brand)
                        .frame(width: 7, height: 7)
                        .help(controller.dirty ? i18n.string("topbar.unsaved") : i18n.string("topbar.saved"))
                }
                .frame(maxWidth: 205, alignment: .leading)
                .padding(.leading, 16)

                Spacer()

                // Right cluster: Undo, Redo, Presets popover, solid mint Export CTA
                HStack(spacing: 8) {
                    Button {
                        controller.undo()
                    } label: {
                        LucideIconView("undo-2", size: 16, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                            .foregroundStyle(controller.canUndo ? p.fg2 : p.muted.opacity(0.55))
                            .frame(width: 32, height: 32)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!controller.canUndo)
                    .help(i18n.string("topbar.undo"))

                    Button {
                        controller.redo()
                    } label: {
                        LucideIconView("redo-2", size: 16, strokeWidth: 2.0, fallback: "arrow.uturn.forward")
                            .foregroundStyle(controller.canRedo ? p.fg2 : p.muted.opacity(0.55))
                            .frame(width: 32, height: 32)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!controller.canRedo)
                    .help(i18n.string("topbar.redo"))

                    // Presets Popover trigger (`04_presets_menu.png`)
                    Button {
                        openMenu = (openMenu == .presets) ? .none : .presets
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("swatch-book", size: 15, strokeWidth: 2.0, fallback: "swatchpalette")
                            Text(i18n.string("topbar.presets"))
                                .font(.system(size: 13, weight: .medium))
                        }
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 10)
                        .frame(height: 32)
                        .contentShape(Rectangle())
                        .background(openMenu == .presets ? p.fg.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)

                    // Blue self-update pill just before Export when an update is available/ready (`manual-e2e-checklist.md:987`)
                    if !updater.isManagedChannel,
                       let prepared = updater.preparedUpdate,
                       !capture.isRecording,
                       !capture.isSaving {
                        Button {
                            openMenu = .none
                            Task { @MainActor in
                                await updater.installPreparedUpdate(i18n: i18n)
                            }
                        } label: {
                            HStack(spacing: 5) {
                                LucideIconView("download", size: 14, strokeWidth: 2.2, fallback: "arrow.down.circle.fill")
                                Text(i18n.currentLocale.hasPrefix("fr")
                                    ? "Maj v\(prepared.version)"
                                    : "Update v\(prepared.version)")
                                    .font(.system(size: 12.5, weight: .semibold))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(.white)
                            .padding(.horizontal, 11)
                            .frame(height: 32)
                            .contentShape(Rectangle())
                            .background(Color(red: 0x25 / 255.0, green: 0x63 / 255.0, blue: 0xeb / 255.0), in: RoundedRectangle(cornerRadius: 9))
                        }
                        .buttonStyle(.plain)
                        .help(i18n.currentLocale.hasPrefix("fr")
                            ? "Installer OpenScreen v\(prepared.version)"
                            : "Install OpenScreen v\(prepared.version)")
                    }

                    // Sole solid mint CTA: Export (disabled when project has no clips)
                    Button {
                        guard !controller.isEmptyProject else { return }
                        openMenu = .none
                        onOpenExport()
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("download", size: 15, strokeWidth: 2.2, fallback: "square.and.arrow.up")
                            Text(i18n.string("topbar.export"))
                                .font(.system(size: 13, weight: .semibold))
                                .lineLimit(1)
                        }
                        .foregroundStyle(controller.isEmptyProject ? p.muted : p.accentOn)
                        .padding(.horizontal, 14)
                        .frame(minWidth: 93, minHeight: 32, maxHeight: 32)
                        .contentShape(Rectangle())
                        .background(
                            controller.isEmptyProject ? p.surface2 : p.brand,
                            in: RoundedRectangle(cornerRadius: 9)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 9)
                                .stroke(controller.isEmptyProject ? p.border : Color.clear, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.plain)
                    .disabled(controller.isEmptyProject)
                }
            }
            .padding(.leading, 76)
            .padding(.trailing, 20)
        }
        .frame(height: 58)
        .background(p.bg)
    }
}

/// Official OpenScreen brand emblem (`src/assets/openscreen-mark.png`) matching v2.5.0
/// (`02_editor_dark.png` & `03_wordmark_menu.png`), with vector fallback if the PNG is absent.
public struct OpenScreenBrandMark: View {
    public let size: CGFloat

    public init(size: CGFloat = 24) {
        self.size = size
    }

    public var body: some View {
        Group {
            if let img = BundledAssetLoader.shared.brandMarkImage() {
                Image(nsImage: img)
                    .resizable()
                    .interpolation(.high)
                    .antialiased(true)
                    .scaledToFit()
            } else {
                ZStack {
                    Circle()
                        .fill(Color(hex: "#0d261d"))
                    Circle()
                        .stroke(Color(hex: "#10b981"), lineWidth: size * 0.14)
                        .padding(size * 0.08)
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(Circle())
    }
}

/// Keep the full candidate label visible next to the About action.
public struct WordmarkAppMenuView: View {
    private enum MenuItem: Equatable {
        case newProject
        case openProject
        case manageRecordings
        case saveProject
        case shortcuts
        case aiSettings
        case themeToggle
        case language
        case checkUpdates
        case about
        case saveDiagnostics
        case starGithub
    }

    public static func shouldShowCheckForUpdates(isManagedChannel: Bool, isRecording: Bool) -> Bool {
        !isManagedChannel && !isRecording
    }

    @MainActor
    public static func visibleItemCount(
        isManagedChannel: Bool = NativeUpdateController.isManagedChannel,
        isRecording: Bool? = nil
    ) -> Int {
        let recording = isRecording ?? (NativeScreenCaptureManager.shared.isRecording || NativeScreenCaptureManager.shared.isSaving)
        return shouldShowCheckForUpdates(isManagedChannel: isManagedChannel, isRecording: recording) ? 12 : 11
    }

    @MainActor
    public static var itemCount: Int {
        visibleItemCount()
    }

    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared
    @ObservedObject var capture: NativeScreenCaptureManager = .shared
    @Binding var highlightedIndex: Int
    @Binding var activateHighlightNonce: Int
    public var onNewProjectModal: (() -> Void)?
    public var onOpenProjectModal: () -> Void
    public var onOpenRecordings: () -> Void
    public var onOpenShortcuts: () -> Void
    public var onOpenSettings: () -> Void
    public var onSaveDiagnostics: () -> Void
    public var onClose: () -> Void

    @State private var showLangList = false

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        highlightedIndex: Binding<Int> = .constant(-1),
        activateHighlightNonce: Binding<Int> = .constant(0),
        onNewProjectModal: (() -> Void)? = nil,
        onOpenProjectModal: @escaping () -> Void,
        onOpenRecordings: @escaping () -> Void,
        onOpenShortcuts: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onSaveDiagnostics: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._highlightedIndex = highlightedIndex
        self._activateHighlightNonce = activateHighlightNonce
        self.onNewProjectModal = onNewProjectModal
        self.onOpenProjectModal = onOpenProjectModal
        self.onOpenRecordings = onOpenRecordings
        self.onOpenShortcuts = onOpenShortcuts
        self.onOpenSettings = onOpenSettings
        self.onSaveDiagnostics = onSaveDiagnostics
        self.onClose = onClose
    }

    private var showCheckUpdates: Bool {
        Self.shouldShowCheckForUpdates(
            isManagedChannel: updater.isManagedChannel,
            isRecording: capture.isRecording || capture.isSaving
        )
    }

    private var visibleItems: [MenuItem] {
        var items: [MenuItem] = [
            .newProject,
            .openProject,
            .manageRecordings,
            .saveProject,
            .shortcuts,
            .aiSettings,
            .themeToggle,
            .language,
        ]
        if showCheckUpdates {
            items.append(.checkUpdates)
        }
        items.append(contentsOf: [.about, .saveDiagnostics, .starGithub])
        return items
    }

    private func rowIndex(of item: MenuItem) -> Int {
        visibleItems.firstIndex(of: item) ?? -1
    }

    private func triggerItem(_ item: MenuItem) {
        switch item {
        case .newProject:
            if let onNewProjectModal {
                onClose()
                onNewProjectModal()
            } else {
                controller.createProject(title: i18n.currentLocale.hasPrefix("fr") ? "Projet sans titre" : "Untitled project")
                onClose()
            }
        case .openProject:
            onClose()
            onOpenProjectModal()
        case .manageRecordings:
            onClose()
            onOpenRecordings()
        case .saveProject:
            controller.saveProject()
            onClose()
        case .shortcuts:
            onClose()
            onOpenShortcuts()
        case .aiSettings:
            onClose()
            onOpenSettings()
        case .themeToggle:
            services.darkMode.toggle()
            onClose()
        case .language:
            showLangList.toggle()
        case .checkUpdates:
            guard showCheckUpdates else {
                onClose()
                return
            }
            updater.checkManuallyAndPresent(i18n: i18n)
            onClose()
        case .about:
            NSApp.orderFrontStandardAboutPanel(options: [.applicationVersion: AppVersion.current])
            onClose()
        case .saveDiagnostics:
            onClose()
            onSaveDiagnostics()
        case .starGithub:
            if let url = URL(string: "https://github.com/getopenscreen/openscreen") {
                NSWorkspace.shared.open(url)
            }
            onClose()
        }
    }

    public var body: some View {
        let p = services.palette
        let items = visibleItems
        VStack(alignment: .leading, spacing: 2) {
            menuRow(index: rowIndex(of: .newProject), icon: "folder-plus", fallback: "plus.rectangle.on.folder", title: i18n.string("menu.newProject"), palette: p) {
                triggerItem(.newProject)
            }
            menuRow(index: rowIndex(of: .openProject), icon: "folder-open", fallback: "folder", title: i18n.string("menu.openProject"), palette: p) {
                triggerItem(.openProject)
            }
            menuRow(index: rowIndex(of: .manageRecordings), icon: "hard-drive", fallback: "internaldrive", title: i18n.string("menu.manageRecordings"), palette: p) {
                triggerItem(.manageRecordings)
            }
            menuRow(index: rowIndex(of: .saveProject), icon: "save", fallback: "square.and.arrow.down", title: i18n.string("menu.saveProject"), palette: p) {
                triggerItem(.saveProject)
            }

            Divider().overlay(p.borderSoft).padding(.vertical, 5)

            menuRow(index: rowIndex(of: .shortcuts), icon: "keyboard", fallback: "keyboard", title: i18n.string("menu.shortcuts"), palette: p) {
                triggerItem(.shortcuts)
            }
            menuRow(index: rowIndex(of: .aiSettings), icon: "sparkles", fallback: "sparkles", title: i18n.string("menu.aiSettings"), palette: p) {
                triggerItem(.aiSettings)
            }
            menuRow(
                index: rowIndex(of: .themeToggle),
                icon: services.darkMode ? "sun" : "moon",
                fallback: services.darkMode ? "sun.max" : "moon",
                title: services.darkMode ? i18n.string("menu.switchToLight") : i18n.string("menu.switchToDark"),
                palette: p
            ) {
                triggerItem(.themeToggle)
            }
            Button {
                triggerItem(.language)
            } label: {
                HStack(spacing: 10) {
                    LucideIconView("languages", size: 15, strokeWidth: 1.9, fallback: "globe")
                        .foregroundStyle(p.muted)
                    Text(i18n.string("menu.changeLanguage"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg)
                    Spacer()
                    Text(i18n.descriptor.nativeName)
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                    LucideIconView("chevron-down", size: 13, strokeWidth: 1.9, fallback: "chevron.down")
                        .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(highlightedIndex == rowIndex(of: .language) ? p.fg.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if showLangList {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(LocalizationManager.supportedLocales) { loc in
                            Button {
                                i18n.currentLocale = loc.code
                                showLangList = false
                                onClose()
                            } label: {
                                HStack {
                                    Text("\(loc.nativeName) (\(loc.shortCode))")
                                        .font(.system(size: 12))
                                        .foregroundStyle(i18n.currentLocale == loc.code ? p.brand : p.fg2)
                                    Spacer()
                                    if i18n.currentLocale == loc.code {
                                        LucideIconView("check", size: 12, strokeWidth: 2.2, fallback: "checkmark")
                                            .foregroundStyle(p.brand)
                                    }
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 4)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .frame(maxHeight: 140)
            }

            Divider().overlay(p.borderSoft).padding(.vertical, 5)

            if showCheckUpdates {
                menuRow(index: rowIndex(of: .checkUpdates), icon: "refresh-cw", fallback: "arrow.clockwise", title: i18n.string("menu.checkUpdates"), palette: p) {
                    triggerItem(.checkUpdates)
                }
            }
            Button {
                triggerItem(.about)
            } label: {
                HStack(spacing: 10) {
                    LucideIconView("info", size: 15, strokeWidth: 1.9, fallback: "info.circle")
                        .foregroundStyle(p.muted)
                    Text(i18n.string("menu.about"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg)
                    Spacer()
                    Text(AppVersion.current)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: true, vertical: false)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(highlightedIndex == rowIndex(of: .about) ? p.fg.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            menuRow(index: rowIndex(of: .saveDiagnostics), icon: "life-buoy", fallback: "lifepreserver", title: i18n.string("menu.saveDiagnostics"), palette: p) {
                triggerItem(.saveDiagnostics)
            }
            menuRow(index: rowIndex(of: .starGithub), icon: "star", fallback: "star", title: i18n.string("menu.starGithub"), palette: p) {
                triggerItem(.starGithub)
            }
        }
        .padding(8)
        .frame(width: 288)
        .background(p.surface, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(p.border, lineWidth: 1))
        .shadow(color: .black.opacity(p.isDark ? 0.45 : 0.14), radius: 20, y: 8)
        .onChange(of: activateHighlightNonce) { _ in
            if items.indices.contains(highlightedIndex) {
                triggerItem(items[highlightedIndex])
            }
        }
    }

    private func menuRow(index: Int, icon: String, fallback: String, title: String, palette p: ResolvedThemePalette, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                LucideIconView(icon, size: 15, strokeWidth: 1.9, fallback: fallback)
                    .foregroundStyle(p.muted)
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg)
                Spacer()
            }
            .padding(.horizontal, 10)
            .frame(height: 34)
            .background(highlightedIndex == index ? p.fg.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
