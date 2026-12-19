import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Pure click-through geometry tester for the floating HUD panel.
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

/// Pure, testable geometry calculator for horizontal and vertical HUD panel sizing & clamping.
public enum HUDPanelGeometry {
    public static let horizontalPanelSize = CGSize(width: 906, height: 694)
    public static let verticalPanelSize = CGSize(width: 492, height: 694)

    public static func panelSize(isVertical: Bool) -> CGSize {
        isVertical ? verticalPanelSize : horizontalPanelSize
    }

    public static func initialFrame(isVertical: Bool, visibleFrame: CGRect) -> CGRect {
        let size = panelSize(isVertical: isVertical)
        let clampedW = min(size.width, visibleFrame.width)
        let clampedH = min(size.height, visibleFrame.height)
        let originX: CGFloat
        let originY: CGFloat
        if isVertical {
            originX = visibleFrame.maxX - clampedW - 12
            originY = visibleFrame.midY - clampedH * 0.5
        } else {
            originX = visibleFrame.midX - clampedW * 0.5
            originY = visibleFrame.minY + 4
        }
        return clampFrame(
            CGRect(x: originX, y: originY, width: clampedW, height: clampedH),
            to: visibleFrame
        )
    }

    public static func transitionedFrame(
        from currentFrame: CGRect,
        toVertical: Bool,
        visibleFrame: CGRect
    ) -> CGRect {
        let size = panelSize(isVertical: toVertical)
        let clampedW = min(size.width, visibleFrame.width)
        let clampedH = min(size.height, visibleFrame.height)
        let originX: CGFloat
        let originY: CGFloat
        if toVertical {
            originX = visibleFrame.maxX - clampedW - 12
            originY = visibleFrame.midY - clampedH * 0.5
        } else {
            originX = currentFrame.midX - clampedW * 0.5
            originY = visibleFrame.minY + 4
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

public final class FloatingHUDPanel: NSPanel {
    public override var canBecomeKey: Bool { true }
    public override var canBecomeMain: Bool { false }
    public var onCancelOperation: (() -> Void)?

    public override func cancelOperation(_ sender: Any?) {
        onCancelOperation?()
    }
}

public enum HUDPopoverKind: Equatable, Sendable {
    case none
    case deviceSettings
    case language
}

@MainActor
public final class FloatingHUDController: ObservableObject {
    public static let shared = FloatingHUDController()

    @Published public var isVertical: Bool = false
    @Published public var editableCursor: Bool = true {
        didSet {
            NativeScreenCaptureManager.shared.captureEditableCursor = editableCursor
        }
    }
    @Published public var isVisible: Bool = false
    @Published public var activePopover: HUDPopoverKind = .none

    public private(set) var panel: FloatingHUDPanel?
    private var cursorPollTimer: Timer?
    private var escapeMonitor: Any?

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

    public func show(
        capture: NativeScreenCaptureManager = .shared,
        webcam: WebcamCaptureManager = .shared,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared
    ) {
        if panel == nil {
            let content = FloatingHUDView(
                hud: self,
                capture: capture,
                webcam: webcam,
                i18n: i18n,
                services: services
            )
            let hosting = NSHostingController(rootView: content)
            hosting.sizingOptions = []
            let screenFrame = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let initial = HUDPanelGeometry.initialFrame(isVertical: isVertical, visibleFrame: screenFrame)
            hosting.preferredContentSize = initial.size
            hosting.view.frame = NSRect(origin: .zero, size: initial.size)

            let hudPanel = FloatingHUDPanel(
                contentRect: initial,
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            hudPanel.level = .floating
            hudPanel.isOpaque = false
            hudPanel.backgroundColor = .clear
            hudPanel.hasShadow = false
            hudPanel.isMovableByWindowBackground = false
            hudPanel.appearance = NSAppearance(named: .darkAqua)
            hudPanel.onCancelOperation = { [weak self] in
                Task { @MainActor in
                    self?.dismissActivePopover()
                }
            }
            // Multi-Spaces + Fullscreen auxiliary. Never set `sharingType = .none` (macOS 26+ Tahoe bug);
            // instead pass `windowNumber` to `SCContentFilter(excludingWindows:)`.
            hudPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            hudPanel.contentViewController = hosting
            hudPanel.setFrame(initial, display: false)
            hudPanel.ignoresMouseEvents = true
            self.panel = hudPanel
        }

        if editableCursor != capture.captureEditableCursor {
            editableCursor = capture.captureEditableCursor
        }
        panel?.orderFrontRegardless()
        isVisible = true
        startCursorHitTestPoll()
        installEscapeMonitor()
    }

    public func hide() {
        dismissActivePopover()
        if !NativeScreenCaptureManager.shared.isRecording && !FloatingCameraPreviewController.shared.isVisible {
            WebcamCaptureManager.shared.stopPreview()
        }
        stopCursorHitTestPoll()
        removeEscapeMonitor()
        panel?.orderOut(nil)
        isVisible = false
    }

    public func dismissActivePopover() {
        guard activePopover != .none else { return }
        let wasDeviceSettings = activePopover == .deviceSettings
        activePopover = .none
        WebcamCaptureManager.shared.stopMicLevelMetering()
        if wasDeviceSettings {
            stopCameraPreviewIfIdle()
        }
        updateClickThroughState()
    }

    public func toggleOrientation() {
        dismissActivePopover()
        isVertical.toggle()
        if let panel {
            let visibleFrame = panel.screen?.visibleFrame
                ?? NSScreen.main?.visibleFrame
                ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let nextFrame = HUDPanelGeometry.transitionedFrame(
                from: panel.frame,
                toVertical: isVertical,
                visibleFrame: visibleFrame
            )
            panel.contentViewController?.preferredContentSize = nextFrame.size
            panel.contentViewController?.view.frame = NSRect(origin: .zero, size: nextFrame.size)
            panel.setFrame(nextFrame, display: true)
            updateClickThroughState()
        }
    }

    private func stopCameraPreviewIfIdle() {
        if !NativeScreenCaptureManager.shared.isRecording
            && !NativeScreenCaptureManager.shared.captureWebcam
            && !FloatingCameraPreviewController.shared.isVisible {
            WebcamCaptureManager.shared.stopPreview()
        }
    }

    public func togglePopover(_ kind: HUDPopoverKind) {
        if activePopover == kind {
            dismissActivePopover()
        } else {
            let wasDeviceSettings = activePopover == .deviceSettings
            activePopover = kind
            if kind == .deviceSettings {
                WebcamCaptureManager.shared.refreshDevices()
                WebcamCaptureManager.shared.startMicLevelMetering()
                if NativeScreenCaptureManager.shared.captureWebcam || !WebcamCaptureManager.shared.cameras.isEmpty {
                    WebcamCaptureManager.shared.startPreview()
                }
            } else {
                WebcamCaptureManager.shared.stopMicLevelMetering()
                if wasDeviceSettings {
                    stopCameraPreviewIfIdle()
                }
            }
            panel?.makeKey()
            updateClickThroughState()
        }
    }

    private func installEscapeMonitor() {
        guard escapeMonitor == nil else { return }
        escapeMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.isVisible, self.activePopover != .none, event.keyCode == 53 else {
                return event
            }
            self.dismissActivePopover()
            return nil
        }
    }

    private func removeEscapeMonitor() {
        if let escapeMonitor {
            NSEvent.removeMonitor(escapeMonitor)
            self.escapeMonitor = nil
        }
    }

    private func startCursorHitTestPoll() {
        cursorPollTimer?.invalidate()
        cursorPollTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 31.25, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.updateClickThroughState()
            }
        }
    }

    private func stopCursorHitTestPoll() {
        cursorPollTimer?.invalidate()
        cursorPollTimer = nil
    }

    public func updateClickThroughState() {
        guard let panel, panel.isVisible else { return }
        let screenPoint = NSEvent.mouseLocation
        let windowPoint = CGPoint(
            x: screenPoint.x - panel.frame.minX,
            y: screenPoint.y - panel.frame.minY
        )

        var rects: [CGRect] = []
        let barSize: CGSize
        if isVertical {
            barSize = CGSize(width: NativeScreenCaptureManager.shared.isRecording ? 92 : 66, height: 590)
        } else {
            barSize = CGSize(width: NativeScreenCaptureManager.shared.isRecording ? 790 : 720, height: 64)
        }
        let barRect = HUDHitTester.interactiveBarRect(panelSize: panel.frame.size, barSize: barSize, isVertical: isVertical)
        rects.append(barRect.insetBy(dx: -8, dy: -8))

        switch activePopover {
        case .deviceSettings:
            let popW: CGFloat = 372
            let popH: CGFloat = 595
            if isVertical {
                let popX = max(8, barRect.minX - popW - 10)
                let popY = max(12, (panel.frame.height - popH) * 0.5)
                rects.append(CGRect(x: popX, y: popY, width: popW, height: popH))
            } else {
                let popX = max(8, (panel.frame.width - popW) * 0.5)
                let popY = barRect.maxY + 6
                rects.append(CGRect(x: popX, y: popY, width: popW, height: popH))
            }
        case .language:
            let popW: CGFloat = 240
            let popH: CGFloat = 360
            if isVertical {
                let popX = max(8, barRect.minX - popW - 10)
                let popY = max(12, (panel.frame.height - popH) * 0.5)
                rects.append(CGRect(x: popX, y: popY, width: popW, height: popH))
            } else {
                let popX = min(panel.frame.width - popW - 12, barRect.maxX - popW - 60)
                let popY = barRect.maxY + 6
                rects.append(CGRect(x: popX, y: popY, width: popW, height: popH))
            }
        case .none:
            break
        }

        let hit = HUDHitTester.shouldAcceptMouseEvents(windowPoint: windowPoint, interactiveRects: rects)
        if panel.ignoresMouseEvents == hit {
            panel.ignoresMouseEvents = !hit
        }
    }
}

/// Native AppKit drag-handle view (6-dot grip) that genuinely drags the borderless floating HUD
/// window via mouse events and clamps the panel inside the active screen's `visibleFrame`.
private struct HUDWindowDragHandleView: NSViewRepresentable {
    let isVertical: Bool
    let tooltip: String
    let onHoverChange: (Bool) -> Void

