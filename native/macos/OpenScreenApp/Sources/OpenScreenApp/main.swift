import AppKit
import Foundation
import OpenScreenAppKit
import OpenScreenCoreBridge

private struct LaunchArguments {
    var forceHud: Bool = false
    var forceEditor: Bool = false
    var useDemo: Bool = false
    var projectPath: String?
    var themeOverride: String?
    var modeOverride: EditorMode?
    var chatOpenOverride: Bool?
    var facetOverride: InspectorFacet?
    var modalOverride: EditorModalKind = .none
    var benchmarkM2: Bool = false

    static func parse(_ args: [String]) -> LaunchArguments {
        var parsed = LaunchArguments()
        var idx = 1
        while idx < args.count {
            let arg = args[idx]
            switch arg {
            case "--hud":
                parsed.forceHud = true
            case "--editor":
                parsed.forceEditor = true
            case "--demo":
                parsed.useDemo = true
                parsed.forceEditor = true
            case "--benchmark-m2":
                parsed.benchmarkM2 = true
                parsed.forceEditor = true
            case "--project":
                if idx + 1 < args.count {
                    parsed.projectPath = args[idx + 1]
                    parsed.forceEditor = true
                    idx += 1
                }
            case "--theme":
                if idx + 1 < args.count {
                    parsed.themeOverride = args[idx + 1].lowercased()
                    idx += 1
                }
            case "--mode":
                if idx + 1 < args.count {
                    let v = args[idx + 1].lowercased()
                    parsed.modeOverride = (v == "media") ? .media : (v == "rec" || v == "record" ? .rec : .edit)
                    idx += 1
                }
            case "--chat":
                if idx + 1 < args.count {
                    parsed.chatOpenOverride = args[idx + 1].lowercased() == "open"
                    idx += 1
                }
            case "--facet":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "composition", "effects": parsed.facetOverride = .effects
                    case "camera", "layout": parsed.facetOverride = .layout
                    case "audio": parsed.facetOverride = .audio
                    case "cursor": parsed.facetOverride = .cursor
                    case "transcript", "captions": parsed.facetOverride = .transcript
                    default: break
                    }
                    idx += 1
                }
            case "--modal":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "export": parsed.modalOverride = .export
                    case "ai-settings", "settings": parsed.modalOverride = .aiSettings
                    case "shortcuts": parsed.modalOverride = .shortcuts
                    case "recordings": parsed.modalOverride = .manageRecordings
                    case "open-project": parsed.modalOverride = .openProject
                    default: break
                    }
                    idx += 1
                }
            default:
                if !arg.hasPrefix("-") && arg.hasSuffix(".openscreen") {
                    parsed.projectPath = arg
                    parsed.forceEditor = true
                }
            }
            idx += 1
        }
        return parsed
    }
}

@MainActor
final class OpenScreenAppDelegate: NSObject, NSApplicationDelegate {
    private let launchArgs = LaunchArguments.parse(CommandLine.arguments)

    nonisolated override init() {
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)

        let services = AppServicesStore.shared
        let hud = FloatingHUDController.shared
        let capture = NativeScreenCaptureManager.shared
        let webcam = WebcamCaptureManager.shared
        let editor = EditorMainWindowController.shared
        let notes = NotesWindowController.shared
        let camPreview = FloatingCameraPreviewController.shared
        let countdown = CountdownOverlayController.shared

        if let theme = launchArgs.themeOverride {
            services.darkMode = (theme != "light")
        }

        // Exclude HUD, Notes, FloatingCameraPreview, and Countdown via `SCContentFilter(excludingWindows:)`
        // rather than `NSWindow.sharingType = .none` (macOS 26+ Tahoe safety).
        capture.ownExcludedWindowIDsProvider = {
            [
                hud.excludedWindowNumber,
                notes.excludedWindowNumber,
                camPreview.excludedWindowNumber,
                countdown.excludedWindowNumber,
            ].compactMap { $0 }
        }

        let startCountdownAndCapture: (Bool) -> Void = { appendToCurrent in
            let beginCapture = {
                let sec = Int(services.settings.recCountdownSec)
                countdown.startCountdown(seconds: sec) {
                    Task { @MainActor in
                        await capture.startRecording(appendToCurrentProject: appendToCurrent)
                        MenuBarStatusController.shared.updateState(
                            isRecording: capture.isRecording,
                            sourceTitle: capture.selectedSource?.title
                        )
                    }
                }
            }

            if capture.selectedSource == nil {
                SourceSelectorWindowController.shared.show(capture: capture) { chosen in
                    if chosen != nil {
                        beginCapture()
                    }
                }
            } else {
                beginCapture()
            }
        }

