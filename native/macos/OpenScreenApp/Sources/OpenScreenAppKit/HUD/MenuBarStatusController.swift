import AppKit
import Foundation

@MainActor
public final class MenuBarStatusController: NSObject {
    public static let shared = MenuBarStatusController()

    private var statusItem: NSStatusItem?

    public var onOpenApp: (() -> Void)?
    public var onToggleRecording: (() -> Void)?
    public var onOpenPermissions: (() -> Void)?
    public var onOpenSettings: (() -> Void)?
    public var onSaveDiagnostics: (() -> Void)?
    public var onQuit: (() -> Void)?

    public func install() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.target = self
        item.button?.action = #selector(handleStatusClick(_:))
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        self.statusItem = item
        updateState(isRecording: false, sourceTitle: nil)
    }

    public func updateState(isRecording: Bool, sourceTitle: String?) {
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
        statusItem.menu = buildContextMenu(isRecording: isRecording)
    }

    private func buildContextMenu(isRecording: Bool) -> NSMenu {
        let menu = NSMenu()
        if isRecording {
            let stopItem = NSMenuItem(title: "Stop Recording", action: #selector(handleToggleRecording), keyEquivalent: "")
            stopItem.target = self
            menu.addItem(stopItem)
            return menu
        }

        let openItem = NSMenuItem(title: "Open OpenScreen", action: #selector(handleOpenApp), keyEquivalent: "o")
        openItem.keyEquivalentModifierMask = [.command, .shift]
        openItem.target = self
        menu.addItem(openItem)

        let recItem = NSMenuItem(title: "Start Recording", action: #selector(handleToggleRecording), keyEquivalent: "")
        recItem.target = self
        menu.addItem(recItem)

        menu.addItem(.separator())

        let permItem = NSMenuItem(title: "Permissions…", action: #selector(handlePermissions), keyEquivalent: "")
        permItem.target = self
        menu.addItem(permItem)

        let settingsItem = NSMenuItem(title: "Settings…", action: #selector(handleSettings), keyEquivalent: ",")
        settingsItem.target = self
        menu.addItem(settingsItem)

        let diagItem = NSMenuItem(title: "Save Diagnostics", action: #selector(handleDiagnostics), keyEquivalent: "")
        diagItem.target = self
        menu.addItem(diagItem)

        menu.addItem(.separator())

        let quitItem = NSMenuItem(title: "Quit OpenScreen", action: #selector(handleQuit), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        return menu
    }

    @objc private func handleStatusClick(_ sender: Any?) {
        onOpenApp?()
    }

    @objc private func handleOpenApp() {
        onOpenApp?()
    }

    @objc private func handleToggleRecording() {
        onToggleRecording?()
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

    @objc private func handleQuit() {
        onQuit?()
    }
}
