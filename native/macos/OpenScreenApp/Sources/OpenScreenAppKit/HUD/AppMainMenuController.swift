import AppKit
import Combine
import Foundation

/// Builds and maintains the native macOS application menu bar (`NSApp.mainMenu`) so standard
/// system shortcuts (`Cmd+A`, `Cmd+C`, `Cmd+X`, `Cmd+V`, `Cmd+Z`, `Shift+Cmd+Z`, `Cmd+N`,
/// `Cmd+O`, `Cmd+S`, `Cmd+E`, `Cmd+Q`) work cleanly across all text fields, Transcript, and Studio.
@MainActor
public final class AppMainMenuController: NSObject, NSMenuItemValidation {
    public static let shared = AppMainMenuController()

    private var localeCancellable: AnyCancellable?
    private var installed = false

    public var onAbout: (() -> Void)?
    public var onOpenSettings: (() -> Void)?
    public var onOpenPermissions: (() -> Void)?
    public var onSaveDiagnostics: (() -> Void)?
    public var onCheckForUpdates: (() -> Void)?
    public var onNewProject: (() -> Void)?
    public var onOpenProject: (() -> Void)?
    public var onSaveProject: (() -> Void)?
    public var onExport: (() -> Void)?

    public func install(i18n: LocalizationManager = .shared) {
        rebuildMenu(i18n: i18n)
        guard !installed else { return }
        installed = true
        localeCancellable = i18n.$currentLocale
            .receive(on: RunLoop.main)
            .sink { [weak self, weak i18n] _ in
                guard let self, let i18n else { return }
                self.rebuildMenu(i18n: i18n)
            }
    }

    public func rebuildMenu(i18n: LocalizationManager = .shared) {
        let built = Self.buildMainMenu(i18n: i18n, target: self)
        NSApp.mainMenu = built.mainMenu
        NSApp.windowsMenu = built.windowMenu
    }

    public struct BuiltMainMenu {
        public let mainMenu: NSMenu
        public let appMenu: NSMenu
        public let fileMenu: NSMenu
        public let editMenu: NSMenu
        public let windowMenu: NSMenu
    }

