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
    case editClip(String, dragged: Bool)
}

public struct EditorShellView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @StateObject private var chatViewModel = ChatAgentViewModel()
    @State private var activeModal: EditorModalKind
    @State private var openMenu: TopBarMenuKind
    @State private var inspectorScrollBottom: Bool
    @State private var showCaptionsSubpane: Bool
    @State private var recAutoZoom: Bool = true
    @State private var recHideDesktopIcons: Bool = false
    @State private var showRecSourcePicker: Bool = false
    public var onHandoffToHudRecord: ((Bool) -> Void)?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        capture: NativeScreenCaptureManager = .shared,
        webcam: WebcamCaptureManager = .shared,
        initialModal: EditorModalKind = .none,
        initialMenu: TopBarMenuKind = .none,
        initialInspectorScrollBottom: Bool = false,
        initialCaptionsOpen: Bool = false,
        onHandoffToHudRecord: ((Bool) -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.capture = capture
        self.webcam = webcam
        self._activeModal = State(initialValue: initialModal)
        self._openMenu = State(initialValue: initialMenu)
        self._inspectorScrollBottom = State(initialValue: initialInspectorScrollBottom)
        self._showCaptionsSubpane = State(initialValue: initialCaptionsOpen)
        self.onHandoffToHudRecord = onHandoffToHudRecord
    }

    public var body: some View {
        let p = services.palette
        ZStack(alignment: .topLeading) {
            VStack(spacing: 0) {
                EditorTopBar(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    openMenu: $openMenu,
                    onOpenExport: { activeModal = .export },
                    onOpenSettings: { activeModal = .aiSettings },
                    onOpenShortcuts: { activeModal = .shortcuts },
                    onOpenRecordings: { activeModal = .manageRecordings },
                    onOpenProjectModal: { activeModal = .openProject },
                    onOpenPermissions: { PermissionsWindowController.shared.show() },
                    onImportVideo: openVideoPanel,
                    onSaveDiagnostics: saveDiagnosticsZipPanel
                )

                Rectangle()
                    .fill(p.shellRuleSoft)
                    .frame(height: 1)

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
                        Rectangle()
                            .fill(p.borderSoft)
                            .frame(width: 1)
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
                                scrollToBottom: inspectorScrollBottom,
                                showCaptionsSubpane: $showCaptionsSubpane,
                                onEditClip: { clipId in activeModal = .editClip(clipId, dragged: false) },
                                onOpenAiSettings: { activeModal = .aiSettings }
                            )
                        }
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if controller.mode != .rec {
                    Rectangle()
                        .fill(p.shellRule)
                        .frame(height: 1)
                    V4TimelineView(controller: controller, i18n: i18n, services: services)
                        .frame(height: controller.mode == .media ? 188 : 392)
                }
            }
            .background(p.bg)

            // In-window Popover Menus (`03_wordmark_menu.png` & `04_presets_menu.png`)
            if openMenu != .none {
                Color.black.opacity(0.001)
                    .ignoresSafeArea()
                    .onTapGesture { openMenu = .none }

                if openMenu == .wordmark {
                    WordmarkAppMenuView(
                        controller: controller,
                        i18n: i18n,
                        services: services,
                        onOpenProjectModal: { activeModal = .openProject },
                        onOpenRecordings: { activeModal = .manageRecordings },
                        onOpenShortcuts: { activeModal = .shortcuts },
                        onOpenSettings: { activeModal = .aiSettings },
                        onSaveDiagnostics: saveDiagnosticsZipPanel,
                        onClose: { openMenu = .none }
                    )
                    .offset(x: 78, y: 52)
                } else if openMenu == .presets {
                    StylePresetsPopoverView(controller: controller, services: services) {
                        openMenu = .none
                    }
                    .offset(x: 960, y: 49)
                }
            }

            // In-window Modal Overlay (`18`..`22`)
            if activeModal != .none {
                let isTopAlignedExport = (activeModal == .export)
                let isEditClip: Bool = {
                    if case .editClip = activeModal { return true }
                    return false
                }()
                ZStack(alignment: (isTopAlignedExport || isEditClip) ? .top : .center) {
                    Color.black.opacity(0.58)
                        .ignoresSafeArea()
                        .onTapGesture { activeModal = .none }

                    modalSheetContent
                        .clipShape(RoundedRectangle(cornerRadius: 16))
                        .overlay(
                            RoundedRectangle(cornerRadius: 16)
                                .stroke(p.border, lineWidth: 1)
                        )
                        .shadow(color: .black.opacity(0.55), radius: 34, y: 14)
                        .padding(.top, isTopAlignedExport ? 53 : (isEditClip ? 42 : 0))
                }
            }
        }
        .ignoresSafeArea(.all)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
    }

    @ViewBuilder
    private var modalSheetContent: some View {
        switch activeModal {
        case .export:
            ExportSheetView(controller: controller, i18n: i18n, services: services, onClose: { activeModal = .none })
        case .aiSettings:
            SettingsView(i18n: i18n, services: services, onClose: { activeModal = .none })
        case .shortcuts:
            ShortcutsModalView(services: services, onClose: { activeModal = .none })
        case .manageRecordings:
            ManageRecordingsModalView(controller: controller, services: services, onClose: { activeModal = .none })
        case .openProject:
            OpenProjectModalView(controller: controller, services: services, onClose: { activeModal = .none })
        case let .editClip(clipId, dragged):
            EditClipModalView(
                controller: controller,
                services: services,
                clipId: clipId,
                initialDraggedDemo: dragged,
                onClose: { activeModal = .none }
            )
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
            // Exact Legacy PreviewFrame placement:
            // When inspector open: free stage width = 1040 (1438 - 398), height = 447 ->
            // padding(.vertical, 15) gives 417px height -> 683x417 centered at x=177, y=73!
            // When chat open (392px) + inspector open (398px): free stage width = 648 ->
            // padding(.horizontal, 9) gives 630x385 centered at x=408, y=89!
            MetalPreviewContainerView(controller: controller, webcam: webcam)
                .padding(.trailing, controller.inspectorOpen ? (controller.selectedFacet == .transcript ? 522 : 401) : 82)
                .padding(.top, 14)
                .padding(.bottom, 15)
        case .rec:
            recStage
        }
    }

    @State private var mediaQuery = ""

    static func filteredMedia(_ assets: [AxcutAssetModel], query: String) -> [AxcutAssetModel] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return term.isEmpty ? assets : assets.filter { $0.label.localizedStandardContains(term) }
    }

    private var mediaStage: some View {
        let p = services.palette
        let media = Self.filteredMedia(controller.document.assets, query: mediaQuery)
        return VStack(spacing: 18) {
            HStack(spacing: 8) {
                LucideIconView("search", size: 14, strokeWidth: 2.0, fallback: "magnifyingglass")
                    .foregroundStyle(p.muted)
                TextField("Search media...", text: $mediaQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                    .foregroundStyle(p.fg)
                if !mediaQuery.isEmpty {
                    Button { mediaQuery = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.plain)
                    .help("Clear search")
                }
            }
            .padding(.horizontal, 14)
            .frame(height: 38)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))

            if media.isEmpty {
                VStack(spacing: 10) {
                    LucideIconView("film", size: 34, strokeWidth: 1.8, fallback: "film.stack")
                        .foregroundStyle(p.brand)
                    Text(controller.document.assets.isEmpty ? "No media assets yet. Record your screen or import MP4/MOV clips." : "No matching media.")
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView(.vertical) {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 248, maximum: 310), spacing: 14, alignment: .leading)], alignment: .leading, spacing: 14) {
                        ForEach(media) { asset in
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
                                .frame(height: 100)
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
                                        if let size = asset.sizeBytes {
                                            Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: size), countStyle: .file))
                                                .font(.system(size: 11))
                                                .foregroundStyle(p.muted)
                                        }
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
                    .padding(2)
                }
            }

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
        }
        .frame(maxWidth: 960)
        .padding(.vertical, 20)
        .padding(.horizontal, 24)
    }

    // MARK: - Exact Record Mode (`08_mode_record.png`)

    private var recStage: some View {
        let p = services.palette
        return VStack(spacing: 16) {
            HStack(alignment: .top, spacing: 24) {
                // Left 16:9 Preview Card (`max-w=720`, centered vertically)
                VStack {
                    Spacer(minLength: 0)
                    ZStack(alignment: .topLeading) {
                        RoundedRectangle(cornerRadius: 16)
                            .fill(
                                LinearGradient(
                                    colors: [Color(hex: "#181b21"), Color(hex: "#101217")],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 16)
                                    .stroke(Color.white.opacity(0.08), lineWidth: 1)
                            )
                            .shadow(color: .black.opacity(0.55), radius: 34, y: 16)

                        // Top-left red-dot source pill
                        HStack(spacing: 7) {
                            Circle()
                                .fill(p.danger)
                                .frame(width: 7, height: 7)
                            Text(capture.selectedSource?.title ?? "Choose what to record")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(.white)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                        .background(Color.black.opacity(0.45), in: Capsule())
                        .overlay(Capsule().stroke(Color.white.opacity(0.12), lineWidth: 1))
                        .padding(16)

                        // Center camera placeholder / live preview
                        VStack(spacing: 8) {
                            LucideIconView("monitor-smartphone", size: 24, strokeWidth: 1.8, fallback: "display")
                                .foregroundStyle(Color.white.opacity(0.75))
                            Text(capture.selectedSource?.title ?? "Choose what to record")
                                .font(.system(size: 13.5, weight: .medium))
                                .foregroundStyle(Color.white.opacity(0.82))
                            Text("Turn on the camera for a live preview")
                                .font(.system(size: 12.5))
                                .foregroundStyle(Color.white.opacity(0.50))
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    .aspectRatio(16.0 / 9.0, contentMode: .fit)
                    .frame(maxWidth: 720)
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                // Right 360px 8-row Settings Card (`.recPanel`)
                VStack(spacing: 0) {
                    recPickerRow(
                        icon: "monitor-smartphone",
                        fallback: "display",
                        title: "Source",
                        value: capture.selectedSource?.title ?? "Choose what to record",
                        palette: p
                    ) {
                        SourceSelectorWindowController.shared.show(capture: capture) { _ in }
                    }
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: capture.captureSystemAudio ? "volume-2" : "volume-x",
                        fallback: "speaker.slash",
                        title: "System audio",
                        isOn: $capture.captureSystemAudio,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: capture.captureMicrophone ? "mic" : "mic-off",
                        fallback: "mic.slash",
                        title: "Microphone",
                        isOn: $capture.captureMicrophone,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: capture.captureWebcam ? "camera" : "camera-off",
                        fallback: "video.slash",
                        title: "Camera",
                        isOn: $capture.captureWebcam,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: "mouse-pointer-2",
                        fallback: "cursorarrow",
                        title: "Editable cursor",
                        isOn: $capture.captureEditableCursor,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: "zoom-in",
                        fallback: "plus.magnifyingglass",
                        title: "Auto-zoom after recording",
                        isOn: $recAutoZoom,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recToggleRow(
                        icon: "layout-grid",
                        fallback: "square.grid.2x2",
                        title: "Hide desktop icons",
                        isOn: $recHideDesktopIcons,
                        palette: p
                    )
                    Divider().overlay(p.borderSoft)

                    recPickerRow(
                        icon: "folder-open",
                        fallback: "folder",
                        title: "Recordings folder",
                        value: "recordings",
                        palette: p
                    ) {
                        let panel = NSOpenPanel()
                        panel.canChooseDirectories = true
                        panel.canChooseFiles = false
                        if panel.runModal() == .OK, let dir = panel.url {
                            services.settings.recordingsDir = dir.path
                            services.saveSettings()
                        }
                    }

                    Spacer(minLength: 0)
                }
                .frame(width: 360)
                .frame(maxHeight: 700)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).stroke(p.border, lineWidth: 1))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            // Centered Footer: Cancel + Start recording (`176x52`, mint `#10b981`) + caption
            VStack(spacing: 10) {
                HStack(spacing: 12) {
                    Button {
                        controller.mode = .edit
                    } label: {
                        Text("Cancel")
                            .font(.system(size: 13.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 20)
                            .frame(height: 44)
                            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)

                    Button {
                        onHandoffToHudRecord?(false)
                    } label: {
                        HStack(spacing: 9) {
                            Circle()
                                .fill(Color.white)
                                .frame(width: 9, height: 9)
                            Text("Start recording")
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(p.accentOn)
                        }
                        .frame(width: 176, height: 52)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 13))
                    }
                    .buttonStyle(.plain)
                }

                Text("Opens the recording bar and closes this editor window.")
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
            }
        }
        .padding(.horizontal, 28)
        .padding(.vertical, 24)
    }

    private func recPickerRow(
        icon: String,
        fallback: String,
        title: String,
        value: String,
        palette p: ResolvedThemePalette,
        action: @escaping () -> Void
    ) -> some View {
        HStack(spacing: 10) {
            LucideIconView(icon, size: 15, strokeWidth: 1.9, fallback: fallback)
                .foregroundStyle(p.muted)
            Text(title)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.fg2)
            Spacer()
            Button(action: action) {
                HStack(spacing: 6) {
                    Text(value)
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .lineLimit(1)
                    LucideIconView("chevron-down", size: 13, strokeWidth: 2.0, fallback: "chevron.down")
                        .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 10)
                .frame(height: 30)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .frame(height: 54)
    }

    private func recToggleRow(
        icon: String,
        fallback: String,
        title: String,
        isOn: Binding<Bool>,
        palette p: ResolvedThemePalette
    ) -> some View {
        HStack(spacing: 10) {
            LucideIconView(icon, size: 15, strokeWidth: 1.9, fallback: fallback)
                .foregroundStyle(isOn.wrappedValue ? p.fg2 : p.muted)
            Text(title)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(p.fg2)
            Spacer()
            Button {
                isOn.wrappedValue.toggle()
            } label: {
                Text(isOn.wrappedValue ? "On" : "Off")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(isOn.wrappedValue ? p.brand : p.muted)
                    .frame(width: 44, height: 30)
                    .background(isOn.wrappedValue ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(
                        RoundedRectangle(cornerRadius: 8)
                            .stroke(isOn.wrappedValue ? p.brand.opacity(0.55) : Color.clear, lineWidth: 1)
                    )
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .frame(height: 54)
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
        panel.nameFieldStringValue = "openscreen-diagnostics.zip"
        if panel.runModal() == .OK, let url = panel.url {
            try? zipData.write(to: url, options: .atomic)
        }
    }
}

@MainActor
public final class EditorMainWindowController: NSObject, NSWindowDelegate {
    public static let shared = EditorMainWindowController()

    public let controller = AppDocumentController()
    public private(set) var window: NSWindow?
    public var onHandoffToHudRecord: ((Bool) -> Void)?

    public var isVisible: Bool {
        window?.isVisible ?? false
    }

    public func show(
        initialModal: EditorModalKind = .none,
        initialMenu: TopBarMenuKind = .none,
        initialInspectorScrollBottom: Bool = false,
        initialCaptionsOpen: Bool = false
    ) {
        if let existing = window {
            if initialModal != .none || initialMenu != .none || initialInspectorScrollBottom || initialCaptionsOpen {
                let hv = NSHostingView(
                    rootView: EditorShellView(
                        controller: controller,
                        initialModal: initialModal,
                        initialMenu: initialMenu,
                        initialInspectorScrollBottom: initialInspectorScrollBottom,
                        initialCaptionsOpen: initialCaptionsOpen,
                        onHandoffToHudRecord: onHandoffToHudRecord
                    )
                )
                if #available(macOS 13.3, *) {
                    hv.safeAreaRegions = []
                }
                existing.contentView = hv
            }
            existing.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }

        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1438, height: 898),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        win.title = "OpenScreen Studio"
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.minSize = NSSize(width: 1120, height: 740)
        win.center()
        win.delegate = self
        let hv = NSHostingView(
            rootView: EditorShellView(
                controller: controller,
                initialModal: initialModal,
                initialMenu: initialMenu,
                initialInspectorScrollBottom: initialInspectorScrollBottom,
                initialCaptionsOpen: initialCaptionsOpen,
                onHandoffToHudRecord: onHandoffToHudRecord
            )
        )
        if #available(macOS 13.3, *) {
            hv.safeAreaRegions = []
        }
        win.contentView = hv
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
    }

    public func hide() {
        window?.orderOut(nil)
    }

    public func windowWillClose(_ notification: Notification) {
        controller.playing = false
        LiveAudioEngine.shared.stopEngine()
    }
}
