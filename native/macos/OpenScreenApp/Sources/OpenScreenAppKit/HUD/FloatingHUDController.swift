import AppKit
import ApplicationServices
import Combine
import Darwin
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Enables macOS WindowServer background cursor updates (`SetsCursorInBackground`) via
/// safe runtime lookup so `.nonactivatingPanel` HUD controls display `openHand` / `pointingHand`
/// even while another application (e.g. OBS) is frontmost.
@MainActor
public enum HUDBackgroundCursorSupport {
    private static var attempted: Bool = false
    private static var enabled: Bool = false

    @discardableResult
    public static func enableIfAvailable() -> Bool {
        if attempted { return enabled }
        attempted = true
        typealias CGSConnectionID = Int32
        typealias DefaultConnFn = @convention(c) () -> CGSConnectionID
        typealias SetConnPropFn = @convention(c) (CGSConnectionID, CGSConnectionID, CFString, CFTypeRef) -> Int32

        guard let handle = dlopen(nil, RTLD_LAZY) else { return false }
        defer { dlclose(handle) }
        let connSym = dlsym(handle, "CGSMainConnectionID") ?? dlsym(handle, "_CGSDefaultConnection")
        let propSym = dlsym(handle, "CGSSetConnectionProperty")
        guard let connSym, let propSym else { return false }

        let getConn = unsafeBitCast(connSym, to: DefaultConnFn.self)
        let setProp = unsafeBitCast(propSym, to: SetConnPropFn.self)
        let cid = getConn()
        guard cid != 0, let trueVal = kCFBooleanTrue else { return false }
        let status = setProp(cid, cid, "SetsCursorInBackground" as CFString, trueVal)
        enabled = (status == 0)
        return enabled
    }
}

/// Shared panel-level cursor coordinator for `.nonactivatingPanel` HUD windows so hovering
/// adjacent buttons, the grip handle, disabled buttons, and empty glass chrome resolves cleanly
/// via a single `.activeAlways` pass without competing `mouseExited -> arrow` races.
@MainActor
final class HUDPanelCursorCoordinator {
    private struct WeakRegion {
        weak var view: NSView?
        let provider: @MainActor () -> OSCursorKind
    }

    private var regions: [ObjectIdentifier: WeakRegion] = [:]
    private var lastAppliedCursor: OSCursorKind?

    func register(view: NSView, provider: @escaping @MainActor () -> OSCursorKind) {
        pruneDeadRegions()
        regions[ObjectIdentifier(view)] = WeakRegion(view: view, provider: provider)
    }

    func unregister(view: NSView) {
        regions.removeValue(forKey: ObjectIdentifier(view))
    }

    func resolveCursorKind(atWindowPoint windowPoint: NSPoint, in window: NSWindow) -> OSCursorKind {
        pruneDeadRegions()
        // Prioritize active drag handles (`.grabActive` / `.grabIdle`), then enabled interactive controls.
        var fallbackMatch: OSCursorKind = .default
        for entry in regions.values {
            guard let view = entry.view,
                  view.window === window,
                  !view.isHiddenOrHasHiddenAncestor,
                  view.bounds.width > 0,
                  view.bounds.height > 0 else {
                continue
            }
            let local = view.convert(windowPoint, from: nil)
            guard view.bounds.contains(local) else { continue }
            let kind = entry.provider()
            if kind == .grabActive || kind == .grabIdle {
                return kind
            }
            if kind != .default {
                fallbackMatch = kind
            }
        }
        return fallbackMatch
    }

    func applyCursor(atWindowPoint windowPoint: NSPoint, in window: NSWindow) {
        let resolved = resolveCursorKind(atWindowPoint: windowPoint, in: window)
        // Re-apply whenever inactive because the frontmost app may restore arrow on mouse movement.
        if lastAppliedCursor != resolved || !NSApp.isActive {
            resolved.legacyNSCursor.set()
            lastAppliedCursor = resolved
        }
    }

    func resetOnPanelExit(in window: NSWindow) {
        pruneDeadRegions()
        // Never interrupt an active grip drag if the mouse temporarily leaves bounds.
        for entry in regions.values {
            if entry.view?.window === window, entry.provider() == .grabActive {
                return
            }
        }
        NSCursor.arrow.set()
        lastAppliedCursor = nil
    }

    private func pruneDeadRegions() {
        regions = regions.filter { $0.value.view != nil }
    }
}

@MainActor
protocol HUDCursorTrackablePanel: NSWindow {
    var cursorCoordinator: HUDPanelCursorCoordinator { get }
}

/// Pure click-through geometry tester retained for hit-testing parity and unit test coverage.
public enum HUDHitTester {
    public static func shouldAcceptMouseEvents(
        windowPoint: CGPoint,
        interactiveRects: [CGRect]
    ) -> Bool {
        interactiveRects.contains { $0.contains(windowPoint) }
    }

    public static func defaultInteractiveBarRect(
        panelSize: CGSize,
        barSize: CGSize
    ) -> CGRect {
        let x = max(0, (panelSize.width - barSize.width) * 0.5)
        let y: CGFloat = 12
        return CGRect(x: x, y: y, width: barSize.width, height: barSize.height)
    }

    public static func interactiveBarRect(
        panelSize: CGSize,
        barSize: CGSize,
        isVertical: Bool
    ) -> CGRect {
        if isVertical {
            let x = max(8, panelSize.width - barSize.width - 16)
            let y = max(12, (panelSize.height - barSize.height) * 0.5)
            return CGRect(x: x, y: y, width: barSize.width, height: barSize.height)
        }
        return defaultInteractiveBarRect(panelSize: panelSize, barSize: barSize)
    }
}

/// Pure, testable geometry calculator for tight-sized horizontal and vertical HUD panels,
/// in-place orientation pivoting, dynamic bar resizing, compact 720p vertical metrics, and
/// edge-flipping child popovers.
public struct HUDVerticalMetrics: Equatable, Sendable {
    public let isCompact: Bool
    public let buttonSize: CGFloat
    public let recordButtonSize: CGFloat
    public let recControlSize: CGFloat
    public let dragHandleHeight: CGFloat
    public let stackSpacing: CGFloat
    public let capsuleSpacing: CGFloat
    public let verticalPadding: CGFloat
    public let horizontalPadding: CGFloat
}

public enum HUDDeviceSettingsVisibility {
    public static func micLevelKey(denied: Bool, level: Float) -> String {
        if denied { return "hud.micBlocked" }
        return level > 0 ? "hud.inputLevel" : "hud.noSignal"
    }

    /// Camera quality selector and live camera preview box are hidden when no camera is connected.
    public static func shouldShowCameraControls(cameraCount: Int) -> Bool {
        cameraCount > 0
    }
}

public enum HUDPanelGeometry {
    /// Tight default bar sizes before SwiftUI's measured content size refines exact dimensions.
    public static let horizontalPanelSize = CGSize(width: 668, height: 52)
    public static let verticalPanelSize = CGSize(width: 56, height: 544)
    public static let popoverGap: CGFloat = 10
    /// Extra safety margin along the HUD's growth axis so `.continuous` trailing corners and
    /// 1pt glass rim borders never clip flat when dynamic controls (Camera Eye, Recording timer,
    /// Update pill) appear.
    public static let glassBorderSafetyPad: CGFloat = 4

    /// Deterministic layout signature for dynamic HUD bar width/height changes so stale
    /// measurements from a previous state (e.g. before Camera Eye appeared) never mask a resize.
    public static func contentSignature(
        isVertical: Bool,
        compactVertical: Bool,
        captureWebcam: Bool,
        isRecording: Bool,
        isSaving: Bool,
        sourceTitle: String,
        updateVersion: String?,
        localeCode: String
    ) -> String {
        let orient = isVertical ? (compactVertical ? "Vc" : "V") : "H"
        return "\(orient)|cam=\(captureWebcam ? 1 : 0)|rec=\(isRecording ? 1 : 0)|sav=\(isSaving ? 1 : 0)|src=\(sourceTitle)|upd=\(updateVersion ?? "")|loc=\(localeCode)"
    }

    public static func verticalMetrics(forVisibleHeight visibleHeight: CGFloat) -> HUDVerticalMetrics {
        if visibleHeight <= 740 {
            return HUDVerticalMetrics(
                isCompact: true,
                buttonSize: 28,
                recordButtonSize: 30,
                recControlSize: 26,
                dragHandleHeight: 18,
                stackSpacing: 3,
                capsuleSpacing: 2,
                verticalPadding: 6,
                horizontalPadding: 5
            )
        }
        return HUDVerticalMetrics(
            isCompact: false,
            buttonSize: 34,
            recordButtonSize: 36,
            recControlSize: 32,
            dragHandleHeight: 24,
            stackSpacing: 5,
            capsuleSpacing: 2,
            verticalPadding: 9,
            horizontalPadding: 7
        )
    }

    public static func estimatedVerticalHeight(
        metrics m: HUDVerticalMetrics,
        hasCameraEye: Bool,
        isRecording: Bool,
        hasUpdateBadge: Bool
    ) -> CGFloat {
        let capsuleItems: CGFloat = hasCameraEye ? 4 : 3
        let capsuleH = 4 + capsuleItems * m.buttonSize + max(0, capsuleItems - 1) * m.capsuleSpacing
        let recBlockH: CGFloat = isRecording
            ? (m.buttonSize + m.stackSpacing + (4 * m.recControlSize + 6))
            : (m.recordButtonSize + m.stackSpacing + m.buttonSize)
        let updateH: CGFloat = hasUpdateBadge ? (m.buttonSize + m.stackSpacing) : 0
        // Top-to-bottom items: Drag, Div, Orient, Source, Div, SysAudio, Capsule, EditableCursor,
        // [Record+Studio | Stop+RecControls(Pause,Restart,Cancel,Marker)], Notes, Div, [Update?], Language, Div, Hide, Quit.
        let fixedItemsH = m.dragHandleHeight
            + 4 // 4 dividers
            + 8 * m.buttonSize // Orient, Source, SysAudio, Cursor, Notes, Language, Hide, Quit
            + capsuleH
            + recBlockH
            + updateH
        let gapCount: CGFloat = 13 // gaps outside recBlock & update
        return m.verticalPadding * 2 + fixedItemsH + gapCount * m.stackSpacing + glassBorderSafetyPad
    }

    /// Resolves the screen containing the active OS cursor using `NSMouseInRect` (PR #1820),
    /// falling back to `NSScreen.main` and then the first available screen.
    @MainActor
    public static func resolveCursorScreen(
        mouseLocation: NSPoint? = nil,
        screens: [NSScreen]? = nil
    ) -> NSScreen? {
        let loc = mouseLocation ?? NSEvent.mouseLocation
        let screenList = screens ?? NSScreen.screens
        return screenList.first { NSMouseInRect(loc, $0.frame, false) }
            ?? NSScreen.main
            ?? screenList.first
    }