    public static func buildMainMenu(i18n: LocalizationManager, target: AnyObject?) -> BuiltMainMenu {
        let mainMenu = NSMenu(title: "MainMenu")

        // 1. OpenScreen Application Menu
        let appRoot = NSMenuItem(title: "OpenScreen", action: nil, keyEquivalent: "")
        let appMenu = NSMenu(title: "OpenScreen")

        let aboutItem = NSMenuItem(title: i18n.string("menu.about"), action: #selector(handleAbout), keyEquivalent: "")
        aboutItem.target = target
        appMenu.addItem(aboutItem)

        appMenu.addItem(.separator())

        let settingsItem = NSMenuItem(title: i18n.string("menu.settings"), action: #selector(handleSettings), keyEquivalent: ",")
        settingsItem.target = target
        appMenu.addItem(settingsItem)

        let permItem = NSMenuItem(title: i18n.string("menu.permissions"), action: #selector(handlePermissions), keyEquivalent: "")
        permItem.target = target
        appMenu.addItem(permItem)

        let diagItem = NSMenuItem(title: i18n.string("menu.saveDiagnostics"), action: #selector(handleSaveDiagnostics), keyEquivalent: "")
        diagItem.target = target
        appMenu.addItem(diagItem)

        let updatesItem = NSMenuItem(title: i18n.string("menu.checkUpdates"), action: #selector(handleCheckForUpdates), keyEquivalent: "")
        updatesItem.target = target
        appMenu.addItem(updatesItem)

        let starItem = NSMenuItem(title: i18n.string("menu.starGithub"), action: #selector(handleStarGithub), keyEquivalent: "")
        starItem.target = target
        appMenu.addItem(starItem)

        appMenu.addItem(.separator())

        let hideItem = NSMenuItem(title: i18n.string("menu.hideApp"), action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(hideItem)

        let hideOthersItem = NSMenuItem(title: i18n.string("menu.hideOthers"), action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
        hideOthersItem.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(hideOthersItem)

        let showAllItem = NSMenuItem(title: i18n.string("menu.showAll"), action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        appMenu.addItem(showAllItem)

        appMenu.addItem(.separator())

        let quitItem = NSMenuItem(title: i18n.string("menu.quit"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appMenu.addItem(quitItem)

        appRoot.submenu = appMenu
        mainMenu.addItem(appRoot)

        // 2. File Menu
        let fileRoot = NSMenuItem(title: i18n.string("menu.file"), action: nil, keyEquivalent: "")
        let fileMenu = NSMenu(title: i18n.string("menu.file"))

        let newItem = NSMenuItem(title: i18n.string("menu.newProject"), action: #selector(handleNewProject), keyEquivalent: "n")
        newItem.target = target
        fileMenu.addItem(newItem)

        let openItem = NSMenuItem(title: i18n.string("menu.openProject"), action: #selector(handleOpenProject), keyEquivalent: "o")
        openItem.target = target
        fileMenu.addItem(openItem)

        fileMenu.addItem(.separator())

        let saveItem = NSMenuItem(title: i18n.string("topbar.save"), action: #selector(handleSaveProject), keyEquivalent: "s")
        saveItem.target = target
        fileMenu.addItem(saveItem)

        let exportItem = NSMenuItem(title: i18n.string("menu.export"), action: #selector(handleExport), keyEquivalent: "e")
        exportItem.target = target
        fileMenu.addItem(exportItem)

        fileRoot.submenu = fileMenu
        mainMenu.addItem(fileRoot)

        // 3. Edit Menu
        let editRoot = NSMenuItem(title: i18n.string("menu.edit"), action: nil, keyEquivalent: "")
        let editMenu = NSMenu(title: i18n.string("menu.edit"))

        let undoItem = NSMenuItem(title: i18n.string("topbar.undo"), action: #selector(handleUndo), keyEquivalent: "z")
        undoItem.target = target
        editMenu.addItem(undoItem)

        let redoItem = NSMenuItem(title: i18n.string("topbar.redo"), action: #selector(handleRedo), keyEquivalent: "Z")
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        redoItem.target = target
        editMenu.addItem(redoItem)

        editMenu.addItem(.separator())

        // Standard responder-chain Edit actions (`target: nil` routes to focused text field / NarrationTextView)
        editMenu.addItem(NSMenuItem(title: i18n.string("menu.cut"), action: #selector(NSText.cut(_:)), keyEquivalent: "x"))
        editMenu.addItem(NSMenuItem(title: i18n.string("menu.copy"), action: #selector(NSText.copy(_:)), keyEquivalent: "c"))
        editMenu.addItem(NSMenuItem(title: i18n.string("menu.paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "v"))
        editMenu.addItem(NSMenuItem(title: i18n.string("menu.selectAll"), action: #selector(NSResponder.selectAll(_:)), keyEquivalent: "a"))

        editRoot.submenu = editMenu
        mainMenu.addItem(editRoot)

        // 4. Window Menu
        let windowRoot = NSMenuItem(title: i18n.string("menu.window"), action: nil, keyEquivalent: "")
        let windowMenu = NSMenu(title: i18n.string("menu.window"))

        windowMenu.addItem(NSMenuItem(title: i18n.string("menu.minimize"), action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m"))
        windowMenu.addItem(NSMenuItem(title: i18n.string("menu.zoom"), action: #selector(NSWindow.performZoom(_:)), keyEquivalent: ""))
        windowMenu.addItem(.separator())
        windowMenu.addItem(NSMenuItem(title: i18n.string("menu.bringAllToFront"), action: #selector(NSApplication.arrangeInFront(_:)), keyEquivalent: ""))

        windowRoot.submenu = windowMenu
        mainMenu.addItem(windowRoot)

        return BuiltMainMenu(
            mainMenu: mainMenu,
            appMenu: appMenu,
            fileMenu: fileMenu,
            editMenu: editMenu,
            windowMenu: windowMenu
        )
    }

    private func focusedStandardTextUndoManager() -> UndoManager? {
        guard let responder = NSApp.keyWindow?.firstResponder else { return nil }
        // NarrationTextView delegates Undo/Redo to AppDocumentController (Rust command history).
        if responder is NarrationTextView {
            return nil
        }
        if let textView = responder as? NSTextView {
            return textView.undoManager
        }
        return nil
    }

    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(handleExport):
            return !EditorMainWindowController.shared.controller.isEmptyProject
        case #selector(handleUndo):
            if let um = focusedStandardTextUndoManager(), um.canUndo {
                return true
            }
            return EditorMainWindowController.shared.controller.canUndo
        case #selector(handleRedo):
            if let um = focusedStandardTextUndoManager(), um.canRedo {
                return true
            }
            return EditorMainWindowController.shared.controller.canRedo
        default:
            return true
        }
    }

    @objc private func handleAbout() {
        if let onAbout {
            onAbout()
        } else {
            NSApp.orderFrontStandardAboutPanel(options: [.applicationVersion: AppVersion.current])
        }
    }

    @objc private func handleSettings() {
        if let onOpenSettings {
            onOpenSettings()
        } else {
            EditorMainWindowController.shared.show(initialModal: .aiSettings)
        }
    }

    @objc private func handlePermissions() {
        if let onOpenPermissions {
            onOpenPermissions()
        } else {
            PermissionsWindowController.shared.show()
        }
    }

    @objc private func handleSaveDiagnostics() {
        onSaveDiagnostics?()
    }

    @objc private func handleCheckForUpdates() {
        if let onCheckForUpdates {
            onCheckForUpdates()
        } else if let url = URL(string: "https://github.com/getopenscreen/openscreen/releases") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func handleStarGithub() {
        if let url = URL(string: "https://github.com/getopenscreen/openscreen") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func handleNewProject() {
        if let onNewProject {
            onNewProject()
        } else {
            EditorMainWindowController.shared.controller.createProject(title: "Untitled project")
        }
    }

    @objc private func handleOpenProject() {
        if let onOpenProject {
            onOpenProject()
        } else {
            EditorMainWindowController.shared.show(initialModal: .openProject)
        }
    }

    @objc private func handleSaveProject() {
        if let onSaveProject {
            onSaveProject()
        } else {
            EditorMainWindowController.shared.controller.saveProject()
        }
    }

    @objc private func handleExport() {
        guard !EditorMainWindowController.shared.controller.isEmptyProject else { return }
        if let onExport {
            onExport()
        } else {
            EditorMainWindowController.shared.show(initialModal: .export)
        }
    }

    @objc private func handleUndo() {
        if let um = focusedStandardTextUndoManager(), um.canUndo {
            um.undo()
            return
        }
        EditorMainWindowController.shared.controller.undo()
    }

    @objc private func handleRedo() {
        if let um = focusedStandardTextUndoManager(), um.canRedo {
            um.redo()
            return
        }
        EditorMainWindowController.shared.controller.redo()
    }
}