    func makeNSView(context: Context) -> HUDDragHandleNSView {
        let view = HUDDragHandleNSView(frame: NSRect(x: 0, y: 0, width: 24, height: 28))
        view.isVertical = isVertical
        view.toolTip = tooltip
        view.onHoverChange = onHoverChange
        return view
    }

    func updateNSView(_ nsView: HUDDragHandleNSView, context: Context) {
        nsView.isVertical = isVertical
        nsView.toolTip = tooltip
        nsView.onHoverChange = onHoverChange
        nsView.needsDisplay = true
    }
}

private final class HUDDragHandleNSView: NSView {
    var isVertical: Bool = false
    var onHoverChange: ((Bool) -> Void)?
    private var dragStartMouse: NSPoint?
    private var dragStartOrigin: NSPoint?
    private var trackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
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
        onHoverChange?(true)
    }

    override func mouseExited(with event: NSEvent) {
        onHoverChange?(false)
    }

    override func mouseDown(with event: NSEvent) {
        guard let window else { return }
        dragStartMouse = NSEvent.mouseLocation
        dragStartOrigin = window.frame.origin
        NSCursor.closedHand.push()
    }

    override func mouseDragged(with event: NSEvent) {
        guard let window, let startMouse = dragStartMouse, let startOrigin = dragStartOrigin else { return }
        let current = NSEvent.mouseLocation
        let dx = current.x - startMouse.x
        let dy = current.y - startMouse.y
        var nextOrigin = NSPoint(x: startOrigin.x + dx, y: startOrigin.y + dy)

        if let visible = window.screen?.visibleFrame ?? NSScreen.main?.visibleFrame {
            // Keep the bar portion comfortably reachable within screen bounds.
            let minX = visible.minX - (isVertical ? window.frame.width - 76 : 120)
            let maxX = visible.maxX - 76
            let minY = visible.minY - (isVertical ? 120 : 12)
            let maxY = visible.maxY - 84
            nextOrigin.x = min(max(nextOrigin.x, minX), maxX)
            nextOrigin.y = min(max(nextOrigin.y, minY), maxY)
        }
        window.setFrameOrigin(nextOrigin)
    }