        capture.onSessionCompleted = { session in
            Task { @MainActor in
                MenuBarStatusController.shared.updateState(isRecording: false, sourceTitle: nil)
                hud.hide()
                camPreview.hide()
                if session.appendToCurrentProject {
                    editor.controller.appendCapturedSession(session, autoZoom: services.autoZoomAfterRecording)
                } else {
                    editor.controller.loadCapturedSession(session, autoZoom: services.autoZoomAfterRecording)
                }
                editor.show()
            }
        }

        capture.onRecordingCancelled = { wasAppend in
            Task { @MainActor in
                MenuBarStatusController.shared.updateState(isRecording: false, sourceTitle: nil)
                if wasAppend {
                    hud.hide()
                    editor.show()
                }
            }
        }

        editor.onHandoffToHudRecord = { appendToCurrent in
            editor.hide()
            hud.show(capture: capture, webcam: webcam, services: services)
            startCountdownAndCapture(appendToCurrent)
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
            startCountdownAndCapture(false)
        }

        hud.onQuit = {
            NSApp.terminate(nil)
        }

        let menuBar = MenuBarStatusController.shared
        menuBar.onOpenApp = {
            if editor.isVisible {
                editor.show()
            } else {
                hud.show(capture: capture, webcam: webcam, services: services)
            }
        }
        menuBar.onToggleRecording = {
            Task { @MainActor in
                if capture.isRecording {
                    _ = await capture.stopRecording()
                } else {
                    startCountdownAndCapture(false)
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
            hud.hide()
            editor.show(initialModal: .aiSettings)
        }
        menuBar.onSaveDiagnostics = {
            if let zipData = try? services.buildDiagnosticsZip(for: editor.controller) {
                let url = FileManager.default.temporaryDirectory
                    .appendingPathComponent("openscreen-diagnostics-\(Int(Date().timeIntervalSince1970)).zip")
                try? zipData.write(to: url, options: .atomic)
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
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
                hud.show(capture: capture, webcam: webcam, services: services)
            }
        }

        // Apply opt-in CLI arguments cleanly; default no-arg launch opens the floating HUD.
        if let path = launchArgs.projectPath {
            _ = editor.controller.loadProjectFile(url: URL(fileURLWithPath: path))
        } else if launchArgs.useDemo {
            let demo = AppDocumentController.makeSampleDemoDocument()
            editor.controller.document = demo
            editor.controller.syncCoreDocumentFromModel()
            editor.controller.refreshAudioMix()
        }

        if let mode = launchArgs.modeOverride {
            editor.controller.mode = mode
        }
        if let chatOpen = launchArgs.chatOpenOverride {
            editor.controller.chatOpen = chatOpen
            if chatOpen {
                editor.controller.inspectorOpen = false
            }
        }
        if let facet = launchArgs.facetOverride {
            editor.controller.selectedFacet = facet
            editor.controller.inspectorOpen = true
        }

        if launchArgs.forceEditor && !launchArgs.forceHud {
            editor.show(initialModal: launchArgs.modalOverride)
        } else {
            hud.show(capture: capture, webcam: webcam, services: services)
        }

        if launchArgs.benchmarkM2 {
            Task { @MainActor in
                await runM2PlaybackAndScrubBenchmark(controller: editor.controller)
                NSApp.terminate(nil)
            }
        }
    }

    private func runM2PlaybackAndScrubBenchmark(controller: AppDocumentController) async {
        // Warm up window & display link
        try? await Task.sleep(nanoseconds: 350_000_000)

        // Phase 1: 2.5s continuous real 1.00x playback driven solely by `os_clock_*`
        controller.seek(to: 0.0)
        controller.togglePlay()
        try? await Task.sleep(nanoseconds: 2_500_000_000)
        controller.stopPlayback()

        // Phase 2: 2.0s high-frequency scrub (100+ Hz drag sweeps across [0..11.5s])
        controller.isScrubbing = true
        let scrubSteps = 200
        let duration = max(1.0, controller.totalDurationSec - 0.2)
        for i in 0..<scrubSteps {
            let frac = Double(i % 50) / 50.0
            let target = (i / 50) % 2 == 0 ? frac * duration : (1.0 - frac) * duration
            controller.seek(to: target)
            try? await Task.sleep(nanoseconds: 10_000_000) // 100 Hz mouse input
        }
        controller.isScrubbing = false
        controller.seek(to: duration)
        try? await Task.sleep(nanoseconds: 150_000_000)

        controller.perfTelemetry.flush()
        if let json = try? controller.perfTelemetry.reportJSON() {
            print("M2_PERF_REPORT=\(json)")
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        AppServicesStore.shared.stopMcpServer()
        EditorMainWindowController.shared.controller.perfTelemetry.flush()
    }
}

let app = NSApplication.shared
let delegate = OpenScreenAppDelegate()
app.delegate = delegate
app.run()
