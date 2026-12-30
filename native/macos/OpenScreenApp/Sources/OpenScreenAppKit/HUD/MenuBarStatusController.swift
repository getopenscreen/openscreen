import AppKit
import Combine
import Foundation
import OpenScreenCoreBridge

@MainActor
public final class MenuBarStatusController: NSObject, NSMenuDelegate {
    public static let shared = MenuBarStatusController()

    private var statusItem: NSStatusItem?
    private var localeCancellable: AnyCancellable?
    private var updateCancellable: AnyCancellable?
    private var lastIsRecording: Bool = false
    private var lastSourceTitle: String?
    private var activeRecordingsDirectory: URL?

    public var onOpenApp: (() -> Void)?
    public var onToggleRecording: (() -> Void)?
    public var onOpenPermissions: (() -> Void)?
    public var onOpenSettings: (() -> Void)?
    public var onSaveDiagnostics: (() -> Void)?
    public var onInstallUpdate: (() -> Void)?
    public var onCheckForUpdates: (() -> Void)?
    public var onAbout: (() -> Void)?
    public var onQuit: (() -> Void)?

    public func install() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.target = self
        item.button?.action = #selector(handleStatusClick(_:))
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        self.statusItem = item
        updateState(isRecording: false, sourceTitle: nil)
        localeCancellable = LocalizationManager.shared.$currentLocale
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.updateState(isRecording: self.lastIsRecording, sourceTitle: self.lastSourceTitle)
            }
        updateCancellable = NativeUpdateController.shared.$preparedUpdate
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.updateState(isRecording: self.lastIsRecording, sourceTitle: self.lastSourceTitle)
            }
    }

    public func updateState(isRecording: Bool, sourceTitle: String?) {
        lastIsRecording = isRecording
        lastSourceTitle = sourceTitle
        guard let statusItem else { return }
        if let official = BundledAssetLoader.shared.trayIconImage(isRecording: isRecording) {
            statusItem.button?.image = official
            statusItem.button?.toolTip = isRecording ? "Recording: \(sourceTitle ?? "Screen")" : "OpenScreen"
        } else {
            let symbolName = isRecording ? "record.circle.fill" : "sparkles.tv"
            let img = NSImage(systemSymbolName: symbolName, accessibilityDescription: "OpenScreen")
            if isRecording {
                let config = NSImage.SymbolConfiguration(paletteColors: [.systemRed])
                statusItem.button?.image = img?.withSymbolConfiguration(config)
                statusItem.button?.toolTip = "Recording: \(sourceTitle ?? "Screen")"
            } else {
                img?.isTemplate = true
                statusItem.button?.image = img
                statusItem.button?.toolTip = "OpenScreen"
            }
        }
        let menu = buildContextMenu(isRecording: isRecording, i18n: .shared)
        menu.delegate = self
        statusItem.menu = menu
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        populateContextMenu(
            menu,
            isRecording: lastIsRecording,
            i18n: .shared,
            isManagedChannel: NativeUpdateController.isManagedChannel,
            recordingsDirectory: nil
        )
    }

    public func buildContextMenu(
        isRecording: Bool,
        i18n: LocalizationManager = .shared,
        isManagedChannel: Bool = NativeUpdateController.isManagedChannel,
        recordingsDirectory: URL? = nil
    ) -> NSMenu {
        let menu = NSMenu()
        populateContextMenu(
            menu,
            isRecording: isRecording,
            i18n: i18n,
            isManagedChannel: isManagedChannel,
            recordingsDirectory: recordingsDirectory
        )
        return menu
    }

    private func populateContextMenu(
        _ menu: NSMenu,
        isRecording: Bool,
        i18n: LocalizationManager,
        isManagedChannel: Bool,
        recordingsDirectory: URL?
    ) {
        menu.removeAllItems()
        if isRecording {
            let stopItem = NSMenuItem(title: i18n.string("tray.stopRecording"), action: #selector(handleToggleRecording), keyEquivalent: "")
            stopItem.target = self
            menu.addItem(stopItem)
            return
        }

        let openItem = NSMenuItem(title: i18n.string("tray.open"), action: #selector(handleOpenApp), keyEquivalent: "o")
        openItem.keyEquivalentModifierMask = [.command, .shift]
        openItem.target = self
        menu.addItem(openItem)

        let recItem = NSMenuItem(title: i18n.string("tray.startRecording"), action: #selector(handleToggleRecording), keyEquivalent: "")
        recItem.target = self
        menu.addItem(recItem)

        menu.addItem(.separator())

        // Recordings folder & latest recording quick actions (#1817)
        let dir = recordingsDirectory ?? AppServicesStore.shared.recordingsDirectory
        activeRecordingsDirectory = dir
        let openFolderItem = NSMenuItem(
            title: i18n.string("common.actions.openRecordingsFolder", fallback: "Open Recordings Folder"),
            action: #selector(handleOpenRecordingsFolder),
            keyEquivalent: ""
        )
        openFolderItem.target = self
        menu.addItem(openFolderItem)

        if let latest = try? OpenScreenAppServices.latestRecordingPath(in: dir) {
            let revealLatestItem = NSMenuItem(
                title: i18n.string("common.actions.revealLatestRecording", fallback: "Reveal Latest Recording"),
                action: #selector(handleRevealLatestRecording(_:)),
                keyEquivalent: ""
            )
            revealLatestItem.representedObject = latest
            revealLatestItem.target = self
            menu.addItem(revealLatestItem)
        }

        menu.addItem(.separator())

        let permItem = NSMenuItem(title: i18n.string("menu.permissions"), action: #selector(handlePermissions), keyEquivalent: "")
        permItem.target = self
        menu.addItem(permItem)

        let settingsItem = NSMenuItem(title: i18n.string("tray.settings"), action: #selector(handleSettings), keyEquivalent: ",")
        settingsItem.target = self
        menu.addItem(settingsItem)

        let diagItem = NSMenuItem(title: i18n.string("menu.saveDiagnostics"), action: #selector(handleDiagnostics), keyEquivalent: "")
        diagItem.target = self
        menu.addItem(diagItem)

        menu.addItem(.separator())

        if !isManagedChannel {
            if let prepared = NativeUpdateController.shared.preparedUpdate {
                let title = i18n.pick(
                    en: "Update to v\(prepared.version)",
                    fr: "Mettre à jour vers v\(prepared.version)",
                    fa: "به‌روزرسانی به v\(prepared.version)"
                )
                let updateItem = NSMenuItem(title: title, action: #selector(handleInstallUpdate), keyEquivalent: "")
                updateItem.target = self
                menu.addItem(updateItem)
            }

            let updatesItem = NSMenuItem(title: i18n.string("menu.checkUpdates"), action: #selector(handleCheckForUpdates), keyEquivalent: "")
            updatesItem.target = self
            menu.addItem(updatesItem)
        }

        let aboutItem = NSMenuItem(title: i18n.string("menu.about"), action: #selector(handleAbout), keyEquivalent: "")
        aboutItem.target = self
        menu.addItem(aboutItem)

        menu.addItem(.separator())

        let quitItem = NSMenuItem(title: i18n.string("menu.quit"), action: #selector(handleQuit), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)
    }

    public func openAppOnCursorDisplay() {
        if let onOpenApp {
            onOpenApp()
        } else {
            FloatingHUDController.shared.show(moveToCursorDisplay: true)
        }
    }

    @objc private func handleStatusClick(_ sender: Any?) {
        openAppOnCursorDisplay()
    }

    @objc private func handleOpenApp() {
        openAppOnCursorDisplay()
    }

    @objc private func handleToggleRecording() {
        onToggleRecording?()
    }

    @objc private func handleOpenRecordingsFolder() {
        let dir = activeRecordingsDirectory ?? AppServicesStore.shared.recordingsDirectory
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        NSWorkspace.shared.open(dir)
    }

    @objc private func handleRevealLatestRecording(_ sender: NSMenuItem) {
        if let url = sender.representedObject as? URL {
            NSWorkspace.shared.activateFileViewerSelecting([url])
            return
        }
        let dir = activeRecordingsDirectory ?? AppServicesStore.shared.recordingsDirectory
        if let latest = try? OpenScreenAppServices.latestRecordingPath(in: dir) {
            NSWorkspace.shared.activateFileViewerSelecting([latest])
        }
    }

    @objc private func handlePermissions() {
        onOpenPermissions?()
    }

    @objc private func handleSettings() {
        onOpenSettings?()
    }

    @objc private func handleDiagnostics() {
        onSaveDiagnostics?()
    }

    @objc private func handleInstallUpdate() {
        if let onInstallUpdate {
            onInstallUpdate()
        } else {
            Task { @MainActor in
                await NativeUpdateController.shared.installPreparedUpdate()
            }
        }
    }

    @objc private func handleCheckForUpdates() {
        if let onCheckForUpdates {
            onCheckForUpdates()
        } else if let url = URL(string: "https://github.com/getopenscreen/openscreen/releases") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func handleAbout() {
        if let onAbout {
            onAbout()
        } else {
            NSApp.activate(ignoringOtherApps: true)
            NSApp.orderFrontStandardAboutPanel(options: [.applicationVersion: AppVersion.current])
        }
    }

    @objc private func handleQuit() {
        onQuit?()
    }
}
