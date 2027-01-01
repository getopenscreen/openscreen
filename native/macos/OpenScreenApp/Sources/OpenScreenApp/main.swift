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
    var menuOverride: TopBarMenuKind = .none
    var inspectorScrollBottom: Bool = false
    var captionsOpen: Bool = false
    var selectFirstZoom: Bool = false
    var selectAnnotationId: String?
    var selectSpeedId: String?
    var selectTrimId: String?
    var selectLayoutId: String?
    var selectAudioId: String?
    var selectShaderId: String?
    var hudVertical: Bool = false
    var hudPopover: HUDPopoverKind?
    var settingsTab: SettingsTab = .acpHarness
    var exportFormat: NativeExportFormat = .mp4
    var editClipRatio: String?
    var editClipRotation: Int?
    var captureOutPath: String?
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
            case "--select-zoom":
                parsed.selectFirstZoom = true
            case "--hud-vertical":
                parsed.hudVertical = true
            case "--hud-popover":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "device", "devices", "settings": parsed.hudPopover = .deviceSettings
                    case "lang", "language", "locale": parsed.hudPopover = .language
                    default: break
                    }
                    idx += 1
                }
            case "--select-annotation":
                if idx + 1 < args.count {
                    parsed.selectAnnotationId = args[idx + 1]
                    idx += 1
                }
            case "--select-speed":
                if idx + 1 < args.count {
                    parsed.selectSpeedId = args[idx + 1]
                    idx += 1
                }
            case "--select-trim":
                if idx + 1 < args.count {
                    parsed.selectTrimId = args[idx + 1]
                    idx += 1
                }
            case "--select-layout":
                if idx + 1 < args.count {
                    parsed.selectLayoutId = args[idx + 1]
                    idx += 1
                }
            case "--select-audio":
                if idx + 1 < args.count {
                    parsed.selectAudioId = args[idx + 1]
                    idx += 1
                }
            case "--select-shader":
                if idx + 1 < args.count {
                    parsed.selectShaderId = args[idx + 1]
                    idx += 1
                }
            case "--settings-tab":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "acp", "harness", "chat", "ai", "chatai":
                        parsed.settingsTab = .acpHarness
                        parsed.modalOverride = .aiSettings
                    case "mcp":
                        parsed.settingsTab = .mcp
                        parsed.modalOverride = .aiSettings
                    case "transcription", "stt", "captions":
                        parsed.settingsTab = .transcription
                        parsed.modalOverride = .aiSettings
                    case "voice", "tts", "avatar", "voicelipsync":
                        parsed.settingsTab = .voiceLipSync
                        parsed.modalOverride = .aiSettings
                    case "sharing", "share", "google", "drive", "youtube":
                        parsed.settingsTab = .sharing
                        parsed.modalOverride = .aiSettings
                    case "hotkeys":
                        parsed.settingsTab = .hotkeys
                        parsed.modalOverride = .aiSettings
                    case "shortcuts":
                        parsed.modalOverride = .shortcuts
                    default: break
                    }
                    idx += 1
                }
            case "--export-format":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "gif": parsed.exportFormat = .gif
                    case "mp4": parsed.exportFormat = .mp4
                    default: break
                    }
                    idx += 1
                }
            case "--edit-clip-ratio":
                if idx + 1 < args.count {
                    parsed.editClipRatio = args[idx + 1]
                    idx += 1
                }
            case "--edit-clip-rotation":
                if idx + 1 < args.count {
                    if let rot = Int(args[idx + 1]), rot == 0 || rot == 180 {
                        parsed.editClipRotation = rot
                    }
                    idx += 1
                }
            case "--inspector-scroll":
                if idx + 1 < args.count {
                    parsed.inspectorScrollBottom = args[idx + 1].lowercased() == "bottom"
                    idx += 1
                }
            case "--captions":
                parsed.captionsOpen = true
                parsed.facetOverride = .transcript
            case "--menu":
                if idx + 1 < args.count {
                    switch args[idx + 1].lowercased() {
                    case "wordmark": parsed.menuOverride = .wordmark
                    case "presets": parsed.menuOverride = .presets
                    default: break
                    }
                    idx += 1
                }
            case "--capture-out":
                if idx + 1 < args.count {
                    parsed.captureOutPath = args[idx + 1]
                    idx += 1
                }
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
                if idx + 1 < args.count && !args[idx + 1].hasPrefix("-") {
                    let v = args[idx + 1].lowercased()
                    parsed.chatOpenOverride = (v != "closed" && v != "false" && v != "0")
                    idx += 1
                } else {
                    parsed.chatOpenOverride = true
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
                    case "new-project": parsed.modalOverride = .newProject
                    case "edit-clip": parsed.modalOverride = .editClip("clip_1", dragged: false)
                    case "edit-clip-dragged": parsed.modalOverride = .editClip("clip_1", dragged: true)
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
    private var didFinishLaunching = false
    private var pendingOpenURLs: [URL] = []
    private var isSavingRecordingForQuit = false

    nonisolated override init() {
        super.init()
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        guard !urls.isEmpty else { return }
        if didFinishLaunching {
            openProjectURLs(urls)
        } else {
            pendingOpenURLs.append(contentsOf: urls)
        }
    }

    func application(_ sender: NSApplication, openFile filename: String) -> Bool {
        let url = URL(fileURLWithPath: filename)
        guard url.pathExtension.lowercased() == "openscreen" else { return false }
        if didFinishLaunching {
            openProjectURLs([url])
        } else {
            pendingOpenURLs.append(url)
        }
        return true
    }

    private func openProjectURLs(_ urls: [URL]) {
        guard let projectURL = urls.first(where: { $0.pathExtension.lowercased() == "openscreen" }) else {
            return
        }
        let hud = FloatingHUDController.shared
        let capture = NativeScreenCaptureManager.shared
        let webcam = WebcamCaptureManager.shared
        let camPreview = FloatingCameraPreviewController.shared
        let editor = EditorMainWindowController.shared
        guard editor.confirmReplacingProject(),
              editor.controller.loadProjectFile(url: projectURL) else { return }
        hud.hide()
        camPreview.hide()
        if !capture.isRecording {
            webcam.stopPreview()
        }
        editor.show()
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        didFinishLaunching = true
        NSApp.setActivationPolicy(.regular)

        let services = AppServicesStore.shared
        let hud = FloatingHUDController.shared
        let capture = NativeScreenCaptureManager.shared
        let webcam = WebcamCaptureManager.shared
        let editor = EditorMainWindowController.shared
        let notes = NotesWindowController.shared
        let camPreview = FloatingCameraPreviewController.shared
        let countdown = CountdownOverlayController.shared
        let hotkeyNotice = HotkeyNotificationOverlayController.shared
        let liveKeystroke = LiveKeystrokeOverlayController.shared

        if let theme = launchArgs.themeOverride {
            services.darkMode = (theme != "light")
        }
        services.startMcpAppChannel()

        // Exclude HUD, Notes, FloatingCameraPreview, Countdown, HotkeyToast, and LiveKeystroke pill
        // via `SCContentFilter(excludingWindows:)` rather than `NSWindow.sharingType = .none` (macOS 26+ Tahoe safety).
        capture.ownExcludedWindowIDsProvider = {
            hud.excludedWindowNumbers + [
                notes.excludedWindowNumber,
                camPreview.excludedWindowNumber,
                countdown.excludedWindowNumber,
                hotkeyNotice.excludedWindowNumber,
                liveKeystroke.excludedWindowNumber,
            ].compactMap { $0 }
        }

        capture.onRecordingStartFailed = { message in
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = message
            NSApp.activate(ignoringOtherApps: true)
            alert.runModal()
        }

        let startCountdownAndCapture: (Bool) -> Void = { appendToCurrent in
            guard capture.canStartRecording() else { return }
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

            if capture.needsSourceSelection {
                SourceSelectorWindowController.shared.show(capture: capture) { chosen in
                    if chosen != nil { beginCapture() }
                }
            } else {
                beginCapture()
            }
        }

        capture.onSessionCompleted = { [weak self] session in
            guard let self else { return }
            self.completeRecordedSession(session, showEditor: !self.isSavingRecordingForQuit)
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
            camPreview.hide()
            if !capture.isRecording {
                webcam.stopPreview()
            }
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

        let saveDiagnosticsAction: () -> Void = {
            if let zipData = try? services.buildDiagnosticsZip(for: editor.controller) {
                let url = FileManager.default.temporaryDirectory
                    .appendingPathComponent("openscreen-diagnostics-\(Int(Date().timeIntervalSince1970)).zip")
                try? zipData.write(to: url, options: .atomic)
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
        }

        let showAboutAction: () -> Void = {
            NSApp.activate(ignoringOtherApps: true)
            NSApp.orderFrontStandardAboutPanel(options: [.applicationVersion: AppVersion.current])
        }

        let checkUpdatesAction: () -> Void = {
            NativeUpdateController.shared.checkManuallyAndPresent(i18n: .shared)
        }
        NativeUpdateController.shared.startBackgroundScheduler()

        // Install native macOS application menu bar (`OpenScreen`, `File`, `Edit`, `Window`)
        let mainMenu = AppMainMenuController.shared
        mainMenu.onAbout = showAboutAction
        mainMenu.onOpenSettings = {
            if NativeExportCoordinator.isAnyExportOrShareBusy {
                editor.show()
                return
            }
            hud.hide()
            camPreview.hide()
            if !capture.isRecording { webcam.stopPreview() }
            editor.show(initialModal: .aiSettings)
        }
        mainMenu.onOpenPermissions = {
            PermissionsWindowController.shared.show()
        }
        mainMenu.onSaveDiagnostics = saveDiagnosticsAction
        mainMenu.onCheckForUpdates = checkUpdatesAction
        mainMenu.onNewProject = {
            if NativeExportCoordinator.isAnyExportOrShareBusy {
                editor.show()
                return
            }
            hud.hide()
            camPreview.hide()
            if !capture.isRecording { webcam.stopPreview() }
            editor.show(initialModal: .newProject)
        }
        mainMenu.onOpenProject = {
            if NativeExportCoordinator.isAnyExportOrShareBusy {
                editor.show()
                return
            }
            hud.hide()
            camPreview.hide()
            if !capture.isRecording { webcam.stopPreview() }
            editor.show(initialModal: .openProject)
        }
        mainMenu.onSaveProject = {
            editor.controller.saveProject()
        }
        mainMenu.onExport = {
            guard !editor.controller.isEmptyProject else { return }
            if NativeExportCoordinator.isAnyExportOrShareBusy {
                editor.show()
                return
            }
            hud.hide()
            camPreview.hide()
            if !capture.isRecording { webcam.stopPreview() }
            editor.show(initialModal: .export)
        }
        mainMenu.install(i18n: .shared)

        let menuBar = MenuBarStatusController.shared
        menuBar.onOpenApp = {
            if editor.isVisible {
                editor.show()
            } else {
                hud.show(capture: capture, webcam: webcam, services: services, moveToCursorDisplay: true)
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
            camPreview.hide()
            if !capture.isRecording { webcam.stopPreview() }
            editor.show(initialModal: .aiSettings)
        }
        menuBar.onSaveDiagnostics = saveDiagnosticsAction
        menuBar.onCheckForUpdates = checkUpdatesAction
        menuBar.onAbout = showAboutAction
        menuBar.onQuit = {
            NSApp.terminate(nil)
        }
        menuBar.install()

        let shortcutLabelFor: (ShortcutActionIdDTO) -> String? = { action in
            services.shortcuts.binding(for: action)?.macOSKeycap
        }

        let globalHandlers: [ShortcutActionIdDTO: @MainActor () -> Void] = [
            .toggleRecording: {
                if editor.isVisible {
                    editor.show()
                } else if hud.isVisible {
                    if hud.moveToCursorDisplayIfNeeded() {
                        hud.panel?.orderFrontRegardless()
                        hotkeyNotice.show(
                            kind: .toggleHud,
                            shortcutLabel: shortcutLabelFor(.toggleRecording),
                            locale: LocalizationManager.shared.currentLocale
                        )
                    } else {
                        hud.hide()
                    }
                } else {
                    hud.show(capture: capture, webcam: webcam, services: services, moveToCursorDisplay: true)
                    hotkeyNotice.show(
                        kind: .toggleHud,
                        shortcutLabel: shortcutLabelFor(.toggleRecording),
                        locale: LocalizationManager.shared.currentLocale
                    )
                }
            },
            .startRecording: {
                guard !capture.isRecording, !capture.isSaving else { return }
                if editor.isVisible {
                    editor.hide()
                    hud.show(capture: capture, webcam: webcam, services: services, moveToCursorDisplay: true)
                } else if !hud.isVisible {
                    hud.show(capture: capture, webcam: webcam, services: services, moveToCursorDisplay: true)
                }
                if capture.needsSourceSelection {
                    hotkeyNotice.show(
                        kind: .selectSource,
                        shortcutLabel: shortcutLabelFor(.startRecording),
                        locale: LocalizationManager.shared.currentLocale
                    )
                    startCountdownAndCapture(false)
                } else {
                    hotkeyNotice.show(
                        kind: .started,
                        shortcutLabel: shortcutLabelFor(.startRecording),
                        locale: LocalizationManager.shared.currentLocale
                    )
                    startCountdownAndCapture(false)
                }
            },
            .pauseResumeRecording: {
                guard capture.isRecording, !capture.isSaving, !capture.isChoosingRestartSource else { return }
                capture.togglePause()
                hotkeyNotice.show(
                    kind: capture.isPaused ? .paused : .resumed,
                    shortcutLabel: shortcutLabelFor(.pauseResumeRecording),
                    locale: LocalizationManager.shared.currentLocale
                )
            },
            .stopRecording: {
                guard capture.isRecording, !capture.isSaving else { return }
                hotkeyNotice.show(
                    kind: .stopped,
                    shortcutLabel: shortcutLabelFor(.stopRecording),
                    locale: LocalizationManager.shared.currentLocale
                )
                Task { @MainActor in
                    _ = await capture.stopRecording()
                    menuBar.updateState(
                        isRecording: capture.isRecording,
                        sourceTitle: capture.selectedSource?.title
                    )
                }
            },
            .addMarker: {
                guard let count = capture.addRecordingMarker() else { return }
                hotkeyNotice.show(
                    kind: .markerAdded(count: count),
                    shortcutLabel: shortcutLabelFor(.addMarker),
                    locale: LocalizationManager.shared.currentLocale
                )
            },
        ]

        _ = GlobalShortcutManager.shared.registerGlobalShortcuts(
            from: services.shortcuts,
            handlers: globalHandlers
        )
        services.onGlobalShortcutsDidChange = { updatedMap in
            GlobalShortcutManager.shared.registerGlobalShortcuts(
                from: updatedMap,
                handlers: globalHandlers
            ).succeeded
        }

        // Apply opt-in CLI arguments cleanly; default no-arg launch opens the floating HUD.
        let queuedProjectURL = pendingOpenURLs.first(where: { $0.pathExtension.lowercased() == "openscreen" })
        pendingOpenURLs.removeAll()
        var openedProjectFromSystem = false

        if let path = launchArgs.projectPath {
            _ = editor.controller.loadProjectFile(url: URL(fileURLWithPath: path))
        } else if let queuedProjectURL {
            openedProjectFromSystem = editor.controller.loadProjectFile(url: queuedProjectURL)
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
        }
        if let facet = launchArgs.facetOverride {
            editor.controller.selectedFacet = facet
            editor.controller.inspectorOpen = true
        }
        if launchArgs.selectFirstZoom, let firstZoom = editor.controller.document.zoomRanges.first {
            editor.controller.selection = .zoom(id: firstZoom.id)
            editor.controller.inspectorOpen = true
        }
        if let annId = launchArgs.selectAnnotationId {
            let resolved = editor.controller.document.annotations.first(where: { $0.id == annId })?.id
                ?? editor.controller.document.annotations.first?.id
            if let id = resolved {
                editor.controller.selection = .annotation(id: id)
                editor.controller.inspectorOpen = true
            }
        }
        if let speedId = launchArgs.selectSpeedId {
            let speedRanges = editor.controller.document.timeline.speedRanges
            if let idx = Int(speedId), speedRanges.indices.contains(idx) {
                editor.controller.selection = .speed(index: idx)
                editor.controller.inspectorOpen = true
            } else if !speedRanges.isEmpty {
                editor.controller.selection = .speed(index: 0)
                editor.controller.inspectorOpen = true
            }
        }
        if let trimId = launchArgs.selectTrimId {
            let trimRanges = editor.controller.document.timeline.trimRanges
            let resolved = trimRanges.first(where: { $0.id == trimId })?.id
                ?? trimRanges.first?.id
            if let id = resolved {
                editor.controller.selection = .trim(id: id)
                editor.controller.inspectorOpen = true
            }
        }
        if let layoutId = launchArgs.selectLayoutId {
            let layoutRegions = editor.controller.document.layoutRegions ?? []
            let resolved = layoutRegions.first(where: { $0.id == layoutId })?.id
                ?? layoutRegions.first?.id
            if let id = resolved {
                editor.controller.selection = .layoutRegion(id: id)
                editor.controller.inspectorOpen = true
            }
        }
        if let audioId = launchArgs.selectAudioId {
            let resolved = editor.controller.document.audioTracks.first(where: { $0.id == audioId })?.id
                ?? editor.controller.document.audioTracks.first?.id
            if let id = resolved {
                editor.controller.selection = .audioTrack(id: id)
                editor.controller.inspectorOpen = true
            }
        }
        if launchArgs.selectShaderId != nil {
            // Shader ranges do not yet have a dedicated `TimelineSelection` case on macOS;
            // open the Effects inspector facet cleanly for QA capture without failing.
            editor.controller.selectedFacet = .effects
            editor.controller.inspectorOpen = true
        }

        if (launchArgs.forceEditor || openedProjectFromSystem) && !launchArgs.forceHud {
            editor.show(
                initialModal: launchArgs.modalOverride,
                initialMenu: launchArgs.menuOverride,
                initialInspectorScrollBottom: launchArgs.inspectorScrollBottom,
                initialCaptionsOpen: launchArgs.captionsOpen,
                initialSettingsTab: launchArgs.settingsTab,
                initialExportFormat: launchArgs.exportFormat,
                initialEditClipRatio: launchArgs.editClipRatio,
                initialEditClipRotation: launchArgs.editClipRotation
            )
        } else {
            hud.show(capture: capture, webcam: webcam, services: services)
            if launchArgs.hudVertical && !hud.isVertical {
                hud.toggleOrientation()
            }
            if let popover = launchArgs.hudPopover {
                hud.togglePopover(popover)
            }
        }

        if launchArgs.captureOutPath == nil,
           !launchArgs.benchmarkM2,
           ProcessInfo.processInfo.environment["HEADLESS"] != "true",
           ProcessInfo.processInfo.environment["OPENSCREEN_SKIP_PERMISSIONS_ON_LAUNCH"] != "1" {
            PermissionsWindowController.shared.showIfNeeded()
        }

        if let capturePath = launchArgs.captureOutPath {
            let targetWindow: NSWindow? = (launchArgs.forceEditor && !launchArgs.forceHud) ? editor.window : hud.panel
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.65) {
                if let win = targetWindow {
                    self.captureWindowToPNG(win, outputURL: URL(fileURLWithPath: capturePath))
                }
                exit(0)
            }
        } else if launchArgs.benchmarkM2 {
            Task { @MainActor in
                await runM2PlaybackAndScrubBenchmark(controller: editor.controller)
                NSApp.terminate(nil)
            }
        }
    }

    private func captureWindowToPNG(_ window: NSWindow, outputURL: URL) {
        try? FileManager.default.createDirectory(at: outputURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        guard let contentView = window.contentView else { return }
        contentView.layoutSubtreeIfNeeded()
        contentView.displayIfNeeded()

        // Try live macOS `screencapture -l <wid> -o -x` only when opted in (avoids TCC failure delay in headless CI).
        let wid = window.windowNumber
        if ProcessInfo.processInfo.environment["OPENSCREEN_USE_SCREENCAPTURE"] == "1", wid > 0 {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            proc.arguments = ["-l", "\(wid)", "-o", "-x", outputURL.path]
            if (try? proc.run()) != nil {
                proc.waitUntilExit()
                if proc.terminationStatus == 0,
                   let attrs = try? FileManager.default.attributesOfItem(atPath: outputURL.path),
                   let size = attrs[.size] as? UInt64, size > 2048 {
                    normalizeCapturedImage(at: outputURL, targetSize: contentView.bounds.size)
                    return
                }
            }
        }

        // Fallback: in-process deterministic AppKit `cacheDisplay` bitmap at exact logical DIP size.
        let bounds = contentView.bounds
        let width = max(1, Int(bounds.width.rounded()))
        let height = max(1, Int(bounds.height.rounded()))
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: width,
            pixelsHigh: height,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return }
        rep.size = bounds.size
        contentView.cacheDisplay(in: bounds, to: rep)
        let outRep = rep.converting(to: .sRGB, renderingIntent: .default) ?? rep
        if let png = outRep.representation(using: .png, properties: [:]) {
            try? png.write(to: outputURL, options: .atomic)
        }
    }

    private func normalizeCapturedImage(at url: URL, targetSize: CGSize) {
        guard let img = NSImage(contentsOf: url) else { return }
        let w = max(1, Int(targetSize.width.rounded()))
        let h = max(1, Int(targetSize.height.rounded()))
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: w,
            pixelsHigh: h,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return }
        rep.size = targetSize
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        NSGraphicsContext.current?.imageInterpolation = .high
        img.draw(in: NSRect(origin: .zero, size: targetSize), from: NSRect(origin: .zero, size: img.size), operation: .copy, fraction: 1.0)
        NSGraphicsContext.restoreGraphicsState()
        if let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: url, options: .atomic)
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

    private func completeRecordedSession(_ session: CapturedSessionResult, showEditor: Bool) {
        let services = AppServicesStore.shared
        let capture = NativeScreenCaptureManager.shared
        let hud = FloatingHUDController.shared
        let camPreview = FloatingCameraPreviewController.shared
        let editor = EditorMainWindowController.shared

        MenuBarStatusController.shared.updateState(isRecording: false, sourceTitle: nil)
        hud.hide()
        camPreview.hide()
        let shouldAutoZoom = services.autoZoomAfterRecording && capture.captureEditableCursor
        let shouldAutoTranscribe: Bool
        if showEditor,
           services.settings.ttsAudioConfig.autoTranscribeImport,
           AppDocumentController.probeAudioTrackMetadata(at: session.videoURL) != nil {
            shouldAutoTranscribe = services.confirmSttModelDownloadIfNeeded(i18n: .shared)
        } else {
            shouldAutoTranscribe = false
        }
        if session.appendToCurrentProject {
            editor.controller.appendCapturedSession(
                session,
                autoZoom: shouldAutoZoom,
                autoTranscribe: shouldAutoTranscribe
            )
        } else {
            editor.controller.loadCapturedSession(
                session,
                autoZoom: shouldAutoZoom,
                autoTranscribe: shouldAutoTranscribe
            )
        }
        if showEditor {
            editor.show()
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let capture = NativeScreenCaptureManager.shared
        let decision = EditorMainWindowController.decideQuitWhileRecording(
            isRecording: capture.isRecording,
            isSaving: capture.isSaving,
            quitSaveInFlight: isSavingRecordingForQuit
        )
        switch decision.choice {
        case .cancel:
            return .terminateCancel
        case .discardAndQuit:
            guard EditorMainWindowController.shared.confirmClosing() else {
                return .terminateCancel
            }
            capture.cancelRecordingForQuit()
            MenuBarStatusController.shared.updateState(isRecording: false, sourceTitle: nil)
            PermissionsWindowController.shared.markAppTerminating()
            return .terminateNow
        case .saveAndQuit:
            if isSavingRecordingForQuit {
                return .terminateLater
            }
            isSavingRecordingForQuit = true
            Task { @MainActor in
                let savedOK: Bool
                if capture.isRecording {
                    let savedURL = await capture.stopRecording()
                    savedOK = (savedURL != nil)
                } else if capture.isSaving {
                    let deadline = Date().addingTimeInterval(120)
                    while capture.isSaving && Date() < deadline {
                        try? await Task.sleep(nanoseconds: 50_000_000)
                    }
                    savedOK = (capture.lastSession != nil && capture.lastError == nil)
                } else {
                    savedOK = true
                }

                if savedOK || EditorMainWindowController.confirmQuitAfterRecordingSaveFailure() {
                    PermissionsWindowController.shared.markAppTerminating()
                    NSApp.reply(toApplicationShouldTerminate: true)
                } else {
                    self.isSavingRecordingForQuit = false
                    NSApp.reply(toApplicationShouldTerminate: false)
                }
            }
            return .terminateLater
        case .proceed:
            guard EditorMainWindowController.shared.confirmClosing() else {
                return .terminateCancel
            }
            PermissionsWindowController.shared.markAppTerminating()
            return .terminateNow
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        let editor = EditorMainWindowController.shared
        let hud = FloatingHUDController.shared
        if editor.isVisible {
            editor.show()
            return true
        }
        if hud.isVisible {
            _ = hud.moveToCursorDisplayIfNeeded()
            hud.panel?.orderFrontRegardless()
            return true
        }
        hud.show(
            capture: NativeScreenCaptureManager.shared,
            webcam: WebcamCaptureManager.shared,
            services: AppServicesStore.shared,
            moveToCursorDisplay: true
        )
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        DesktopIconsOverlayController.shared.hide()
        AppServicesStore.shared.disconnectAcp()
        AppServicesStore.shared.detachLiveEditorController()
        AppServicesStore.shared.stopMcpAppChannel()
        AppServicesStore.shared.stopMcpServer()
        EditorMainWindowController.shared.controller.perfTelemetry.flush()
    }
}

if CommandLine.arguments.dropFirst().first == "--version" {
    print(AppVersion.current)
    exit(EXIT_SUCCESS)
}
if CommandLine.arguments.dropFirst().first == "--probe-screen-access" {
    exit(CGPreflightScreenCaptureAccess() ? 0 : 1)
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = OpenScreenAppDelegate()
app.delegate = delegate
app.run()