    @MainActor
    public static func displayID(for screen: NSScreen?) -> CGDirectDisplayID? {
        guard let screen else { return nil }
        return (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
    }

    /// Computes bottom-centered clamped macOS HUD bounds via Rust SSOT `os_app_hud_default_bounds_macos_json` (PR #1820).
    public static func hudDefaultBoundsMacos(
        barSize: CGSize,
        visibleFrame: CGRect
    ) -> CGRect {
        if let rect = try? OpenScreenAppServices.hudDefaultBoundsMacos(
            winW: Float(barSize.width),
            winH: Float(barSize.height),
            visX: Float(visibleFrame.origin.x),
            visY: Float(visibleFrame.origin.y),
            visW: Float(visibleFrame.size.width),
            visH: Float(visibleFrame.size.height)
        ) {
            return CGRect(
                x: CGFloat(rect.x),
                y: CGFloat(rect.y),
                width: CGFloat(rect.width),
                height: CGFloat(rect.height)
            )
        }
        return initialFrame(isVertical: false, visibleFrame: visibleFrame, barSize: barSize)
    }

    public static func paddedBarSize(_ contentSize: CGSize, isVertical: Bool) -> CGSize {
        if isVertical {
            return CGSize(
                width: ceil(contentSize.width),
                height: ceil(contentSize.height) + glassBorderSafetyPad
            )
        }
        return CGSize(
            width: ceil(contentSize.width) + glassBorderSafetyPad,
            height: ceil(contentSize.height)
        )
    }

    public static func panelSize(isVertical: Bool) -> CGSize {
        isVertical ? verticalPanelSize : horizontalPanelSize
    }

    public static func initialFrame(
        isVertical: Bool,
        visibleFrame: CGRect,
        barSize: CGSize? = nil
    ) -> CGRect {
        let size = barSize ?? panelSize(isVertical: isVertical)
        let clampedW = min(max(1, size.width), visibleFrame.width)
        let clampedH = min(max(1, size.height), visibleFrame.height)
        let originX: CGFloat
        let originY: CGFloat
        if isVertical {
            originX = visibleFrame.maxX - clampedW - 16
            originY = visibleFrame.midY - clampedH * 0.5
        } else {
            originX = visibleFrame.midX - clampedW * 0.5
            originY = visibleFrame.minY + 16
        }
        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    /// Pivots horizontal <-> vertical in place around the current bar's center (`midX` / `midY`)
    /// and clamps cleanly inside `visibleFrame`.
    public static func transitionedFrame(
        from currentFrame: CGRect,
        toVertical: Bool,
        visibleFrame: CGRect,
        targetSize: CGSize? = nil
    ) -> CGRect {
        let size = targetSize ?? panelSize(isVertical: toVertical)
        let clampedW = min(max(1, size.width), visibleFrame.width)
        let clampedH = min(max(1, size.height), visibleFrame.height)
        let originX = currentFrame.midX - clampedW * 0.5
        let originY = currentFrame.midY - clampedH * 0.5
        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    /// Restores the saved horizontal bar anchor (center-X and bottom-Y) when toggling
    /// vertical -> horizontal so clamping the tall vertical bar near the bottom edge never
    /// shifts the horizontal bar upward.
    public static func restoredHorizontalFrame(
        anchorFrame: CGRect,
        targetSize: CGSize,
        visibleFrame: CGRect
    ) -> CGRect {
        let clampedW = min(max(1, targetSize.width), visibleFrame.width)
        let clampedH = min(max(1, targetSize.height), visibleFrame.height)
        let originX = anchorFrame.midX - clampedW * 0.5
        let originY = anchorFrame.minY
        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    /// Resizes the tight HUD panel around its current center while clamping inside `visibleFrame`.
    public static func resizedFrame(
        from currentFrame: CGRect,
        toSize newSize: CGSize,
        visibleFrame: CGRect
    ) -> CGRect {
        let clampedW = min(max(1, newSize.width), visibleFrame.width)
        let clampedH = min(max(1, newSize.height), visibleFrame.height)
        let originX = currentFrame.midX - clampedW * 0.5
        let originY = currentFrame.midY - clampedH * 0.5
        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    /// Anchors a child HUD popover panel relative to the HUD bar's current frame, flipping
    /// above <-> below (horizontal) or left <-> right (vertical) when near screen edges.
    public static func popoverFrame(
        anchorFrame: CGRect,
        popoverSize: CGSize,
        isVertical: Bool,
        visibleFrame: CGRect,
        gap: CGFloat = popoverGap
    ) -> CGRect {
        let clampedW = min(max(1, popoverSize.width), visibleFrame.width)
        let clampedH = min(max(1, popoverSize.height), visibleFrame.height)
        let originX: CGFloat
        let originY: CGFloat

        if isVertical {
            originY = anchorFrame.midY - clampedH * 0.5
            let leftX = anchorFrame.minX - gap - clampedW
            let rightX = anchorFrame.maxX + gap
            if leftX >= visibleFrame.minX {
                originX = leftX
            } else if rightX + clampedW <= visibleFrame.maxX {
                originX = rightX
            } else {
                let roomLeft = (anchorFrame.minX - gap) - visibleFrame.minX
                let roomRight = visibleFrame.maxX - (anchorFrame.maxX + gap)
                originX = roomLeft >= roomRight ? leftX : rightX
            }
        } else {
            originX = anchorFrame.midX - clampedW * 0.5
            let aboveY = anchorFrame.maxY + gap
            let belowY = anchorFrame.minY - gap - clampedH
            if aboveY + clampedH <= visibleFrame.maxY {
                originY = aboveY
            } else if belowY >= visibleFrame.minY {
                originY = belowY
            } else {
                let roomAbove = visibleFrame.maxY - (anchorFrame.maxY + gap)
                let roomBelow = (anchorFrame.minY - gap) - visibleFrame.minY
                originY = roomAbove >= roomBelow ? aboveY : belowY
            }
        }

        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    public static func clampFrame(_ frame: CGRect, to visibleFrame: CGRect) -> CGRect {
        let minX = visibleFrame.minX
        let maxX = max(minX, visibleFrame.maxX - frame.width)
        let minY = visibleFrame.minY
        let maxY = max(minY, visibleFrame.maxY - frame.height)
        return CGRect(
            x: min(max(frame.minX, minX), maxX),
            y: min(max(frame.minY, minY), maxY),
            width: frame.width,
            height: frame.height
        )
    }
}

public final class FloatingHUDPanel: NSPanel, HUDCursorTrackablePanel {
    public override var canBecomeKey: Bool { true }
    public override var canBecomeMain: Bool { false }
    public var onCancelOperation: (() -> Void)?
    let cursorCoordinator = HUDPanelCursorCoordinator()

    public override init(
        contentRect: NSRect,
        styleMask style: NSWindow.StyleMask,
        backing backingStoreType: NSWindow.BackingStoreType,
        defer flag: Bool
    ) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
        hidesOnDeactivate = false
        allowsToolTipsWhenApplicationIsInactive = true
        acceptsMouseMovedEvents = true
        HUDBackgroundCursorSupport.enableIfAvailable()
    }

    public func resolveCursorKind(atWindowPoint point: NSPoint) -> OSCursorKind {
        cursorCoordinator.resolveCursorKind(atWindowPoint: point, in: self)
    }

    public override func cancelOperation(_ sender: Any?) {
        onCancelOperation?()
    }

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.keyCode == 53,
           event.modifierFlags.intersection([.command, .control, .option]).isEmpty,
           let onCancelOperation {
            onCancelOperation()
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    public override func keyDown(with event: NSEvent) {
        if event.keyCode == 53,
           event.modifierFlags.intersection([.command, .control, .option]).isEmpty,
           let onCancelOperation {
            onCancelOperation()
            return
        }
        super.keyDown(with: event)
    }
}

public final class FloatingHUDPopoverPanel: NSPanel, HUDCursorTrackablePanel {
    public override var canBecomeKey: Bool { true }
    public override var canBecomeMain: Bool { false }
    public var onCancelOperation: (() -> Void)?
    let cursorCoordinator = HUDPanelCursorCoordinator()

    public override init(
        contentRect: NSRect,
        styleMask style: NSWindow.StyleMask,
        backing backingStoreType: NSWindow.BackingStoreType,
        defer flag: Bool
    ) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
        hidesOnDeactivate = false
        allowsToolTipsWhenApplicationIsInactive = true
        acceptsMouseMovedEvents = true
        HUDBackgroundCursorSupport.enableIfAvailable()
    }

    public func resolveCursorKind(atWindowPoint point: NSPoint) -> OSCursorKind {
        cursorCoordinator.resolveCursorKind(atWindowPoint: point, in: self)
    }

    public override func cancelOperation(_ sender: Any?) {
        onCancelOperation?()
    }

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.keyCode == 53,
           event.modifierFlags.intersection([.command, .control, .option]).isEmpty,
           let onCancelOperation {
            onCancelOperation()
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    public override func keyDown(with event: NSEvent) {
        if event.keyCode == 53,
           event.modifierFlags.intersection([.command, .control, .option]).isEmpty,
           let onCancelOperation {
            onCancelOperation()
            return
        }
        super.keyDown(with: event)
    }
}

public enum HUDPopoverKind: Equatable, Sendable {
    case none
    case deviceSettings
    case language
}

struct HUDMeasuredBar: Equatable {
    let size: CGSize
    let signature: String
}

private struct HUDMeasuredBarPreferenceKey: PreferenceKey {
    static var defaultValue: HUDMeasuredBar? { nil }

    static func reduce(value: inout HUDMeasuredBar?, nextValue: () -> HUDMeasuredBar?) {
        if let next = nextValue(), next.size.width > 0, next.size.height > 0 {
            value = next
        }
    }
}

private struct HUDMeasuredSizePreferenceKey: PreferenceKey {
    static var defaultValue: CGSize { .zero }

    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        let next = nextValue()
        if next.width > 0 && next.height > 0 {
            value = next
        }
    }
}

@MainActor
public final class FloatingHUDController: ObservableObject {
    public static let shared = FloatingHUDController()

    private static let hudCornerRadius: CGFloat = 17
    private static let hudOpaqueFill = NSColor(srgbRed: 0x14 / 255.0, green: 0x17 / 255.0, blue: 0x1c / 255.0, alpha: 1.0)
    private static let hudOpaqueBorder = NSColor(srgbRed: 0x24 / 255.0, green: 0x29 / 255.0, blue: 0x32 / 255.0, alpha: 1.0)
    private static let popoverOpaqueFill = NSColor(srgbRed: 0x1a / 255.0, green: 0x1e / 255.0, blue: 0x25 / 255.0, alpha: 1.0)
    private static let popoverOpaqueBorder = NSColor.white.withAlphaComponent(0.14)

    @Published public var isVertical: Bool = false
    @Published public var compactVertical: Bool = false
    @Published public var editableCursor: Bool = true {
        didSet {
            NativeScreenCaptureManager.shared.captureEditableCursor = editableCursor
        }
    }
    @Published public var isVisible: Bool = false
    @Published public var activePopover: HUDPopoverKind = .none
    public var isDragging: Bool = false

    public private(set) var panel: FloatingHUDPanel?
    public private(set) var popoverPanel: FloatingHUDPopoverPanel?

    private var hudHostingView: NSHostingView<FloatingHUDView>?
    private var popoverHostingView: NSHostingView<FloatingHUDPopoverContentView>?
    private var lastMeasuredHorizontalSize: CGSize?
    private var lastMeasuredVerticalSize: CGSize?
    private var savedHorizontalAnchorFrame: CGRect?
    private var latestMeasuredBar: HUDMeasuredBar?
    private var latestMeasuredPopoverSize: CGSize?
    private var contentResizeCancellables = Set<AnyCancellable>()
    private var pendingSizeSyncTask: Task<Void, Never>?
    private var pendingPopoverSizeSyncTask: Task<Void, Never>?

    private var boundCapture: NativeScreenCaptureManager = .shared
    private var boundWebcam: WebcamCaptureManager = .shared
    private var boundI18n: LocalizationManager = .shared
    private var boundServices: AppServicesStore = .shared

    private var escapeMonitor: Any?
    private var globalEscapeMonitor: Any?
    private var globalMouseDownMonitor: Any?
    private var localMouseDownMonitor: Any?
    private var accessibilityObserver: NSObjectProtocol?

    public var onOpenStudio: (() -> Void)?
    public var onOpenSourceSelector: (() -> Void)?
    public var onToggleNotes: (() -> Void)?
    public var onToggleCameraPreview: (() -> Void)?
    public var onStartCountdownAndRecord: (() -> Void)?
    public var onQuit: (() -> Void)?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public var excludedWindowNumbers: [UInt32] {
        var ids: [UInt32] = []
        if let num = panel?.windowNumber, num > 0 {
            ids.append(UInt32(num))
        }
        if let popNum = popoverPanel?.windowNumber, popNum > 0 {
            ids.append(UInt32(popNum))
        }
        return ids
    }

    public func show(
        capture: NativeScreenCaptureManager = .shared,
        webcam: WebcamCaptureManager = .shared,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        moveToCursorDisplay: Bool = false
    ) {
        boundCapture = capture
        boundWebcam = webcam
        boundI18n = i18n
        boundServices = services
        HUDBackgroundCursorSupport.enableIfAvailable()

        if panel == nil {
            let cursorScreen = HUDPanelGeometry.resolveCursorScreen()
            let screenFrame = cursorScreen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            compactVertical = screenFrame.height <= 740
            let content = FloatingHUDView(
                hud: self,
                capture: capture,
                webcam: webcam,
                i18n: i18n,
                services: services
            )
            let hosting = NSHostingView(rootView: content)
            hosting.sizingOptions = []
            let measured = measureIntrinsicBarSize(of: hosting)
            let initialSize: CGSize
            if isMeasuredSizeValid(measured, forVertical: isVertical) {
                initialSize = HUDPanelGeometry.paddedBarSize(measured, isVertical: isVertical)
                storeMeasuredSize(initialSize, forVertical: isVertical)
            } else {
                initialSize = HUDPanelGeometry.panelSize(isVertical: isVertical)
            }

            let initial: CGRect
            if isVertical {
                initial = HUDPanelGeometry.initialFrame(
                    isVertical: true,
                    visibleFrame: screenFrame,
                    barSize: initialSize
                )
            } else {
                initial = HUDPanelGeometry.hudDefaultBoundsMacos(
                    barSize: initialSize,
                    visibleFrame: screenFrame
                )
            }

            let hudPanel = FloatingHUDPanel(
                contentRect: initial,
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            hudPanel.level = .floating
            hudPanel.isOpaque = false
            hudPanel.backgroundColor = .clear
            hudPanel.hasShadow = true
            hudPanel.isMovableByWindowBackground = false
            hudPanel.hidesOnDeactivate = false
            hudPanel.appearance = NSAppearance(named: .darkAqua)
            hudPanel.allowsToolTipsWhenApplicationIsInactive = true
            hudPanel.acceptsMouseMovedEvents = true
            hudPanel.ignoresMouseEvents = false
            hudPanel.onCancelOperation = { [weak self] in
                Task { @MainActor in
                    self?.dismissActivePopover()
                }
            }
            // Multi-Spaces + Fullscreen auxiliary. Never set `sharingType = .none` (macOS 26+ Tahoe bug);
            // instead pass `windowNumber` to `SCContentFilter(excludingWindows:)`.
            hudPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            hudPanel.contentView = OpenScreenFloatingGlassHost.makePanelRootView(
                wrapping: hosting,
                size: initial.size,
                cornerRadius: Self.hudCornerRadius,
                opaqueFill: Self.hudOpaqueFill,
                opaqueBorder: Self.hudOpaqueBorder
            )
            hudPanel.setFrame(initial, display: false)
            OpenScreenFloatingGlassHost.syncPanelRootView(
                hudPanel.contentView,
                wrapping: hosting,
                size: initial.size,
                cornerRadius: Self.hudCornerRadius
            )
            hudPanel.invalidateShadow()

            self.hudHostingView = hosting
            self.panel = hudPanel
        } else {
            refreshGlassSurfaceAppearance()
            if moveToCursorDisplay {
                _ = moveToCursorDisplayIfNeeded()
            }
        }

        installContentResizeObservers()
        if editableCursor != capture.captureEditableCursor {
            editableCursor = capture.captureEditableCursor
        }
        panel?.orderFrontRegardless()
        isVisible = true
        installAccessibilityObserver()
        schedulePanelSizeSync()
    }

    /// Moves the floating HUD to the bottom-center of the display currently under the OS cursor
    /// via Rust SSOT `hudDefaultBoundsMacos` (PR #1820).
    /// Skips if the HUD is currently being dragged, miniaturized, or already on the cursor screen.
    @discardableResult
    public func moveToCursorDisplayIfNeeded(
        mouseLocation: NSPoint? = nil,
        screens: [NSScreen]? = nil
    ) -> Bool {
        guard let panel, !isDragging, !panel.isMiniaturized else {
            return false
        }
        guard let targetScreen = HUDPanelGeometry.resolveCursorScreen(
            mouseLocation: mouseLocation,
            screens: screens
        ) else {
            return false
        }

        let currentID = HUDPanelGeometry.displayID(for: panel.screen)
        let targetID = HUDPanelGeometry.displayID(for: targetScreen)
        if let currentID, let targetID, currentID == targetID {
            return false
        }
        if currentID == nil && targetID == nil && panel.screen == targetScreen {
            return false
        }

        let visibleFrame = targetScreen.visibleFrame
        compactVertical = visibleFrame.height <= 740
        let targetFrame: CGRect
        if isVertical {
            targetFrame = HUDPanelGeometry.initialFrame(
                isVertical: true,
                visibleFrame: visibleFrame,
                barSize: panel.frame.size
            )
        } else {
            targetFrame = HUDPanelGeometry.hudDefaultBoundsMacos(
                barSize: panel.frame.size,
                visibleFrame: visibleFrame
            )
        }

        savedHorizontalAnchorFrame = nil
        panel.setFrame(targetFrame, display: true)
        if let hudHostingView {
            OpenScreenFloatingGlassHost.syncPanelRootView(
                panel.contentView,
                wrapping: hudHostingView,
                size: targetFrame.size,
                cornerRadius: Self.hudCornerRadius
            )
        }
        panel.displayIfNeeded()
        panel.invalidateShadow()
        repositionActivePopoverIfNeeded()
        return true
    }

    /// Ordering out the panel keeps its position and device session intact.
    /// If Studio hides the HUD while the picker is open, it must stay hidden.
    func suspendForSystemPicker() -> () -> Void {
        guard isVisible, let panel, panel.isVisible else { return {} }
        dismissActivePopover()
        panel.orderOut(nil)
        return { [weak self, weak panel] in
            guard let self, self.isVisible, self.panel === panel else { return }
            panel?.orderFrontRegardless()
        }
    }

    public func hide() {
        dismissActivePopover()
        if !boundCapture.isRecording && !FloatingCameraPreviewController.shared.isVisible {
            boundWebcam.stopPreview()
        }
        removeAccessibilityObserver()
        panel?.orderOut(nil)
        isVisible = false
    }

    public func dismissActivePopover() {
        guard activePopover != .none else { return }
        let wasDeviceSettings = activePopover == .deviceSettings
        activePopover = .none
        closePopoverPanel()
        removePopoverDismissMonitors()
        boundWebcam.stopMicLevelMetering()
        if wasDeviceSettings {
            stopCameraPreviewIfIdle()
        }
    }

    public func toggleOrientation() {
        dismissActivePopover()
        let wasVertical = isVertical
        let previousFrame = panel?.frame
        if !wasVertical, let previousFrame {
            savedHorizontalAnchorFrame = previousFrame
        }
        isVertical.toggle()
        latestMeasuredBar = nil
        guard let panel else { return }
        let visibleFrame = activeVisibleFrame(for: panel)
        compactVertical = visibleFrame.height <= 740
        let targetSize = isVertical
            ? (lastMeasuredVerticalSize ?? HUDPanelGeometry.verticalPanelSize)
            : (lastMeasuredHorizontalSize ?? HUDPanelGeometry.horizontalPanelSize)
        let nextFrame: CGRect
        if !isVertical, let anchor = savedHorizontalAnchorFrame {
            savedHorizontalAnchorFrame = nil
            nextFrame = HUDPanelGeometry.restoredHorizontalFrame(
                anchorFrame: anchor,
                targetSize: targetSize,
                visibleFrame: visibleFrame
            )
        } else {
            nextFrame = HUDPanelGeometry.transitionedFrame(
                from: panel.frame,
                toVertical: isVertical,
                visibleFrame: visibleFrame,
                targetSize: targetSize
            )
        }
        panel.setFrame(nextFrame, display: true)
        if let hudHostingView {
            OpenScreenFloatingGlassHost.syncPanelRootView(
                panel.contentView,
                wrapping: hudHostingView,
                size: nextFrame.size,
                cornerRadius: Self.hudCornerRadius
            )
        }
        panel.displayIfNeeded()
        panel.invalidateShadow()
        schedulePanelSizeSync()
    }

    public func togglePopover(_ kind: HUDPopoverKind) {
        guard kind != .none else {
            dismissActivePopover()
            return
        }
        if activePopover == kind {
            dismissActivePopover()
            return
        }

        let wasDeviceSettings = activePopover == .deviceSettings
        closePopoverPanel()
        activePopover = kind

        if kind == .deviceSettings {
            boundWebcam.refreshDevices()
            boundWebcam.startMicLevelMetering()
            if boundCapture.captureWebcam || !boundWebcam.cameras.isEmpty {
                boundWebcam.startPreview()
            }
        } else {
            boundWebcam.stopMicLevelMetering()
            if wasDeviceSettings {
                stopCameraPreviewIfIdle()
            }
        }

        presentPopoverPanel(for: kind)
        installPopoverDismissMonitors()
    }

    func currentContentSignature() -> String {
        let updater = NativeUpdateController.shared
        let rawTitle = boundCapture.selectedSource?.title ?? boundI18n.string("hud.source")
        let sourceTitle = rawTitle.count > 24 ? (String(rawTitle.prefix(23)) + "…") : rawTitle
        let updateVersion: String? = (!updater.isManagedChannel && !boundCapture.isRecording && !boundCapture.isSaving)
            ? updater.preparedUpdate?.version
            : nil
        return HUDPanelGeometry.contentSignature(
            isVertical: isVertical,
            compactVertical: compactVertical,
            captureWebcam: boundCapture.captureWebcam,
            isRecording: boundCapture.isRecording,
            isSaving: boundCapture.isSaving,
            sourceTitle: sourceTitle,
            updateVersion: updateVersion,
            localeCode: boundI18n.descriptor.shortCode
        )
    }

    func updatePanelSizeIfNeeded(_ measured: HUDMeasuredBar) {
        guard isMeasuredSizeValid(measured.size, forVertical: isVertical) else { return }
        latestMeasuredBar = measured
        // Apply frame updates outside SwiftUI's in-flight `onPreferenceChange` layout transaction so
        // `NSGlassEffectView` never caches a stale backing rect or clips the trailing rounded corner.
        schedulePanelSizeSync()
    }

    func schedulePanelSizeSync() {
        pendingSizeSyncTask?.cancel()
        pendingSizeSyncTask = Task { @MainActor [weak self] in
            await Task.yield()
            guard !Task.isCancelled, let self else { return }
            self.syncPanelSizeToFittingContent()
            // If SwiftUI has not yet committed the new layout pass for a Combine property toggle
            // (e.g. `captureWebcam` toggled ON while idle), run one follow-up pass after the next
            // display frame so the panel and `NSGlassEffectView` are guaranteed to expand/shrink.
            if self.latestMeasuredBar?.signature != self.currentContentSignature() {
                try? await Task.sleep(nanoseconds: 35_000_000)
                guard !Task.isCancelled else { return }
                self.syncPanelSizeToFittingContent()
            }
        }
    }

    private func measureIntrinsicBarSize(of hostingView: NSHostingView<FloatingHUDView>) -> CGSize {
        let prevOptions = hostingView.sizingOptions
        hostingView.sizingOptions = [.intrinsicContentSize]
        hostingView.invalidateIntrinsicContentSize()
        hostingView.layoutSubtreeIfNeeded()
        let intrinsic = hostingView.intrinsicContentSize
        let fit = hostingView.fittingSize
        hostingView.sizingOptions = prevOptions
        let resolvedW = intrinsic.width > 0 ? intrinsic.width : fit.width
        let resolvedH = intrinsic.height > 0 ? intrinsic.height : fit.height
        return CGSize(width: resolvedW, height: resolvedH)
    }

    /// Synchronously recomputes the HUD panel frame from the live SwiftUI bar's measured size /
    /// intrinsic content size and updates `NSGlassEffectView` / `NSHostingView` bounds so dynamic
    /// controls (Camera Eye, Recording controls, Update badge, Source name) NEVER clip the right
    /// rounded corner and cleanly shrink back when removed.
    public func syncPanelSizeToFittingContent(measuredHint: CGSize? = nil) {
        guard let panel, let hudHostingView else { return }
        let visibleFrame = activeVisibleFrame(for: panel)
        let shouldCompactVertical = visibleFrame.height <= 740
        if compactVertical != shouldCompactVertical {
            compactVertical = shouldCompactVertical
        }
        let currentSig = currentContentSignature()
        let validHint = measuredHint.flatMap { isMeasuredSizeValid($0, forVertical: isVertical) ? $0 : nil }
        let authoritativeMeasured: CGSize? = {
            guard let bar = latestMeasuredBar,
                  bar.signature == currentSig,
                  isMeasuredSizeValid(bar.size, forVertical: isVertical) else {
                return nil
            }
            return bar.size
        }()
        let fit = measureIntrinsicBarSize(of: hudHostingView)
        let validFit = isMeasuredSizeValid(fit, forVertical: isVertical) ? fit : nil

        let rawSize: CGSize
        if let hint = validHint {
            rawSize = hint
        } else if let measured = authoritativeMeasured {
            rawSize = measured
        } else if let fit = validFit {
            rawSize = fit
        } else {
            return
        }

        let target = HUDPanelGeometry.paddedBarSize(rawSize, isVertical: isVertical)
        storeMeasuredSize(target, forVertical: isVertical)
        let nextFrame = HUDPanelGeometry.resizedFrame(
            from: panel.frame,
            toSize: target,
            visibleFrame: visibleFrame
        )
        let sizeChanged = abs(nextFrame.width - panel.frame.width) > 0.5
            || abs(nextFrame.height - panel.frame.height) > 0.5
            || abs(nextFrame.minX - panel.frame.minX) > 0.5
            || abs(nextFrame.minY - panel.frame.minY) > 0.5
        if sizeChanged {
            panel.setFrame(nextFrame, display: true)
        }
        OpenScreenFloatingGlassHost.syncPanelRootView(
            panel.contentView,
            wrapping: hudHostingView,
            size: panel.frame.size,
            cornerRadius: Self.hudCornerRadius
        )
        if sizeChanged {
            panel.displayIfNeeded()
            panel.invalidateShadow()
            repositionActivePopoverIfNeeded()
        }
    }

    private func installContentResizeObservers() {
        contentResizeCancellables.removeAll()
        let trigger: @MainActor () -> Void = { [weak self] in
            self?.schedulePanelSizeSync()
        }
        boundCapture.$captureWebcam
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
        boundCapture.$isRecording
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
        boundCapture.$isSaving
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
        boundCapture.$selectedSource
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
        NativeUpdateController.shared.$preparedUpdate
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
        boundI18n.$currentLocale
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { _ in trigger() }
            .store(in: &contentResizeCancellables)
    }

    func updatePopoverSizeIfNeeded(_ measured: CGSize) {
        guard activePopover != .none,
              measured.width >= 40,
              measured.height >= 40 else {
            return
        }
        latestMeasuredPopoverSize = measured
        // Apply popover frame updates outside SwiftUI's in-flight `onPreferenceChange` layout
        // transaction so `NSGlassEffectView` and AppKit's window shadow silhouette stay 100%
        // aligned (prevents a stale 9pt rectangular shadow shelf above the rounded glass rim).
        schedulePopoverSizeSync()
    }

    private func schedulePopoverSizeSync() {
        pendingPopoverSizeSyncTask?.cancel()
        pendingPopoverSizeSyncTask = Task { @MainActor [weak self] in
            await Task.yield()
            guard !Task.isCancelled, let self else { return }
            self.syncPopoverSizeToFittingContent()
        }
    }

    private func measureIntrinsicPopoverSize(
        of hostingView: NSHostingView<FloatingHUDPopoverContentView>,
        fixedWidth: CGFloat
    ) -> CGSize {
        let prevOptions = hostingView.sizingOptions
        hostingView.frame = NSRect(x: 0, y: 0, width: fixedWidth, height: 1000)
        hostingView.sizingOptions = [.intrinsicContentSize]
        hostingView.invalidateIntrinsicContentSize()
        hostingView.layoutSubtreeIfNeeded()
        let fit = hostingView.fittingSize
        let intrinsic = hostingView.intrinsicContentSize
        hostingView.sizingOptions = prevOptions
        let resolvedH = fit.height >= 40 ? fit.height : intrinsic.height
        return CGSize(width: fixedWidth, height: resolvedH)
    }

    public func syncPopoverSizeToFittingContent() {
        guard let popPanel = popoverPanel,
              let hudPanel = panel,
              let popoverHostingView,
              activePopover != .none else {
            return
        }
        let fallback = Self.defaultPopoverSize(for: activePopover)
        let measured = latestMeasuredPopoverSize
            ?? measureIntrinsicPopoverSize(of: popoverHostingView, fixedWidth: fallback.width)
        guard measured.height >= 40 else { return }
        let visibleFrame = activeVisibleFrame(for: hudPanel)
        let maxHeight = max(120, visibleFrame.height - 24)
        let target = CGSize(
            width: fallback.width,
            height: min(ceil(measured.height), maxHeight)
        )
        let sizeChanged = abs(target.width - popPanel.frame.width) > 0.5
            || abs(target.height - popPanel.frame.height) > 0.5
        if sizeChanged {
            let nextFrame = HUDPanelGeometry.popoverFrame(
                anchorFrame: hudPanel.frame,
                popoverSize: target,
                isVertical: isVertical,
                visibleFrame: visibleFrame
            )
            popPanel.setFrame(nextFrame, display: true)
        }
        OpenScreenFloatingGlassHost.syncPanelRootView(
            popPanel.contentView,
            wrapping: popoverHostingView,
            size: popPanel.frame.size,
            cornerRadius: Self.popoverCornerRadius(for: activePopover)
        )
        if sizeChanged {
            popPanel.displayIfNeeded()
            popPanel.invalidateShadow()
        }
    }

    func handleBarDragged() {
        if isVertical {
            savedHorizontalAnchorFrame = nil
        }
        repositionActivePopoverIfNeeded()
    }

    func repositionActivePopoverIfNeeded() {
        guard let popPanel = popoverPanel,
              let hudPanel = panel,
              activePopover != .none else {
            return
        }
        let visibleFrame = activeVisibleFrame(for: hudPanel)
        let nextFrame = HUDPanelGeometry.popoverFrame(
            anchorFrame: hudPanel.frame,
            popoverSize: popPanel.frame.size,
            isVertical: isVertical,
            visibleFrame: visibleFrame
        )
        if abs(nextFrame.minX - popPanel.frame.minX) > 0.5
            || abs(nextFrame.minY - popPanel.frame.minY) > 0.5
            || abs(nextFrame.width - popPanel.frame.width) > 0.5
            || abs(nextFrame.height - popPanel.frame.height) > 0.5 {
            popPanel.setFrame(nextFrame, display: true)
            popPanel.invalidateShadow()
        }
    }

    private func presentPopoverPanel(for kind: HUDPopoverKind) {
        guard let hudPanel = panel, kind != .none else { return }

        let content = FloatingHUDPopoverContentView(
            kind: kind,
            hud: self,
            capture: boundCapture,
            webcam: boundWebcam,
            i18n: boundI18n,
            services: boundServices
        )
        let hosting = NSHostingView(rootView: content)
        hosting.sizingOptions = []

        let fallback = Self.defaultPopoverSize(for: kind)
        let measured = measureIntrinsicPopoverSize(of: hosting, fixedWidth: fallback.width)
        let visibleFrame = activeVisibleFrame(for: hudPanel)
        let maxHeight = max(120, visibleFrame.height - 24)
        let resolvedSize = CGSize(
            width: fallback.width,
            height: min(measured.height >= 40 ? ceil(measured.height) : fallback.height, maxHeight)
        )
        let popFrame = HUDPanelGeometry.popoverFrame(
            anchorFrame: hudPanel.frame,
            popoverSize: resolvedSize,
            isVertical: isVertical,
            visibleFrame: visibleFrame
        )

        let popPanel = FloatingHUDPopoverPanel(
            contentRect: popFrame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        popPanel.level = .floating
        popPanel.isOpaque = false
        popPanel.backgroundColor = .clear
        popPanel.hasShadow = true
        popPanel.isMovableByWindowBackground = false
        popPanel.hidesOnDeactivate = false
        popPanel.appearance = NSAppearance(named: .darkAqua)
        popPanel.allowsToolTipsWhenApplicationIsInactive = true
        popPanel.acceptsMouseMovedEvents = true
        popPanel.ignoresMouseEvents = false
        popPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        popPanel.onCancelOperation = { [weak self] in
            Task { @MainActor in
                self?.dismissActivePopover()
            }
        }
        let cornerRadius = Self.popoverCornerRadius(for: kind)
        popPanel.contentView = OpenScreenFloatingGlassHost.makePanelRootView(
            wrapping: hosting,
            size: popFrame.size,
            cornerRadius: cornerRadius,
            tintColor: OpenScreenFloatingGlassHost.defaultFloatingPopoverTint,
            opaqueFill: Self.popoverOpaqueFill,
            opaqueBorder: Self.popoverOpaqueBorder
        )
        popPanel.setFrame(popFrame, display: false)
        OpenScreenFloatingGlassHost.syncPanelRootView(
            popPanel.contentView,
            wrapping: hosting,
            size: popFrame.size,
            cornerRadius: cornerRadius
        )
        hudPanel.addChildWindow(popPanel, ordered: .above)
        popPanel.orderFrontRegardless()
        popPanel.makeKey()
        popPanel.displayIfNeeded()
        popPanel.invalidateShadow()

        self.latestMeasuredPopoverSize = nil
        self.popoverHostingView = hosting
        self.popoverPanel = popPanel
        schedulePopoverSizeSync()
    }

    private func closePopoverPanel() {
        pendingPopoverSizeSyncTask?.cancel()
        pendingPopoverSizeSyncTask = nil
        latestMeasuredPopoverSize = nil
        guard let popPanel = popoverPanel else { return }
        if let hosting = popoverHostingView {
            OpenScreenFloatingGlassHost.detachContentView(hosting, from: popPanel.contentView)
        }
        panel?.removeChildWindow(popPanel)
        popPanel.orderOut(nil)
        popoverPanel = nil
        popoverHostingView = nil
    }

    private func refreshGlassSurfaceAppearance() {
        if let panel, let hudHostingView {
            OpenScreenFloatingGlassHost.detachContentView(hudHostingView, from: panel.contentView)
            panel.contentView = OpenScreenFloatingGlassHost.makePanelRootView(
                wrapping: hudHostingView,
                size: panel.frame.size,
                cornerRadius: Self.hudCornerRadius,
                opaqueFill: Self.hudOpaqueFill,
                opaqueBorder: Self.hudOpaqueBorder
            )
            panel.invalidateShadow()
        }
        if let popoverPanel, let popoverHostingView, activePopover != .none {
            let cornerRadius = Self.popoverCornerRadius(for: activePopover)
            OpenScreenFloatingGlassHost.detachContentView(popoverHostingView, from: popoverPanel.contentView)
            popoverPanel.contentView = OpenScreenFloatingGlassHost.makePanelRootView(
                wrapping: popoverHostingView,
                size: popoverPanel.frame.size,
                cornerRadius: cornerRadius,
                tintColor: OpenScreenFloatingGlassHost.defaultFloatingPopoverTint,
                opaqueFill: Self.popoverOpaqueFill,
                opaqueBorder: Self.popoverOpaqueBorder
            )
            OpenScreenFloatingGlassHost.syncPanelRootView(
                popoverPanel.contentView,
                wrapping: popoverHostingView,
                size: popoverPanel.frame.size,
                cornerRadius: cornerRadius
            )
            popoverPanel.displayIfNeeded()
            popoverPanel.invalidateShadow()
        }
    }

    private func stopCameraPreviewIfIdle() {
        if !boundCapture.isRecording
            && !boundCapture.captureWebcam
            && !FloatingCameraPreviewController.shared.isVisible {
            boundWebcam.stopPreview()
        }
    }

    private func installPopoverDismissMonitors() {
        if escapeMonitor == nil {
            escapeMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event -> NSEvent? in
                MainActor.assumeIsolated { () -> NSEvent? in
                    guard let self, self.isVisible, self.activePopover != .none, event.keyCode == 53 else {
                        return event
                    }
                    self.dismissActivePopover()
                    return nil
                }
            }
        }
        if globalEscapeMonitor == nil, AXIsProcessTrusted() {
            globalEscapeMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard event.keyCode == 53 else { return }
                Task { @MainActor [weak self] in
                    guard let self, self.isVisible, self.activePopover != .none else { return }
                    self.dismissActivePopover()
                }
            }
        }
        if globalMouseDownMonitor == nil {
            globalMouseDownMonitor = NSEvent.addGlobalMonitorForEvents(
                matching: [.leftMouseDown, .rightMouseDown]
            ) { [weak self] _ in
                let screenPoint = NSEvent.mouseLocation
                Task { @MainActor [weak self] in
                    self?.dismissPopoverIfClickOutside(screenPoint: screenPoint)
                }
            }
        }
        if localMouseDownMonitor == nil {
            localMouseDownMonitor = NSEvent.addLocalMonitorForEvents(
                matching: [.leftMouseDown, .rightMouseDown]
            ) { [weak self] event -> NSEvent? in
                MainActor.assumeIsolated { () -> NSEvent? in
                    guard let self, self.isVisible, self.activePopover != .none else {
                        return event
                    }
                    if event.window !== self.panel && event.window !== self.popoverPanel {
                        self.dismissPopoverIfClickOutside(screenPoint: NSEvent.mouseLocation)
                    }
                    return event
                }
            }
        }
    }

    private func removePopoverDismissMonitors() {
        if let escapeMonitor {
            NSEvent.removeMonitor(escapeMonitor)
            self.escapeMonitor = nil
        }
        if let globalEscapeMonitor {
            NSEvent.removeMonitor(globalEscapeMonitor)
            self.globalEscapeMonitor = nil
        }
        if let globalMouseDownMonitor {
            NSEvent.removeMonitor(globalMouseDownMonitor)
            self.globalMouseDownMonitor = nil
        }
        if let localMouseDownMonitor {
            NSEvent.removeMonitor(localMouseDownMonitor)
            self.localMouseDownMonitor = nil
        }
    }

    private func dismissPopoverIfClickOutside(screenPoint: NSPoint) {
        guard isVisible, activePopover != .none else { return }
        if panel?.frame.contains(screenPoint) == true {
            return
        }
        if popoverPanel?.frame.contains(screenPoint) == true {
            return
        }
        dismissActivePopover()
    }

    private func installAccessibilityObserver() {
        guard accessibilityObserver == nil else { return }
        accessibilityObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshGlassSurfaceAppearance()
            }
        }
    }

    private func removeAccessibilityObserver() {
        if let accessibilityObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(accessibilityObserver)
            self.accessibilityObserver = nil
        }
    }

    private func activeVisibleFrame(for window: NSWindow) -> CGRect {
        window.screen?.visibleFrame
            ?? NSScreen.main?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
    }

    private func isMeasuredSizeValid(_ size: CGSize, forVertical vertical: Bool) -> Bool {
        guard size.width >= 32, size.height >= 32 else { return false }
        return vertical ? (size.height > size.width) : (size.width > size.height)
    }

    private func storeMeasuredSize(_ size: CGSize, forVertical vertical: Bool) {
        if vertical {
            lastMeasuredVerticalSize = size
        } else {
            lastMeasuredHorizontalSize = size
        }
    }

    private static func defaultPopoverSize(for kind: HUDPopoverKind) -> CGSize {
        switch kind {
        case .deviceSettings:
            return CGSize(width: 360, height: 500)
        case .language:
            return CGSize(width: 224, height: 336)
        case .none:
            return .zero
        }
    }

    public static func popoverCornerRadius(for kind: HUDPopoverKind) -> CGFloat {
        switch kind {
        case .deviceSettings:
            return 16
        case .language:
            return 14
        case .none:
            return 14
        }
    }
}

/// Native AppKit drag-handle view (6-dot grip) that drags the tight floating HUD window freely
/// across the entire visible screen (and across multiple displays), clamping cleanly to the
/// screen under the cursor.
private struct HUDWindowDragHandleView: View {
    let isVertical: Bool
    let tooltip: String
    let onDragStateChanged: (Bool) -> Void
    let onDragMoved: () -> Void

    @State private var isDragging = false

    var body: some View {
        let handle = HUDDragHandleRepresentable(
            isVertical: isVertical,
            tooltip: tooltip,
            onDragStateChange: { dragging in
                isDragging = dragging
                onDragStateChanged(dragging)
            },
            onDragMoved: onDragMoved
        )
        #if compiler(>=6.0)
        if #available(macOS 15.0, *) {
            handle.pointerStyle(isDragging ? .grabActive : .grabIdle)
        } else {
            handle
        }
        #else
        handle
        #endif
    }
}

private struct HUDDragHandleRepresentable: NSViewRepresentable {
    let isVertical: Bool
    let tooltip: String
    let onDragStateChange: (Bool) -> Void
    let onDragMoved: () -> Void

