import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

public enum EditorModalKind: Equatable, Sendable {
    case none
    case export
    case aiSettings
    case shortcuts
    case manageRecordings
    case openProject
    case editClip(String)
}

public struct EditorShellView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var services: AppServicesStore
    @StateObject private var chatViewModel: ChatAgentViewModel

    @State private var activeModal: EditorModalKind = .none

    public var onHandoffToHudRecord: ((Bool) -> Void)?

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        capture: NativeScreenCaptureManager = .shared,
        webcam: WebcamCaptureManager = .shared,
        services: AppServicesStore = .shared,
        initialModal: EditorModalKind = .none,
        onHandoffToHudRecord: ((Bool) -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.capture = capture
        self.webcam = webcam
        self.services = services
        self._chatViewModel = StateObject(wrappedValue: ChatAgentViewModel(services: services))
        self._activeModal = State(initialValue: initialModal)
        self.onHandoffToHudRecord = onHandoffToHudRecord
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            EditorTopBar(
                controller: controller,
                i18n: i18n,
                services: services,
                onOpenExport: { activeModal = .export },
                onOpenSettings: { activeModal = .aiSettings },
                onOpenShortcuts: { activeModal = .shortcuts },
                onOpenRecordings: { activeModal = .manageRecordings },
                onOpenProjectModal: { activeModal = .openProject },
                onOpenPermissions: { PermissionsWindowController.shared.show() },
                onImportVideo: openVideoPanel,
                onSaveDiagnostics: saveDiagnosticsZipPanel
            )

            Divider().overlay(p.shellRuleSoft)

            // Center Stage Row (Docked Left AI Chat + Preview Stage + Floating Right Inspector & Rail)
            HStack(spacing: 0) {
                if controller.mode == .edit && controller.chatOpen {
                    ChatStripView(
                        controller: controller,
                        i18n: i18n,
                        viewModel: chatViewModel,
                        services: services,
                        onOpenProviderSettings: { activeModal = .aiSettings }
                    )
                    Divider().overlay(p.borderSoft)
                }

                ZStack(alignment: .topTrailing) {
                    centerStage
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(
                            RadialGradient(
                                colors: [p.bgGlow, p.bg],
                                center: UnitPoint(x: 0.52, y: 0.32),
                                startRadius: 10,
                                endRadius: 560
                            )
                        )

                    if controller.mode == .edit {
                        FloatingInspectorView(
                            controller: controller,
                            i18n: i18n,
                            services: services,
                            onEditClip: { clipId in activeModal = .editClip(clipId) },
                            onOpenAiSettings: { activeModal = .aiSettings }
                        )
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if controller.mode != .rec {
                Divider().overlay(p.shellRule)
                V4TimelineView(controller: controller, i18n: i18n, services: services)
                    .frame(height: controller.mode == .media ? 188 : 340)
            }
        }
        .background(p.bg)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
        .sheet(isPresented: Binding(
            get: { activeModal != .none },
            set: { if !$0 { activeModal = .none } }
        )) {
            modalSheetContent
        }
    }

    @ViewBuilder
    private var modalSheetContent: some View {
        switch activeModal {
        case .export:
            ExportSheetView(controller: controller, i18n: i18n)
        case .aiSettings:
            SettingsView(i18n: i18n, services: services)
        case .shortcuts:
            ShortcutsModalView(services: services)
        case .manageRecordings:
            ManageRecordingsModalView(controller: controller, services: services)
        case .openProject:
            OpenProjectModalView(controller: controller, services: services)
        case let .editClip(clipId):
            EditClipModalView(controller: controller, services: services, clipId: clipId)
        case .none:
            EmptyView()
        }
    }

    @ViewBuilder
    private var centerStage: some View {
        switch controller.mode {
        case .media:
            mediaStage
        case .edit:
            MetalPreviewContainerView(controller: controller, webcam: webcam)
                .padding(.trailing, controller.inspectorOpen ? 378 : 74)
                .padding(.horizontal, 18)
                .padding(.vertical, 14)
        case .rec:
            recStage
        }
    }

    private var mediaStage: some View {
        let p = services.palette
        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Project Media")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button("Import Video…", action: openVideoPanel)
                    .buttonStyle(.borderedProminent)
                    .tint(p.brand)
            }

            if controller.document.assets.isEmpty {
                VStack(spacing: 10) {
                    LucideIconView("film", size: 34, strokeWidth: 1.8, fallback: "film.stack")
                        .foregroundStyle(p.brand)
                    Text("No media assets yet. Record your screen or import MP4/MOV clips.")
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                        ForEach(controller.document.assets) { asset in
                            HStack(spacing: 12) {
                                LucideIconView(asset.kind == .video ? "film" : "music", size: 22, strokeWidth: 1.8, fallback: "film")
                                    .foregroundStyle(p.brand)
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(asset.label)
                                        .font(.system(size: 13.5, weight: .semibold))
                                        .foregroundStyle(p.fg)
                                        .lineLimit(1)
                                    Text(asset.originalPath)
                                        .font(.caption2)
                                        .foregroundStyle(p.muted)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                }
                                Spacer()
                                if let dur = asset.durationSec {
                                    Text(String(format: "%.1fs", dur))
                                        .font(.system(size: 11, design: .monospaced))
                                        .foregroundStyle(p.muted)
                                }
                            }
                            .padding(12)
                            .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                        }
                    }
                }
            }
        }
        .padding(24)
    }

    private var recStage: some View {
        let p = services.palette
        return VStack(spacing: 18) {
            LucideIconView("monitor", size: 42, strokeWidth: 1.8, fallback: "display")
                .foregroundStyle(capture.isRecording ? p.danger : p.brand)
            Text(capture.selectedSource?.title ?? "Ready to record with ScreenCaptureKit")
                .font(.title3.weight(.semibold))
                .foregroundStyle(p.fgEmphasis)
            Text("Choose a screen or window, then start a fresh recording or append directly onto the current project timeline.")
                .font(.caption)
                .foregroundStyle(p.muted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)

            HStack(spacing: 12) {
                Button("Choose Source…") {
                    SourceSelectorWindowController.shared.show(capture: capture) { _ in }
                }
                .buttonStyle(.bordered)

                Button("Start recording") {
                    if let handoff = onHandoffToHudRecord {
                        handoff(false)
                    } else {
                        Task { await capture.startRecording(appendToCurrentProject: false) }
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)

                // T-001: Add to current project
                if !controller.document.timeline.clips.isEmpty {
                    Button("+ Add to current project") {
                        if let handoff = onHandoffToHudRecord {
                            handoff(true)
                        } else {
                            Task { await capture.startRecording(appendToCurrentProject: true) }
                        }
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func openVideoPanel() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.mpeg4Movie, .quickTimeMovie, .movie]
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            controller.importVideoAsset(url: url)
        }
    }

    private func saveDiagnosticsZipPanel() {
        guard let zipData = try? services.buildDiagnosticsZip(for: controller) else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.zip]
        panel.nameFieldStringValue = "openscreen-diagnostics-\(Int(Date().timeIntervalSince1970)).zip"
        if panel.runModal() == .OK, let url = panel.url {
            try? zipData.write(to: url, options: .atomic)
            NSWorkspace.shared.activateFileViewerSelecting([url])
        }
    }
}

@MainActor
public final class EditorMainWindowController {
    public static let shared = EditorMainWindowController()

    /// ZERO hardcoded demo fallback on normal startup: loads most recent real project or empty workspace.
    public let controller = AppDocumentController()
    public private(set) var window: NSWindow?
    public var onHandoffToHudRecord: ((Bool) -> Void)?

    public func show(initialModal: EditorModalKind = .none) {
        if window == nil {
            let root = EditorShellView(
                controller: controller,
                initialModal: initialModal,
                onHandoffToHudRecord: { [weak self] appendToCurrent in
                    self?.onHandoffToHudRecord?(appendToCurrent)
                }
            )
            let hosting = NSHostingController(rootView: root)
            let win = NSWindow(contentViewController: hosting)
            win.title = "OpenScreen"
            win.setContentSize(NSSize(width: 1438, height: 898))
            win.minSize = NSSize(width: 1024, height: 680)
            win.styleMask = [.titled, .closable, .miniaturizable, .resizable]
            win.isReleasedWhenClosed = false
            win.center()
            self.window = win
        }
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    public func hide() {
        window?.orderOut(nil)
    }

    public var isVisible: Bool {
        window?.isVisible ?? false
    }
}
