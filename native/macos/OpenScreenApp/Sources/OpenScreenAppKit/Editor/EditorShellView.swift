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
                    .frame(height: controller.mode == .media ? 188 : 392)
            }
        }
        .background(p.bg)
        .overlay {
            if activeModal != .none {
                ZStack {
                    Color.black.opacity(0.56)
                        .ignoresSafeArea()
                        .onTapGesture { activeModal = .none }

                    modalSheetContent
                        .clipShape(RoundedRectangle(cornerRadius: 16))
                        .overlay(
                            RoundedRectangle(cornerRadius: 16)
                                .stroke(p.border, lineWidth: 1)
                        )
                        .shadow(color: .black.opacity(0.55), radius: 32, y: 12)
                }
            }
        }
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
    }

    @ViewBuilder
    private var modalSheetContent: some View {
        switch activeModal {
        case .export:
            ExportSheetView(controller: controller, i18n: i18n, onClose: { activeModal = .none })
        case .aiSettings:
            SettingsView(i18n: i18n, services: services, onClose: { activeModal = .none })
        case .shortcuts:
            ShortcutsModalView(services: services, onClose: { activeModal = .none })
        case .manageRecordings:
            ManageRecordingsModalView(controller: controller, services: services, onClose: { activeModal = .none })
        case .openProject:
            OpenProjectModalView(controller: controller, services: services, onClose: { activeModal = .none })
        case let .editClip(clipId):
            EditClipModalView(controller: controller, services: services, clipId: clipId, onClose: { activeModal = .none })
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
        return VStack(spacing: 18) {
            // Centered search field matching `07_mode_media.png`
            HStack(spacing: 8) {
                LucideIconView("search", size: 14, strokeWidth: 2.0, fallback: "magnifyingglass")
                    .foregroundStyle(p.muted)
                Text("Search media...")
                    .font(.system(size: 13))
                    .foregroundStyle(p.muted)
                Spacer()
            }
            .padding(.horizontal, 14)
            .frame(height: 38)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))

            if controller.document.assets.isEmpty {
                VStack(spacing: 10) {
                    LucideIconView("film", size: 34, strokeWidth: 1.8, fallback: "film.stack")
                        .foregroundStyle(p.brand)
                    Text("No media assets yet. Record your screen or import MP4/MOV clips.")
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, minHeight: 160)
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 200, maximum: 220), spacing: 14, alignment: .leading)], alignment: .leading, spacing: 14) {
                    ForEach(controller.document.assets) { asset in
                        VStack(alignment: .leading, spacing: 8) {
                            ZStack {
                                LinearGradient(
                                    colors: [Color(hex: "#fb7185"), Color(hex: "#f97316")],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                                LucideIconView("film", size: 22, strokeWidth: 2.0, fallback: "film")
                                    .foregroundStyle(.white)
                            }
                            .frame(height: 92)
                            .clipShape(RoundedRectangle(cornerRadius: 9))

                            VStack(alignment: .leading, spacing: 3) {
                                Text(asset.label)
                                    .font(.system(size: 12.5, weight: .semibold))
                                    .foregroundStyle(p.fgEmphasis)
                                    .lineLimit(1)
                                HStack {
                                    Text(String(format: "0:%04.1f", asset.durationSec ?? 0))
                                        .font(.system(size: 11, design: .monospaced))
                                        .foregroundStyle(p.muted)
                                    Spacer()
                                    Circle()
                                        .fill(p.brand)
                                        .frame(width: 6, height: 6)
                                }
                            }
                            .padding(.horizontal, 4)
                            .padding(.bottom, 4)
                        }
                        .padding(6)
                        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            Text("+ Drag a clip onto the timeline below to add it")
                .font(.caption)
                .foregroundStyle(p.muted)

            Button(action: openVideoPanel) {
                HStack(spacing: 6) {
                    LucideIconView("plus", size: 14, strokeWidth: 2.0, fallback: "plus")
                    Text("Import media")
                }
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.fg2)
                .frame(maxWidth: .infinity, minHeight: 44)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(p.borderHi, style: StrokeStyle(lineWidth: 1, dash: [4]))
                )
            }
            .buttonStyle(.plain)

            Spacer()
        }
        .frame(maxWidth: 640)
        .padding(.top, 24)
        .padding(.horizontal, 24)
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