    override func mouseUp(with event: NSEvent) {
        if dragStartMouse != nil {
            NSCursor.pop()
        }
        dragStartMouse = nil
        dragStartOrigin = nil
        window?.invalidateCursorRects(for: self)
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

    @State private var hoveredTooltip: String?

    private let barBg = Color(hex: "#14171c")
    private let barBorder = Color(hex: "#242932")
    private let popoverBg = Color(hex: "#1a1e25")
    private let idleFg = Color.white.opacity(0.86)
    private let secondaryFg = Color.white.opacity(0.74)
    private let titleFg = Color.white.opacity(0.96)
    private let mint = Color(hex: "#10b981")
    private let mintOn = Color(hex: "#08090d")
    private let red = Color(hex: "#f87171")
    private let amber = Color(hex: "#fbbf24")

    public var body: some View {
        let panelSize = HUDPanelGeometry.panelSize(isVertical: hud.isVertical)
        ZStack(alignment: hud.isVertical ? .trailing : .bottom) {
            Color.clear

            // Keep hudBar, popovers, and hover tooltip strictly OUTSIDE any shared GlassEffectContainer
            // so moving the pointer across buttons never resizes or shifts a merged glass backing rect.
            if hud.isVertical {
                HStack(alignment: .center, spacing: 10) {
                    Spacer(minLength: 0)

                    if hud.activePopover == .deviceSettings {
                        deviceSettingsCard
                            .transition(.opacity.combined(with: .move(edge: .trailing)))
                    } else if hud.activePopover == .language {
                        languagePopoverCard
                            .transition(.opacity.combined(with: .move(edge: .trailing)))
                    } else if let tip = hoveredTooltip, !tip.isEmpty {
                        hudTooltipPill(tip)
                            .allowsHitTesting(false)
                    }

                    hudBar
                        .padding(.trailing, 16)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
            } else {
                VStack(spacing: 10) {
                    Spacer(minLength: 0)

                    if hud.activePopover == .deviceSettings {
                        deviceSettingsCard
                            .transition(.opacity.combined(with: .move(edge: .bottom)))
                    } else if hud.activePopover == .language {
                        languagePopoverCard
                            .transition(.opacity.combined(with: .move(edge: .bottom)))
                    } else if let tip = hoveredTooltip, !tip.isEmpty {
                        hudTooltipPill(tip)
                            .allowsHitTesting(false)
                    }

                    hudBar
                        .padding(.bottom, 20)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            }
        }
        .frame(width: panelSize.width, height: panelSize.height)
        .preferredColorScheme(.dark)
    }

    private func hudTooltipPill(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(titleFg)
            .padding(.horizontal, 11)
            .padding(.vertical, 5)
            .background(
                Color(red: 0.08, green: 0.10, blue: 0.14).opacity(0.92),
                in: Capsule(style: .continuous)
            )
            .overlay(Capsule(style: .continuous).strokeBorder(Color.white.opacity(0.20), lineWidth: 1))
            .shadow(color: .black.opacity(0.40), radius: 8, y: 3)
    }

    private func trackTooltip(_ text: String) -> (Bool) -> Void {
        { hovering in
            if hovering {
                hoveredTooltip = text
            } else if hoveredTooltip == text {
                hoveredTooltip = nil
            }
        }
    }

    private var hudBar: some View {
        let locked = capture.isRecording || capture.isSaving
        let layout = hud.isVertical
            ? AnyLayout(VStackLayout(spacing: 5))
            : AnyLayout(HStackLayout(spacing: 5))

        return layout {
            // Drag handle (6 dots) wired directly to native NSWindow dragging
            HUDWindowDragHandleView(
                isVertical: hud.isVertical,
                tooltip: i18n.string("hud.dragBar"),
                onHoverChange: trackTooltip(i18n.string("hud.dragBar"))
            )
            .frame(width: hud.isVertical ? 28 : 24, height: hud.isVertical ? 24 : 28)
            .help(i18n.string("hud.dragBar"))

            hudDivider

            // Orientation toggle (`01_hud.png` vertical capsule split)
            Button {
                hoveredTooltip = nil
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
                .frame(width: 34, height: 34)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover(perform: trackTooltip(i18n.string("hud.switchOrientation")))
            .help(i18n.string("hud.switchOrientation"))

            // Source selector button (intrinsic width, crisp monitor icon + label)
            Button {
                hud.dismissActivePopover()
                hud.onOpenSourceSelector?()
            } label: {
                HStack(spacing: 6) {
                    LucideIconView("monitor", size: 18, strokeWidth: 2.1, fallback: "display")
                    if !hud.isVertical {
                        Text(capture.selectedSource?.title ?? i18n.string("hud.source"))
                            .font(.system(size: 13.5, weight: .semibold))
                            .lineLimit(1)
                    }
                }
                .foregroundStyle(titleFg)
                .padding(.horizontal, hud.isVertical ? 0 : 14)
                .frame(minWidth: 34, minHeight: 34)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)
            .onHover(perform: trackTooltip(i18n.string("hud.chooseSource")))
            .help(i18n.string("hud.chooseSource"))

            hudDivider

            // System audio toggle
            hudIconButton(
                icon: capture.captureSystemAudio ? "volume-2" : "volume-x",
                fallback: capture.captureSystemAudio ? "speaker.wave.2" : "speaker.slash",
                active: capture.captureSystemAudio,
                activeFg: .white,
                help: i18n.string("hud.systemAudio")
            ) {
                capture.captureSystemAudio.toggle()
            }
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)

            // Grouped device capsule: Mic, Camera, conditional Eye, Device Settings Gear
            let capsuleLayout = hud.isVertical
                ? AnyLayout(VStackLayout(spacing: 2))
                : AnyLayout(HStackLayout(spacing: 3))

            capsuleLayout {
                hudIconButton(
                    icon: capture.captureMicrophone ? "mic" : "mic-off",
                    fallback: capture.captureMicrophone ? "mic" : "mic.slash",
                    active: capture.captureMicrophone,
                    activeFg: mint,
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
                    help: i18n.string("hud.deviceSettings")
                ) {
                    hud.togglePopover(.deviceSettings)
                }
                .disabled(locked)
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 2)
            .background(Color.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).stroke(Color.white.opacity(0.14), lineWidth: 1))
            .opacity(locked ? 0.5 : 1.0)

            // Editable Cursor toggle (solid mint #10b981 pill with filled dark arrow cursor)
            Button {
                capture.captureEditableCursor.toggle()
                hud.editableCursor = capture.captureEditableCursor
            } label: {
                StageCursorArrowShape()
                    .fill(capture.captureEditableCursor ? mintOn : idleFg)
                    .frame(width: 10, height: 15)
                    .frame(width: 34, height: 34)
                    .background(
                        capture.captureEditableCursor ? mint : Color.clear,
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                    )
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(locked ? 0.5 : 1.0)
            .disabled(locked)
            .onHover(perform: trackTooltip(i18n.string("hud.editableCursor")))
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
                .padding(.horizontal, hud.isVertical ? 6 : 12)
                .frame(minWidth: hud.isVertical ? 36 : 88, minHeight: 34, maxHeight: 34)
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
                    .padding(.horizontal, hud.isVertical ? 8 : 12)
                    .frame(minWidth: hud.isVertical ? 36 : 78, minHeight: 34, maxHeight: 34)
                    .background(red.opacity(0.14), in: RoundedRectangle(cornerRadius: 17))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onHover(perform: trackTooltip(i18n.string("hud.stopRecording")))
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
                        size: 32,
                        help: capture.isPaused ? i18n.string("hud.resumeRecording") : i18n.string("hud.pauseRecording")
                    ) {
                        capture.togglePause()
                    }

                    hudIconButton(
                        icon: "rotate-ccw",
                        fallback: "arrow.counterclockwise",
                        active: false,
                        size: 32,
                        help: i18n.string("hud.restartRecording")
                    ) {
                        Task { await capture.restartRecording() }
                    }

                    hudIconButton(
                        icon: "trash-2",
                        fallback: "trash",
                        active: false,
                        size: 32,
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
                        .frame(width: 36, height: 36)
                        .background(red.opacity(0.14), in: Circle())
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .onHover(perform: trackTooltip(recordTooltip))
                .help(recordTooltip)

                // Open Studio clapperboard
                hudIconButton(
                    icon: "clapperboard",
                    fallback: "film.stack",
                    active: false,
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
                    .frame(minWidth: 34, minHeight: 34)
                    .background(
                        Color(red: 0x25 / 255.0, green: 0x63 / 255.0, blue: 0xeb / 255.0),
                        in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onHover(perform: trackTooltip("Update to v\(prepared.version)"))
                .help("Update to v\(prepared.version)")
            }

            // Language menu button
            Button {
                hud.togglePopover(.language)
            } label: {
                HStack(spacing: 5) {
                    LucideIconView("languages", size: 16, strokeWidth: 2.0, fallback: "globe")
                        .foregroundStyle(hud.activePopover == .language ? .white : idleFg)
                    if !hud.isVertical {
                        Text(i18n.descriptor.shortCode)
                            .font(.system(size: 13, weight: .bold))
                            .foregroundStyle(.white)
                    }
                }
                .padding(.horizontal, hud.isVertical ? 0 : 8)
                .frame(minWidth: 34, minHeight: 34)
                .background(
                    hud.activePopover == .language ? Color.white.opacity(0.10) : Color.clear,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover(perform: trackTooltip(i18n.string("hud.language")))
            .help(i18n.string("hud.language"))

            hudDivider

            // Hide bar (-)
            hudIconButton(
                icon: "close",
                fallback: "minus",
                active: false,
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
                dangerHover: true,
                help: i18n.string("hud.quit")
            ) {
                hud.onQuit?()
            }
        }
        .padding(.leading, hud.isVertical ? 7 : 13)
        .padding(.trailing, hud.isVertical ? 7 : 10)
        .padding(.vertical, hud.isVertical ? 9 : 7)
        .openScreenGlassSurface(
            .floatingHud,
            cornerRadius: 17,
            isDark: true,
            solidFill: barBg,
            solidBorder: barBorder,
            shadowRadius: 18,
            shadowY: 8
        )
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
        activeFg: Color = Color(hex: "#10b981"),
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
            onHoverChange: trackTooltip(help),
            action: action
        )
    }

    // MARK: - Device Settings Popover (`360px` card above/beside HUD bar)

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
                .buttonStyle(.plain)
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
                        }
                        .buttonStyle(.plain)
                    }
                }

                // 12-segment live green VU meter
                HStack(spacing: 4) {
                    Text(i18n.string("hud.inputLevel"))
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

            // Camera section + quality (`1080p | 1440p | 4K`, default `4K`) + live 16:9 mirrored AVCaptureSession preview
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(i18n.string("hud.camera"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(secondaryFg)
                    Spacer()
                    Picker("", selection: $webcam.qualityPreset) {
                        ForEach(CameraQualityPreset.allCases) { q in
                            Text(q.rawValue).tag(q)
                        }
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 156)
                    .controlSize(.mini)
                }

                if webcam.cameras.isEmpty {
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
                        }
                        .buttonStyle(.plain)
                    }
                }

                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Color.black.opacity(0.78))
                    if webcam.isRunning {
                        CameraPreviewLayerView(session: webcam.captureSession, mirrored: true)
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
                }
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
                .buttonStyle(.plain)
                .disabled(updater.isChecking)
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
        .openScreenGlassSurface(
            .floatingHud,
            cornerRadius: 15,
            isDark: true,
            solidFill: popoverBg,
            solidBorder: Color.white.opacity(0.10),
            shadowRadius: 22,
            shadowY: 10
        )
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
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .frame(maxHeight: 290)
        }
        .padding(8)
        .frame(width: 224)
        .openScreenGlassSurface(
            .floatingHud,
            cornerRadius: 14,
            isDark: true,
            solidFill: popoverBg,
            solidBorder: Color.white.opacity(0.10),
            shadowRadius: 20,
            shadowY: 8
        )
    }

    private func formatElapsed(_ sec: TimeInterval) -> String {
        let total = max(0, Int(sec))
        return String(format: "%02d:%02d", total / 60, total % 60)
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
    let onHoverChange: (Bool) -> Void
    let action: () -> Void

    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Group {
                if useSystemSymbolOnly {
                    Image(systemName: fallback)
                        .font(.system(size: 14, weight: .semibold))
                } else {
                    LucideIconView(icon, size: 17, strokeWidth: 2.0, fallback: fallback)
                }
            }
            .foregroundStyle(
                hovered && dangerHover ? Color(hex: "#f87171") :
                (active ? activeFg : (hovered ? Color(hex: "#f5f7fa") : idleFg))
            )
            .frame(width: size, height: size)
            .background(
                hovered
                    ? (dangerHover ? Color(hex: "#f87171").opacity(0.16) : Color.white.opacity(0.08))
                    : Color.clear,
                in: RoundedRectangle(cornerRadius: 10, style: .continuous)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { isHovering in
            hovered = isHovering
            onHoverChange(isHovering)
        }
        .help(helpText)
    }
}
