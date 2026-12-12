import AppKit
import OpenScreenAppKit

@MainActor
final class OpenScreenAppDelegate: NSObject, NSApplicationDelegate {
    nonisolated override init() {
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)

        let hud = FloatingHUDController.shared
        let capture = NativeScreenCaptureManager.shared
        let webcam = WebcamCaptureManager.shared
        let editor = EditorMainWindowController.shared
        let notes = NotesWindowController.shared
        let camPreview = FloatingCameraPreviewController.shared

        // Exclude HUD, Notes, and FloatingCameraPreview via `SCContentFilter(excludingWindows:)`
        // rather than `NSWindow.sharingType = .none` (macOS 26+ Tahoe safety).
        capture.ownExcludedWindowIDsProvider = {
            [hud.excludedWindowNumber, notes.excludedWindowNumber, camPreview.excludedWindowNumber]
                .compactMap { $0 }
        }

        capture.onSessionCompleted = { session in
            Task { @MainActor in
                MenuBarStatusController.shared.updateState(isRecording: false, sourceTitle: nil)
                editor.controller.loadCapturedSession(session)
                editor.show()
            }
        }

        hud.onOpenStudio = {
            hud.hide()
            editor.show()
        }

        hud.onOpenSourceSelector = {
            SourceSelectorWindowController.shared.show(capture: capture) { _ in }
        }

        hud.onToggleNotes = {
            notes.toggle()
        }

        hud.onToggleCameraPreview = {
            camPreview.toggle(webcam: webcam)
        }

        hud.onStartCountdownAndRecord = {
            CountdownOverlayController.shared.startCountdown(seconds: 3) {
                Task { @MainActor in
                    await capture.startRecording()
                    MenuBarStatusController.shared.updateState(
                        isRecording: capture.isRecording,
                        sourceTitle: capture.selectedSource?.title
                    )
                }
            }
        }

        hud.onQuit = {
            NSApp.terminate(nil)
        }

        let menuBar = MenuBarStatusController.shared
        menuBar.onOpenApp = {
            if editor.isVisible {
                editor.show()
            } else {
                hud.show(capture: capture, webcam: webcam)
            }
        }
        menuBar.onToggleRecording = {
            Task { @MainActor in
                if capture.isRecording {
                    _ = await capture.stopRecording()
                } else {
                    await capture.startRecording()
                }
                menuBar.updateState(
                    isRecording: capture.isRecording,
                    sourceTitle: capture.selectedSource?.title
                )
            }
        }
        menuBar.onOpenPermissions = {
            PermissionsWindowController.shared.show()
        }
        menuBar.onOpenSettings = {
            editor.show()
        }
        menuBar.onSaveDiagnostics = {
            let info = "OpenScreen macOS Native\nOS: \(ProcessInfo.processInfo.operatingSystemVersionString)\n"
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("openscreen-diagnostics.txt")
            try? info.write(to: url, atomically: true, encoding: .utf8)
            NSWorkspace.shared.activateFileViewerSelecting([url])
        }
        menuBar.onQuit = {
            NSApp.terminate(nil)
        }
        menuBar.install()

        _ = GlobalShortcutManager.shared.registerToggleAppShortcut {
            if editor.isVisible {
                editor.show()
            } else if hud.isVisible {
                hud.hide()
            } else {
                hud.show(capture: capture, webcam: webcam)
            }
        }

        hud.show(capture: capture, webcam: webcam)
    }
}

let app = NSApplication.shared
let delegate = OpenScreenAppDelegate()
app.delegate = delegate
app.run()
