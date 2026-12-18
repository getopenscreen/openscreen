import AppKit
import CoreTransferable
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

public enum EditorEscapeAction: Equatable, Sendable {
    case passThrough
    case closeModal
    case closeMenu
    case clearSelection
}

public enum EditorTimelineHotkey: Equatable, Sendable {
    case addZoom
    case addSpeed
    case addTrim
    case addAnnotation
    case deleteSelection
}

/// Pure, layout-independent keyboard router for Escape dismissal and single-key timeline hotkeys.
public enum EditorKeyboardRouter {
    public static func routeEscape(
        isCapturingShortcut: Bool,
        activeModal: EditorModalKind,
        openMenu: TopBarMenuKind,
        hasSelection: Bool
    ) -> EditorEscapeAction {
        if isCapturingShortcut { return .passThrough }
        if activeModal != .none { return .closeModal }
        if openMenu != .none { return .closeMenu }
        if hasSelection { return .clearSelection }
        return .passThrough
    }

    public static func routeSingleKeyHotkey(
        character: String?,
        keyCode: UInt16,
        hasModifiers: Bool,
        isTextResponderFocused: Bool,
        mode: EditorMode,
        activeModal: EditorModalKind,
        openMenu: TopBarMenuKind
    ) -> EditorTimelineHotkey? {
        guard mode == .edit,
              activeModal == .none,
              openMenu == .none,
              !hasModifiers,
              !isTextResponderFocused else {
            return nil
        }
        if keyCode == 51 || keyCode == 117 {
            return .deleteSelection
        }
        switch character?.lowercased() {
        case "z": return .addZoom
        case "s": return .addSpeed
        case "t": return .addTrim
        case "a": return .addAnnotation
        default: return nil
        }
    }
}

/// Keep the rail clear of the picture and leave room for every timeline lane.
/// The requested sizes survive facet changes and temporary window constraints.
struct EditorPanelLayout {
    static func width(_ requested: CGFloat, shellWidth: CGFloat, chatOpen: Bool, transcript: Bool) -> CGFloat {
        let minimum: CGFloat = transcript ? 374 : 310
        let reserved: CGFloat = 324 + (chatOpen ? 392 : 0)
        return min(max(minimum, requested), max(minimum, shellWidth - reserved))
    }

    static func height(_ requested: CGFloat, shellHeight: CGFloat) -> CGFloat {
        min(max(348, requested), max(348, shellHeight - 332))
    }
}

private struct EditorResizeHandle: View {
    let horizontal: Bool
    let size: CGFloat
    let tint: Color
    let resize: (CGFloat) -> Void
    @State private var initial: CGFloat?
    @State private var hover = false

    var body: some View {
        Capsule()
            .fill(tint.opacity(hover || initial != nil ? 0.9 : 0.34))
            .frame(width: horizontal ? 3 : 38, height: horizontal ? 38 : 3)
            .frame(width: horizontal ? 10 : nil, height: horizontal ? nil : 10)
            .frame(maxWidth: horizontal ? nil : .infinity, maxHeight: horizontal ? .infinity : nil)
            .contentShape(Rectangle())
            .onHover { inside in
                hover = inside
                if inside {
                    (horizontal ? NSCursor.resizeLeftRight : NSCursor.resizeUpDown).push()
                } else {
                    NSCursor.pop()
                }
            }
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { drag in
                    let origin = initial ?? size
                    initial = origin
                    resize(origin - (horizontal ? drag.translation.width : drag.translation.height))
                }
                .onEnded { _ in initial = nil }
            )
            .accessibilityLabel(horizontal ? "Resize inspector" : "Resize timeline")
            .accessibilityAdjustableAction { direction in
                resize(size + (direction == .increment ? 12 : -12))
            }
    }
}

private struct LibraryVideo: Codable, Transferable {
    let projectId: String
    let assetId: String

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .json).visibility(.ownProcess)
    }
}