    func makeNSView(context: Context) -> HUDDragHandleNSView {
        let view = HUDDragHandleNSView(frame: NSRect(x: 0, y: 0, width: 24, height: 28))
        view.isVertical = isVertical
        view.toolTip = tooltip
        view.onDragStateChange = onDragStateChange
        view.onDragMoved = onDragMoved
        return view
    }

    func updateNSView(_ nsView: HUDDragHandleNSView, context: Context) {
        nsView.isVertical = isVertical
        nsView.toolTip = tooltip
        nsView.onDragStateChange = onDragStateChange
        nsView.onDragMoved = onDragMoved
        nsView.needsDisplay = true
    }
}

private final class HUDDragHandleNSView: NSView {
    var isVertical: Bool = false
    var onDragStateChange: ((Bool) -> Void)?
    var onDragMoved: (() -> Void)?
    private var dragStartMouse: NSPoint?
    private var dragStartOrigin: NSPoint?
    private var trackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if let oldPanel = window as? HUDCursorTrackablePanel {
            oldPanel.cursorCoordinator.unregister(view: self)
        }
        if newWindow == nil, dragStartMouse != nil {
            NSCursor.pop()
            dragStartMouse = nil
            dragStartOrigin = nil
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.register(view: self) { [weak self] in
                (self?.dragStartMouse != nil) ? .grabActive : .grabIdle
            }
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: dragStartMouse != nil ? .closedHand : .openHand)
    }

