import AppKit
import AVFoundation
import Combine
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
    case newProject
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
    case recordVoice
    case copy
    case paste
    case playPause
    case duplicate
    case changeLayout
    case importAudio
    case deleteSelection
}

/// Pure, layout-independent keyboard router for Escape dismissal and single-key timeline hotkeys.
public enum EditorKeyboardRouter {
    @MainActor
    public static func isAppKitPopoverWindow(_ window: NSWindow) -> Bool {
        if window is FloatingHUDPopoverPanel {
            return false
        }
        return window.className.localizedCaseInsensitiveContains("popover")
    }

    @MainActor
    public static func hasVisibleAppKitPopover(
        for eventWindow: NSWindow?,
        allWindows: [NSWindow]? = nil
    ) -> Bool {
        if let eventWindow, isAppKitPopoverWindow(eventWindow) {
            return true
        }
        if let children = eventWindow?.childWindows,
           children.contains(where: { $0.isVisible && isAppKitPopoverWindow($0) }) {
            return true
        }
        let windows = allWindows ?? (NSApp?.windows ?? [])
        return windows.contains { $0.isVisible && isAppKitPopoverWindow($0) }
    }

    public static func routeEscape(
        isCapturingShortcut: Bool,
        hasVisiblePopover: Bool = false,
        activeModal: EditorModalKind,
        openMenu: TopBarMenuKind,
        hasSelection: Bool
    ) -> EditorEscapeAction {
        if isCapturingShortcut || hasVisiblePopover { return .passThrough }
        if activeModal != .none { return .closeModal }
        if openMenu != .none { return .closeMenu }
        if hasSelection { return .clearSelection }
        return .passThrough
    }

    public static func routeSingleKeyHotkey(
        character: String?,
        keyCode: UInt16,
        modifiers: NSEvent.ModifierFlags = [],
        shortcuts: ShortcutMapDTO = ShortcutMapDTO(),
        isTextResponderFocused: Bool,
        mode: EditorMode,
        activeModal: EditorModalKind,
        openMenu: TopBarMenuKind
    ) -> EditorTimelineHotkey? {
        guard mode == .edit,
              activeModal == .none,
              openMenu == .none,
              !isTextResponderFocused else {
            return nil
        }
        if keyCode == 51 || keyCode == 117, modifiers.isDisjoint(with: [.command, .control, .option]) {
            return .deleteSelection
        }
        switch ShortcutsModalView.action(
            keyCode: keyCode, character: character, modifiers: modifiers, in: shortcuts
        ) {
        case .addZoom: return .addZoom
        case .addSpeed: return .addSpeed
        case .addTrim: return .addTrim
        case .addAnnotation: return .addAnnotation
        case .recordVoiceover: return .recordVoice
        case .copy: return .copy
        case .paste: return .paste
        case .playPause: return .playPause
        case .duplicate: return .duplicate
        case .splitClip: return .changeLayout
        case .addAudio: return .importAudio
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
        min(max(180, requested), max(180, shellHeight - 240))
    }
}

/// Pure responsive geometry solver for `EditorShellView`, guaranteeing minimum Preview
/// viewport bounds (`>= 360×200pt`), preserved `12pt` bottom breathing margin between
/// Inspector/Rail and Timeline, and non-clipping modals across `960×600`..`1920×1080`.
public struct EditorResponsiveLayout: Equatable, Sendable {
    // At 720p the menu bar and a visible Dock leave about 630 points for Studio.
    public static let minWindowSize = CGSize(width: 960, height: 600)
    public static let minPreviewWidth: CGFloat = 360
    public static let minPreviewHeight: CGFloat = 200
    public static let inspectorTopMargin: CGFloat = 19
    public static let inspectorBottomMargin: CGFloat = 12
    public static let topBarTotalHeight: CGFloat = 59
    public static let timelineDividerHeight: CGFloat = 1
    public static let minStageHeight: CGFloat = 308
    public static let openRailReserve: CGFloat = 88
    public static let closedRailReserve: CGFloat = 82

    public struct SplitMetrics: Equatable, Sendable {
        public let chatWidth: CGFloat
        public let inspectorWidth: CGFloat
        public let timelineHeight: CGFloat
        public let stageHeight: CGFloat
        public let previewWidth: CGFloat
        public let previewHeight: CGFloat
        public let inspectorMaxHeight: CGFloat
    }

    public struct ModalBounds: Equatable, Sendable {
        public let width: CGFloat
        public let height: CGFloat?
        public let maxHeight: CGFloat?
    }

    public static func computeSplit(
        shellSize: CGSize,
        requestedInspectorWidth: CGFloat,
        requestedTimelineHeight: CGFloat,
        chatOpen: Bool,
        inspectorOpen: Bool,
        isTranscript: Bool
    ) -> SplitMetrics {
        let w = max(640, shellSize.width)
        let h = max(480, shellSize.height)

        let bodyHeight = max(360, h - topBarTotalHeight - timelineDividerHeight)
        let maxTimeline = max(180, bodyHeight - minStageHeight)
        let timelineH = min(max(180, requestedTimelineHeight), maxTimeline)
        let stageH = max(minStageHeight, bodyHeight - timelineH)
        let previewH = max(minPreviewHeight, stageH - 29)
        let inspectorMaxH = max(160, stageH - inspectorTopMargin - inspectorBottomMargin)

        let railReserve = inspectorOpen ? openRailReserve : closedRailReserve
        let chatW: CGFloat
        let inspectorW: CGFloat
        let previewW: CGFloat

        if !chatOpen {
            chatW = 0
            if !inspectorOpen {
                inspectorW = 0
                previewW = max(minPreviewWidth, w - railReserve)
            } else {
                let baseMin: CGFloat = isTranscript ? 374 : 310
                let maxInsp = max(240, w - railReserve - minPreviewWidth)
                let effMin = min(baseMin, maxInsp)
                inspectorW = min(max(effMin, requestedInspectorWidth), maxInsp)
                previewW = max(minPreviewWidth, w - railReserve - inspectorW)
            }
        } else {
            let dividerW: CGFloat = 1
            if !inspectorOpen {
                let maxChat = max(240, w - railReserve - dividerW - minPreviewWidth)
                chatW = min(392, maxChat)
                inspectorW = 0
                previewW = max(minPreviewWidth, w - chatW - dividerW - railReserve)
            } else {
                let sideBudget = max(480, w - railReserve - dividerW - minPreviewWidth)
                let baseMin: CGFloat = isTranscript ? 374 : 310
                if sideBudget >= 392 + baseMin {
                    chatW = 392
                    let maxInsp = sideBudget - chatW
                    inspectorW = min(max(baseMin, requestedInspectorWidth), maxInsp)
                } else {
                    let chatShare: CGFloat = isTranscript ? 0.45 : 0.48
                    chatW = min(392, max(240, floor(sideBudget * chatShare)))
                    let maxInsp = max(240, sideBudget - chatW)
                    let effMin = min(baseMin, maxInsp)
                    inspectorW = min(max(effMin, requestedInspectorWidth), maxInsp)
                }
                previewW = max(minPreviewWidth, w - chatW - dividerW - railReserve - inspectorW)
            }
        }

        return SplitMetrics(
            chatWidth: chatW,
            inspectorWidth: inspectorW,
            timelineHeight: timelineH,
            stageHeight: stageH,
            previewWidth: previewW,
            previewHeight: previewH,
            inspectorMaxHeight: inspectorMaxH
        )
    }

    public static func modalBounds(
        idealWidth: CGFloat,
        idealHeight: CGFloat?,
        hostSize: CGSize?
    ) -> ModalBounds {
        guard let hostSize, hostSize.width > 1, hostSize.height > 1 else {
            return ModalBounds(width: idealWidth, height: idealHeight, maxHeight: idealHeight)
        }
        let maxW = max(360, hostSize.width - 48)
        let maxH = max(360, hostSize.height - 48)
        let clampedW = min(idealWidth, maxW)
        let clampedH = idealHeight.map { min($0, maxH) }
        return ModalBounds(width: clampedW, height: clampedH, maxHeight: maxH)
    }

    public static func mediaDrawerWidth(shellWidth: CGFloat) -> CGFloat {
        min(344, max(276, floor(shellWidth * 0.33)))
    }

    public static func mediaTimelineHeight(shellHeight: CGFloat) -> CGFloat {
        min(188, max(150, floor(shellHeight * 0.24)))
    }

    public static func recordCardWidth(shellWidth: CGFloat) -> CGFloat {
        min(360, max(308, floor(shellWidth * 0.35)))
    }

    public static func recordCardMaxHeight(shellHeight: CGFloat) -> CGFloat {
        min(700, max(280, shellHeight - 190))
    }
}

/// Shrink-wraps a modal card to its natural intrinsic height when shorter than `maxHeight`,
/// while capping cleanly to `maxHeight` on compact windows so internal `ViewThatFits` / `ScrollView`
/// containers scroll without SwiftUI `.frame(maxHeight:)` stretching blank bands on tall windows.
public struct CappedModalHeightLayout: Layout {
    public let maxHeight: CGFloat?

    public init(maxHeight: CGFloat?) {
        self.maxHeight = maxHeight
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        guard let first = subviews.first else { return .zero }
        let cappedHeight: CGFloat? = {
            switch (proposal.height, maxHeight) {
            case let (p?, m?): return min(p, m)
            case let (p?, nil): return p
            case let (nil, m?): return m
            case (nil, nil): return nil
            }
        }()
        let childSize = first.sizeThatFits(
            ProposedViewSize(width: proposal.width, height: cappedHeight)
        )
        let finalHeight = cappedHeight.map { min(childSize.height, $0) } ?? childSize.height
        return CGSize(width: childSize.width, height: finalHeight)
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        guard let first = subviews.first else { return }
        first.place(
            at: bounds.origin,
            anchor: .topLeading,
            proposal: ProposedViewSize(width: bounds.width, height: bounds.height)
        )
    }
}

/// Lightweight signal allowing `EditorShellView` to notify its enclosing `EditorToolTipContainerView`
/// when structural UI state (mode, facet, modal, menu, locale) changes without a window resize.
@MainActor
public final class EditorToolTipRefreshSignal {
    public var onNeedsSync: (@MainActor (Int) -> Void)?
    public private(set) var activeLayer: Int = 0

    public init() {}

    public func requestSync(activeLayer: Int? = nil) {
        if let activeLayer {
            self.activeLayer = activeLayer
        }
        onNeedsSync?(self.activeLayer)
    }
}

private struct EditorResizePointerModifier: ViewModifier {
    let horizontal: Bool

    func body(content: Content) -> some View {
        #if compiler(>=6.0)
        if #available(macOS 15, *) {
            content.pointerStyle(horizontal ? .columnResize : .rowResize)
        } else {
            content
        }
        #else
        content
        #endif
    }
}

private struct EditorResizeHandle: View {
    let horizontal: Bool
    let size: CGFloat
    let tint: Color
    let resize: (CGFloat) -> Void
    @State private var initial: CGFloat?
    @State private var hover = false
    @State private var pushedCursor = false