public struct EditorShellView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @StateObject private var chatViewModel = ChatAgentViewModel()
    @State private var activeModal: EditorModalKind
    @State private var aiSettingsInitialTab: SettingsTab = .chatAI
    @State private var openMenu: TopBarMenuKind
    @State private var wordmarkHighlightIndex: Int = -1
    @State private var wordmarkActivateNonce: Int = 0
    @State private var keyMonitor: Any?
    @State private var inspectorScrollBottom: Bool
    @State private var showCaptionsSubpane: Bool
    @State private var recAutoZoom: Bool = true
    @State private var recHideDesktopIcons: Bool = false
    @State private var recAppendToCurrentProject: Bool = false
    @State private var recCountdownSec: Int = 0
    @State private var showRecSourcePicker: Bool = false
    @State private var shellSize = CGSize(width: 1438, height: 898)
    @State private var transcriptWidth: CGFloat = 434
    @State private var regularWidth: CGFloat?
    @State private var timelineHeight: CGFloat = 392

    private var inspectorWidth: CGFloat {
        let transcript = controller.selectedFacet == .transcript
        let width = transcript ? transcriptWidth : (regularWidth ?? services.palette.inspectorW)
        return EditorPanelLayout.width(width, shellWidth: shellSize.width,
                                       chatOpen: controller.chatOpen, transcript: transcript)
    }

    private var fittedTimelineHeight: CGFloat {
        EditorPanelLayout.height(timelineHeight, shellHeight: shellSize.height)
    }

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
                    onOpenExport: {
                        guard !controller.isEmptyProject else { return }
                        activeModal = .export
                    },
                    onOpenSettings: {
                        aiSettingsInitialTab = .chatAI
                        activeModal = .aiSettings
                    },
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
                            onOpenProviderSettings: {
                                aiSettingsInitialTab = .chatAI
                                activeModal = .aiSettings
                            }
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
                                panelWidth: inspectorWidth,
                                scrollToBottom: inspectorScrollBottom,
                                showCaptionsSubpane: $showCaptionsSubpane,
                                onEditClip: { clipId in activeModal = .editClip(clipId, dragged: false) },
                                onOpenAiSettings: {
                                    aiSettingsInitialTab = .chatAI
                                    activeModal = .aiSettings
                                },
                                onOpenVoiceSettings: {
                                    aiSettingsInitialTab = .voiceLipSync
                                    activeModal = .aiSettings
                                }
                            )
                            .overlay(alignment: .leading) {
                                if controller.inspectorOpen {
                                    EditorResizeHandle(horizontal: true, size: inspectorWidth, tint: p.muted) { width in
                                        if controller.selectedFacet == .transcript {
                                            transcriptWidth = width
                                        } else {
                                            regularWidth = width
                                        }
                                    }
                                    .offset(x: -9)
                                }
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if controller.mode != .rec {
                    Rectangle()
                        .fill(p.shellRule)
                        .frame(height: 1)
                    V4TimelineView(controller: controller, i18n: i18n, services: services)
                        .frame(height: controller.mode == .media ? 188 : fittedTimelineHeight)
                        .overlay {
                            if droppingVideo {
                                RoundedRectangle(cornerRadius: 10)
                                    .strokeBorder(p.brand, lineWidth: 2)
                                    .allowsHitTesting(false)
                            }
                        }
                        .dropDestination(for: LibraryVideo.self) { videos, _ in
                            guard let video = videos.first, video.projectId == controller.document.project.id else {
                                return false
                            }
                            return controller.appendVideoAsset(video.assetId)
                        } isTargeted: { droppingVideo = $0 }
                        .overlay(alignment: .top) {
                            if controller.mode == .edit {
                                EditorResizeHandle(horizontal: false, size: fittedTimelineHeight, tint: p.muted) { height in
                                    timelineHeight = height
                                }
                                .offset(y: -5)
                            }
                        }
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
                        highlightedIndex: $wordmarkHighlightIndex,
                        activateHighlightNonce: $wordmarkActivateNonce,
                        onOpenProjectModal: { activeModal = .openProject },
                        onOpenRecordings: { activeModal = .manageRecordings },
                        onOpenShortcuts: { activeModal = .shortcuts },
                        onOpenSettings: {
                            aiSettingsInitialTab = .chatAI
                            activeModal = .aiSettings
                        },
                        onSaveDiagnostics: saveDiagnosticsZipPanel,
                        onClose: {
                            wordmarkHighlightIndex = -1
                            openMenu = .none
                        }
                    )
                    .padding(.leading, 122)
                    .padding(.top, 52)
                } else if openMenu == .presets {
                    HStack {
                        Spacer()
                        StylePresetsPopoverView(controller: controller, i18n: i18n, services: services) {
                            openMenu = .none
                        }
                    }
                    .padding(.trailing, 118)
                    .padding(.top, 49)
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
        .background(GeometryReader { proxy in
            Color.clear.onAppear { shellSize = proxy.size }
                .onChange(of: proxy.size) { shellSize = $0 }
        })
        .onChange(of: openMenu) { newMenu in
            if newMenu != .wordmark {
                wordmarkHighlightIndex = -1
            }
        }
        .onAppear {
            installKeyboardMonitor()
        }
        .onDisappear {
            removeKeyboardMonitor()
        }
        .ignoresSafeArea(.all)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
        .alert(i18n.currentLocale.hasPrefix("fr") ? "Ajout impossible" : "Cannot add video", isPresented: Binding(
            get: { controller.mediaError != nil },
            set: { if !$0 { controller.mediaError = nil } }
        )) {
            Button("OK") { controller.mediaError = nil }
        } message: {
            Text(controller.mediaError ?? "")
        }
    }

    private func installKeyboardMonitor() {
        guard keyMonitor == nil else { return }
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            // Never swallow keys intended for NSPanels (Open/Save dialogs, HUD) or SwiftUI sheets.
            if event.window?.sheetParent != nil || event.window is NSPanel {
                return event
            }
            if event.keyCode == 53 {
                let action = EditorKeyboardRouter.routeEscape(
                    isCapturingShortcut: services.isCapturingShortcut,
                    activeModal: activeModal,
                    openMenu: openMenu,
                    hasSelection: controller.selection != nil
                )
                switch action {
                case .passThrough:
                    return event
                case .closeModal:
                    activeModal = .none
                    return nil
                case .closeMenu:
                    openMenu = .none
                    wordmarkHighlightIndex = -1
                    return nil
                case .clearSelection:
                    controller.selection = nil
                    return nil
                }
            }

            if openMenu == .wordmark {
                switch event.keyCode {
                case 125: // Down arrow
                    wordmarkHighlightIndex = (wordmarkHighlightIndex + 1 + WordmarkAppMenuView.itemCount) % WordmarkAppMenuView.itemCount
                    return nil
                case 126: // Up arrow
                    if wordmarkHighlightIndex <= 0 {
                        wordmarkHighlightIndex = WordmarkAppMenuView.itemCount - 1
                    } else {
                        wordmarkHighlightIndex -= 1
                    }
                    return nil
                case 36, 76: // Return / Enter
                    if wordmarkHighlightIndex >= 0 {
                        wordmarkActivateNonce &+= 1
                        return nil
                    }
                default:
                    break
                }
            }

            let mods = event.modifierFlags.intersection([.command, .control, .option])
            let responder = event.window?.firstResponder ?? NSApp.keyWindow?.firstResponder
            let isTextFocused = (responder is NSText) || (responder is NSTextView) || (responder is NSTextField)
            if let hotkey = EditorKeyboardRouter.routeSingleKeyHotkey(
                character: event.charactersIgnoringModifiers,
                keyCode: event.keyCode,
                hasModifiers: !mods.isEmpty,
                isTextResponderFocused: isTextFocused,
                mode: controller.mode,
                activeModal: activeModal,
                openMenu: openMenu
            ) {
                switch hotkey {
                case .addZoom:
                    controller.addZoomRegion()
                    return nil
                case .addSpeed:
                    controller.addSpeedRange(at: controller.timelineSec, durationSec: 2.0, speed: 1.5)
                    return nil
                case .addTrim:
                    controller.addTrimRange(startSec: controller.timelineSec, endSec: controller.timelineSec + 1.0)
                    return nil
                case .addAnnotation:
                    controller.addAnnotation(type: .text)
                    return nil
                case .deleteSelection:
                    if controller.selection != nil {
                        controller.deleteSelectedElement()
                        return nil
                    }
                }
            }
            return event
        }
    }

    private func removeKeyboardMonitor() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }

    @ViewBuilder
    private var modalSheetContent: some View {
        switch activeModal {
        case .export:
            ExportSheetView(controller: controller, i18n: i18n, services: services, onClose: { activeModal = .none })
        case .aiSettings:
            SettingsView(i18n: i18n, services: services, initialTab: aiSettingsInitialTab, onClose: { activeModal = .none })
        case .shortcuts:
            ShortcutsModalView(i18n: i18n, services: services, onClose: { activeModal = .none })
        case .manageRecordings:
            ManageRecordingsModalView(controller: controller, i18n: i18n, services: services, onClose: { activeModal = .none })
        case .openProject:
            OpenProjectModalView(controller: controller, i18n: i18n, services: services, onClose: { activeModal = .none })
        case let .editClip(clipId, dragged):
            EditClipModalView(
                controller: controller,
                i18n: i18n,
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
            MetalPreviewContainerView(
                controller: controller,
                webcam: webcam,
                i18n: i18n,
                services: services,
                onRecordScreen: { controller.mode = .rec },
                onImportVideo: openVideoPanel,
                onOpenProject: { activeModal = .openProject }
            )
                .padding(.trailing, controller.inspectorOpen ? inspectorWidth + 88 : 82)
                .padding(.top, 14)
                .padding(.bottom, 15)
        case .rec:
            recStage
        }
    }

    @State private var mediaQuery = ""
    @State private var droppingVideo = false

    static func filteredMedia(_ assets: [AxcutAssetModel], query: String) -> [AxcutAssetModel] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return term.isEmpty ? assets : assets.filter { $0.label.localizedStandardContains(term) }
    }

    private func mediaCard(_ asset: AxcutAssetModel) -> some View {
        let p = services.palette
        return VStack(alignment: .leading, spacing: 8) {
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

    private var mediaStage: some View {
        let p = services.palette
        let media = Self.filteredMedia(controller.document.assets, query: mediaQuery)
        return VStack(spacing: 18) {
            HStack(spacing: 8) {
                LucideIconView("search", size: 14, strokeWidth: 2.0, fallback: "magnifyingglass")
                    .foregroundStyle(p.muted)
                TextField(i18n.string("media.search"), text: $mediaQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                    .foregroundStyle(p.fg)
                if !mediaQuery.isEmpty {
                    Button { mediaQuery = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.plain)
                    .help(i18n.string("export.cancel"))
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
                    Text(controller.document.assets.isEmpty ? i18n.string("media.empty") : i18n.string("media.noMatch"))
                        .foregroundStyle(p.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView(.vertical) {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 248, maximum: 310), spacing: 14, alignment: .leading)], alignment: .leading, spacing: 14) {
                        ForEach(media) { asset in
                            if asset.kind == .video {
                                mediaCard(asset)
                                    .draggable(LibraryVideo(projectId: controller.document.project.id, assetId: asset.id))
                                    .overlay(alignment: .topTrailing) {
                                        Button { controller.appendVideoAsset(asset.id) } label: {
                                            Image(systemName: "plus")
                                                .frame(width: 28, height: 28)
                                                .foregroundStyle(.white)
                                                .background(.black.opacity(0.65), in: Circle())
                                        }
                                        .buttonStyle(.plain)
                                        .help(i18n.currentLocale.hasPrefix("fr") ? "Ajouter au montage" : "Add to timeline")
                                        .accessibilityLabel(i18n.currentLocale.hasPrefix("fr") ? "Ajouter au montage" : "Add to timeline")
                                        .padding(12)
                                    }
                            } else {
                                mediaCard(asset)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(2)
                }
            }

            Button(action: openVideoPanel) {
                HStack(spacing: 6) {
                    LucideIconView("plus", size: 14, strokeWidth: 2.0, fallback: "plus")
                    Text(i18n.string("media.import"))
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
        let sourceTitle = capture.selectedSource?.title ?? i18n.string("rec.chooseSource")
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
                            Text(sourceTitle)
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(.white)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                        .background(Color.black.opacity(0.45), in: Capsule())
                        .overlay(Capsule().stroke(Color.white.opacity(0.12), lineWidth: 1))
                        .padding(16)

                        // Center camera live preview when camera is enabled, else clean source placeholder
                        if capture.captureWebcam && webcam.isRunning {
                            CameraPreviewLayerView(session: webcam.captureSession, mirrored: true)
                                .clipShape(RoundedRectangle(cornerRadius: 16))
                        } else {
                            VStack(spacing: 8) {
                                LucideIconView("monitor-smartphone", size: 24, strokeWidth: 1.8, fallback: "display")
                                    .foregroundStyle(Color.white.opacity(0.75))
                                Text(sourceTitle)
                                    .font(.system(size: 13.5, weight: .medium))
                                    .foregroundStyle(Color.white.opacity(0.82))
                                Text(i18n.string("rec.cameraPreview"))
                                    .font(.system(size: 12.5))
                                    .foregroundStyle(Color.white.opacity(0.50))
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                    }
                    .aspectRatio(16.0 / 9.0, contentMode: .fit)
                    .frame(maxWidth: 720)
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                // Right 360px Settings Card (`.recPanel`) — aligned with Windows, Linux, and v2.5.0 RecStage
                ScrollView(.vertical, showsIndicators: false) {
                    VStack(spacing: 0) {
                        recPickerRow(
                            icon: "monitor-smartphone",
                            fallback: "display",
                            title: i18n.string("rec.source"),
                            value: sourceTitle,
                            palette: p
                        ) {
                            SourceSelectorWindowController.shared.show(capture: capture, i18n: i18n) { _ in }
                        }
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: capture.captureSystemAudio ? "volume-2" : "volume-x",
                            fallback: "speaker.slash",
                            title: i18n.string("rec.systemAudio"),
                            isOn: $capture.captureSystemAudio,
                            palette: p
                        )
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: capture.captureMicrophone ? "mic" : "mic-off",
                            fallback: "mic.slash",
                            title: i18n.string("rec.microphone"),
                            isOn: $capture.captureMicrophone,
                            palette: p
                        )
                        if capture.captureMicrophone {
                            VStack(alignment: .leading, spacing: 6) {
                                if !webcam.microphones.isEmpty {
                                    Picker("", selection: $webcam.selectedMicrophoneId) {
                                        ForEach(webcam.microphones) { mic in
                                            Text(mic.name).tag(Optional(mic.id))
                                        }
                                    }
                                    .labelsHidden()
                                    .pickerStyle(.menu)
                                }
                                HStack(spacing: 4) {
                                    Text(i18n.string("hud.inputLevel"))
                                        .font(.system(size: 11))
                                        .foregroundStyle(p.muted)
                                    Spacer()
                                    HStack(spacing: 3) {
                                        ForEach(0..<12, id: \.self) { idx in
                                            let threshold = Float(idx + 1) / 12.0
                                            let lit = webcam.micInputLevel >= threshold * 0.85
                                            RoundedRectangle(cornerRadius: 2)
                                                .fill(lit ? (idx >= 10 ? p.warn : p.brand) : p.fg.opacity(0.10))
                                                .frame(width: 10, height: 6)
                                        }
                                    }
                                }
                            }
                            .padding(.horizontal, 16)
                            .padding(.bottom, 10)
                        }
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: capture.captureWebcam ? "camera" : "camera-off",
                            fallback: "video.slash",
                            title: i18n.string("rec.camera"),
                            isOn: $capture.captureWebcam,
                            palette: p
                        )
                        if capture.captureWebcam && !webcam.cameras.isEmpty {
                            Picker("", selection: $webcam.selectedCameraId) {
                                ForEach(webcam.cameras) { cam in
                                    Text(cam.name).tag(Optional(cam.id))
                                }
                            }
                            .labelsHidden()
                            .pickerStyle(.menu)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 10)
                        }
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "mouse-pointer-2",
                            fallback: "cursorarrow",
                            title: i18n.string("rec.cursor"),
                            isOn: $capture.captureEditableCursor,
                            palette: p
                        )
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "zoom-in",
                            fallback: "plus.magnifyingglass",
                            title: i18n.string("rec.autoZoom"),
                            isOn: $recAutoZoom,
                            palette: p
                        )
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "layout-grid",
                            fallback: "square.grid.2x2",
                            title: i18n.string("rec.hideDesktop"),
                            isOn: $recHideDesktopIcons,
                            palette: p
                        )
                        Divider().overlay(p.borderSoft)

                        recPickerRow(
                            icon: "clock",
                            fallback: "timer",
                            title: i18n.currentLocale.hasPrefix("fr") ? "Compte à rebours" : "Countdown",
                            value: recCountdownSec > 0 ? "\(recCountdownSec)s" : i18n.string("rec.off"),
                            palette: p
                        ) {
                            recCountdownSec = recCountdownSec == 0 ? 3 : 0
                            services.settings.recCountdownSec = UInt8(recCountdownSec)
                            services.saveSettings()
                        }
                        Divider().overlay(p.borderSoft)

                        recPickerRow(
                            icon: "folder-open",
                            fallback: "folder",
                            title: i18n.string("rec.folder"),
                            value: services.recordingsDirectory.lastPathComponent,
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
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "plus",
                            fallback: "plus.circle",
                            title: i18n.currentLocale.hasPrefix("fr") ? "Ajouter au projet actuel" : "Add to current project",
                            isOn: $recAppendToCurrentProject,
                            palette: p
                        )
                    }
                }
                .frame(width: 360)
                .frame(maxHeight: 700)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).stroke(p.border, lineWidth: 1))
                .onAppear {
                    recCountdownSec = Int(services.settings.recCountdownSec)
                    recAppendToCurrentProject = !controller.document.timeline.clips.isEmpty
                    webcam.refreshDevices()
                    if capture.captureMicrophone { webcam.startMicLevelMetering() }
                    if capture.captureWebcam { webcam.startPreview() }
                }
                .onDisappear {
                    webcam.stopMicLevelMetering()
                    if !capture.isRecording { webcam.stopPreview() }
                }
                .onChange(of: capture.captureMicrophone) { enabled in
                    if enabled {
                        webcam.refreshDevices()
                        webcam.startMicLevelMetering()
                    } else {
                        webcam.stopMicLevelMetering()
                    }
                }
                .onChange(of: capture.captureWebcam) { enabled in
                    if enabled {
                        webcam.refreshDevices()
                        webcam.startPreview()
                    } else {
                        webcam.stopPreview()
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            // Let longer translations determine the recording button width.
            VStack(spacing: 10) {
                HStack(spacing: 12) {
                    Button {
                        controller.mode = .edit
                    } label: {
                        Text(i18n.string("rec.cancel"))
                            .font(.system(size: 13.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 20)
                            .frame(height: 44)
                            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)

                    Button {
                        onHandoffToHudRecord?(recAppendToCurrentProject)
                    } label: {
                        HStack(spacing: 9) {
                            Circle()
                                .fill(Color.white)
                                .frame(width: 9, height: 9)
                            Text(i18n.string("rec.start"))
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(p.accentOn)
                        }
                        .fixedSize(horizontal: true, vertical: true)
                        .padding(.horizontal, 18)
                        .frame(minWidth: 176, minHeight: 52)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 13))
                    }
                    .buttonStyle(.plain)
                }

                Text(i18n.string("rec.hint"))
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
            .help(value)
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
                Text(i18n.string(isOn.wrappedValue ? "rec.on" : "rec.off"))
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
            .accessibilityLabel(title)
            .accessibilityValue(i18n.string(isOn.wrappedValue ? "rec.on" : "rec.off"))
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
