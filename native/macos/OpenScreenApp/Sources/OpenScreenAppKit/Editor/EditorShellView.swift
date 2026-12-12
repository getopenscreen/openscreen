import AppKit
import Foundation
import SwiftUI
import UniformTypeIdentifiers

public struct EditorShellView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @StateObject private var chatViewModel = ChatAgentViewModel()

    @State private var themeMode: AppThemeMode = .dark
    @State private var showExportSheet: Bool = false
    @State private var showSettingsSheet: Bool = false
    @Environment(\.colorScheme) private var systemScheme

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        capture: NativeScreenCaptureManager = .shared,
        webcam: WebcamCaptureManager = .shared
    ) {
        self.controller = controller
        self.i18n = i18n
        self.capture = capture
        self.webcam = webcam
    }

    private var tokens: OpenScreenThemeTokens {
        OpenScreenThemeTokens.resolved(for: themeMode, systemIsDark: systemScheme == .dark)
    }

    public var body: some View {
        VStack(spacing: 0) {
            EditorTopBar(
                controller: controller,
                i18n: i18n,
                themeMode: $themeMode,
                onOpenExport: { showExportSheet = true },
                onOpenSettings: { showSettingsSheet = true },
                onOpenPermissions: { PermissionsWindowController.shared.show() },
                onImportVideo: openVideoPanel
            )
            .background(tokens.surface)

            Divider()

            HStack(spacing: 0) {
                if controller.mode == .edit && controller.chatOpen {
                    ChatStripView(
                        controller: controller,
                        i18n: i18n,
                        viewModel: chatViewModel,
                        onOpenProviderSettings: { showSettingsSheet = true }
                    )
                    .background(tokens.surface)
                    Divider()
                }

                centerStage
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(tokens.bg)

                if controller.mode == .edit {
                    Divider()
                    FloatingInspectorView(controller: controller, i18n: i18n)
                        .background(tokens.surface)
                }
            }

            if controller.mode != .rec {
                Divider()
                V4TimelineView(controller: controller, i18n: i18n)
                    .frame(height: 224)
                    .background(tokens.surface1)
            }
        }
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(themeMode == .dark ? .dark : (themeMode == .light ? .light : nil))
        .sheet(isPresented: $showExportSheet) {
            ExportSheetView(controller: controller, i18n: i18n)
        }
        .sheet(isPresented: $showSettingsSheet) {
            SettingsView(i18n: i18n)
        }
    }

    @ViewBuilder
    private var centerStage: some View {
        switch controller.mode {
        case .media:
            mediaStage
        case .edit:
            MetalPreviewContainerView(controller: controller, webcam: webcam)
        case .rec:
            recStage
        }
    }

    private var mediaStage: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Project Media")
                    .font(.title3.weight(.semibold))
                Spacer()
                Button("Import Video…", action: openVideoPanel)
                    .buttonStyle(.borderedProminent)
                    .tint(tokens.brand)
            }

            if controller.document.assets.isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "film.stack")
                        .font(.system(size: 36))
                        .foregroundStyle(tokens.brand)
                    Text("No media assets yet. Record your screen or import MP4/MOV clips.")
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List(controller.document.assets) { asset in
                    HStack {
                        Image(systemName: asset.kind == .video ? "video.fill" : "waveform")
                            .foregroundStyle(tokens.brand)
                        VStack(alignment: .leading) {
                            Text(asset.label).font(.headline)
                            Text(asset.originalPath).font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        if let dur = asset.durationSec {
                            Text(String(format: "%.1fs", dur))
                                .font(.system(.caption, design: .monospaced))
                        }
                    }
                }
            }
        }
        .padding(20)
    }

    private var recStage: some View {
        VStack(spacing: 18) {
            Image(systemName: capture.isRecording ? "record.circle.fill" : "display")
                .font(.system(size: 46))
                .foregroundStyle(capture.isRecording ? Color.red : tokens.brand)
            Text(capture.selectedSource?.title ?? "Ready to Record with ScreenCaptureKit")
                .font(.title3.weight(.semibold))
            HStack(spacing: 12) {
                Button("Choose Source…") {
                    SourceSelectorWindowController.shared.show(capture: capture) { _ in }
                }
                .buttonStyle(.bordered)

                Button(capture.isRecording ? "Stop Recording" : "Start Recording") {
                    Task {
                        if capture.isRecording {
                            if let url = await capture.stopRecording() {
                                controller.importVideoAsset(url: url)
                            }
                        } else {
                            await capture.startRecording()
                        }
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(capture.isRecording ? .red : tokens.brand)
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
}

@MainActor
public final class EditorMainWindowController {
    public static let shared = EditorMainWindowController()
    public let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
    public private(set) var window: NSWindow?

    public func show() {
        if window == nil {
            let root = EditorShellView(controller: controller)
            let hosting = NSHostingController(rootView: root)
            let win = NSWindow(contentViewController: hosting)
            win.title = "OpenScreen Studio"
            win.setContentSize(NSSize(width: 1340, height: 860))
            win.minSize = NSSize(width: 960, height: 640)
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