    override func mouseEntered(with event: NSEvent) {
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func mouseMoved(with event: NSEvent) {
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func cursorUpdate(with event: NSEvent) {
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func mouseExited(with event: NSEvent) {
        if dragStartMouse == nil {
            if let panel = window as? HUDCursorTrackablePanel {
                panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
            } else {
                NSCursor.arrow.set()
            }
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard let window else { return }
        dragStartMouse = NSEvent.mouseLocation
        dragStartOrigin = window.frame.origin
        onDragStateChange?(true)
        NSCursor.closedHand.push()
    }

    override func mouseDragged(with event: NSEvent) {
        guard let window, let startMouse = dragStartMouse, let startOrigin = dragStartOrigin else { return }
        let current = NSEvent.mouseLocation
        let dx = current.x - startMouse.x
        let dy = current.y - startMouse.y
        let candidate = NSRect(
            x: startOrigin.x + dx,
            y: startOrigin.y + dy,
            width: window.frame.width,
            height: window.frame.height
        )

        let targetScreen = NSScreen.screens.first { $0.frame.contains(current) }
            ?? window.screen
            ?? NSScreen.main
        if let visible = targetScreen?.visibleFrame {
            let clamped = HUDPanelGeometry.clampFrame(candidate, to: visible)
            window.setFrameOrigin(clamped.origin)
        } else {
            window.setFrameOrigin(candidate.origin)
        }
        onDragMoved?()
    }

    override func mouseUp(with event: NSEvent) {
        if dragStartMouse != nil {
            NSCursor.pop()
        }
        dragStartMouse = nil
        dragStartOrigin = nil
        onDragStateChange?(false)
        window?.invalidateCursorRects(for: self)
        if let window {
            let local = convert(window.mouseLocationOutsideOfEventStream, from: nil)
            if bounds.contains(local) {
                NSCursor.openHand.set()
            } else {
                NSCursor.arrow.set()
            }
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        let dotColor = NSColor(white: 1.0, alpha: 0.78)
        dotColor.setFill()
        let cols = isVertical ? 3 : 2
        let rows = isVertical ? 2 : 3
        let dotSize: CGFloat = 3.0
        let spacing: CGFloat = 3.0
        let totalW = CGFloat(cols) * dotSize + CGFloat(cols - 1) * spacing
        let totalH = CGFloat(rows) * dotSize + CGFloat(rows - 1) * spacing
        let startX = (bounds.width - totalW) * 0.5
        let startY = (bounds.height - totalH) * 0.5
        for r in 0..<rows {
            for c in 0..<cols {
                let x = startX + CGFloat(c) * (dotSize + spacing)
                let y = startY + CGFloat(r) * (dotSize + spacing)
                NSBezierPath(ovalIn: NSRect(x: x, y: y, width: dotSize, height: dotSize)).fill()
            }
        }
    }
}

public struct FloatingHUDView: View {
    @ObservedObject var hud: FloatingHUDController
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared
    @ObservedObject var camPreview: FloatingCameraPreviewController = .shared
    @ObservedObject var notes: NotesWindowController = .shared

    private let idleFg = Color.white.opacity(0.86)
    private let titleFg = Color.white.opacity(0.96)
    private let mint = ResolvedThemePalette.brandGreen
    private let mintOn = Color(hex: "#08090d")
    private let red = Color(hex: "#f87171")
    private let amber = Color(hex: "#fbbf24")

    public var body: some View {
        let updateVersion: String? = (!updater.isManagedChannel && !capture.isRecording && !capture.isSaving)
            ? updater.preparedUpdate?.version
            : nil
        let layoutSignature = HUDPanelGeometry.contentSignature(
            isVertical: hud.isVertical,
            compactVertical: hud.compactVertical,
            captureWebcam: capture.captureWebcam,
            isRecording: capture.isRecording,
            isSaving: capture.isSaving,
            sourceTitle: sourceButtonTitle,
            updateVersion: updateVersion,
            localeCode: i18n.descriptor.shortCode
        )
        hudBar
            .fixedSize()
            .background(HUDPanelCursorTrackingRepresentable())
            .background(
                GeometryReader { proxy in
                    Color.clear
                        .preference(
                            key: HUDMeasuredBarPreferenceKey.self,
                            value: HUDMeasuredBar(size: proxy.size, signature: layoutSignature)
                        )
                }
            )
            .onPreferenceChange(HUDMeasuredBarPreferenceKey.self) { measured in
                if let measured {
                    hud.updatePanelSizeIfNeeded(measured)
                }
            }
            .onChange(of: layoutSignature) { _ in
                hud.schedulePanelSizeSync()
            }
            .environment(\.layoutDirection, i18n.layoutDirection)
            .preferredColorScheme(.dark)
    }

    private var sourceButtonTitle: String {
        let raw = capture.selectedSource?.title ?? i18n.string("hud.source")
        guard raw.count > 24 else { return raw }
        return String(raw.prefix(23)) + "…"
    }

    private var hudBar: some View {
        let locked = capture.isRecording || capture.isSaving
        let vMetrics = HUDPanelGeometry.verticalMetrics(forVisibleHeight: hud.compactVertical ? 680 : 900)
        let btnSize: CGFloat = hud.isVertical ? vMetrics.buttonSize : 34
        let recBtnSize: CGFloat = hud.isVertical ? vMetrics.recordButtonSize : 36
        let recCtrlSize: CGFloat = hud.isVertical ? vMetrics.recControlSize : 32
        let layout = hud.isVertical
            ? AnyLayout(VStackLayout(spacing: vMetrics.stackSpacing))
            : AnyLayout(HStackLayout(spacing: 5))

        return layout {
            // Drag handle (6 dots) wired directly to native NSWindow dragging
            HUDWindowDragHandleView(
                isVertical: hud.isVertical,
                tooltip: i18n.string("hud.dragBar"),
                onDragStateChanged: { hud.isDragging = $0 },
                onDragMoved: { hud.handleBarDragged() }
            )
            .frame(width: hud.isVertical ? btnSize : 24, height: hud.isVertical ? vMetrics.dragHandleHeight : 28)

            hudDivider

            // Orientation toggle (`01_hud.png` vertical capsule split)
            Button {
                hud.toggleOrientation()
            } label: {
                ZStack {
                    RoundedRectangle(cornerRadius: 4)
                        .stroke(idleFg, lineWidth: 2.0)
                        .frame(width: 11, height: 18)
                    Rectangle()
                        .fill(idleFg)
                        .frame(width: 11, height: 1.8)
                }
                .rotationEffect(.degrees(hud.isVertical ? 90 : 0))
                .frame(width: btnSize, height: btnSize)
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .hudInteractiveCursor()
            .help(i18n.string("hud.switchOrientation"))

            // Source selector button (intrinsic width, crisp monitor icon + label)
            Button {
                hud.dismissActivePopover()
                hud.onOpenSourceSelector?()
            } label: {
                HStack(spacing: 6) {
                    LucideIconView("monitor", size: hud.isVertical && vMetrics.isCompact ? 16 : 18, strokeWidth: 2.1, fallback: "display")
                    if !hud.isVertical {
                        Text(sourceButtonTitle)
                            .font(.system(size: 13.5, weight: .semibold))
                            .lineLimit(1)
                    }
                }
                .foregroundStyle(titleFg)
                .padding(.horizontal, hud.isVertical ? 0 : 14)
                .frame(minWidth: btnSize, minHeight: btnSize)
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)
            .hudInteractiveCursor(enabled: !locked)
            .help(i18n.string("hud.chooseSource"))

            hudDivider

            // System audio toggle
            hudIconButton(
                icon: capture.captureSystemAudio ? "volume-2" : "volume-x",
                fallback: capture.captureSystemAudio ? "speaker.wave.2" : "speaker.slash",
                active: capture.captureSystemAudio,
                activeFg: .white,
                size: btnSize,
                help: i18n.string("hud.systemAudio")
            ) {
                capture.captureSystemAudio.toggle()
            }
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)

            // Grouped device capsule: Mic, Camera, conditional Eye, Device Settings Gear
            let capsuleLayout = hud.isVertical
                ? AnyLayout(VStackLayout(spacing: vMetrics.capsuleSpacing))
                : AnyLayout(HStackLayout(spacing: 3))

            capsuleLayout {
                hudIconButton(
                    icon: capture.captureMicrophone ? "mic" : "mic-off",
                    fallback: capture.captureMicrophone ? "mic" : "mic.slash",
                    active: capture.captureMicrophone,
                    activeFg: mint,
                    size: btnSize,
                    help: i18n.string("hud.microphone")
                ) {
                    capture.captureMicrophone.toggle()
                }
                .disabled(locked)

                hudIconButton(
                    icon: capture.captureWebcam ? "camera" : "camera-off",
                    fallback: capture.captureWebcam ? "video" : "video.slash",
                    active: capture.captureWebcam,
                    activeFg: mint,
                    size: btnSize,
                    help: i18n.string("hud.camera")
                ) {
                    capture.captureWebcam.toggle()
                    if capture.captureWebcam {
                        webcam.startPreview()
                        FloatingCameraPreviewController.shared.show(webcam: webcam)
                    } else {
                        FloatingCameraPreviewController.shared.hide()
                        if hud.activePopover != .deviceSettings {
                            webcam.stopPreview()
                        }
                    }
                }
                .disabled(locked)

                if capture.captureWebcam {
                    hudIconButton(
                        icon: camPreview.isVisible ? "eye" : "eye-off",
                        fallback: camPreview.isVisible ? "eye" : "eye.slash",
                        active: camPreview.isVisible,
                        activeFg: .white,
                        size: btnSize,
                        help: i18n.string("hud.cameraBubble")
                    ) {
                        hud.onToggleCameraPreview?()
                    }
                }

                hudIconButton(
                    icon: "settings",
                    fallback: "gearshape",
                    active: hud.activePopover == .deviceSettings,
                    activeFg: .white,
                    size: btnSize,
                    help: i18n.string("hud.deviceSettings")
                ) {
                    hud.togglePopover(.deviceSettings)
                }
                .disabled(locked)
            }
            .padding(.horizontal, hud.isVertical ? 3 : 4)
            .padding(.vertical, 2)
            .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).stroke(Color.white.opacity(0.14), lineWidth: 1))
            .opacity(locked ? 0.5 : 1.0)

            // Editable Cursor toggle (solid green pill with filled dark arrow cursor)
            Button {
                capture.captureEditableCursor.toggle()
                hud.editableCursor = capture.captureEditableCursor
            } label: {
                StageCursorArrowShape()
                    .fill(capture.captureEditableCursor ? mintOn : idleFg)
                    .frame(width: 10, height: 15)
                    .frame(width: btnSize, height: btnSize)
                    .background(
                        capture.captureEditableCursor ? mint : Color.clear,
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                    )
                    .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)
            .hudInteractiveCursor(enabled: !locked)
            .help(i18n.string("hud.editableCursor"))

            // Record / Active Recording Stop + Timer + Pause / Restart / Cancel
            if capture.isSaving {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    if !hud.isVertical {
                        Text(i18n.string("hud.saving"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(.white)
                    }
                }
                .padding(.horizontal, hud.isVertical ? 4 : 12)
                .frame(minWidth: hud.isVertical ? btnSize : 88, minHeight: btnSize, maxHeight: btnSize)
                .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 17))
            } else if capture.isRecording {
                Button {
                    Task { _ = await capture.stopRecording() }
                } label: {
                    HStack(spacing: 6) {
                        RoundedRectangle(cornerRadius: 3)
                            .fill(capture.isPaused ? amber : red)
                            .frame(width: 11, height: 11)
                        if !hud.isVertical {
                            Text(formatElapsed(capture.elapsedSeconds))
                                .font(.system(size: 12, weight: .semibold, design: .monospaced))
                                .monospacedDigit()
                                .foregroundStyle(capture.isPaused ? amber : .white)
                        }
                    }
                    .padding(.horizontal, hud.isVertical ? 6 : 12)
                    .frame(minWidth: hud.isVertical ? btnSize : 78, minHeight: btnSize, maxHeight: btnSize)
                    .background(red.opacity(0.14), in: RoundedRectangle(cornerRadius: 17))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .hudInteractiveCursor()
                .help(i18n.string("hud.stopRecording"))

                let recControlsLayout = hud.isVertical
                    ? AnyLayout(VStackLayout(spacing: 2))
                    : AnyLayout(HStackLayout(spacing: 2))

                recControlsLayout {
                    hudIconButton(
                        icon: capture.isPaused ? "play" : "pause",
                        fallback: capture.isPaused ? "play.fill" : "pause.fill",
                        active: capture.isPaused,
                        activeFg: amber,
                        size: recCtrlSize,
                        help: capture.isPaused ? i18n.string("hud.resumeRecording") : i18n.string("hud.pauseRecording")
                    ) {
                        capture.togglePause()
                    }

                    hudIconButton(
                        icon: "rotate-ccw",
                        fallback: "arrow.counterclockwise",
                        active: false,
                        size: recCtrlSize,
                        help: i18n.string("hud.restartRecording")
                    ) {
                        Task { await capture.restartRecording() }
                    }

                    // Live mid-recording timeline marker button (`hud.marker_btn`, PR #1575)
                    let markerDisabled = capture.isPaused || capture.isSaving
                    let markerBadge = capture.markerBadgeText
                    Button {
                        _ = capture.addRecordingMarker()
                    } label: {
                        ZStack(alignment: .topTrailing) {
                            LucideIconView("bookmark", size: 15, strokeWidth: 2.0, fallback: "bookmark")
                                .foregroundStyle(capture.markerCount > 0 ? amber : idleFg)
                                .frame(width: recCtrlSize, height: recCtrlSize)
                                .background(
                                    capture.markerCount > 0 ? amber.opacity(0.14) : Color.clear,
                                    in: RoundedRectangle(cornerRadius: 9, style: .continuous)
                                )
                            if let markerBadge {
                                Text(markerBadge)
                                    .font(.system(size: 9, weight: .bold, design: .rounded))
                                    .monospacedDigit()
                                    .foregroundStyle(mintOn)
                                    .padding(.horizontal, 4)
                                    .frame(minWidth: 15, minHeight: 14)
                                    .background(amber, in: Capsule(style: .continuous))
                                    .offset(x: 3, y: -2)
                            }
                        }
                        .frame(width: recCtrlSize, height: recCtrlSize)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .disabled(markerDisabled)
                    .opacity(markerDisabled ? 0.45 : 1.0)
                    .hudInteractiveCursor(enabled: !markerDisabled)
                    .accessibilityIdentifier("hud.marker_btn")
                    .help(i18n.string("launch.tooltips.addTimelineMarker"))

                    hudIconButton(
                        icon: "trash-2",
                        fallback: "trash",
                        active: false,
                        size: recCtrlSize,
                        dangerHover: true,
                        help: i18n.string("hud.cancelRecording")
                    ) {
                        Task { await capture.cancelRecording() }
                    }
                }
            } else {
                let recordTooltip = capture.selectedSource == nil
                    ? i18n.string("hud.chooseToRecord")
                    : i18n.string("hud.record")
                // Record red dot button (36x36 circle, rgba(248,113,113,0.14), 12px dot #f87171)
                Button {
                    hud.dismissActivePopover()
                    hud.onStartCountdownAndRecord?()
                } label: {
                    Circle()
                        .fill(red)
                        .frame(width: 12, height: 12)
                        .frame(width: recBtnSize, height: recBtnSize)
                        .background(red.opacity(0.14), in: Circle())
                        .contentShape(Circle())
                }
                .buttonStyle(.osPlain)
                .hudInteractiveCursor()
                .help(recordTooltip)

                // Open Studio clapperboard
                hudIconButton(
                    icon: "clapperboard",
                    fallback: "film.stack",
                    active: false,
                    size: btnSize,
                    help: i18n.string("hud.studio")
                ) {
                    hud.dismissActivePopover()
                    hud.onOpenStudio?()
                }
            }

            // Speaker Notes (always usable even mid-take!)
            hudIconButton(
                icon: "file-text",
                fallback: "note.text",
                active: notes.isVisible,
                activeFg: .white,
                size: btnSize,
                help: i18n.string("hud.notes")
            ) {
                hud.onToggleNotes?()
            }

            hudDivider

            // Blue Update pill just before Language when idle (`manual-e2e-checklist.md:987-988`)
            if !updater.isManagedChannel, let prepared = updater.preparedUpdate, !capture.isRecording, !capture.isSaving {
                Button {
                    hud.dismissActivePopover()
                    Task { @MainActor in
                        await updater.installPreparedUpdate(i18n: i18n)
                    }
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("download", size: 14, strokeWidth: 2.2, fallback: "arrow.down.circle.fill")
                            .foregroundStyle(.white)
                        if !hud.isVertical {
                            Text("v\(prepared.version)")
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(.white)
                                .lineLimit(1)
                        }
                    }
                    .padding(.horizontal, hud.isVertical ? 0 : 9)
                    .frame(minWidth: btnSize, minHeight: btnSize)
                    .background(
                        Color(red: 0x25 / 255.0, green: 0x63 / 255.0, blue: 0xeb / 255.0),
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .hudInteractiveCursor()
                .help("Update to v\(prepared.version)")
            }

            // Language menu button
            Button {
                hud.togglePopover(.language)
            } label: {
                HStack(spacing: 5) {
                    LucideIconView("languages", size: hud.isVertical && vMetrics.isCompact ? 15 : 16, strokeWidth: 2.0, fallback: "globe")
                        .foregroundStyle(hud.activePopover == .language ? .white : idleFg)
                    if !hud.isVertical {
                        Text(i18n.descriptor.shortCode)
                            .font(.system(size: 13, weight: .bold))
                            .foregroundStyle(.white)
                    }
                }
                .padding(.horizontal, hud.isVertical ? 0 : 8)
                .frame(minWidth: btnSize, minHeight: btnSize)
                .background(
                    hud.activePopover == .language ? Color.white.opacity(0.10) : Color.clear,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            .hudInteractiveCursor()
            .help(i18n.string("hud.language"))

            hudDivider

            // Hide bar (-)
            hudIconButton(
                icon: "close",
                fallback: "minus",
                active: false,
                size: btnSize,
                useSystemSymbolOnly: true,
                help: i18n.string("hud.hideBar")
            ) {
                hud.hide()
            }

            // Quit OpenScreen (×)
            hudIconButton(
                icon: "close",
                fallback: "xmark",
                active: false,
                size: btnSize,
                dangerHover: true,
                help: i18n.string("hud.quit")
            ) {
                hud.onQuit?()
            }
        }
        .padding(.leading, hud.isVertical ? vMetrics.horizontalPadding : 13)
        .padding(.trailing, hud.isVertical ? vMetrics.horizontalPadding : 10)
        .padding(.vertical, hud.isVertical ? vMetrics.verticalPadding : 7)
        .hudArrowCursor()
    }

    private var hudDivider: some View {
        Rectangle()
            .fill(Color.white.opacity(0.16))
            .frame(width: hud.isVertical ? 22 : 1, height: hud.isVertical ? 1 : 22)
    }

    private func hudIconButton(
        icon: String,
        fallback: String,
        active: Bool,
        activeFg: Color = ResolvedThemePalette.brandGreen,
        size: CGFloat = 34,
        dangerHover: Bool = false,
        useSystemSymbolOnly: Bool = false,
        help: String,
        action: @escaping () -> Void
    ) -> some View {
        HUDHoverIconButton(
            icon: icon,
            fallback: fallback,
            active: active,
            activeFg: activeFg,
            idleFg: idleFg,
            size: size,
            dangerHover: dangerHover,
            useSystemSymbolOnly: useSystemSymbolOnly,
            helpText: help,
            action: action
        )
    }

    private func formatElapsed(_ sec: TimeInterval) -> String {
        let total = max(0, Int(sec))
        return String(format: "%02d:%02d", total / 60, total % 60)
    }
}

/// Transparent SwiftUI popover content embedded inside `FloatingHUDPopoverPanel`'s native
/// AppKit `NSGlassEffectView` / `NSVisualEffectView` root view.
private struct FloatingHUDPopoverContentView: View {
    let kind: HUDPopoverKind
    @ObservedObject var hud: FloatingHUDController
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared

    private let idleFg = Color.white.opacity(0.86)
    private let secondaryFg = Color.white.opacity(0.74)
    private let titleFg = Color.white.opacity(0.96)
    private let mint = ResolvedThemePalette.brandGreen
    private let amber = Color(hex: "#fbbf24")

    var body: some View {
        Group {
            switch kind {
            case .deviceSettings:
                deviceSettingsCard
            case .language:
                languagePopoverCard
            case .none:
                EmptyView()
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .background(HUDPanelCursorTrackingRepresentable())
        .background(
            GeometryReader { proxy in
                Color.clear
                    .preference(key: HUDMeasuredSizePreferenceKey.self, value: proxy.size)
            }
        )
        .onPreferenceChange(HUDMeasuredSizePreferenceKey.self) { measured in
            hud.updatePopoverSizeIfNeeded(measured)
        }
        .onExitCommand {
            hud.dismissActivePopover()
        }
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(.dark)
    }

    // MARK: - Device Settings Popover (`360px` card in child popover panel)

    private var deviceSettingsCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(i18n.string("hud.deviceSettings"))
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(titleFg)
                Spacer()
                Button {
                    hud.dismissActivePopover()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(idleFg)
                        .frame(width: 24, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .hudInteractiveCursor()
                .help(i18n.currentLocale.hasPrefix("fr") ? "Fermer" : "Close")
            }

            Divider().overlay(Color.white.opacity(0.14))

            // Microphone section + 12-segment green live CoreAudio VU meter
            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("hud.microphone"))
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(secondaryFg)

                if webcam.microphones.isEmpty {
                    Text(i18n.string("hud.noMic"))
                        .font(.caption)
                        .foregroundStyle(secondaryFg)
                } else {
                    ForEach(webcam.microphones) { mic in
                        let selected = webcam.selectedMicrophoneId == mic.id
                        Button {
                            webcam.selectedMicrophoneId = mic.id
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: selected ? "checkmark" : "")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(mint)
                                    .frame(width: 14)
                                Text(mic.name)
                                    .font(.system(size: 12.5, weight: selected ? .medium : .regular))
                                    .foregroundStyle(titleFg)
                                    .lineLimit(1)
                                Spacer()
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(selected ? Color.white.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .hudInteractiveCursor()
                    }
                }

                // 12-segment live green VU meter
                HStack(spacing: 4) {
                    Text(i18n.string(HUDDeviceSettingsVisibility.micLevelKey(
                        denied: webcam.micAccessDenied, level: webcam.micInputLevel
                    )))
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(secondaryFg)
                    Spacer()
                    HStack(spacing: 3) {
                        ForEach(0..<12, id: \.self) { idx in
                            let threshold = Float(idx + 1) / 12.0
                            let lit = webcam.micInputLevel >= threshold * 0.85
                            RoundedRectangle(cornerRadius: 2)
                                .fill(lit ? (idx >= 10 ? amber : mint) : Color.white.opacity(0.16))
                                .frame(width: 11, height: 6)
                        }
                    }
                }
                .padding(.top, 2)
            }

            Divider().overlay(Color.white.opacity(0.14))

            // Camera section + quality (`1080p | 1440p | 4K`, hidden when no camera is available)
            VStack(alignment: .leading, spacing: 6) {
                let showCameraControls = HUDDeviceSettingsVisibility.shouldShowCameraControls(cameraCount: webcam.cameras.count)
                HStack {
                    Text(i18n.string("hud.camera"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(secondaryFg)
                    Spacer()
                    if showCameraControls {
                        Picker("", selection: $webcam.qualityPreset) {
                            ForEach(CameraQualityPreset.allCases) { q in
                                Text(q.rawValue).tag(q)
                            }
                        }
                        .pickerStyle(.segmented)
                        .frame(width: 156)
                        .controlSize(.mini)
                        .hudInteractiveCursor()
                    }
                }

                if !showCameraControls {
                    Text(i18n.string("hud.noCam"))
                        .font(.caption)
                        .foregroundStyle(secondaryFg)
                } else {
                    ForEach(webcam.cameras) { cam in
                        let selected = webcam.selectedCameraId == cam.id
                        Button {
                            webcam.selectedCameraId = cam.id
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: selected ? "checkmark" : "")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(mint)
                                    .frame(width: 14)
                                Text(cam.name)
                                    .font(.system(size: 12.5, weight: selected ? .medium : .regular))
                                    .foregroundStyle(titleFg)
                                    .lineLimit(1)
                                Spacer()
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(selected ? Color.white.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .hudInteractiveCursor()
                    }

                    ZStack {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(Color.black.opacity(0.78))
                        if webcam.isRunning {
                            CameraPreviewLayerView(
                                session: webcam.captureSession,
                                mirrored: true,
                                cornerRadius: 10
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        } else {
                            VStack(spacing: 4) {
                                Image(systemName: "video.slash")
                                    .foregroundStyle(secondaryFg)
                                Text(i18n.string("hud.previewInactive"))
                                    .font(.caption2)
                                    .foregroundStyle(secondaryFg)
                            }
                        }
                    }
                    .frame(height: 118)
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color.white.opacity(0.14), lineWidth: 1))
                }
            }

            Divider().overlay(Color.white.opacity(0.14))

            // 3s Countdown & Auto-Zoom toggles
            HStack {
                Text(i18n.string("hud.countdown3s"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(titleFg)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { services.settings.recCountdownSec > 0 },
                    set: { enabled in
                        services.settings.recCountdownSec = enabled ? 3 : 0
                        services.saveSettings()
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(mint)
                .hudInteractiveCursor()
            }

            if capture.captureEditableCursor {
                HStack {
                    Text(i18n.string("hud.autoZoomClicks"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(titleFg)
                    Spacer()
                    Toggle("", isOn: $services.autoZoomAfterRecording)
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .tint(mint)
                        .hudInteractiveCursor()
                }
            }

            // Opt-in sanitized keystroke overlay toggle (`hud.dev.keystrokes_toggle`, PR #1633, default OFF)
            HStack {
                Text(i18n.string("hud.keystrokes"))
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(titleFg)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { services.settings.recordingPrefs.keystrokeOverlayEnabled },
                    set: { enabled in
                        services.setKeystrokeOverlayEnabled(enabled)
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(mint)
                .hudInteractiveCursor()
                .accessibilityIdentifier("hud.dev.keystrokes_toggle")
            }

            if capture.captureMicrophone {
                HStack {
                    Text(i18n.string("settings.audio.echoCancellation", fallback: "Speaker echo cancellation"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(titleFg)
                    Spacer()
                    Toggle("", isOn: $services.echoCancellationDuringRecording)
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .tint(mint)
                        .accessibilityIdentifier("hud.device.echo_cancellation")
                        .hudInteractiveCursor()
                }
                .help(i18n.string("settings.audio.echoCancellationHint", fallback: "Remove speaker bleed from your microphone without ducking system audio"))
            }

            if !updater.isManagedChannel && !capture.isRecording && !capture.isSaving {
                Button {
                    hud.dismissActivePopover()
                    updater.checkManuallyAndPresent(i18n: i18n)
                } label: {
                    HStack(spacing: 7) {
                        LucideIconView("refresh-cw", size: 13, strokeWidth: 2.0, fallback: "arrow.clockwise")
                            .foregroundStyle(titleFg)
                        Text(i18n.string("menu.checkUpdates"))
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(titleFg)
                        Spacer()
                        if updater.isChecking {
                            ProgressView().controlSize(.mini)
                        }
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(Color.white.opacity(0.10), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color.white.opacity(0.16), lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .disabled(updater.isChecking)
                .hudInteractiveCursor(enabled: !updater.isChecking)
                .help(i18n.string("menu.checkUpdates"))
            }

            HStack {
                Text("OpenScreen macOS Native")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(secondaryFg)
                Spacer()
                Text("v\(AppVersion.current)")
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(secondaryFg)
            }
        }
        .padding(14)
        .frame(width: 360)
        .hudArrowCursor()
    }

    // MARK: - Language Popover (18 locales from `openscreen-app`)

    private var languagePopoverCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(i18n.string("hud.language"))
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(titleFg)
                .padding(.horizontal, 8)
                .padding(.top, 4)

            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(LocalizationManager.supportedLocales) { loc in
                        let selected = i18n.currentLocale == loc.code
                        Button {
                            i18n.currentLocale = loc.code
                            hud.dismissActivePopover()
                        } label: {
                            HStack {
                                Image(systemName: selected ? "checkmark" : "")
                                    .font(.system(size: 11, weight: .bold))
                                    .foregroundStyle(mint)
                                    .frame(width: 14)
                                Text(loc.nativeName)
                                    .font(.system(size: 12.5, weight: selected ? .medium : .regular))
                                    .foregroundStyle(titleFg)
                                Spacer()
                                Text(loc.shortCode)
                                    .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                                    .foregroundStyle(secondaryFg)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(selected ? Color.white.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .hudInteractiveCursor()
                    }
                }
            }
            .frame(maxHeight: 290)
        }
        .padding(8)
        .frame(width: 224)
        .hudArrowCursor()
    }
}

/// Full-panel `.activeAlways` tracking surface driving `HUDPanelCursorCoordinator` so hovering
/// the floating `.nonactivatingPanel` HUD updates `NSCursor` reliably even when another app is frontmost.
private final class HUDPanelCursorTrackingNSView: NSView {
    private var trackingArea: NSTrackingArea?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor
        layer?.isOpaque = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        guard let panel = window as? HUDCursorTrackablePanel else { return }
        panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
    }

    override func mouseMoved(with event: NSEvent) {
        guard let panel = window as? HUDCursorTrackablePanel else { return }
        panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
    }

    override func cursorUpdate(with event: NSEvent) {
        guard let panel = window as? HUDCursorTrackablePanel else { return }
        panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
    }

    override func mouseExited(with event: NSEvent) {
        guard let panel = window as? HUDCursorTrackablePanel else { return }
        panel.cursorCoordinator.resetOnPanelExit(in: panel)
    }
}

private struct HUDPanelCursorTrackingRepresentable: NSViewRepresentable {
    func makeNSView(context: Context) -> HUDPanelCursorTrackingNSView {
        HUDPanelCursorTrackingNSView(frame: .zero)
    }

    func updateNSView(_ nsView: HUDPanelCursorTrackingNSView, context: Context) {}
}

/// Non-hit-testing AppKit `.activeAlways` cursor region registered with `HUDPanelCursorCoordinator`
/// so floating `.nonactivatingPanel` HUD buttons update `NSCursor` reliably even when OpenScreen is NOT active.
private final class HUDActiveAlwaysCursorNSView: NSView {
    var cursorKind: OSCursorKind = .default {
        didSet {
            if oldValue != cursorKind {
                window?.invalidateCursorRects(for: self)
                if let panel = window as? HUDCursorTrackablePanel {
                    let pt = panel.mouseLocationOutsideOfEventStream
                    if bounds.contains(convert(pt, from: nil)) {
                        panel.cursorCoordinator.applyCursor(atWindowPoint: pt, in: panel)
                    }
                }
            }
        }
    }
    private var trackingArea: NSTrackingArea?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor
        layer?.isOpaque = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if let oldPanel = window as? HUDCursorTrackablePanel {
            oldPanel.cursorCoordinator.unregister(view: self)
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.register(view: self) { [weak self] in
                self?.cursorKind ?? .default
            }
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .cursorUpdate, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: cursorKind.legacyNSCursor)
    }

    override func mouseEntered(with event: NSEvent) {
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
        } else {
            cursorKind.legacyNSCursor.set()
        }
    }

    override func mouseMoved(with event: NSEvent) {
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
        } else if cursorKind != .default {
            cursorKind.legacyNSCursor.set()
        }
    }

    override func cursorUpdate(with event: NSEvent) {
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
        } else if cursorKind != .default {
            cursorKind.legacyNSCursor.set()
        }
    }

    override func mouseExited(with event: NSEvent) {
        if let panel = window as? HUDCursorTrackablePanel {
            panel.cursorCoordinator.applyCursor(atWindowPoint: event.locationInWindow, in: panel)
        } else if cursorKind != .default {
            NSCursor.arrow.set()
        }
    }
}

private struct HUDActiveAlwaysCursorRepresentable: NSViewRepresentable {
    let kind: OSCursorKind

    func makeNSView(context: Context) -> HUDActiveAlwaysCursorNSView {
        let view = HUDActiveAlwaysCursorNSView(frame: .zero)
        view.cursorKind = kind
        return view
    }

    func updateNSView(_ nsView: HUDActiveAlwaysCursorNSView, context: Context) {
        nsView.cursorKind = kind
    }
}

private struct HUDActiveCursorModifier: ViewModifier {
    let kind: OSCursorKind
    let enabled: Bool

    @Environment(\.isEnabled) private var envEnabled

    private var resolvedKind: OSCursorKind {
        OSCursorKind.resolved(
            kind,
            enabled: enabled,
            environmentEnabled: kind != .default ? envEnabled : true
        )
    }

    func body(content: Content) -> some View {
        let target = resolvedKind
        content
            .background(HUDActiveAlwaysCursorRepresentable(kind: target))
            .osCursor(target, enabled: target != .default)
    }
}

private extension View {
    func hudInteractiveCursor(enabled: Bool = true) -> some View {
        modifier(HUDActiveCursorModifier(kind: .interactive, enabled: enabled))
    }

    func hudArrowCursor() -> some View {
        // Keep arrow enforcement inside HUDPanelCursorCoordinator without wrapping child buttons
        // in an outer SwiftUI `.pointerStyle(.default)` that could affect native `.help()` tooltips.
        background(HUDActiveAlwaysCursorRepresentable(kind: .default))
    }
}

private struct HUDHoverIconButton: View {
    let icon: String
    let fallback: String
    let active: Bool
    let activeFg: Color
    let idleFg: Color
    let size: CGFloat
    let dangerHover: Bool
    let useSystemSymbolOnly: Bool
    let helpText: String
    let action: () -> Void

    @Environment(\.isEnabled) private var isEnabled
    @State private var hovered = false

    var body: some View {
        let iconSize: CGFloat = size <= 30 ? 15 : 17
        Button(action: action) {
            Group {
                if useSystemSymbolOnly {
                    Image(systemName: fallback)
                        .font(.system(size: size <= 30 ? 12.5 : 14, weight: .semibold))
                } else {
                    LucideIconView(icon, size: iconSize, strokeWidth: 2.0, fallback: fallback)
                }
            }
            .foregroundStyle(
                hovered && isEnabled && dangerHover ? Color(hex: "#f87171") :
                (active ? activeFg : (hovered && isEnabled ? Color(hex: "#f5f7fa") : idleFg))
            )
            .frame(width: size, height: size)
            .background(
                hovered && isEnabled
                    ? (dangerHover ? Color(hex: "#f87171").opacity(0.16) : Color.white.opacity(0.08))
                    : Color.clear,
                in: RoundedRectangle(cornerRadius: 10, style: .continuous)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.osPlain)
        .onHover { isHovering in
            hovered = isHovering
        }
        .hudInteractiveCursor(enabled: isEnabled)
        .help(helpText)
    }
}