    private var usesNativePointerStyle: Bool {
        #if compiler(>=6.0)
        if #available(macOS 15, *) {
            return true
        }
        #endif
        return false
    }

    private var resizeCursor: NSCursor {
        #if compiler(>=6.0)
        if #available(macOS 15, *) {
            return horizontal ? .columnResize : .rowResize
        }
        #endif
        return horizontal ? .resizeLeftRight : .resizeUpDown
    }

    private func setCursorPushed(_ pushed: Bool) {
        if pushed && !pushedCursor {
            resizeCursor.push()
            pushedCursor = true
        } else if !pushed && pushedCursor {
            NSCursor.pop()
            pushedCursor = false
        }
    }

    var body: some View {
        Capsule()
            .fill(tint.opacity(hover || initial != nil ? 0.9 : 0.34))
            .frame(width: horizontal ? 3 : 38, height: horizontal ? 38 : 3)
            .frame(width: horizontal ? 10 : nil, height: horizontal ? nil : 10)
            .frame(maxWidth: horizontal ? nil : .infinity, maxHeight: horizontal ? .infinity : nil)
            .contentShape(Rectangle())
            .modifier(EditorResizePointerModifier(horizontal: horizontal))
            .onHover { inside in
                hover = inside
                if !usesNativePointerStyle {
                    setCursorPushed(hover || initial != nil)
                }
            }
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { drag in
                    let origin = initial ?? size
                    if initial == nil {
                        initial = origin
                        setCursorPushed(true)
                    }
                    resize(origin - (horizontal ? drag.translation.width : drag.translation.height))
                }
                .onEnded { _ in
                    initial = nil
                    setCursorPushed(usesNativePointerStyle ? false : hover)
                }
            )
            .onDisappear {
                initial = nil
                hover = false
                setCursorPushed(false)
            }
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
    @State private var activeModal: EditorModalKind
    @State private var aiSettingsInitialTab: SettingsTab
    private let initialExportFormat: NativeExportFormat
    private let initialEditClipRatio: String?
    private let initialEditClipRotation: Int?
    @State private var openMenu: TopBarMenuKind
    @State private var wordmarkHighlightIndex: Int = -1
    @State private var wordmarkActivateNonce: Int = 0
    @State private var keyMonitor: Any?
    @State private var pressMonitor: Any?
    @State private var inspectorScrollBottom: Bool
    @State private var showCaptionsSubpane: Bool
    @State private var recAppendToCurrentProject: Bool = false
    @State private var recCountdownSec: Int = 0
    @State private var showRecSourcePicker: Bool = false
    @State private var selectedMediaAssetId: String? = nil
    @State private var mediaVocabDraft: String = ""
    @State private var mediaRegenLanguage: String = "auto"
    @State private var mediaTranscribingAssetId: String? = nil
    @State private var mediaTranscribeError: String? = nil
    @State private var assetPendingDelete: AxcutAssetModel? = nil
    @State private var mediaThumbnails: [String: NSImage] = [:]
    @FocusState private var mediaVocabFocused: Bool
    @State private var shellSize = CGSize(width: 1438, height: 898)
    @State private var transcriptWidth: CGFloat = 434
    @State private var regularWidth: CGFloat?
    @State private var timelineHeight: CGFloat = 392

    private var splitMetrics: EditorResponsiveLayout.SplitMetrics {
        let transcript = controller.selectedFacet == .transcript
        let requestedW = transcript ? transcriptWidth : (regularWidth ?? services.palette.inspectorW)
        return EditorResponsiveLayout.computeSplit(
            shellSize: shellSize,
            requestedInspectorWidth: requestedW,
            requestedTimelineHeight: timelineHeight,
            chatOpen: controller.mode == .edit && controller.chatOpen,
            inspectorOpen: controller.mode == .edit && controller.inspectorOpen,
            isTranscript: transcript
        )
    }

    private var inspectorWidth: CGFloat {
        splitMetrics.inspectorWidth
    }

    private var fittedTimelineHeight: CGFloat {
        splitMetrics.timelineHeight
    }

    public var onHandoffToHudRecord: ((Bool) -> Void)?
    public var toolTipRefreshSignal: EditorToolTipRefreshSignal?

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
        initialSettingsTab: SettingsTab = .acpHarness,
        initialExportFormat: NativeExportFormat = .mp4,
        initialEditClipRatio: String? = nil,
        initialEditClipRotation: Int? = nil,
        toolTipRefreshSignal: EditorToolTipRefreshSignal? = nil,
        onHandoffToHudRecord: ((Bool) -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.capture = capture
        self.webcam = webcam
        self._activeModal = State(initialValue: initialModal)
        self._aiSettingsInitialTab = State(initialValue: initialSettingsTab)
        self.initialExportFormat = initialExportFormat
        self.initialEditClipRatio = initialEditClipRatio
        self.initialEditClipRotation = initialEditClipRotation
        self._openMenu = State(initialValue: initialMenu)
        self._inspectorScrollBottom = State(initialValue: initialInspectorScrollBottom)
        self._showCaptionsSubpane = State(initialValue: initialCaptionsOpen)
        self.toolTipRefreshSignal = toolTipRefreshSignal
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
                        aiSettingsInitialTab = .acpHarness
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
                            services: services,
                            panelWidth: splitMetrics.chatWidth,
                            onOpenAcpSettings: {
                                aiSettingsInitialTab = .acpHarness
                                activeModal = .aiSettings
                            },
                            onOpenVoiceSettings: {
                                aiSettingsInitialTab = .voiceLipSync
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
                                maxAvailableHeight: splitMetrics.stageHeight,
                                scrollToBottom: inspectorScrollBottom,
                                showCaptionsSubpane: $showCaptionsSubpane,
                                onEditClip: { clipId in activeModal = .editClip(clipId, dragged: false) },
                                onOpenAiSettings: {
                                    aiSettingsInitialTab = .acpHarness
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
                                    .zIndex(10)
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
                        .overlay {
                            if controller.mode == .edit {
                                EditorResizeHandle(horizontal: false, size: fittedTimelineHeight, tint: p.muted) { height in
                                    timelineHeight = height
                                }
                                .zIndex(10)
                            }
                        }
                        .zIndex(10)
                    V4TimelineView(
                        controller: controller,
                        i18n: i18n,
                        services: services,
                        isOverlayActive: activeModal != .none || openMenu != .none,
                        onEditClip: { clipId in activeModal = .editClip(clipId, dragged: false) }
                    )
                        .frame(height: controller.mode == .media
                            ? EditorResponsiveLayout.mediaTimelineHeight(shellHeight: shellSize.height)
                            : fittedTimelineHeight)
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
                        onNewProjectModal: { activeModal = .newProject },
                        onOpenProjectModal: { activeModal = .openProject },
                        onOpenRecordings: { activeModal = .manageRecordings },
                        onOpenShortcuts: { activeModal = .shortcuts },
                        onOpenSettings: {
                            aiSettingsInitialTab = .acpHarness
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
                    .environment(\.osToolTipLayer, 1)
                } else if openMenu == .presets {
                    HStack {
                        Spacer()
                        StylePresetsPopoverView(controller: controller, i18n: i18n, services: services) {
                            openMenu = .none
                        }
                    }
                    .padding(.trailing, 118)
                    .padding(.top, 49)
                    .environment(\.osToolTipLayer, 1)
                }
            }

            // In-window Modal Overlay (`18`..`22`)
            if activeModal != .none {
                let isTopAlignedExport = (activeModal == .export)
                let topPad: CGFloat = isTopAlignedExport ? (shellSize.height < 740 ? 16 : 32) : 16
                ZStack(alignment: isTopAlignedExport ? .top : .center) {
                    Color.black.opacity(0.58)
                        .ignoresSafeArea()
                        .onTapGesture {
                            if activeModal == .export {
                                if NativeExportCoordinator.isAnyExportOrShareBusy {
                                    return
                                }
                                if NativeExportCoordinator.isAnyOverlayPresented {
                                    NotificationCenter.default.post(
                                        name: .openScreenDismissExportOverlay,
                                        object: nil
                                    )
                                    return
                                }
                            }
                            activeModal = .none
                        }

                    modalSheetContent
                        .environment(\.osToolTipLayer, 2)
                        .clipShape(RoundedRectangle(cornerRadius: 16))
                        .overlay(
                            RoundedRectangle(cornerRadius: 16)
                                .stroke(p.border, lineWidth: 1)
                        )
                        .shadow(color: .black.opacity(0.55), radius: 34, y: 14)
                        .padding(.top, topPad)
                        .padding(.bottom, 16)
                }
            }
        }
        // Measure the window proposal even when the initial timeline and stage
        // would make the stack taller. Otherwise the split keeps its own oversized height.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .background(GeometryReader { proxy in
            Color.clear.onAppear { shellSize = proxy.size }
                .onChange(of: proxy.size) { shellSize = $0 }
        })
        .onChange(of: openMenu) { newMenu in
            if newMenu != .wordmark {
                wordmarkHighlightIndex = -1
            }
            toolTipRefreshSignal?.requestSync(activeLayer: activeModal != .none ? 2 : (newMenu != .none ? 1 : 0))
        }
        .onChange(of: activeModal) { newModal in
            toolTipRefreshSignal?.requestSync(activeLayer: newModal != .none ? 2 : (openMenu != .none ? 1 : 0))
            if newModal == .none && controller.narration.resumeReviewAfterSettings {
                controller.narration.resumeReviewAfterSettings = false
                DispatchQueue.main.async {
                    controller.narration.generate()
                }
            }
        }
        .onChange(of: controller.mode) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.selectedFacet) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.inspectorOpen) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.chatOpen) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.selection) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.playing) { isPlaying in
            if !isPlaying {
                toolTipRefreshSignal?.requestSync()
            }
        }
        .onChange(of: controller.isScrubbing) { isScrubbing in
            if !isScrubbing {
                toolTipRefreshSignal?.requestSync()
            }
        }
        .onChange(of: i18n.currentLocale) { _ in
            toolTipRefreshSignal?.requestSync()
        }
        .onChange(of: controller.document.project.id) { projectId in
            toolTipRefreshSignal?.requestSync()
            services.openAcpProject(id: projectId)
        }
        .onAppear {
            services.openAcpProject(id: controller.document.project.id)
            installKeyboardMonitor()
            let layer = activeModal != .none ? 2 : (openMenu != .none ? 1 : 0)
            toolTipRefreshSignal?.requestSync(activeLayer: layer)
        }
        .onDisappear {
            removeKeyboardMonitor()
        }
        .ignoresSafeArea(.all)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
        .alert(i18n.pick(en: "Cannot add video", fr: "Ajout impossible", fa: "افزودن ویدیو ممکن نشد"), isPresented: Binding(
            get: { controller.mediaError != nil },
            set: { if !$0 { controller.mediaError = nil } }
        )) {
            Button("OK") { controller.mediaError = nil }
        } message: {
            Text(controller.mediaError ?? "")
        }
        .alert(
            i18n.pick(en: "Delete from project?", fr: "Supprimer du projet ?", fa: "از پروژه حذف شود؟"),
            isPresented: Binding(
                get: { assetPendingDelete != nil },
                set: { if !$0 { assetPendingDelete = nil } }
            ),
            presenting: assetPendingDelete
        ) { target in
            Button(i18n.string("settings.cancel"), role: .cancel) {
                assetPendingDelete = nil
            }
            Button(i18n.string("presets.delete"), role: .destructive) {
                if selectedMediaAssetId == target.id {
                    selectedMediaAssetId = nil
                }
                controller.deleteAssetFromProject(assetId: target.id)
                assetPendingDelete = nil
            }
        } message: { target in
            Text(i18n.pick(
                en: "Remove \"\(target.label)\" from this project and timeline? The original file on disk will not be deleted.",
                fr: "Retirer « \(target.label) » du projet et de la timeline ? Le fichier d’origine sur le disque est conservé.",
                fa: "«\(target.label)» از این پروژه و خط زمان حذف شود؟ فایل اصلی روی دیسک پاک نمی‌شود."
            ))
        }
    }

    private func installKeyboardMonitor() {
        guard keyMonitor == nil else { return }
        pressMonitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
            if controller.levelStretch != nil, !controller.pointerOnLevels {
                controller.levelStretch = nil
            }
            return event
        }
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            // Never swallow keys intended for NSPanels (Open/Save dialogs, HUD) or SwiftUI sheets.
            if event.window?.sheetParent != nil || event.window is NSPanel {
                return event
            }
            // Every other key waits, so the take always fits the text it started in.
            if controller.narration.taking {
                let quits = event.modifierFlags.contains(.command) && event.charactersIgnoringModifiers == "q"
                if quits { return event }
                if event.keyCode == 53 {
                    controller.narration.cancelTake()
                } else if !event.isARepeat, controller.narration.recording,
                          [36, 49, 76].contains(event.keyCode) || ShortcutsModalView.action(
                              keyCode: event.keyCode, character: event.charactersIgnoringModifiers,
                              modifiers: event.modifierFlags, in: services.shortcuts
                          ) == .recordVoiceover {
                    controller.narration.finishTake()
                }
                return nil
            }
            if event.keyCode == 53 {
                let hasPopover = EditorKeyboardRouter.hasVisibleAppKitPopover(for: event.window)
                if !services.isCapturingShortcut && !hasPopover && activeModal == .none && openMenu == .none {
                    if controller.isLevelDragging {
                        controller.levelCancelNonce &+= 1
                        controller.levelStretch = nil
                        return nil
                    }
                    if controller.levelStretch != nil {
                        controller.levelStretch = nil
                        return nil
                    }
                }
                let action = EditorKeyboardRouter.routeEscape(
                    isCapturingShortcut: services.isCapturingShortcut,
                    hasVisiblePopover: hasPopover,
                    activeModal: activeModal,
                    openMenu: openMenu,
                    hasSelection: controller.selection != nil
                )
                switch action {
                case .passThrough:
                    return event
                case .closeModal:
                    if activeModal == .export {
                        if NativeExportCoordinator.isAnyExportOrShareBusy {
                            return nil
                        }
                        if NativeExportCoordinator.isAnyOverlayPresented {
                            NotificationCenter.default.post(
                                name: .openScreenDismissExportOverlay,
                                object: nil
                            )
                            return nil
                        }
                    }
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
                let menuCount = WordmarkAppMenuView.visibleItemCount(
                    isManagedChannel: NativeUpdateController.isManagedChannel,
                    isRecording: capture.isRecording || capture.isSaving
                )
                switch event.keyCode {
                case 125: // Down arrow
                    if menuCount > 0 {
                        wordmarkHighlightIndex = (wordmarkHighlightIndex + 1 + menuCount) % menuCount
                    }
                    return nil
                case 126: // Up arrow
                    if menuCount > 0 {
                        if wordmarkHighlightIndex <= 0 {
                            wordmarkHighlightIndex = menuCount - 1
                        } else {
                            wordmarkHighlightIndex -= 1
                        }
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

            // Cmd+, opens Settings from anywhere in the Editor when no modal is open;
            // consume it while any modal or active export/share is open so the native App Menu
            // cannot tear down an active export sheet.
            if event.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command,
               event.charactersIgnoringModifiers == ",",
               !services.isCapturingShortcut {
                if activeModal == .none && !NativeExportCoordinator.isAnyExportOrShareBusy {
                    openMenu = .none
                    aiSettingsInitialTab = .acpHarness
                    activeModal = .aiSettings
                }
                return nil
            }

            let responder = event.window?.firstResponder ?? NSApp.keyWindow?.firstResponder
            let isTextFocused = (responder is NSText) || (responder is NSTextView) || (responder is NSTextField)
            if let hotkey = EditorKeyboardRouter.routeSingleKeyHotkey(
                character: event.charactersIgnoringModifiers,
                keyCode: event.keyCode,
                modifiers: event.modifierFlags,
                shortcuts: services.shortcuts,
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
                case .recordVoice:
                    if !event.isARepeat {
                        controller.selection = nil
                        controller.selectedFacet = .transcript
                        controller.inspectorOpen = true
                        controller.narration.editor?.clearInsertMode()
                        controller.narration.toggleTake()
                    }
                    return nil
                case .copy:
                    if controller.copySelection() { return nil }
                case .paste:
                    if controller.pasteRegion() { return nil }
                case .playPause:
                    if !event.isARepeat { controller.togglePlay() }
                    return nil
                case .duplicate:
                    if controller.duplicateSelection() { return nil }
                case .changeLayout, .importAudio:
                    if !event.isARepeat { controller.timelineToolRequest.send(hotkey) }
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
        if let pressMonitor {
            NSEvent.removeMonitor(pressMonitor)
            self.pressMonitor = nil
        }
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }

    @ViewBuilder
    private var modalSheetContent: some View {
        switch activeModal {
        case .export:
            ExportSheetView(
                controller: controller,
                i18n: i18n,
                services: services,
                initialFormat: initialExportFormat,
                hostSize: shellSize,
                onClose: { activeModal = .none }
            )
        case .aiSettings:
            SettingsView(
                i18n: i18n,
                services: services,
                initialTab: aiSettingsInitialTab,
                controller: controller,
                hostSize: shellSize,
                onClose: { activeModal = .none }
            )
        case .shortcuts:
            ShortcutsModalView(i18n: i18n, services: services, hostSize: shellSize, onClose: { activeModal = .none })
        case .manageRecordings:
            ManageRecordingsModalView(controller: controller, i18n: i18n, services: services, hostSize: shellSize, onClose: { activeModal = .none })
        case .openProject:
            OpenProjectModalView(controller: controller, i18n: i18n, services: services, hostSize: shellSize, onClose: { activeModal = .none })
        case .newProject:
            NewProjectModalView(
                controller: controller,
                i18n: i18n,
                services: services,
                hostSize: shellSize,
                onImportMedia: openVideoPanel,
                onStartRecording: { controller.mode = .rec },
                onClose: { activeModal = .none }
            )
        case let .editClip(clipId, dragged):
            EditClipModalView(
                controller: controller,
                i18n: i18n,
                services: services,
                clipId: clipId,
                initialDraggedDemo: dragged,
                initialRatio: initialEditClipRatio,
                initialRotation: initialEditClipRotation,
                hostSize: shellSize,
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

    private static let mediaTranscriptionLanguages: [(code: String, label: String)] = [
        ("auto", "Auto"),
        ("en", "English"),
        ("fr", "Français"),
        ("es", "Español"),
        ("de", "Deutsch"),
        ("it", "Italiano"),
        ("pt", "Português"),
        ("nl", "Nederlands"),
        ("pl", "Polski"),
        ("ru", "Русский"),
        ("ja", "日本語"),
        ("ko", "한국어"),
        ("zh", "中文"),
        ("ar", "العربية"),
        ("tr", "Türkçe"),
        ("vi", "Tiếng Việt"),
        ("cs", "Čeština"),
        ("fa", "فارسی"),
    ]

    private func mediaCard(_ asset: AxcutAssetModel, selected: Bool) -> some View {
        let p = services.palette
        let hasTranscript = controller.transcript(forAssetId: asset.id).map { !$0.words.isEmpty || !$0.segments.isEmpty } ?? false
        return VStack(alignment: .leading, spacing: 8) {
            ZStack {
                if let thumb = mediaThumbnails[asset.id] {
                    Image(nsImage: thumb)
                        .resizable()
                        .scaledToFill()
                } else {
                    LinearGradient(
                        colors: [Color(hex: "#fb7185"), Color(hex: "#f97316")],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                    LucideIconView("film", size: 22, strokeWidth: 2.0, fallback: "film")
                        .foregroundStyle(.white)
                }
            }
            .frame(height: 100)
            .clipShape(RoundedRectangle(cornerRadius: 9))

            VStack(alignment: .leading, spacing: 3) {
                Text(asset.label)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .lineLimit(1)
                HStack {
                    Text(formatMediaDuration(asset.durationSec ?? 0))
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(p.muted)
                    Spacer()
                    if let size = asset.sizeBytes {
                        Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: size), countStyle: .file))
                            .font(.system(size: 11))
                            .foregroundStyle(p.muted)
                    }
                    Circle()
                        .fill(hasTranscript ? p.brand : p.muted.opacity(0.4))
                        .frame(width: 6, height: 6)
                }
            }
            .padding(.horizontal, 4)
            .padding(.bottom, 4)
        }
        .padding(6)
        .background(selected ? p.accentSoft : p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .stroke(selected ? p.brand : p.border, lineWidth: selected ? 2 : 1)
        )
        .onAppear { loadMediaThumbnailIfNeeded(for: asset) }
    }

    private func formatMediaDuration(_ sec: Double) -> String {
        let clamped = max(0, sec)
        let mins = Int(clamped) / 60
        let rem = clamped - Double(mins * 60)
        return String(format: "%d:%04.1f", mins, rem)
    }

    private func loadMediaThumbnailIfNeeded(for asset: AxcutAssetModel) {
        guard asset.kind == .video,
              mediaThumbnails[asset.id] == nil,
              !asset.originalPath.isEmpty,
              FileManager.default.fileExists(atPath: asset.originalPath) else { return }
        let assetId = asset.id
        let path = asset.originalPath
        Task { @MainActor in
            let cgImage: CGImage? = await Task.detached(priority: .utility) {
                let avAsset = AVURLAsset(url: URL(fileURLWithPath: path))
                let gen = AVAssetImageGenerator(asset: avAsset)
                gen.appliesPreferredTrackTransform = true
                gen.maximumSize = CGSize(width: 480, height: 270)
                return try? gen.copyCGImage(at: CMTime(seconds: 0.2, preferredTimescale: 600), actualTime: nil)
            }.value
            if let cgImage {
                mediaThumbnails[assetId] = NSImage(
                    cgImage: cgImage,
                    size: NSSize(width: cgImage.width, height: cgImage.height)
                )
            }
        }
    }

    private func regenerateTranscript(for asset: AxcutAssetModel) {
        guard mediaTranscribingAssetId == nil else { return }
        controller.updateProjectVocabulary(mediaVocabDraft)
        mediaTranscribeError = nil

        let isFr = i18n.currentLocale.hasPrefix("fr")
        let path = asset.originalPath
        guard !path.isEmpty, FileManager.default.fileExists(atPath: path) else {
            mediaTranscribeError = isFr
                ? "Le fichier source est introuvable sur le disque."
                : "Source media file was not found on disk."
            return
        }

        guard services.confirmSttModelDownloadIfNeeded(i18n: i18n) else {
            return
        }

        mediaTranscribingAssetId = asset.id

        let projectId = controller.document.project.id
        let assetId = asset.id
        let duration = asset.durationSec
        let language = mediaRegenLanguage
        let vocab = controller.document.project.vocabulary ?? ""

        guard let snapshot = try? controller.makeSnapshot() else {
            mediaTranscribingAssetId = nil
            mediaTranscribeError = i18n.pick(
                en: "Could not prepare project snapshot.",
                fr: "Impossible de préparer le projet.",
                fa: "آماده‌سازی نسخهٔ موقت پروژه ممکن نشد."
            )
            return
        }

        Task { @MainActor in
            defer { mediaTranscribingAssetId = nil }
            do {
                let rawResult = try await Task.detached(priority: .userInitiated) {
                    let doc = try OpenScreenDocument(json: snapshot)
                    var request: [String: Any] = [
                        "transcribe": path,
                        "language": language,
                        "prompt": vocab,
                    ]
                    if let duration, duration > 0 {
                        request["duration"] = duration
                    }
                    return try NarrationCursor().step(document: doc, request: request)
                }.value

                guard controller.document.project.id == projectId else { return }
                let response = try JSONDecoder().decode(SttTranscribeResponseDTO.self, from: Data(rawResult.utf8))
                let built = Self.transcriptModel(
                    from: response,
                    assetId: assetId,
                    fallbackLanguage: language == "auto" ? "en" : language
                )
                let current = try OpenScreenDocument(json: controller.makeSnapshot())
                let heard = try JSONSerialization.jsonObject(with: JSONEncoder().encode(built))
                _ = try NarrationCursor().step(document: current, request: ["applyRecognition": heard])
                let updated = try JSONDecoder().decode(AxcutDocumentModel.self, from: Data(current.toJSON().utf8))
                controller.mutate { $0 = updated }
            } catch {
                mediaTranscribeError = error.localizedDescription
            }
        }
    }

    static func transcriptModel(
        from response: SttTranscribeResponseDTO,
        assetId: String,
        fallbackLanguage: String
    ) -> AxcutTranscriptModel {
        let lang = response.detectedLanguage ?? fallbackLanguage
        var segments: [AxcutTranscriptSegmentModel] = []
        var words: [AxcutWordModel] = []
        var wordCounter = 0
        for (idx, seg) in response.segments.enumerated() {
            let rawSegId = seg.id.isEmpty ? "seg_\(idx + 1)" : seg.id
            let segId = rawSegId.hasPrefix("\(assetId)_") ? rawSegId : "\(assetId)_\(rawSegId)"
            var segWordIds: [String] = []
            for w in seg.words {
                let clean = w.text.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !clean.isEmpty else { continue }
                wordCounter += 1
                let rawWid = w.id.isEmpty ? "w_\(wordCounter)" : w.id
                let wid = rawWid.hasPrefix("\(assetId)_") ? rawWid : "\(assetId)_\(rawWid)"
                segWordIds.append(wid)
                words.append(
                    AxcutWordModel(
                        id: wid,
                        segmentId: segId,
                        startSec: w.startSec,
                        endSec: max(w.startSec + 0.02, w.endSec),
                        text: clean,
                        originalText: nil,
                        source: .asr
                    )
                )
            }
            segments.append(
                AxcutTranscriptSegmentModel(
                    id: segId,
                    kind: .speech,
                    startSec: seg.startSec,
                    endSec: max(seg.startSec + 0.02, seg.endSec),
                    text: seg.text.trimmingCharacters(in: .whitespacesAndNewlines),
                    wordIds: segWordIds
                )
            )
        }
        return AxcutTranscriptModel(assetId: assetId, language: lang, segments: segments, words: words)
    }

    private func mediaDetailDrawer(_ asset: AxcutAssetModel, palette p: ResolvedThemePalette) -> some View {
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let transcript = controller.transcript(forAssetId: asset.id)
        let isGenerating = mediaTranscribingAssetId == asset.id
        let isTranscribed = transcript.map { !$0.words.isEmpty || !$0.segments.isEmpty } ?? false
        let hasFailure = asset.transcriptionFailure != nil
        let fileExists = !asset.originalPath.isEmpty && FileManager.default.fileExists(atPath: asset.originalPath)

        return VStack(alignment: .leading, spacing: 0) {
            // Drawer Header
            HStack(spacing: 8) {
                LucideIconView("film", size: 15, strokeWidth: 2.0, fallback: "film")
                    .foregroundStyle(p.brand)
                Text(asset.label)
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .lineLimit(1)
                Spacer()
                Button {
                    selectedMediaAssetId = nil
                } label: {
                    LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.string("export.cancel"))
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            Divider().overlay(p.borderSoft)

            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 14) {
                    // Thumbnail preview
                    ZStack {
                        if let thumb = mediaThumbnails[asset.id] {
                            Image(nsImage: thumb)
                                .resizable()
                                .scaledToFill()
                        } else {
                            LinearGradient(
                                colors: [Color(hex: "#fb7185"), Color(hex: "#f97316")],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                            LucideIconView("film", size: 28, strokeWidth: 1.9, fallback: "film")
                                .foregroundStyle(.white)
                        }
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 148)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))

                    // Metadata chips (Resolution, Duration, FPS, File Size)
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                        if let v = asset.video {
                            mediaMetaTile(title: i18n.pick(en: "Resolution", fr: "Résolution", fa: "وضوح"), value: "\(v.width) × \(v.height)", palette: p)
                            mediaMetaTile(title: "FPS", value: String(format: "%.0f fps", v.fps), palette: p)
                        }
                        mediaMetaTile(title: i18n.pick(en: "Duration", fr: "Durée", fa: "مدت زمان"), value: formatMediaDuration(asset.durationSec ?? 0), palette: p)
                        if let sz = asset.sizeBytes {
                            mediaMetaTile(
                                title: i18n.pick(en: "Size", fr: "Taille", fa: "حجم"),
                                value: ByteCountFormatter.string(fromByteCount: Int64(clamping: sz), countStyle: .file),
                                palette: p
                            )
                        }
                    }

                    // Primary & Secondary Actions (Add to Timeline, Reveal in Finder, Delete from Project)
                    VStack(spacing: 8) {
                        if asset.kind == .video {
                            Button {
                                controller.appendVideoAsset(asset.id)
                            } label: {
                                HStack(spacing: 6) {
                                    LucideIconView("plus", size: 14, strokeWidth: 2.1, fallback: "plus")
                                    Text(i18n.pick(en: "Add to Timeline", fr: "Ajouter au montage", fa: "افزودن به خط زمان"))
                                }
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(p.accentOn)
                                .frame(maxWidth: .infinity, minHeight: 34)
                                .background(p.brand, in: RoundedRectangle(cornerRadius: 9))
                            }
                            .buttonStyle(.osPlain)
                        }

                        HStack(spacing: 8) {
                            Button {
                                guard fileExists else { return }
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: asset.originalPath)])
                            } label: {
                                HStack(spacing: 5) {
                                    LucideIconView("folder-open", size: 13, strokeWidth: 2.0, fallback: "folder")
                                    Text(i18n.pick(en: "Reveal in Finder", fr: "Afficher dans le Finder", fa: "نمایش در Finder"))
                                        .lineLimit(1)
                                }
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(fileExists ? p.fg : p.muted)
                                .frame(maxWidth: .infinity, minHeight: 30)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                            .disabled(!fileExists)

                            Button {
                                assetPendingDelete = asset
                            } label: {
                                HStack(spacing: 5) {
                                    LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                                    Text(i18n.pick(en: "Delete", fr: "Supprimer", fa: "حذف"))
                                        .lineLimit(1)
                                }
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(p.danger)
                                .padding(.horizontal, 10)
                                .frame(minHeight: 30)
                                .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.35), lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.pick(en: "Delete from Project", fr: "Supprimer du projet", fa: "حذف از پروژه"))
                        }
                    }

                    Divider().overlay(p.borderSoft)

                    // Transcription Status, Vocabulary ("Names & terms") & Regenerate
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 6) {
                            Text(i18n.pick(en: "Transcription", fr: "Transcription", fa: "رونویسی"))
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(p.fg2)
                            Spacer()
                            if isGenerating {
                                HStack(spacing: 5) {
                                    ProgressView().controlSize(.mini)
                                    Text(i18n.pick(en: "Generating…", fr: "Génération…", fa: "در حال تولید…"))
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(p.warn)
                                }
                            } else if isTranscribed {
                                HStack(spacing: 5) {
                                    Circle().fill(p.brand).frame(width: 6, height: 6)
                                    Text(i18n.pick(en: "Transcribed", fr: "Transcrit", fa: "رونویسی‌شده"))
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(p.brand)
                                    if let lang = transcript?.language, !lang.isEmpty {
                                        Text(lang.uppercased())
                                            .font(.system(size: 10, weight: .semibold, design: .monospaced))
                                            .foregroundStyle(p.muted)
                                            .padding(.horizontal, 5)
                                            .padding(.vertical, 1)
                                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 4))
                                    }
                                }
                            } else if hasFailure {
                                HStack(spacing: 5) {
                                    Circle().fill(p.danger).frame(width: 6, height: 6)
                                    Text(i18n.pick(en: "Failed", fr: "Échec", fa: "ناموفق"))
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(p.danger)
                                }
                            } else {
                                HStack(spacing: 5) {
                                    Circle().fill(p.muted.opacity(0.6)).frame(width: 6, height: 6)
                                    Text(i18n.pick(en: "Not transcribed", fr: "Non transcrit", fa: "رونویسی نشده"))
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(p.muted)
                                }
                            }
                        }

                        VStack(alignment: .leading, spacing: 4) {
                            Text(i18n.pick(en: "Names & terms", fr: "Noms et termes", fa: "نام‌ها و اصطلاحات"))
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(p.muted)
                            TextField(
                                i18n.pick(en: "e.g. OpenScreen, Metal, Whisper…", fr: "ex. OpenScreen, Metal, Whisper…", fa: "مثلاً OpenScreen، Metal، Whisper…"),
                                text: $mediaVocabDraft
                            )
                            .textFieldStyle(.plain)
                            .font(.system(size: 12))
                            .foregroundStyle(p.fg)
                            .padding(.horizontal, 9)
                            .padding(.vertical, 7)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            .osTextCursor()
                            .focused($mediaVocabFocused)
                            .onSubmit {
                                mediaVocabFocused = false
                                controller.updateProjectVocabulary(mediaVocabDraft)
                            }
                            .onChange(of: mediaVocabFocused) { focused in
                                if !focused {
                                    controller.updateProjectVocabulary(mediaVocabDraft)
                                }
                            }
                        }

                        VStack(alignment: .leading, spacing: 4) {
                            Text(i18n.pick(en: "Regenerate as", fr: "Régénérer en", fa: "بازتولید با زبان"))
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(p.muted)
                            HStack(spacing: 8) {
                                Picker("", selection: $mediaRegenLanguage) {
                                    ForEach(Self.mediaTranscriptionLanguages, id: \.code) { item in
                                        Text(item.label).tag(item.code)
                                    }
                                }
                                .labelsHidden()
                                .pickerStyle(.menu)
                                .frame(maxWidth: .infinity)
                                .osInteractiveCursor()

                                Button {
                                    regenerateTranscript(for: asset)
                                } label: {
                                    HStack(spacing: 5) {
                                        if isGenerating {
                                            ProgressView().controlSize(.mini)
                                        } else {
                                            LucideIconView("refresh-cw", size: 12, strokeWidth: 2.0, fallback: "arrow.clockwise")
                                        }
                                        Text(i18n.pick(en: "Regenerate", fr: "Régénérer", fa: "بازتولید"))
                                    }
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(isGenerating ? p.muted : p.fgEmphasis)
                                    .padding(.horizontal, 11)
                                    .frame(height: 30)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                                }
                                .buttonStyle(.osPlain)
                                .disabled(!fileExists || isGenerating || mediaTranscribingAssetId != nil)
                            }
                        }

                        if let err = mediaTranscribeError {
                            Text(err)
                                .font(.system(size: 11))
                                .foregroundStyle(p.danger)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }

                    Divider().overlay(p.borderSoft)

                    // Read-only Source Transcript Preview
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(i18n.pick(en: "Transcript preview", fr: "Aperçu de la transcription", fa: "پیش‌نمایش متن گفتار"))
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(p.fg2)
                            Spacer()
                            if let tr = transcript, !tr.words.isEmpty {
                                Text("\(tr.words.count) " + i18n.pick(en: "words", fr: "mots", fa: "واژه"))
                                    .font(.system(size: 10.5, design: .monospaced))
                                    .foregroundStyle(p.muted)
                            }
                        }

                        if isGenerating {
                            HStack(spacing: 8) {
                                ProgressView().controlSize(.small)
                                Text(i18n.pick(en: "Transcribing locally…", fr: "Transcription locale en cours…", fa: "در حال رونویسی محلی…"))
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.muted)
                            }
                            .frame(maxWidth: .infinity, minHeight: 80, alignment: .center)
                            .background(p.surface2.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.borderSoft, lineWidth: 1))
                        } else if let tr = transcript, !tr.segments.isEmpty {
                            ScrollView(.vertical, showsIndicators: true) {
                                LazyVStack(alignment: .leading, spacing: 8) {
                                    ForEach(tr.segments.filter { $0.kind == .speech && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) { seg in
                                        HStack(alignment: .top, spacing: 8) {
                                            Text(formatMediaDuration(seg.startSec))
                                                .font(.system(size: 10.5, design: .monospaced))
                                                .foregroundStyle(p.muted)
                                                .frame(width: 42, alignment: .leading)
                                            Text(seg.text)
                                                .font(.system(size: 12))
                                                .foregroundStyle(p.fg)
                                                .textSelection(.enabled)
                                                .osTextCursor()
                                                .frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                    }
                                }
                                .padding(10)
                            }
                            .frame(minHeight: 110, maxHeight: 200)
                            .background(p.surface2.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.borderSoft, lineWidth: 1))
                        } else if let tr = transcript, !tr.words.isEmpty {
                            ScrollView(.vertical, showsIndicators: true) {
                                Text(tr.words.map(\.text).joined(separator: " "))
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.fg)
                                    .textSelection(.enabled)
                                    .osTextCursor()
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(10)
                            }
                            .frame(minHeight: 110, maxHeight: 200)
                            .background(p.surface2.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.borderSoft, lineWidth: 1))
                        } else {
                            Text(isFr
                                ? "Aucune transcription disponible. Cliquez sur Régénérer pour transcrire cette source."
                                : "No transcript yet. Click Regenerate to transcribe this source.")
                                .font(.system(size: 11.5))
                                .foregroundStyle(p.muted)
                                .padding(12)
                                .frame(maxWidth: .infinity, minHeight: 72, alignment: .leading)
                                .background(p.surface2.opacity(0.45), in: RoundedRectangle(cornerRadius: 8))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8)
                                        .strokeBorder(p.border, style: StrokeStyle(lineWidth: 1, dash: [4]))
                                )
                        }
                    }
                }
                .padding(14)
            }
        }
        .frame(width: EditorResponsiveLayout.mediaDrawerWidth(shellWidth: shellSize.width))
        .frame(maxHeight: .infinity, alignment: .top)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(p.border, lineWidth: 1))
        .onAppear {
            mediaVocabDraft = controller.document.project.vocabulary ?? ""
            if let lang = transcript?.language, !lang.isEmpty {
                mediaRegenLanguage = lang
            } else {
                mediaRegenLanguage = services.settings.ttsAudioConfig.sttLanguage.isEmpty ? "auto" : services.settings.ttsAudioConfig.sttLanguage
            }
        }
        .onChange(of: asset.id) { newAssetId in
            mediaTranscribeError = nil
            mediaVocabDraft = controller.document.project.vocabulary ?? ""
            if let lang = controller.transcript(forAssetId: newAssetId)?.language, !lang.isEmpty {
                mediaRegenLanguage = lang
            } else {
                mediaRegenLanguage = services.settings.ttsAudioConfig.sttLanguage.isEmpty ? "auto" : services.settings.ttsAudioConfig.sttLanguage
            }
        }
    }

    private func mediaMetaTile(title: String, value: String, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.system(size: 10.5))
                .foregroundStyle(p.muted)
            Text(value)
                .font(.system(size: 12, weight: .semibold, design: .monospaced))
                .foregroundStyle(p.fg)
                .lineLimit(1)
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
    }

    private var mediaStage: some View {
        let p = services.palette
        let videoAssets = controller.document.assets.filter { $0.kind == .video }
        let media = Self.filteredMedia(videoAssets, query: mediaQuery)
        let selectedAsset = selectedMediaAssetId.flatMap { id in
            controller.document.assets.first(where: { $0.id == id })
        }

        return HStack(alignment: .top, spacing: 18) {
            VStack(spacing: 16) {
                // Toolbar: Search + Import + New Recording CTA
                HStack(spacing: 10) {
                    HStack(spacing: 8) {
                        LucideIconView("search", size: 14, strokeWidth: 2.0, fallback: "magnifyingglass")
                            .foregroundStyle(p.muted)
                        TextField(i18n.string("media.search"), text: $mediaQuery)
                            .textFieldStyle(.plain)
                            .font(.system(size: 13))
                            .foregroundStyle(p.fg)
                            .osTextCursor()
                        if !mediaQuery.isEmpty {
                            Button { mediaQuery = "" } label: {
                                Image(systemName: "xmark.circle.fill")
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.string("export.cancel"))
                        }
                    }
                    .padding(.horizontal, 14)
                    .frame(height: 38)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))

                    Button(action: openVideoPanel) {
                        HStack(spacing: 6) {
                            LucideIconView("plus", size: 14, strokeWidth: 2.0, fallback: "plus")
                            Text(i18n.string("media.import"))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                    .fixedSize(horizontal: true, vertical: false)

                    Button {
                        controller.mode = .rec
                    } label: {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(Color.white)
                                .frame(width: 7, height: 7)
                            Text(i18n.pick(en: "New recording", fr: "Nouvel enregistrement", fa: "ضبط جدید"))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .padding(.horizontal, 13)
                        .frame(height: 38)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.osPlain)
                    .fixedSize(horizontal: true, vertical: false)
                }

                if media.isEmpty {
                    VStack(spacing: 10) {
                        LucideIconView("film", size: 34, strokeWidth: 1.8, fallback: "film.stack")
                            .foregroundStyle(p.brand)
                        Text(videoAssets.isEmpty ? i18n.string("media.empty") : i18n.string("media.noMatch"))
                            .foregroundStyle(p.muted)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView(.vertical) {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 190, maximum: 290), spacing: 14, alignment: .leading)], alignment: .leading, spacing: 14) {
                            ForEach(media) { asset in
                                let isSelected = selectedMediaAssetId == asset.id
                                mediaCard(asset, selected: isSelected)
                                    .contentShape(RoundedRectangle(cornerRadius: 12))
                                    .osInteractiveCursor()
                                    .onTapGesture {
                                        selectedMediaAssetId = (selectedMediaAssetId == asset.id) ? nil : asset.id
                                    }
                                    .draggable(LibraryVideo(projectId: controller.document.project.id, assetId: asset.id))
                                    .contextMenu {
                                        if asset.kind == .video {
                                            Button(i18n.string(
                                                "editor.mediaStage.addToTimeline",
                                                fallback: i18n.pick(en: "Add to timeline", fr: "Ajouter au montage", fa: "افزودن به خط زمان")
                                            )) {
                                                controller.appendVideoAsset(asset.id)
                                            }
                                            Divider()
                                        }
                                        if !asset.originalPath.isEmpty {
                                            Button(i18n.string(
                                                "editor.contextMenu.revealInFinder",
                                                fallback: "Reveal in Finder"
                                            )) {
                                                NativeFileActions.revealInFinder(
                                                    path: asset.originalPath,
                                                    i18n: i18n,
                                                    services: services
                                                )
                                            }
                                            if let camPath = asset.cameraTrack?.sourcePath, !camPath.isEmpty {
                                                Button(i18n.string(
                                                    "editor.contextMenu.showWebcamInFolder",
                                                    fallback: "Show webcam file in folder"
                                                )) {
                                                    NativeFileActions.revealInFinder(
                                                        path: camPath,
                                                        i18n: i18n,
                                                        services: services
                                                    )
                                                }
                                            }
                                            Button(i18n.string(
                                                "editor.contextMenu.copyFilePath",
                                                fallback: "Copy file path"
                                            )) {
                                                NativeFileActions.copyFilePath(
                                                    asset.originalPath,
                                                    i18n: i18n,
                                                    services: services
                                                )
                                            }
                                            Button(i18n.string(
                                                "editor.contextMenu.saveRawCopy",
                                                fallback: "Save a copy of the original…"
                                            )) {
                                                NativeFileActions.saveRawCopyWithPanel(
                                                    sourcePath: asset.originalPath,
                                                    i18n: i18n,
                                                    services: services
                                                )
                                            }
                                            Divider()
                                        }
                                        Button(
                                            i18n.string(
                                                "editor.contextMenu.delete",
                                                fallback: i18n.pick(en: "Delete", fr: "Supprimer", fa: "حذف")
                                            ),
                                            role: .destructive
                                        ) {
                                            assetPendingDelete = asset
                                        }
                                    }
                                    .overlay(alignment: .topTrailing) {
                                        Button { controller.appendVideoAsset(asset.id) } label: {
                                            Image(systemName: "plus")
                                                .frame(width: 28, height: 28)
                                                .foregroundStyle(.white)
                                                .background(.black.opacity(0.65), in: Circle())
                                        }
                                        .buttonStyle(.osPlain)
                                        .help(osNative: i18n.pick(en: "Add to timeline", fr: "Ajouter au montage", fa: "افزودن به خط زمان"))
                                        .accessibilityLabel(i18n.pick(en: "Add to timeline", fr: "Ajouter au montage", fa: "افزودن به خط زمان"))
                                        .padding(12)
                                    }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(2)
                    }
                }
            }
            .frame(maxWidth: selectedAsset == nil ? 960 : .infinity, maxHeight: .infinity)

            if let selectedAsset {
                mediaDetailDrawer(selectedAsset, palette: p)
                    .transition(.move(edge: .trailing).combined(with: .opacity))
            }
        }
        .padding(.vertical, 20)
        .padding(.horizontal, 24)
    }

    // MARK: - Exact Record Mode (`08_mode_record.png`)

    private var recStage: some View {
        let p = services.palette
        let sourceTitle = capture.selectedSource?.title ?? i18n.string("rec.chooseSource")
        let compactHeight = shellSize.height < 740
        let compactWidth = shellSize.width < 1080
        return VStack(spacing: compactHeight ? 10 : 16) {
            HStack(alignment: .top, spacing: compactWidth ? 16 : 24) {
                // Left 16:9 Preview Card (`max-w=720`, centered vertically)
                VStack {
                    Spacer(minLength: 0)
                    ZStack {
                        RoundedRectangle(cornerRadius: 16)
                            .fill(
                                LinearGradient(
                                    colors: [Color(hex: "#181b21"), Color(hex: "#101217")],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                )
                            )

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
                    .clipShape(RoundedRectangle(cornerRadius: 16))
                    .overlay(alignment: .topLeading) {
                        // Top-left red-dot source pill (rendered above live camera preview)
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
                        .background(.ultraThinMaterial, in: Capsule())
                        .background(Color.black.opacity(0.45), in: Capsule())
                        .overlay(Capsule().stroke(Color.white.opacity(0.12), lineWidth: 1))
                        .padding(16)
                    }
                    .overlay(alignment: .bottomLeading) {
                        // Frosted mic VU overlay pill (`rec.preview_mic_vu_pill`)
                        if capture.captureMicrophone {
                            HStack(spacing: 8) {
                                LucideIconView("mic", size: 12.5, strokeWidth: 2.1, fallback: "mic.fill")
                                    .foregroundStyle(p.brand)
                                HStack(spacing: 3) {
                                    ForEach(0..<12, id: \.self) { idx in
                                        let threshold = Float(idx + 1) / 12.0
                                        let lit = webcam.micInputLevel >= threshold * 0.85
                                        RoundedRectangle(cornerRadius: 2)
                                            .fill(lit ? (idx >= 10 ? p.warn : p.brand) : Color.white.opacity(0.22))
                                            .frame(width: 6, height: 10)
                                    }
                                }
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 7)
                            .background(.ultraThinMaterial, in: Capsule())
                            .background(Color.black.opacity(0.42), in: Capsule())
                            .overlay(Capsule().stroke(Color.white.opacity(0.14), lineWidth: 1))
                            .padding(16)
                            .accessibilityLabel(i18n.string("hud.inputLevel"))
                        }
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: 16)
                            .stroke(Color.white.opacity(0.08), lineWidth: 1)
                    )
                    .shadow(color: .black.opacity(0.55), radius: 34, y: 16)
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
                                    .osInteractiveCursor()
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
                            .osInteractiveCursor()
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

                        if capture.captureEditableCursor {
                            recToggleRow(
                                icon: "zoom-in",
                                fallback: "plus.magnifyingglass",
                                title: i18n.string("rec.autoZoom"),
                                isOn: $services.autoZoomAfterRecording,
                                palette: p
                            )
                            Divider().overlay(p.borderSoft)
                        }

                        recToggleRow(
                            icon: "layout-grid",
                            fallback: "square.grid.2x2",
                            title: i18n.string("rec.hideDesktop"),
                            isOn: Binding(
                                get: { capture.hideDesktopIcons },
                                set: { enabled in
                                    capture.hideDesktopIcons = enabled
                                    services.hideDesktopIconsDuringRecording = enabled
                                }
                            ),
                            palette: p
                        )
                        Divider().overlay(p.borderSoft)

                        recPickerRow(
                            icon: "clock",
                            fallback: "timer",
                            title: i18n.pick(en: "Countdown", fr: "Compte à rebours", fa: "شمارش معکوس"),
                            value: recCountdownSec > 0 ? "\(recCountdownSec)s" : i18n.string("rec.off"),
                            palette: p
                        ) {
                            recCountdownSec = recCountdownSec == 0 ? 3 : 0
                            services.settings.recCountdownSec = UInt8(recCountdownSec)
                            services.saveSettings()
                        }
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "keyboard",
                            fallback: "keyboard",
                            title: i18n.string("editor.rec.keystrokeOverlay"),
                            isOn: Binding(
                                get: { services.settings.recordingPrefs.keystrokeOverlayEnabled },
                                set: { enabled in
                                    services.setKeystrokeOverlayEnabled(enabled)
                                }
                            ),
                            palette: p
                        )
                        .accessibilityIdentifier("rec.keystrokes_toggle")
                        Divider().overlay(p.borderSoft)

                        HStack(spacing: 8) {
                            LucideIconView("folder-open", size: 15, strokeWidth: 1.9, fallback: "folder")
                                .foregroundStyle(p.muted)
                            Text(i18n.string("rec.folder"))
                                .font(.system(size: 13, weight: .medium))
                                .foregroundStyle(p.fg2)
                            Spacer()
                            Button {
                                let panel = NSOpenPanel()
                                panel.canChooseDirectories = true
                                panel.canChooseFiles = false
                                if panel.runModal() == .OK, let dir = panel.url {
                                    services.settings.recordingsDir = dir.path
                                    services.saveSettings()
                                    services.refreshRecordings()
                                }
                            } label: {
                                HStack(spacing: 6) {
                                    Text(services.recordingsDirectory.lastPathComponent)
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
                            .buttonStyle(.osPlain)
                            .help(osNative: services.recordingsDirectory.path)

                            let hasCustomFolder = !(services.settings.recordingsDir?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
                            Button {
                                services.settings.recordingsDir = nil
                                services.saveSettings()
                                services.refreshRecordings()
                            } label: {
                                LucideIconView("rotate-ccw", size: 13, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                    .foregroundStyle(hasCustomFolder ? p.fg2 : p.muted.opacity(0.45))
                                    .frame(width: 30, height: 30)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            }
                            .buttonStyle(.osPlain)
                            .disabled(!hasCustomFolder)
                            .help(osNative: i18n.pick(en: "Reset recordings folder", fr: "Réinitialiser le dossier des enregistrements", fa: "بازنشانی پوشهٔ ضبط‌ها"))
                        }
                        .padding(.horizontal, 16)
                        .frame(height: 54)
                        Divider().overlay(p.borderSoft)

                        recToggleRow(
                            icon: "plus",
                            fallback: "plus.circle",
                            title: i18n.pick(en: "Add to current project", fr: "Ajouter au projet actuel", fa: "افزودن به پروژهٔ فعلی"),
                            isOn: $recAppendToCurrentProject,
                            palette: p
                        )
                    }
                }
                .frame(width: EditorResponsiveLayout.recordCardWidth(shellWidth: shellSize.width))
                .frame(maxHeight: EditorResponsiveLayout.recordCardMaxHeight(shellHeight: shellSize.height))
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
                    .buttonStyle(.osPlain)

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
                    .buttonStyle(.osPlain)
                }

                Text(i18n.string("rec.hint"))
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
            }
        }
        .padding(.horizontal, compactWidth ? 18 : 28)
        .padding(.vertical, compactHeight ? 12 : 24)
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
            .buttonStyle(.osPlain)
            .help(osNative: value)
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
                .lineLimit(1)
            Spacer()
            Toggle("", isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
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
            if services.settings.ttsAudioConfig.autoTranscribeImport,
               AppDocumentController.probeAudioTrackMetadata(at: url) != nil {
                _ = services.confirmSttModelDownloadIfNeeded(i18n: i18n)
            }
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
private final class EditorToolTipOwner: NSObject, NSViewToolTipOwner {
    weak var container: EditorToolTipContainerView?
    private var textByTag: [NSView.ToolTipTag: String] = [:]

    func setText(_ text: String, forTag tag: NSView.ToolTipTag) {
        textByTag[tag] = text
    }

    func removeAll() {
        textByTag.removeAll()
    }

    @objc func view(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String {
        if let resolved = container?.toolTipText(atContainerPoint: point), !resolved.isEmpty {
            return resolved
        }
        return textByTag[tag] ?? ""
    }
}

@MainActor
@objc protocol OSInformalToolTipOwner {
    @objc(view:stringForToolTip:point:userData:)
    func os_informalToolTipString(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String?
}

@MainActor
private final class FallbackToolTipOwnerProxy: NSObject, NSViewToolTipOwner {
    private let staticString: String?
    private weak var primaryOwner: (any NSViewToolTipOwner)?
    private weak var informalOwner: NSObject?
    private weak var container: EditorToolTipContainerView?

    init(
        staticString: String?,
        primaryOwner: (any NSViewToolTipOwner)?,
        informalOwner: NSObject?,
        container: EditorToolTipContainerView?
    ) {
        self.staticString = staticString
        self.primaryOwner = primaryOwner
        self.informalOwner = informalOwner
        self.container = container
        super.init()
    }

    @objc func view(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String {
        let windowPoint = view.convert(point, to: nil)
        if let anchorTip = container?.toolTipText(atWindowPoint: windowPoint),
           !anchorTip.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        {
            return anchorTip
        }
        if let staticString, !staticString.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return staticString
        }
        if let primaryOwner {
            let native = primaryOwner.view(view, stringForToolTip: tag, point: point, userData: data)
            if !native.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return native
            }
        }
        if let informalOwner {
            let anyObj: AnyObject = informalOwner
            let native: String? = anyObj.os_informalToolTipString?(
                view,
                stringForToolTip: tag,
                point: point,
                userData: data
            ) ?? nil
            if let native, !native.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return native
            }
        }
        return ""
    }
}

@MainActor
private final class EditorToolTipHostingView<Content: View>: NSHostingView<Content> {
    weak var toolTipContainer: EditorToolTipContainerView?
    var onLayoutDidComplete: (@MainActor () -> Void)?
    var onMouseUpDidComplete: (@MainActor () -> Void)?
    private var ownerProxies: [NSView.ToolTipTag: FallbackToolTipOwnerProxy] = [:]

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil {
            ownerProxies.removeAll()
        }
    }

    override func layout() {
        super.layout()
        onLayoutDidComplete?()
    }

    override func mouseUp(with event: NSEvent) {
        super.mouseUp(with: event)
        onMouseUpDidComplete?()
    }

    override func addToolTip(
        _ rect: NSRect,
        owner: Any,
        userData data: UnsafeMutableRawPointer?
    ) -> NSView.ToolTipTag {
        if let str = owner as? String {
            let proxy = FallbackToolTipOwnerProxy(
                staticString: str,
                primaryOwner: nil,
                informalOwner: nil,
                container: toolTipContainer
            )
            let tag = super.addToolTip(rect, owner: proxy, userData: data)
            ownerProxies[tag] = proxy
            return tag
        }
        if let typedOwner = owner as? any NSViewToolTipOwner {
            let proxy = FallbackToolTipOwnerProxy(
                staticString: nil,
                primaryOwner: typedOwner,
                informalOwner: nil,
                container: toolTipContainer
            )
            let tag = super.addToolTip(rect, owner: proxy, userData: data)
            ownerProxies[tag] = proxy
            return tag
        }
        if let objOwner = owner as? NSObject {
            let proxy = FallbackToolTipOwnerProxy(
                staticString: nil,
                primaryOwner: nil,
                informalOwner: objOwner,
                container: toolTipContainer
            )
            let tag = super.addToolTip(rect, owner: proxy, userData: data)
            ownerProxies[tag] = proxy
            return tag
        }
        return super.addToolTip(rect, owner: owner, userData: data)
    }

    override func removeToolTip(_ tag: NSView.ToolTipTag) {
        ownerProxies.removeValue(forKey: tag)
        super.removeToolTip(tag)
    }

    override func removeAllToolTips() {
        ownerProxies.removeAll()
        super.removeAllToolTips()
    }
}

/// Pure-native AppKit container view (`window.contentView`) wrapping the Studio `NSHostingView`
/// and mapping registered `.help(osNative:)` anchor views (`OSNativeToolTipAnchorNSView`) directly
/// to native AppKit `NSView.addToolTip(_:owner:userData:)` tracking rects. Completely independent
/// of VoiceOver / Accessibility client activation, insulated from `NSHostingView.removeAllToolTips()`
/// hover churn, using zero repeating timers and skipping playback/scrubbing.
@MainActor
final class EditorToolTipContainerView: NSView, OSNativeToolTipHost {
    private struct WeakAnchor {
        weak var view: OSNativeToolTipAnchorNSView?
    }

    private struct ToolTipSpec {
        let rect: NSRect
        let text: String
    }

    private struct RegisteredEntry {
        let tag: NSView.ToolTipTag
        let rect: NSRect
        let text: String
    }

    let hostingView: NSView
    var shouldDeferToolTipSync: (@MainActor () -> Bool)?
    var activeToolTipLayer: Int = 0 {
        didSet {
            if activeToolTipLayer != oldValue {
                scheduleToolTipSync(delay: 0.04)
            }
        }
    }

    private let toolTipOwner = EditorToolTipOwner()
    private var anchors: [ObjectIdentifier: WeakAnchor] = [:]
    private var registeredEntries: [RegisteredEntry] = []
    private var pendingSyncWorkItem: DispatchWorkItem?
    private var scrollObserver: NSObjectProtocol?
    private var hoverTrackingArea: NSTrackingArea?
    private var lastAppliedHostingToolTip: String?
    private(set) var lastSyncDiagnostics: String = "not-synced"

    var registeredToolTipCount: Int {
        registeredEntries.count
    }

    var registeredToolTipTexts: [String] {
        registeredEntries.map(\.text)
    }

    init(frame: NSRect, hostingView: NSView) {
        self.hostingView = hostingView
        super.init(frame: frame)
        toolTipOwner.container = self
        autoresizingMask = [.width, .height]
        hostingView.frame = bounds
        hostingView.autoresizingMask = [.width, .height]
        addSubview(hostingView)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func registerToolTipAnchor(_ anchor: OSNativeToolTipAnchorNSView) {
        anchors[ObjectIdentifier(anchor)] = WeakAnchor(view: anchor)
        scheduleToolTipSync()
    }

    func unregisterToolTipAnchor(_ anchor: OSNativeToolTipAnchorNSView) {
        anchors.removeValue(forKey: ObjectIdentifier(anchor))
        scheduleToolTipSync()
    }

    func scheduleToolTipSyncFromAnchor() {
        scheduleToolTipSync()
    }

    func toolTipText(atWindowPoint windowPoint: NSPoint) -> String {
        let pt = convert(windowPoint, from: nil)
        return toolTipText(atContainerPoint: pt) ?? ""
    }

    func toolTipText(atContainerPoint point: NSPoint) -> String? {
        var bestText: String?
        var bestArea = CGFloat.greatestFiniteMagnitude
        for entry in registeredEntries where entry.rect.contains(point) {
            let area = entry.rect.width * entry.rect.height
            if area < bestArea {
                bestArea = area
                bestText = entry.text
            }
        }
        return bestText
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil {
            pendingSyncWorkItem?.cancel()
            pendingSyncWorkItem = nil
            if let scrollObserver {
                NotificationCenter.default.removeObserver(scrollObserver)
                self.scrollObserver = nil
            }
            clearRegisteredToolTips()
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        if scrollObserver == nil {
            scrollObserver = NotificationCenter.default.addObserver(
                forName: NSScrollView.didEndLiveScrollNotification,
                object: nil,
                queue: .main
            ) { [weak self] note in
                MainActor.assumeIsolated {
                    guard let self, let win = self.window else { return }
                    let scrollView = note.object as? NSView
                    if scrollView?.window === win {
                        self.scheduleToolTipSync(delay: 0.12)
                    }
                }
            }
        }
        scheduleToolTipSync(delay: 0.12)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hoverTrackingArea {
            removeTrackingArea(hoverTrackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        hoverTrackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        let pt = convert(event.locationInWindow, from: nil)
        let hitView = hostingView.hitTest(pt)
        let resolved: String? = (hitView is NarrationTextView)
            ? nil
            : toolTipText(atContainerPoint: pt)
        if lastAppliedHostingToolTip != resolved {
            lastAppliedHostingToolTip = resolved
            hostingView.toolTip = resolved
        }
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        if lastAppliedHostingToolTip != nil {
            lastAppliedHostingToolTip = nil
            hostingView.toolTip = nil
        }
    }

    override func layout() {
        super.layout()
        if hostingView.frame != bounds {
            hostingView.frame = bounds
        }
        scheduleToolTipSync()
    }

    func scheduleToolTipSync(delay: TimeInterval = 0.15) {
        pendingSyncWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                self?.syncToolTipsNow()
            }
        }
        pendingSyncWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    func syncToolTipsNow(allowHiddenWindow: Bool = false) {
        pendingSyncWorkItem?.cancel()
        pendingSyncWorkItem = nil
        guard let window,
              (allowHiddenWindow || window.isVisible),
              !(shouldDeferToolTipSync?() ?? false),
              bounds.width >= 2,
              bounds.height >= 2 else {
            return
        }

        let nextSpecs = collectRegisteredAnchorToolTipSpecs(in: window)
        if specsMatchRegistered(nextSpecs) {
            return
        }

        clearRegisteredToolTips()
        var nextEntries: [RegisteredEntry] = []
        nextEntries.reserveCapacity(nextSpecs.count)
        for spec in nextSpecs {
            let tag = addToolTip(spec.rect, owner: toolTipOwner, userData: nil)
            toolTipOwner.setText(spec.text, forTag: tag)
            nextEntries.append(
                RegisteredEntry(
                    tag: tag,
                    rect: spec.rect,
                    text: spec.text
                )
            )
        }
        registeredEntries = nextEntries
    }

    private func clearRegisteredToolTips() {
        for entry in registeredEntries {
            removeToolTip(entry.tag)
        }
        registeredEntries.removeAll()
        toolTipOwner.removeAll()
    }

    private func specsMatchRegistered(_ specs: [ToolTipSpec]) -> Bool {
        guard specs.count == registeredEntries.count else { return false }
        for (lhs, rhs) in zip(specs, registeredEntries) {
            if lhs.text != rhs.text {
                return false
            }
            if abs(lhs.rect.minX - rhs.rect.minX) > 0.5
                || abs(lhs.rect.minY - rhs.rect.minY) > 0.5
                || abs(lhs.rect.width - rhs.rect.width) > 0.5
                || abs(lhs.rect.height - rhs.rect.height) > 0.5 {
                return false
            }
        }
        return true
    }

    private func collectRegisteredAnchorToolTipSpecs(in window: NSWindow) -> [ToolTipSpec] {
        anchors = anchors.filter { $0.value.view != nil }

        var specs: [ToolTipSpec] = []
        var seenDedupKeys = Set<String>()
        var rejLayer = 0
        var rejHidden = 0
        var rejVisible = 0
        var rejBounds = 0
        var rejNative = 0

        for weakAnchor in anchors.values {
            guard let anchor = weakAnchor.view, anchor.window === window else {
                rejHidden += 1
                continue
            }
            guard anchor.toolTipLayer == activeToolTipLayer else {
                rejLayer += 1
                continue
            }
            guard !anchor.isHiddenOrHasHiddenAncestor else {
                rejHidden += 1
                continue
            }
            let text = anchor.toolTipText.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else {
                continue
            }
            let visibleLocal = anchor.visibleRect
            guard visibleLocal.width >= 4 && visibleLocal.height >= 4 else {
                rejVisible += 1
                continue
            }
            let containerRect = convert(visibleLocal, from: anchor).intersection(bounds)
            guard containerRect.width >= 4 && containerRect.height >= 4 else {
                rejBounds += 1
                continue
            }
            let centerInContainer = NSPoint(x: containerRect.midX, y: containerRect.midY)
            let hitView = hostingView.hitTest(centerInContainer)
            // Never treat `hostingView.toolTip` (managed by this container in `mouseMoved`) as a
            // competing dedicated native tooltip, or hover-dwell sync wipes all SwiftUI anchors.
            let hasDedicatedNativeToolTip = (hitView is NarrationTextView)
                || (hitView != nil && hitView !== hostingView && !((hitView?.toolTip ?? "").isEmpty))
            if hasDedicatedNativeToolTip {
                rejNative += 1
                continue
            }
            let dedupKey = "\(Int(containerRect.minX.rounded()))|\(Int(containerRect.minY.rounded()))|\(Int(containerRect.width.rounded()))|\(Int(containerRect.height.rounded()))|\(text)"
            if seenDedupKeys.insert(dedupKey).inserted {
                specs.append(ToolTipSpec(rect: containerRect, text: text))
            }
        }

        // Deterministic descending-area order (so nested inner controls register last and win
        // priority, and `specsMatchRegistered` never churns on Dictionary hash ordering).
        specs.sort { lhs, rhs in
            let areaL = lhs.rect.width * lhs.rect.height
            let areaR = rhs.rect.width * rhs.rect.height
            if abs(areaL - areaR) > 1.0 { return areaL > areaR }
            if abs(lhs.rect.minY - rhs.rect.minY) > 0.5 { return lhs.rect.minY < rhs.rect.minY }
            if abs(lhs.rect.minX - rhs.rect.minX) > 0.5 { return lhs.rect.minX < rhs.rect.minX }
            return lhs.text < rhs.text
        }

        lastSyncDiagnostics = "anchors=\(anchors.count) layer=\(activeToolTipLayer) specs=\(specs.count) rejLayer=\(rejLayer) rejHidden=\(rejHidden) rejVisible=\(rejVisible) rejBounds=\(rejBounds) rejNative=\(rejNative)"
        return specs
    }
}

@MainActor
public final class EditorMainWindowController: NSObject, NSWindowDelegate {
    public static let shared = EditorMainWindowController()

    public let controller = AppDocumentController()
    public private(set) var window: NSWindow?
    public var onHandoffToHudRecord: ((Bool) -> Void)?
    private var themeCancellable: AnyCancellable?
    private weak var toolTipContainerView: EditorToolTipContainerView?

    public var isVisible: Bool {
        window?.isVisible ?? false
    }

    public var registeredToolTipCount: Int {
        toolTipContainerView?.registeredToolTipCount ?? 0
    }

    public var registeredToolTipTexts: [String] {
        toolTipContainerView?.registeredToolTipTexts ?? []
    }

    public var lastToolTipSyncDiagnostics: String {
        toolTipContainerView?.lastSyncDiagnostics ?? "no-container"
    }

    public func toolTipTextForTesting(atWindowPoint point: NSPoint) -> String {
        toolTipContainerView?.toolTipText(atWindowPoint: point) ?? ""
    }

    public func syncToolTipsImmediatelyForTesting() {
        guard let container = toolTipContainerView else { return }
        container.layoutSubtreeIfNeeded()
        container.syncToolTipsNow(allowHiddenWindow: true)
    }

    private func makeEditorContentView(
        size: NSSize,
        initialModal: EditorModalKind,
        initialMenu: TopBarMenuKind,
        initialInspectorScrollBottom: Bool,
        initialCaptionsOpen: Bool,
        initialSettingsTab: SettingsTab = .acpHarness,
        initialExportFormat: NativeExportFormat = .mp4,
        initialEditClipRatio: String? = nil,
        initialEditClipRotation: Int? = nil
    ) -> EditorToolTipContainerView {
        let signal = EditorToolTipRefreshSignal()
        let hv = EditorToolTipHostingView(
            rootView: EditorShellView(
                controller: controller,
                initialModal: initialModal,
                initialMenu: initialMenu,
                initialInspectorScrollBottom: initialInspectorScrollBottom,
                initialCaptionsOpen: initialCaptionsOpen,
                initialSettingsTab: initialSettingsTab,
                initialExportFormat: initialExportFormat,
                initialEditClipRatio: initialEditClipRatio,
                initialEditClipRotation: initialEditClipRotation,
                toolTipRefreshSignal: signal,
                onHandoffToHudRecord: onHandoffToHudRecord
            )
        )
        hv.sizingOptions = []
        hv.autoresizingMask = [.width, .height]
        if #available(macOS 13.3, *) {
            hv.safeAreaRegions = []
        }
        let container = EditorToolTipContainerView(
            frame: NSRect(origin: .zero, size: size),
            hostingView: hv
        )
        container.activeToolTipLayer = initialModal != .none ? 2 : (initialMenu != .none ? 1 : 0)
        hv.toolTipContainer = container
        let ctrl = controller
        container.shouldDeferToolTipSync = { [weak ctrl] in
            (ctrl?.playing ?? false) || (ctrl?.isScrubbing ?? false)
        }
        hv.onLayoutDidComplete = { [weak container] in
            container?.scheduleToolTipSync()
        }
        hv.onMouseUpDidComplete = { [weak container] in
            container?.scheduleToolTipSync()
        }
        signal.onNeedsSync = { [weak container] layer in
            container?.activeToolTipLayer = layer
            container?.scheduleToolTipSync()
        }
        toolTipContainerView = container
        return container
    }

    public func show(
        initialModal: EditorModalKind = .none,
        initialMenu: TopBarMenuKind = .none,
        initialInspectorScrollBottom: Bool = false,
        initialCaptionsOpen: Bool = false,
        initialSettingsTab: SettingsTab = .acpHarness,
        initialExportFormat: NativeExportFormat = .mp4,
        initialEditClipRatio: String? = nil,
        initialEditClipRotation: Int? = nil
    ) {
        if let existing = window {
            // Never replace the editor's hosting view while an export render or share upload is
            // active; doing so would tear down ExportSheetView and cancel the user's in-flight job.
            if !NativeExportCoordinator.isAnyExportOrShareBusy,
               (initialModal != .none || initialMenu != .none || initialInspectorScrollBottom || initialCaptionsOpen
                || initialSettingsTab != .acpHarness || initialExportFormat != .mp4
                || initialEditClipRatio != nil || initialEditClipRotation != nil) {
                let targetSize = existing.contentView?.bounds.size ?? NSSize(width: 1438, height: 898)
                existing.contentView = makeEditorContentView(
                    size: targetSize,
                    initialModal: initialModal,
                    initialMenu: initialMenu,
                    initialInspectorScrollBottom: initialInspectorScrollBottom,
                    initialCaptionsOpen: initialCaptionsOpen,
                    initialSettingsTab: initialSettingsTab,
                    initialExportFormat: initialExportFormat,
                    initialEditClipRatio: initialEditClipRatio,
                    initialEditClipRotation: initialEditClipRotation
                )
            }
            existing.allowsToolTipsWhenApplicationIsInactive = true
            existing.acceptsMouseMovedEvents = true
            existing.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            AppServicesStore.shared.attachLiveEditorController(controller)
            toolTipContainerView?.scheduleToolTipSync(delay: 0.12)
            return
        }

        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1438, height: 898),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        // The controller reuses this window when Finder opens another project after Close.
        // AppKit's release-on-close would leave the retained reference dangling.
        win.isReleasedWhenClosed = false
        win.title = "OpenScreen Studio"
        win.titleVisibility = .hidden
        win.titlebarAppearsTransparent = true
        win.titlebarSeparatorStyle = .none
        // Attach a clean native unified NSToolbar so macOS 26+ (Tahoe) grants genuine native
        // ~26pt continuous window corners and vertically centered traffic lights while staying
        // 100% native on macOS 13–15.
        let toolbar = NSToolbar(identifier: NSToolbar.Identifier("OpenScreenEditorToolbar"))
        toolbar.displayMode = .iconOnly
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        win.toolbar = toolbar
        win.toolbarStyle = .unified
        win.isMovableByWindowBackground = false
        win.allowsToolTipsWhenApplicationIsInactive = true
        win.acceptsMouseMovedEvents = true
        win.appearance = NSAppearance(named: AppServicesStore.shared.darkMode ? .darkAqua : .aqua)
        win.minSize = EditorResponsiveLayout.minWindowSize
        let autosaveName = NSWindow.FrameAutosaveName("OpenScreenStudioWindow")
        let restored = win.setFrameUsingName(autosaveName)
        if restored {
            // Keep restored window inside an active screen's visible frame if monitors changed.
            let targetScreen = NSScreen.screens.first(where: { $0.visibleFrame.intersects(win.frame) }) ?? NSScreen.main
            if let visible = targetScreen?.visibleFrame {
                var clamped = win.frame
                clamped.size.width = max(win.minSize.width, min(clamped.size.width, visible.width))
                clamped.size.height = max(win.minSize.height, min(clamped.size.height, visible.height))
                clamped.origin.x = min(max(clamped.origin.x, visible.minX), visible.maxX - clamped.size.width)
                clamped.origin.y = min(max(clamped.origin.y, visible.minY), visible.maxY - clamped.size.height)
                win.setFrame(clamped, display: false)
            }
        } else {
            win.center()
        }
        win.setFrameAutosaveName(autosaveName)
        win.delegate = self
        let initialContentSize = win.contentRect(forFrameRect: win.frame).size
        win.contentView = makeEditorContentView(
            size: initialContentSize,
            initialModal: initialModal,
            initialMenu: initialMenu,
            initialInspectorScrollBottom: initialInspectorScrollBottom,
            initialCaptionsOpen: initialCaptionsOpen,
            initialSettingsTab: initialSettingsTab,
            initialExportFormat: initialExportFormat,
            initialEditClipRatio: initialEditClipRatio,
            initialEditClipRotation: initialEditClipRotation
        )
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
        AppServicesStore.shared.attachLiveEditorController(controller)
        self.themeCancellable = AppServicesStore.shared.$darkMode.sink { [weak win] isDark in
            Task { @MainActor [weak win] in
                win?.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
            }
        }
    }

    public func hide() {
        AppServicesStore.shared.detachLiveEditorController(controller)
        window?.orderOut(nil)
    }

    public enum RecordingQuitChoice: Equatable, Sendable {
        case proceed
        case saveAndQuit
        case discardAndQuit
        case cancel
    }

    /// Guards application quit when a screen recording is active or still finalizing (#1785).
    /// Returns both the user's choice and the corresponding `NSApplication.TerminateReply`.
    public static func decideQuitWhileRecording(
        isRecording: Bool,
        isSaving: Bool = false,
        quitSaveInFlight: Bool = false,
        i18n: LocalizationManager? = nil,
        runAlert: ((NSAlert) -> NSApplication.ModalResponse)? = nil
    ) -> (choice: RecordingQuitChoice, reply: NSApplication.TerminateReply) {
        if quitSaveInFlight {
            return (.saveAndQuit, .terminateLater)
        }
        guard isRecording || isSaving else {
            return (.proceed, .terminateNow)
        }
        let resolvedI18n = i18n ?? .shared
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = resolvedI18n.string("recording.quitTitle")
        alert.informativeText = resolvedI18n.string("recording.quitDetail")
        alert.addButton(withTitle: resolvedI18n.string("recording.saveAndQuit"))
        alert.addButton(withTitle: resolvedI18n.string("recording.discardAndQuit"))
        alert.addButton(withTitle: resolvedI18n.string("settings.cancel"))
        let response: NSApplication.ModalResponse
        if let runAlert {
            response = runAlert(alert)
        } else {
            NSApp.activate(ignoringOtherApps: true)
            response = alert.runModal()
        }
        switch response {
        case .alertFirstButtonReturn:
            return (.saveAndQuit, .terminateLater)
        case .alertSecondButtonReturn:
            return (.discardAndQuit, .terminateNow)
        default:
            return (.cancel, .terminateCancel)
        }
    }

    /// Asks whether to quit anyway if finalizing the recording failed during Save & Quit (#1785).
    public static func confirmQuitAfterRecordingSaveFailure(
        i18n: LocalizationManager? = nil,
        runAlert: ((NSAlert) -> NSApplication.ModalResponse)? = nil
    ) -> Bool {
        let resolvedI18n = i18n ?? .shared
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = resolvedI18n.string("recording.quitSaveFailedTitle")
        alert.informativeText = resolvedI18n.string("recording.quitSaveFailedDetail")
        alert.addButton(withTitle: resolvedI18n.string("recording.quitAnyway"))
        alert.addButton(withTitle: resolvedI18n.string("settings.cancel"))
        let response: NSApplication.ModalResponse
        if let runAlert {
            response = runAlert(alert)
        } else {
            NSApp.activate(ignoringOtherApps: true)
            response = alert.runModal()
        }
        return response == .alertFirstButtonReturn
    }

    public func windowShouldClose(_ sender: NSWindow) -> Bool { confirmClosing() }

    /// Asks before the open project closes. `false` keeps it open.
    public func confirmClosing() -> Bool {
        let i18n = LocalizationManager.shared
        return Self.confirmUnsavedChanges(
            in: controller,
            saveTitle: i18n.pick(en: "Save & Close", fr: "Enregistrer et fermer", fa: "ذخیره و بستن"),
            warning: i18n.pick(
                en: "Your unsaved changes will be lost if you close without saving.",
                fr: "Vos modifications non enregistrées seront perdues si vous fermez sans enregistrer.",
                fa: "اگر بدون ذخیره ببندید، تغییرات ذخیره‌نشده از بین می‌روند."
            )
        )
    }

    /// Asks before another project replaces the open one. `false` keeps the open project.
    public func confirmReplacingProject() -> Bool {
        let i18n = LocalizationManager.shared
        return Self.confirmUnsavedChanges(
            in: controller,
            saveTitle: i18n.pick(en: "Save & Continue", fr: "Enregistrer et continuer", fa: "ذخیره و ادامه"),
            warning: i18n.pick(
                en: "Your unsaved changes will be lost if you continue without saving.",
                fr: "Vos modifications non enregistrées seront perdues si vous continuez sans enregistrer.",
                fa: "اگر بدون ذخیره ادامه دهید، تغییرات ذخیره‌نشده از بین می‌روند."
            )
        )
    }

    static func confirmUnsavedChanges(
        in controller: AppDocumentController,
        saveTitle: String,
        warning: String,
        runAlert: (NSAlert) -> NSApplication.ModalResponse = { $0.runModal() }
    ) -> Bool {
        guard controller.dirty else { return true }
        let i18n = LocalizationManager.shared
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = i18n.pick(
            en: "Save changes to \"\(controller.document.project.title)\"?",
            fr: "Enregistrer les modifications de « \(controller.document.project.title) » ?",
            fa: "تغییرات پروژهٔ «\(controller.document.project.title)» ذخیره شود؟"
        )
        alert.informativeText = warning
        alert.addButton(withTitle: saveTitle)
        alert.addButton(withTitle: i18n.pick(en: "Discard", fr: "Ne pas enregistrer", fa: "صرف‌نظر از ذخیره"))
        alert.addButton(withTitle: i18n.string("settings.cancel"))
        switch runAlert(alert) {
        case .alertFirstButtonReturn:
            controller.saveProject()
            // A save that failed keeps the project open.
            return !controller.dirty
        case .alertSecondButtonReturn:
            return true
        default:
            return false
        }
    }

    public func windowDidMove(_ notification: Notification) {
        window?.saveFrame(usingName: NSWindow.FrameAutosaveName("OpenScreenStudioWindow"))
    }

    public func windowDidResize(_ notification: Notification) {
        window?.saveFrame(usingName: NSWindow.FrameAutosaveName("OpenScreenStudioWindow"))
    }

    public func windowWillClose(_ notification: Notification) {
        window?.saveFrame(usingName: NSWindow.FrameAutosaveName("OpenScreenStudioWindow"))
        AppServicesStore.shared.disconnectAcp()
        AppServicesStore.shared.detachLiveEditorController(controller)
        controller.playing = false
        LiveAudioEngine.shared.stopEngine()
    }
}
