import AppKit
import ApplicationServices
import Combine
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public struct SourceSelectorView: View {
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var i18n: LocalizationManager
    @State private var activeTab: CaptureSourceDescriptor.Kind = .display
    public var onSelectAndClose: (CaptureSourceDescriptor?) -> Void

    @MainActor
    public init(
        capture: NativeScreenCaptureManager = .shared,
        i18n: LocalizationManager = .shared,
        onSelectAndClose: @escaping (CaptureSourceDescriptor?) -> Void
    ) {
        self.capture = capture
        self.i18n = i18n
        self.onSelectAndClose = onSelectAndClose
    }

    private var screenCount: Int {
        capture.availableSources.filter { $0.kind == .display }.count
    }

    private var windowCount: Int {
        capture.availableSources.filter { $0.kind == .window }.count
    }

    private var filteredSources: [CaptureSourceDescriptor] {
        capture.availableSources.filter { $0.kind == activeTab }
    }

    public var body: some View {
        VStack(spacing: 14) {
            HStack {
                Text(i18n.string("rec.picker.title"))
                    .font(.headline)
                Spacer()
                if PermissionsManager.usesSystemPickerByDefault() {
                    Button(i18n.string("rec.picker.useSystem")) {
                        capture.presentSystemContentPicker()
                        onSelectAndClose(capture.selectedSource)
                    }
                    .buttonStyle(.osBordered)
                }
                Button {
                    Task { await capture.refreshShareableSources() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.osBorderless)
                .help(i18n.string("rec.picker.refreshHint"))
            }

            Picker(i18n.string("rec.picker.type"), selection: $activeTab) {
                Text("\(i18n.string("rec.picker.screens")) (\(screenCount))").tag(CaptureSourceDescriptor.Kind.display)
                Text("\(i18n.string("rec.picker.windows")) (\(windowCount))").tag(CaptureSourceDescriptor.Kind.window)
            }
            .pickerStyle(.segmented)
            .osInteractiveCursor()

            if filteredSources.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "rectangle.dashed")
                        .font(.largeTitle)
                        .foregroundStyle(.secondary)
                    if let reason = capture.lastError {
                        Text(reason)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                        Button(i18n.string("rec.picker.permissions")) {
                            PermissionsWindowController.shared.show()
                        }
                        .buttonStyle(.osBordered)
                    } else {
                        Text(i18n.string("rec.picker.empty"))
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                    Button(i18n.string("rec.picker.refresh")) {
                        Task { await capture.refreshShareableSources() }
                    }
                    .buttonStyle(.osBordered)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 184), spacing: 12)], spacing: 12) {
                        ForEach(filteredSources) { source in
                            let selected = capture.selectedSource?.id == source.id
                            Button {
                                capture.selectedSource = source
                            } label: {
                                VStack(alignment: .leading, spacing: 6) {
                                    ZStack {
                                        RoundedRectangle(cornerRadius: 8)
                                            .fill(Color.black.opacity(0.35))
                                            .frame(height: 102)
                                        if let thumb = source.thumbnail {
                                            Image(nsImage: thumb)
                                                .resizable()
                                                .aspectRatio(contentMode: .fill)
                                                .frame(height: 102)
                                                .clipShape(RoundedRectangle(cornerRadius: 8))
                                        } else {
                                            Image(systemName: source.kind == .display ? "display" : "macwindow")
                                                .font(.title)
                                                .foregroundStyle(selected ? ResolvedThemePalette.brandGreen : .secondary)
                                        }
                                    }
                                    Text(source.title)
                                        .font(.subheadline.weight(.medium))
                                        .lineLimit(1)
                                    Text(source.subtitle)
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }
                                .padding(8)
                                .background(
                                    RoundedRectangle(cornerRadius: 10)
                                        .fill(Color.white.opacity(selected ? 0.06 : 0.02))
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10)
                                        .stroke(selected ? ResolvedThemePalette.brandGreen : Color.secondary.opacity(0.25), lineWidth: selected ? 2 : 1)
                                )
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
            }

            HStack {
                Button(i18n.string("rec.cancel")) {
                    onSelectAndClose(nil)
                }
                .buttonStyle(.osBordered)
                Spacer()
                Button(i18n.string("rec.picker.share")) {
                    onSelectAndClose(capture.selectedSource)
                }
                .buttonStyle(.osBorderedProminent)
                .tint(ResolvedThemePalette.brandGreen)
                .disabled(capture.selectedSource == nil)
            }
        }
        .padding(20)
        .frame(width: 600, height: 450)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .osDefaultCursor()
        .task {
            await capture.refreshShareableSources()
        }
    }
}

@MainActor
public final class SourceSelectorWindowController {
    public static let shared = SourceSelectorWindowController()
    private var window: NSWindow?

    public func show(
        capture: NativeScreenCaptureManager = .shared,
        i18n: LocalizationManager = .shared,
        onSelected: @escaping (CaptureSourceDescriptor?) -> Void
    ) {
        // Studio, the HUD and the menu bar must all use the same permission scope.
        if PermissionsManager.usesSystemPickerByDefault() {
            capture.presentSystemContentPicker(onSelected: onSelected)
            return
        }
        let view = SourceSelectorView(capture: capture, i18n: i18n) { [weak self] chosen in
            self?.window?.close()
            self?.window = nil
            onSelected(chosen)
        }
        let hosting = NSHostingController(rootView: view)
        let win = NSWindow(contentViewController: hosting)
        win.isReleasedWhenClosed = false
        win.title = i18n.string("rec.picker.windowTitle")
        win.styleMask = [.titled, .closable]
        win.allowsToolTipsWhenApplicationIsInactive = true
        win.center()
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
    }
}

/// Pure geometry helper for the target-display / target-window countdown & marquee ring overlay (PR #1632).
public enum CountdownOverlayGeometry {
    public static let ringDiameter: CGFloat = 164
    public static let ringLineWidth: CGFloat = 5
    public static let outerMargin: CGFloat = 32
    public static let hintSpacing: CGFloat = 14
    public static let hintHeight: CGFloat = 30
    public static let panelSize = CGSize(width: 260, height: 272)
    /// Total marquee wait gate matching Rust `RECORDING_MARQUEE_TOTAL_MS` (PR #1632: 1400ms).
    public static let recordingMarqueeTotalMs: UInt64 = 1_400

    /// Centers the countdown badge rect strictly on the target display's exact midpoint (`midX`, `midY`).
    public static func centeredPanelFrame(
        on displayFrame: CGRect,
        panelSize: CGSize = Self.panelSize
    ) -> CGRect {
        CGRect(
            x: round(displayFrame.midX - panelSize.width * 0.5),
            y: round(displayFrame.midY - panelSize.height * 0.5),
            width: panelSize.width,
            height: panelSize.height
        )
    }

    /// Ring bounds (in badge-local top-left coordinates), guaranteed strictly inside badge bounds
    /// with generous margin (`>= 16pt` on all 4 sides) so stroke & shadow never clip.
    public static func ringBoundsInPanel(panelSize: CGSize = Self.panelSize) -> CGRect {
        let halfStroke = ringLineWidth * 0.5
        return CGRect(
            x: (panelSize.width - ringDiameter) * 0.5 - halfStroke,
            y: outerMargin - halfStroke,
            width: ringDiameter + ringLineWidth,
            height: ringDiameter + ringLineWidth
        )
    }

    /// Converts a top-down CoreGraphics rect (origin at primary display top-left) into AppKit
    /// screen coordinates (origin at primary display bottom-left).
    public static func cocoaFrame(
        fromTopDownCGRect cgRect: CGRect,
        primaryScreenHeight: CGFloat
    ) -> CGRect {
        CGRect(
            x: cgRect.origin.x,
            y: primaryScreenHeight - (cgRect.origin.y + cgRect.size.height),
            width: cgRect.size.width,
            height: cgRect.size.height
        )
    }

    @MainActor
    public static func resolveTargetScreen(
        displayID: CGDirectDisplayID? = nil,
        hudScreen: NSScreen? = nil
    ) -> NSScreen? {
        if let displayID {
            let screenNumberKey = NSDeviceDescriptionKey("NSScreenNumber")
            if let matched = NSScreen.screens.first(where: {
                ($0.deviceDescription[screenNumberKey] as? NSNumber)?.uint32Value == displayID
            }) {
                return matched
            }
        }
        return hudScreen ?? NSScreen.main ?? NSScreen.screens.first
    }

    /// Resolves the FULL AppKit screen-coordinate frame of the selected target window or display
    /// so both the `3->2->1` digit and the perimeter marquee ring land on the recorded surface (PR #1632).
    @MainActor
    public static func resolveTargetOverlayFrame(
        targetDisplayID: CGDirectDisplayID? = nil,
        selectedSource: CaptureSourceDescriptor? = nil,
        hudScreen: NSScreen? = nil
    ) -> CGRect {
        let primaryHeight = NSScreen.screens.first?.frame.height
            ?? NSScreen.main?.frame.height
            ?? 900

        if let source = selectedSource, source.kind == .window, let wid = source.windowID,
           let cgRect = NativeScreenCaptureManager.windowBoundsInTopDownPoints(windowID: wid),
           cgRect.width > 1, cgRect.height > 1 {
            return cocoaFrame(fromTopDownCGRect: cgRect, primaryScreenHeight: primaryHeight)
        }

        if let pickerTopDown = NativeScreenCaptureManager.shared.pendingPickerTopDownFrame,
           pickerTopDown.width > 1, pickerTopDown.height > 1 {
            return cocoaFrame(fromTopDownCGRect: pickerTopDown, primaryScreenHeight: primaryHeight)
        }

        let screen = resolveTargetScreen(
            displayID: targetDisplayID ?? selectedSource?.displayID,
            hudScreen: hudScreen
        )
        return screen?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
    }
}

/// Custom borderless overlay panel that allows spanning the full display frame (including above
/// the macOS menu bar) without AppKit constraining `y` downward (PR #1632).
private final class CountdownOverlayPanel: NSPanel {
    override init(
        contentRect: NSRect,
        styleMask style: NSWindow.StyleMask,
        backing backingStoreType: NSWindow.BackingStoreType,
        defer flag: Bool
    ) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
        self.allowsToolTipsWhenApplicationIsInactive = true
    }

    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        frameRect
    }
}

public enum CountdownOverlayPhase: Equatable, Sendable {
    case hidden
    case counting(remaining: Int)
    case marquee(sample: MarqueeRingSampleDTO)
}

/// Full target-display/window click-through `3 -> 2 -> 1` countdown + ~1.3s animated marquee ring
/// overlay (`RECORDING_MARQUEE_TOTAL_MS = 1400ms`), driven by Rust SSOT `marqueeRingSample`,
/// clearing atomically & ordering out BEFORE arming SCStream capture (PR #1632).
@MainActor
public final class CountdownOverlayController {
    public static let shared = CountdownOverlayController()
    public private(set) var panel: NSPanel?
    public private(set) var currentPhase: CountdownOverlayPhase = .hidden
    private var runId: UInt64 = 0
    private var countdownTimer: Timer?
    private var marqueeTimer: Timer?
    private var marqueeStartedAt: Date?
    private var globalEscapeMonitor: Any?
    private var localEscapeMonitor: Any?
    private var activeModel: CountdownModel?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func startCountdown(
        seconds: Int = 3,
        targetDisplayID: CGDirectDisplayID? = nil,
        targetFrame: CGRect? = nil,
        playMarqueeWhenZero: Bool = false,
        onComplete: @escaping () -> Void
    ) {
        cancel()
        guard seconds > 0 || playMarqueeWhenZero else {
            onComplete()
            return
        }

        runId &+= 1
        let activeRunId = runId

        let initialPhase: CountdownOverlayPhase = seconds > 0
            ? .counting(remaining: seconds)
            : .marquee(sample: Self.sampleMarquee(elapsedMs: 0))
        let state = CountdownModel(total: max(1, seconds), phase: initialPhase)
        self.activeModel = state
        self.currentPhase = initialPhase

        let cancelHint = LocalizationManager.shared.pick(
            en: "Press Esc to cancel",
            fr: "Échap pour annuler",
            fa: "برای لغو، Esc را بزنید"
        )

        let overlayFrame = targetFrame ?? CountdownOverlayGeometry.resolveTargetOverlayFrame(
            targetDisplayID: targetDisplayID,
            selectedSource: NativeScreenCaptureManager.shared.selectedSource,
            hudScreen: FloatingHUDController.shared.panel?.screen
        )

        let countdownPanel = CountdownOverlayPanel(
            contentRect: overlayFrame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        countdownPanel.level = .screenSaver
        countdownPanel.isOpaque = false
        countdownPanel.backgroundColor = .clear
        countdownPanel.hasShadow = false
        countdownPanel.ignoresMouseEvents = true
        countdownPanel.hidesOnDeactivate = false
        countdownPanel.appearance = NSAppearance(named: .darkAqua)
        countdownPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]

        let hosting = NSHostingView(
            rootView: CountdownOverlayView(model: state, cancelHint: cancelHint)
        )
        hosting.sizingOptions = []
        hosting.frame = NSRect(origin: .zero, size: overlayFrame.size)
        hosting.autoresizingMask = [.width, .height]
        hosting.wantsLayer = true
        hosting.layer?.backgroundColor = NSColor.clear.cgColor
        hosting.layer?.isOpaque = false
        countdownPanel.contentView = hosting
        countdownPanel.setFrame(overlayFrame, display: true)
        countdownPanel.orderFrontRegardless()
        self.panel = countdownPanel

        installEscapeMonitors()

        if seconds > 0 {
            countdownTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
                Task { @MainActor [weak self] in
                    guard let self, self.runId == activeRunId else { return }
                    if case let .counting(rem) = state.phase, rem > 1 {
                        let nextPhase: CountdownOverlayPhase = .counting(remaining: rem - 1)
                        state.phase = nextPhase
                        self.currentPhase = nextPhase
                    } else {
                        self.countdownTimer?.invalidate()
                        self.countdownTimer = nil
                        self.beginMarqueePhase(runId: activeRunId, state: state, onComplete: onComplete)
                    }
                }
            }
        } else {
            beginMarqueePhase(runId: activeRunId, state: state, onComplete: onComplete)
        }
    }

    private func beginMarqueePhase(
        runId activeRunId: UInt64,
        state: CountdownModel,
        onComplete: @escaping () -> Void
    ) {
        guard self.runId == activeRunId else { return }
        let start = Date()
        marqueeStartedAt = start
        let initialSample = Self.sampleMarquee(elapsedMs: 0)
        state.phase = .marquee(sample: initialSample)
        currentPhase = .marquee(sample: initialSample)

        marqueeTimer?.invalidate()
        marqueeTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 60.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.runId == activeRunId else { return }
                let elapsedMs = UInt64(max(0.0, Date().timeIntervalSince(start) * 1000.0).rounded())
                let sample = Self.sampleMarquee(elapsedMs: elapsedMs)
                if sample.finished || elapsedMs >= CountdownOverlayGeometry.recordingMarqueeTotalMs {
                    // Atomically clear both digit and marquee ring, flush presentation, and orderOut
                    // BEFORE arming SCStream capture so zero overlay frames leak into the video.
                    self.clearAndHideAtomically()
                    DispatchQueue.main.async {
                        guard self.runId == activeRunId else { return }
                        onComplete()
                    }
                } else {
                    let phase: CountdownOverlayPhase = .marquee(sample: sample)
                    state.phase = phase
                    self.currentPhase = phase
                }
            }
        }
    }

    private func installEscapeMonitors() {
        if AXIsProcessTrusted() {
            globalEscapeMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] ev in
                if ev.keyCode == 53 { // Escape
                    Task { @MainActor [weak self] in
                        self?.cancel()
                    }
                }
            }
        }
        localEscapeMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] ev -> NSEvent? in
            if ev.keyCode == 53 {
                MainActor.assumeIsolated {
                    self?.cancel()
                }
                return nil
            }
            return ev
        }
    }

    private func clearAndHideAtomically() {
        countdownTimer?.invalidate()
        countdownTimer = nil
        marqueeTimer?.invalidate()
        marqueeTimer = nil
        marqueeStartedAt = nil
        if let globalEscapeMonitor {
            NSEvent.removeMonitor(globalEscapeMonitor)
            self.globalEscapeMonitor = nil
        }
        if let localEscapeMonitor {
            NSEvent.removeMonitor(localEscapeMonitor)
            self.localEscapeMonitor = nil
        }
        activeModel?.phase = .hidden
        currentPhase = .hidden
        if let panel {
            panel.contentView?.displayIfNeeded()
            panel.orderOut(nil)
        }
        panel = nil
        activeModel = nil
    }

    public func cancel() {
        runId &+= 1
        clearAndHideAtomically()
    }

    public static func sampleMarquee(elapsedMs: UInt64) -> MarqueeRingSampleDTO {
        if let sample = try? OpenScreenAppServices.marqueeRingSample(elapsedMs: elapsedMs) {
            return sample
        }
        let finished = elapsedMs >= CountdownOverlayGeometry.recordingMarqueeTotalMs
        let sweepT = min(1.0, max(0.0, Float(elapsedMs) / 1200.0))
        let turns = 1.5 * sweepT
        let fadeT = min(1.0, max(0.0, Float(elapsedMs) / 1300.0))
        let opacity: Float = fadeT <= 0.75 ? 1.0 : max(0.0, 1.0 - (fadeT - 0.75) / 0.25)
        return MarqueeRingSampleDTO(
            sweepTurns: turns,
            sweepRadians: turns * Float.pi * 2.0,
            opacity: opacity,
            borderPx: 6.0,
            cornerRadiusPx: 24.0,
            finished: finished
        )
    }
}

@MainActor
private final class CountdownModel: ObservableObject {
    let total: Int
    @Published var phase: CountdownOverlayPhase
    init(total: Int, phase: CountdownOverlayPhase) {
        self.total = max(1, total)
        self.phase = phase
    }
}

private struct CountdownOverlayView: View {
    @ObservedObject var model: CountdownModel
    let cancelHint: String
    @State private var ringProgress: CGFloat = 1.0

    var body: some View {
        let diameter = CountdownOverlayGeometry.ringDiameter
        let lineWidth = CountdownOverlayGeometry.ringLineWidth
        let pad = CountdownOverlayGeometry.outerMargin

        ZStack {
            switch model.phase {
            case .hidden:
                Color.clear

            case let .counting(remaining):
                VStack(spacing: CountdownOverlayGeometry.hintSpacing) {
                    ZStack {
                        Circle()
                            .fill(Color(hex: "#10141b").opacity(0.86))
                        Circle()
                            .stroke(Color.white.opacity(0.14), lineWidth: lineWidth)
                        Circle()
                            .trim(from: 0, to: ringProgress)
                            .stroke(
                                ResolvedThemePalette.brandGreen,
                                style: StrokeStyle(lineWidth: lineWidth, lineCap: .round)
                            )
                            .rotationEffect(.degrees(-90))
                        Text("\(remaining)")
                            .font(.system(size: 82, weight: .bold, design: .rounded))
                            .monospacedDigit()
                            .foregroundStyle(.white)
                    }
                    .frame(width: diameter, height: diameter)
                    .shadow(color: .black.opacity(0.45), radius: 14, y: 4)

                    Text(cancelHint)
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(.white.opacity(0.92))
                        .padding(.horizontal, 12)
                        .frame(height: CountdownOverlayGeometry.hintHeight)
                        .background(Color(hex: "#10141b").opacity(0.84), in: Capsule(style: .continuous))
                        .overlay(Capsule(style: .continuous).stroke(Color.white.opacity(0.14), lineWidth: 1))
                        .shadow(color: .black.opacity(0.32), radius: 8, y: 2)
                }
                .padding(.vertical, pad)
                .padding(.horizontal, pad)
                .onAppear {
                    animateTickRing()
                }
                .onChange(of: remaining) { _ in
                    animateTickRing()
                }

            case let .marquee(sample):
                GeometryReader { geo in
                    let cornerRadius = CGFloat(sample.cornerRadiusPx)
                    let borderWidth = CGFloat(sample.borderPx)
                    let diagonal = hypot(geo.size.width, geo.size.height) * 1.4
                    ZStack {
                        AngularGradient(
                            gradient: Gradient(stops: [
                                .init(color: .clear, location: 0.0),
                                .init(color: Color(hex: "#38bdf8"), location: 0.25),
                                .init(color: Color(hex: "#a5f3fc"), location: 160.0 / 360.0),
                                .init(color: Color(hex: "#38bdf8"), location: 230.0 / 360.0),
                                .init(color: .clear, location: 320.0 / 360.0),
                                .init(color: .clear, location: 1.0),
                            ]),
                            center: .center
                        )
                        .frame(width: diagonal, height: diagonal)
                        .rotationEffect(.radians(Double(sample.sweepRadians)))
                    }
                    .frame(width: geo.size.width, height: geo.size.height)
                    .clipped()
                    .mask(
                        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                            .strokeBorder(Color.white, lineWidth: borderWidth)
                    )
                    .opacity(Double(sample.opacity))
                }
                .ignoresSafeArea()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.clear)
        .preferredColorScheme(.dark)
    }

    private func animateTickRing() {
        ringProgress = 1.0
        withAnimation(.linear(duration: 0.96)) {
            ringProgress = 0.0
        }
    }
}

/// Non-focusable `1.8s` floating status toast pill triggered by global recording hotkeys (PR #1809).
/// Backed strictly by Rust SSOT `os_app_hotkey_notice_json` and excluded from recordings via `SCContentFilter`.
@MainActor
public final class HotkeyNotificationOverlayController {
    public static let shared = HotkeyNotificationOverlayController()

    public private(set) var panel: NSPanel?
    public private(set) var lastPayload: HotkeyNoticePayloadDTO?
    private var dismissTimer: Timer?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func show(
        kind: HotkeyNoticeKindDTO,
        shortcutLabel: String? = nil,
        locale: String? = nil
    ) {
        let resolvedLocale = locale ?? LocalizationManager.shared.currentLocale
        let payload: HotkeyNoticePayloadDTO
        if let rustPayload = try? OpenScreenAppServices.hotkeyNotice(
            kind: kind,
            shortcut: shortcutLabel,
            locale: resolvedLocale
        ) {
            payload = rustPayload
        } else {
            payload = HotkeyNoticePayloadDTO(
                kind: kind,
                message: "OpenScreen",
                shortcutLabel: shortcutLabel,
                durationMs: 1_800,
                accent: "mint"
            )
        }
        present(payload: payload)
    }

    public func present(payload: HotkeyNoticePayloadDTO) {
        dismissTimer?.invalidate()
        dismissTimer = nil
        lastPayload = payload

        let hosting = NSHostingView(rootView: HotkeyNoticePillView(payload: payload))
        hosting.sizingOptions = [.intrinsicContentSize]
        hosting.layoutSubtreeIfNeeded()
        let fit = hosting.fittingSize
        let size = CGSize(width: max(180, ceil(fit.width) + 4), height: max(38, ceil(fit.height) + 4))

        let targetScreen = HUDPanelGeometry.resolveCursorScreen()
            ?? NSScreen.main
            ?? NSScreen.screens.first
        let vis = targetScreen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let frame = NSRect(
            x: round(vis.midX - size.width * 0.5),
            y: round(vis.maxY - size.height - 24),
            width: size.width,
            height: size.height
        )

        if let existing = panel {
            existing.contentView = hosting
            existing.setFrame(frame, display: true)
            existing.orderFrontRegardless()
        } else {
            let p = NSPanel(
                contentRect: frame,
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.level = .statusBar
            p.isOpaque = false
            p.backgroundColor = .clear
            p.hasShadow = true
            p.ignoresMouseEvents = true
            p.hidesOnDeactivate = false
            p.appearance = NSAppearance(named: .darkAqua)
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            p.contentView = hosting
            p.setFrame(frame, display: true)
            p.orderFrontRegardless()
            self.panel = p
        }

        let delaySec = max(0.4, Double(payload.durationMs) / 1000.0)
        dismissTimer = Timer.scheduledTimer(withTimeInterval: delaySec, repeats: false) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.hide()
            }
        }
    }

    public func hide() {
        dismissTimer?.invalidate()
        dismissTimer = nil
        panel?.orderOut(nil)
        panel = nil
    }
}

private struct HotkeyNoticePillView: View {
    let payload: HotkeyNoticePayloadDTO

    private var accentColor: Color {
        switch payload.accent.lowercased() {
        case "red": return Color(hex: "#f87171")
        case "amber": return Color(hex: "#fbbf24")
        case "neutral": return Color.white.opacity(0.65)
        default: return ResolvedThemePalette.brandGreen
        }
    }

    var body: some View {
        HStack(spacing: 9) {
            Circle()
                .fill(accentColor)
                .frame(width: 8, height: 8)
            Text(payload.message)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(.white)
                .lineLimit(1)
            if let shortcut = payload.shortcutLabel, !shortcut.isEmpty {
                Text(shortcut)
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(Color.white.opacity(0.82))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.white.opacity(0.12), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .background(Color(hex: "#10141b").opacity(0.92), in: Capsule(style: .continuous))
        .overlay(Capsule(style: .continuous).stroke(Color.white.opacity(0.16), lineWidth: 1))
        .fixedSize()
        .preferredColorScheme(.dark)
    }
}

/// Non-focusable live keystroke pill shown while recording when opt-in keystroke capture is enabled (PR #1633).
/// Excluded from SCStream capture via `SCContentFilter(excludingWindows:)` so keystrokes remain non-destructive
/// and are composited identically in Metal Preview and Export via `crates/compositor`.
@MainActor
public final class LiveKeystrokeOverlayController {
    public static let shared = LiveKeystrokeOverlayController()

    public private(set) var panel: NSPanel?
    public private(set) var currentLabel: String?
    private var dismissTimer: Timer?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func show(label: String, durationMs: UInt64 = 1_300) {
        let clean = label.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        dismissTimer?.invalidate()
        dismissTimer = nil
        currentLabel = clean

        let hosting = NSHostingView(rootView: LiveKeystrokePillView(label: clean))
        hosting.sizingOptions = [.intrinsicContentSize]
        hosting.layoutSubtreeIfNeeded()
        let fit = hosting.fittingSize
        let size = CGSize(width: max(84, ceil(fit.width) + 4), height: max(40, ceil(fit.height) + 4))

        let targetScreen = CountdownOverlayGeometry.resolveTargetScreen(
            displayID: NativeScreenCaptureManager.shared.selectedSource?.displayID,
            hudScreen: FloatingHUDController.shared.panel?.screen
        )
        let vis = targetScreen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let frame = NSRect(
            x: round(vis.midX - size.width * 0.5),
            y: round(vis.minY + 96),
            width: size.width,
            height: size.height
        )

        if let existing = panel {
            existing.contentView = hosting
            existing.setFrame(frame, display: true)
            existing.orderFrontRegardless()
        } else {
            let p = NSPanel(
                contentRect: frame,
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.level = .floating
            p.isOpaque = false
            p.backgroundColor = .clear
            p.hasShadow = true
            p.ignoresMouseEvents = true
            p.hidesOnDeactivate = false
            p.appearance = NSAppearance(named: .darkAqua)
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            p.contentView = hosting
            p.setFrame(frame, display: true)
            p.orderFrontRegardless()
            self.panel = p
        }

        let delaySec = max(0.3, Double(durationMs) / 1000.0)
        dismissTimer = Timer.scheduledTimer(withTimeInterval: delaySec, repeats: false) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.hide()
            }
        }
    }

    public func hide() {
        dismissTimer?.invalidate()
        dismissTimer = nil
        currentLabel = nil
        panel?.orderOut(nil)
        panel = nil
    }
}

private struct LiveKeystrokePillView: View {
    let label: String

    var body: some View {
        Text(label)
            .font(.system(size: 16, weight: .semibold, design: .monospaced))
            .foregroundStyle(.white)
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            .background(Color(hex: "#10141b").opacity(0.90), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color.white.opacity(0.18), lineWidth: 1))
            .fixedSize()
            .preferredColorScheme(.dark)
    }
}

/// Floating draggable & resizable circular camera preview (`160 / 224 / 320` sizes + hover `-`/`+`/`×`).
@MainActor
public final class FloatingCameraPreviewController: ObservableObject {
    public static let shared = FloatingCameraPreviewController()
    public static let allowedSizes: [CGFloat] = [160, 224, 320]

    @Published public var bubbleSize: CGFloat = 224
    @Published public var mirrored: Bool = true
    @Published public var isVisible: Bool = false

    public private(set) var panel: NSPanel?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public var canShrinkSize: Bool {
        bubbleSize > (Self.allowedSizes.first ?? 160)
    }

    public var canGrowSize: Bool {
        bubbleSize < (Self.allowedSizes.last ?? 320)
    }

    public func stepSizeDown() {
        let idx = Self.allowedSizes.firstIndex(of: bubbleSize) ?? 1
        guard idx > 0 else { return }
        setSize(Self.allowedSizes[idx - 1])
    }

    public func stepSizeUp() {
        let idx = Self.allowedSizes.firstIndex(of: bubbleSize) ?? 1
        guard idx + 1 < Self.allowedSizes.count else { return }
        setSize(Self.allowedSizes[idx + 1])
    }

    public func cycleSize() {
        let idx = Self.allowedSizes.firstIndex(of: bubbleSize) ?? 1
        let next = Self.allowedSizes[(idx + 1) % Self.allowedSizes.count]
        setSize(next)
    }

    public func setSize(_ size: CGFloat) {
        bubbleSize = size
        if let p = panel {
            let oldFrame = p.frame
            var newFrame = NSRect(
                x: oldFrame.midX - size * 0.5,
                y: oldFrame.midY - size * 0.5,
                width: size,
                height: size
            )
            if let visible = p.screen?.visibleFrame ?? NSScreen.main?.visibleFrame {
                newFrame.origin.x = min(max(newFrame.origin.x, visible.minX), max(visible.minX, visible.maxX - size))
                newFrame.origin.y = min(max(newFrame.origin.y, visible.minY), max(visible.minY, visible.maxY - size))
            }
            p.contentViewController?.preferredContentSize = newFrame.size
            p.contentViewController?.view.frame = NSRect(origin: .zero, size: newFrame.size)
            p.setFrame(newFrame, display: true, animate: true)
            p.invalidateShadow()
        }
    }

    public func show(webcam: WebcamCaptureManager = .shared) {
        if panel == nil {
            let hosting = NSHostingController(rootView: FloatingCameraBubbleView(controller: self, webcam: webcam))
            hosting.sizingOptions = []
            let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let initialFrame = NSRect(
                x: screen.maxX - bubbleSize - 32,
                y: screen.minY + 110,
                width: bubbleSize,
                height: bubbleSize
            )
            hosting.preferredContentSize = initialFrame.size
            hosting.view.frame = NSRect(origin: .zero, size: initialFrame.size)

            let p = FloatingHUDPanel(
                contentRect: initialFrame,
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.level = .floating
            p.allowsToolTipsWhenApplicationIsInactive = true
            p.acceptsMouseMovedEvents = true
            p.isOpaque = false
            p.backgroundColor = .clear
            p.hasShadow = true
            p.isMovableByWindowBackground = false
            p.appearance = NSAppearance(named: .darkAqua)
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.contentViewController = hosting
            p.setFrame(initialFrame, display: false)
            self.panel = p
        }
        webcam.startPreview()
        panel?.orderFrontRegardless()
        isVisible = true
    }

    public func hide() {
        panel?.orderOut(nil)
        isVisible = false
    }

    public func toggle(webcam: WebcamCaptureManager = .shared) {
        if isVisible {
            hide()
        } else {
            show(webcam: webcam)
        }
    }
}

/// Native AppKit drag surface for the floating circular camera bubble so dragging anywhere on
/// the video smoothly moves the `NSPanel` across displays (even while unfocused), while keeping
/// hover `-`/`+`/`×` buttons above it clickable.
private struct CameraBubbleDragOverlayView: NSViewRepresentable {
    let onHoverChange: @MainActor (Bool) -> Void

    @MainActor
    func makeNSView(context: Context) -> CameraBubbleDragNSView {
        let view = CameraBubbleDragNSView()
        view.onHoverChange = onHoverChange
        return view
    }

    @MainActor
    func updateNSView(_ nsView: CameraBubbleDragNSView, context: Context) {
        nsView.onHoverChange = onHoverChange
    }
}

private final class CameraBubbleDragNSView: NSView {
    var onHoverChange: (@MainActor (Bool) -> Void)?
    private var dragStartMouse: NSPoint?
    private var dragStartOrigin: NSPoint?
    private var trackingArea: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }
    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? {
        let local = superview != nil ? convert(point, from: superview) : point
        let radius = min(bounds.width, bounds.height) * 0.5
        let dx = local.x - bounds.midX
        let dy = local.y - bounds.midY
        guard dx * dx + dy * dy <= radius * radius else { return nil }
        return self
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if newWindow == nil && dragStartMouse != nil {
            NSCursor.pop()
            dragStartMouse = nil
            dragStartOrigin = nil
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

    override func cursorUpdate(with event: NSEvent) {
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func mouseEntered(with event: NSEvent) {
        onHoverChange?(true)
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func mouseMoved(with event: NSEvent) {
        (dragStartMouse != nil ? NSCursor.closedHand : NSCursor.openHand).set()
    }

    override func mouseExited(with event: NSEvent) {
        guard dragStartMouse == nil else { return }
        if let window {
            let mouse = NSEvent.mouseLocation
            let frame = window.frame
            let dx = mouse.x - frame.midX
            let dy = mouse.y - frame.midY
            let radius = min(frame.width, frame.height) * 0.5
            if dx * dx + dy * dy <= radius * radius {
                return
            }
        }
        NSCursor.arrow.set()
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
        var nextOrigin = NSPoint(
            x: startOrigin.x + (current.x - startMouse.x),
            y: startOrigin.y + (current.y - startMouse.y)
        )
        let activeScreen = NSScreen.screens.first(where: { $0.frame.contains(current) })
            ?? window.screen
            ?? NSScreen.main
        if let visible = activeScreen?.visibleFrame {
            let maxX = max(visible.minX, visible.maxX - window.frame.width)
            let maxY = max(visible.minY, visible.maxY - window.frame.height)
            nextOrigin.x = min(max(nextOrigin.x, visible.minX), maxX)
            nextOrigin.y = min(max(nextOrigin.y, visible.minY), maxY)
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
}

private struct FloatingCameraBubbleView: View {
    @ObservedObject var controller: FloatingCameraPreviewController
    @ObservedObject var webcam: WebcamCaptureManager
    @State private var hovered = false

    var body: some View {
        ZStack(alignment: .bottom) {
            Group {
                if webcam.isRunning {
                    CameraPreviewLayerView(
                        session: webcam.captureSession,
                        mirrored: controller.mirrored,
                        isCircle: true
                    )
                } else {
                    ZStack {
                        Color(hex: "#14171c")
                        Image(systemName: "video.slash")
                            .font(.largeTitle)
                            .foregroundStyle(Color.white.opacity(0.65))
                    }
                }
            }
            .allowsHitTesting(false)
            .clipShape(Circle())
            .overlay(
                Circle()
                    .strokeBorder(Color.white.opacity(0.32), lineWidth: 2)
                    .allowsHitTesting(false)
            )

            CameraBubbleDragOverlayView { isHovering in
                hovered = isHovering
            }
            .clipShape(Circle())

            if hovered {
                HStack(spacing: 8) {
                    Button {
                        controller.stepSizeDown()
                    } label: {
                        Image(systemName: "minus")
                            .font(.system(size: 11, weight: .bold))
                            .frame(width: 22, height: 22)
                            .contentShape(Circle())
                    }
                    .disabled(!controller.canShrinkSize)
                    .opacity(controller.canShrinkSize ? 1.0 : 0.4)
                    .help("Smaller camera bubble")

                    Button {
                        controller.stepSizeUp()
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 11, weight: .bold))
                            .frame(width: 22, height: 22)
                            .contentShape(Circle())
                    }
                    .disabled(!controller.canGrowSize)
                    .opacity(controller.canGrowSize ? 1.0 : 0.4)
                    .help("Larger camera bubble")

                    Button {
                        controller.hide()
                    } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 11, weight: .bold))
                            .frame(width: 22, height: 22)
                            .contentShape(Circle())
                    }
                    .help("Hide camera bubble")
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(
                    Color(red: 0.06, green: 0.08, blue: 0.12).opacity(0.86),
                    in: Capsule(style: .continuous)
                )
                .overlay(Capsule(style: .continuous).strokeBorder(Color.white.opacity(0.24), lineWidth: 1))
                .buttonStyle(.osPlain)
                .padding(.bottom, 12)
                .transition(.opacity)
            }
        }
        .frame(width: controller.bubbleSize, height: controller.bubbleSize)
        .onHover { hovered = $0 }
        .preferredColorScheme(.dark)
    }
}

/// Pure testable teleprompter scrolling logic for `NotesWindow`.
public struct NotesTeleprompterState: Equatable, Sendable {
    public var text: String
    public var fontSize: Double
    public var scrollSpeedPxPerSec: Double
    public var scrollOffset: Double
    public var isAutoScrolling: Bool
    public var isMirrored: Bool

    public init(
        text: String = "Welcome! Introduce the key workflow and press Record when ready.",
        fontSize: Double = 18,
        scrollSpeedPxPerSec: Double = 28,
        scrollOffset: Double = 0,
        isAutoScrolling: Bool = false,
        isMirrored: Bool = false
    ) {
        self.text = text
        self.fontSize = fontSize
        self.scrollSpeedPxPerSec = scrollSpeedPxPerSec
        self.scrollOffset = scrollOffset
        self.isAutoScrolling = isAutoScrolling
        self.isMirrored = isMirrored
    }

    public mutating func step(deltaSec: Double) {
        guard isAutoScrolling, deltaSec > 0 else { return }
        scrollOffset = max(0, scrollOffset + scrollSpeedPxPerSec * deltaSec)
    }

    public mutating func step(deltaSec: Double, maxOffset: Double) {
        guard isAutoScrolling, deltaSec > 0 else { return }
        let limit = max(0, maxOffset)
        let next = scrollOffset + scrollSpeedPxPerSec * deltaSec
        if limit > 0, next >= limit {
            scrollOffset = limit
            isAutoScrolling = false
        } else {
            scrollOffset = max(0, next)
        }
    }

    public mutating func resetScroll() {
        isAutoScrolling = false
        scrollOffset = 0
    }

    public mutating func adjustFontSize(by delta: Double) {
        fontSize = min(48, max(12, fontSize + delta))
    }

    public mutating func adjustSpeed(by delta: Double) {
        scrollSpeedPxPerSec = min(120, max(10, scrollSpeedPxPerSec + delta))
    }
}

public enum NotesRichTextCommand: Equatable, Sendable {
    case toggleBold
    case toggleItalic
    case toggleBulletList
    case clearAll
    case resetScroll
}

public struct NotesWindowAppearanceColors: Equatable, Sendable {
    public let isDark: Bool
    public let appearanceName: NSAppearance.Name
    public let editorBackgroundHex: String
    public let editorTextHex: String
    public let insertionPointHex: String

    public var editorBackground: NSColor {
        isDark
            ? NSColor(srgbRed: 0x14 / 255.0, green: 0x18 / 255.0, blue: 0x1f / 255.0, alpha: 1.0)
            : NSColor(srgbRed: 0xf8 / 255.0, green: 0xfa / 255.0, blue: 0xfc / 255.0, alpha: 1.0)
    }

    public var editorText: NSColor {
        isDark
            ? NSColor(srgbRed: 0xe6 / 255.0, green: 0xe9 / 255.0, blue: 0xef / 255.0, alpha: 1.0)
            : NSColor(srgbRed: 0x0f / 255.0, green: 0x17 / 255.0, blue: 0x2a / 255.0, alpha: 1.0)
    }

    public var insertionPoint: NSColor {
        isDark
            ? .white
            : NSColor(srgbRed: 0x0f / 255.0, green: 0x17 / 255.0, blue: 0x2a / 255.0, alpha: 1.0)
    }

    public static func resolved(darkMode: Bool) -> NotesWindowAppearanceColors {
        if darkMode {
            return NotesWindowAppearanceColors(
                isDark: true,
                appearanceName: .darkAqua,
                editorBackgroundHex: "#14181f",
                editorTextHex: "#e6e9ef",
                insertionPointHex: "#ffffff"
            )
        } else {
            return NotesWindowAppearanceColors(
                isDark: false,
                appearanceName: .aqua,
                editorBackgroundHex: "#f8fafc",
                editorTextHex: "#0f172a",
                insertionPointHex: "#0f172a"
            )
        }
    }
}

@MainActor
public final class NotesWindowController: NSObject, ObservableObject, NSWindowDelegate {
    public static let shared = NotesWindowController()
    public let services: AppServicesStore
    @Published public var state: NotesTeleprompterState
    @Published public var isVisible: Bool = false
    @Published public var isSelectionBold: Bool = false
    @Published public var isSelectionItalic: Bool = false
    @Published public private(set) var commandNonce: UInt64 = 0
    @Published public private(set) var pendingCommand: NotesRichTextCommand?
    public private(set) var panel: NSPanel?
    private var themeCancellable: AnyCancellable?

    private var notesFileURL: URL {
        services.configDir.appendingPathComponent("notes.txt")
    }

    private var notesRTFURL: URL {
        services.configDir.appendingPathComponent("notes.rtf")
    }

    public var currentAppearanceColors: NotesWindowAppearanceColors {
        .resolved(darkMode: services.darkMode)
    }

    public init(services: AppServicesStore? = nil) {
        let resolvedServices = services ?? .shared
        self.services = resolvedServices
        let url = resolvedServices.configDir.appendingPathComponent("notes.txt")
        let saved = (try? String(contentsOf: url, encoding: .utf8))
            ?? "Welcome! Introduce the key workflow and press Record when ready."
        self.state = NotesTeleprompterState(text: saved)
        super.init()
        self.themeCancellable = resolvedServices.$darkMode.sink { [weak self] isDark in
            if Thread.isMainThread {
                MainActor.assumeIsolated {
                    self?.syncTheme(darkMode: isDark)
                }
            } else {
                Task { @MainActor [weak self] in
                    self?.syncTheme(darkMode: isDark)
                }
            }
        }
    }

    public func syncTheme(darkMode: Bool) {
        let colors = NotesWindowAppearanceColors.resolved(darkMode: darkMode)
        panel?.appearance = NSAppearance(named: colors.appearanceName)
    }

    public func windowWillClose(_ notification: Notification) {
        state.isAutoScrolling = false
        persistNotes()
        isVisible = false
    }

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func dispatchCommand(_ command: NotesRichTextCommand) {
        if command == .resetScroll {
            state.resetScroll()
        } else if command == .clearAll {
            state.resetScroll()
            state.text = ""
            persistNotes()
        }
        pendingCommand = command
        commandNonce &+= 1
    }

    public func persistNotes() {
        try? state.text.write(to: notesFileURL, atomically: true, encoding: .utf8)
    }

    public func persistAttributedNotes(_ attributed: NSAttributedString) {
        state.text = attributed.string
        persistNotes()
        let fullRange = NSRange(location: 0, length: attributed.length)
        if let rtfData = attributed.rtf(from: fullRange, documentAttributes: [:]) {
            try? rtfData.write(to: notesRTFURL, options: .atomic)
        }
    }

    public func loadSavedAttributedNotes() -> NSAttributedString? {
        guard FileManager.default.fileExists(atPath: notesRTFURL.path),
              let data = try? Data(contentsOf: notesRTFURL) else {
            return nil
        }
        return NSAttributedString(rtf: data, documentAttributes: nil)
    }

    public func toggle() {
        if panel?.isVisible == true {
            persistNotes()
            panel?.orderOut(nil)
            isVisible = false
            return
        }
        if panel == nil {
            let hosting = NSHostingController(
                rootView: NotesTeleprompterView(controller: self, services: services)
            )
            let p = FloatingHUDPanel(
                contentRect: NSRect(x: 100, y: 180, width: 484, height: 348),
                styleMask: [.titled, .closable, .resizable, .utilityWindow, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.minSize = NSSize(width: 460, height: 280)
            p.title = "OpenScreen Notes"
            p.level = .floating
            p.allowsToolTipsWhenApplicationIsInactive = true
            p.appearance = NSAppearance(named: currentAppearanceColors.appearanceName)
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.isReleasedWhenClosed = false
            p.delegate = self
            p.contentViewController = hosting
            p.setContentSize(NSSize(width: 484, height: 348))
            self.panel = p
        }
        syncTheme(darkMode: services.darkMode)
        panel?.orderFrontRegardless()
        isVisible = true
    }
}

private struct TeleprompterTextView: NSViewRepresentable {
    @ObservedObject var controller: NotesWindowController
    let darkMode: Bool

    func makeCoordinator() -> Coordinator {
        Coordinator(controller: controller)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let colors = NotesWindowAppearanceColors.resolved(darkMode: darkMode)
        let scrollView = NSTextView.scrollableTextView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.drawsBackground = true
        scrollView.backgroundColor = colors.editorBackground

        let textView = (scrollView.documentView as? NSTextView) ?? NSTextView(frame: scrollView.contentView.bounds)
        textView.minSize = NSSize(width: 0, height: 0)
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: 420, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainerInset = NSSize(width: 14, height: 14)

        textView.isRichText = true
        textView.isEditable = true
        textView.isSelectable = true
        textView.allowsUndo = true
        textView.usesFontPanel = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.drawsBackground = true
        textView.backgroundColor = colors.editorBackground
        textView.insertionPointColor = colors.insertionPoint

        let defaultFont = NSFont.systemFont(ofSize: CGFloat(controller.state.fontSize))
        let defaultColor = colors.editorText
        textView.typingAttributes = [
            .font: defaultFont,
            .foregroundColor: defaultColor,
        ]

        if let savedRTF = controller.loadSavedAttributedNotes(), savedRTF.length > 0 {
            let mutable = NSMutableAttributedString(attributedString: savedRTF)
            let full = NSRange(location: 0, length: mutable.length)
            mutable.addAttribute(.foregroundColor, value: defaultColor, range: full)
            textView.textStorage?.setAttributedString(mutable)
        } else {
            let initial = NSAttributedString(
                string: controller.state.text,
                attributes: [.font: defaultFont, .foregroundColor: defaultColor]
            )
            textView.textStorage?.setAttributedString(initial)
        }

        textView.delegate = context.coordinator
        scrollView.documentView = textView
        scrollView.contentView.postsBoundsChangedNotifications = true
        context.coordinator.attach(scrollView: scrollView, textView: textView)
        context.coordinator.lastAppliedFontSize = controller.state.fontSize
        context.coordinator.lastCommandNonce = controller.commandNonce
        context.coordinator.lastAppliedDarkMode = darkMode
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        let coord = context.coordinator
        guard let textView = coord.textView else { return }

        if coord.lastAppliedDarkMode != darkMode {
            coord.lastAppliedDarkMode = darkMode
            coord.applyTheme(darkMode: darkMode)
        }

        if coord.lastCommandNonce != controller.commandNonce {
            coord.lastCommandNonce = controller.commandNonce
            if let cmd = controller.pendingCommand {
                coord.execute(command: cmd)
            }
        }

        if abs(coord.lastAppliedFontSize - controller.state.fontSize) > 0.05 {
            coord.lastAppliedFontSize = controller.state.fontSize
            coord.applyFontSize(controller.state.fontSize)
        }

        let clipView = scrollView.contentView
        let docHeight = textView.bounds.height
        let clipHeight = clipView.bounds.height
        let maxY = max(0, docHeight - clipHeight)
        let targetY = min(maxY, max(0, CGFloat(controller.state.scrollOffset)))
        let currentY = clipView.bounds.origin.y

        if abs(currentY - targetY) > 0.4 {
            coord.isProgrammaticScroll = true
            clipView.scroll(to: NSPoint(x: 0, y: targetY))
            scrollView.reflectScrolledClipView(clipView)
            coord.isProgrammaticScroll = false
        }

        if controller.state.isAutoScrolling && clipHeight > 10 && targetY >= maxY - 0.5 {
            Task { @MainActor in
                controller.state.scrollOffset = Double(maxY)
                controller.state.isAutoScrolling = false
            }
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        let controller: NotesWindowController
        weak var scrollView: NSScrollView?
        weak var textView: NSTextView?
        var isProgrammaticScroll: Bool = false
        var lastAppliedFontSize: Double = 18
        var lastCommandNonce: UInt64 = 0
        var lastAppliedDarkMode: Bool = true

        init(controller: NotesWindowController) {
            self.controller = controller
            super.init()
        }

        deinit {
            NotificationCenter.default.removeObserver(self)
        }

        func attach(scrollView: NSScrollView, textView: NSTextView) {
            self.scrollView = scrollView
            self.textView = textView
            NotificationCenter.default.addObserver(
                self,
                selector: #selector(clipViewBoundsDidChange(_:)),
                name: NSView.boundsDidChangeNotification,
                object: scrollView.contentView
            )
            syncSelectionTraits()
        }

        @objc func clipViewBoundsDidChange(_ notification: Notification) {
            guard !isProgrammaticScroll, let scrollView else { return }
            let y = Double(max(0, scrollView.contentView.bounds.origin.y))
            Task { @MainActor [weak self] in
                guard let self else { return }
                if self.controller.state.isAutoScrolling {
                    self.controller.state.isAutoScrolling = false
                }
                if abs(self.controller.state.scrollOffset - y) > 0.5 {
                    self.controller.state.scrollOffset = y
                }
            }
        }

        func textDidChange(_ notification: Notification) {
            guard let textView else { return }
            if controller.state.isAutoScrolling {
                controller.state.isAutoScrolling = false
            }
            controller.persistAttributedNotes(textView.attributedString())
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            syncSelectionTraits()
        }

        private func syncSelectionTraits() {
            guard let textView else { return }
            let font: NSFont
            let range = textView.selectedRange()
            if range.length > 0, let storage = textView.textStorage, range.location < storage.length,
               let existing = storage.attribute(.font, at: range.location, effectiveRange: nil) as? NSFont {
                font = existing
            } else if let typingFont = textView.typingAttributes[.font] as? NSFont {
                font = typingFont
            } else {
                font = NSFont.systemFont(ofSize: CGFloat(controller.state.fontSize))
            }
            let traits = NSFontManager.shared.traits(of: font)
            let symbolic = font.fontDescriptor.symbolicTraits
            let bold = traits.contains(.boldFontMask) || symbolic.contains(.bold)
            let italic = traits.contains(.italicFontMask) || symbolic.contains(.italic)
            if controller.isSelectionBold != bold { controller.isSelectionBold = bold }
            if controller.isSelectionItalic != italic { controller.isSelectionItalic = italic }
        }

        func applyTheme(darkMode: Bool) {
            guard let scrollView, let textView else { return }
            let colors = NotesWindowAppearanceColors.resolved(darkMode: darkMode)
            scrollView.backgroundColor = colors.editorBackground
            textView.backgroundColor = colors.editorBackground
            textView.insertionPointColor = colors.insertionPoint
            textView.typingAttributes[.foregroundColor] = colors.editorText
            if let storage = textView.textStorage, storage.length > 0 {
                let fullRange = NSRange(location: 0, length: storage.length)
                storage.beginEditing()
                storage.addAttribute(.foregroundColor, value: colors.editorText, range: fullRange)
                storage.endEditing()
            }
            textView.needsDisplay = true
        }

        func applyFontSize(_ newSize: Double) {
            guard let textView, let storage = textView.textStorage else { return }
            let size = CGFloat(min(48, max(12, newSize)))
            let fullRange = NSRange(location: 0, length: storage.length)
            storage.beginEditing()
            storage.enumerateAttribute(.font, in: fullRange, options: []) { value, range, _ in
                let baseFont = (value as? NSFont) ?? NSFont.systemFont(ofSize: size)
                let resized = NSFontManager.shared.convert(baseFont, toSize: size)
                storage.addAttribute(.font, value: resized, range: range)
            }
            storage.endEditing()
            let curTyping = (textView.typingAttributes[.font] as? NSFont) ?? NSFont.systemFont(ofSize: size)
            textView.typingAttributes[.font] = NSFontManager.shared.convert(curTyping, toSize: size)
            controller.persistAttributedNotes(textView.attributedString())
        }

        func execute(command: NotesRichTextCommand) {
            guard let textView, let storage = textView.textStorage else { return }
            switch command {
            case .toggleBold:
                toggleFontTrait(.boldFontMask)
            case .toggleItalic:
                toggleFontTrait(.italicFontMask)
            case .toggleBulletList:
                toggleBulletPrefix()
            case .clearAll:
                let defaultFont = NSFont.systemFont(ofSize: CGFloat(controller.state.fontSize))
                let defaultColor = NotesWindowAppearanceColors.resolved(darkMode: lastAppliedDarkMode).editorText
                storage.setAttributedString(NSAttributedString(string: "", attributes: [.font: defaultFont, .foregroundColor: defaultColor]))
                textView.typingAttributes = [.font: defaultFont, .foregroundColor: defaultColor]
                scrollToTop()
                controller.persistAttributedNotes(textView.attributedString())
                syncSelectionTraits()
            case .resetScroll:
                scrollToTop()
            }
        }

        private func scrollToTop() {
            guard let scrollView else { return }
            isProgrammaticScroll = true
            scrollView.contentView.scroll(to: NSPoint(x: 0, y: 0))
            scrollView.reflectScrolledClipView(scrollView.contentView)
            isProgrammaticScroll = false
        }

        private func convertFont(_ base: NSFont, trait: NSFontTraitMask, removing: Bool) -> NSFont {
            let converted = removing
                ? NSFontManager.shared.convert(base, toNotHaveTrait: trait)
                : NSFontManager.shared.convert(base, toHaveTrait: trait)
            if converted != base {
                return converted
            }
            var symbolic = base.fontDescriptor.symbolicTraits
            let symTrait: NSFontDescriptor.SymbolicTraits = (trait == .boldFontMask) ? .bold : .italic
            if removing {
                symbolic.remove(symTrait)
            } else {
                symbolic.insert(symTrait)
            }
            let descriptor = base.fontDescriptor.withSymbolicTraits(symbolic)
            return NSFont(descriptor: descriptor, size: base.pointSize) ?? converted
        }

        private func hasTrait(_ trait: NSFontTraitMask, on font: NSFont) -> Bool {
            let fmTraits = NSFontManager.shared.traits(of: font)
            let symTraits = font.fontDescriptor.symbolicTraits
            if trait == .boldFontMask {
                return fmTraits.contains(.boldFontMask) || symTraits.contains(.bold)
            }
            if trait == .italicFontMask {
                return fmTraits.contains(.italicFontMask) || symTraits.contains(.italic)
            }
            return fmTraits.contains(trait)
        }

        private func toggleFontTrait(_ trait: NSFontTraitMask) {
            guard let textView, let storage = textView.textStorage else { return }
            let range = textView.selectedRange()
            let fallbackFont = NSFont.systemFont(ofSize: CGFloat(controller.state.fontSize))
            if range.length > 0, range.location < storage.length {
                let safeLen = min(range.length, storage.length - range.location)
                let safeRange = NSRange(location: range.location, length: safeLen)
                let firstFont = (storage.attribute(.font, at: safeRange.location, effectiveRange: nil) as? NSFont) ?? fallbackFont
                let alreadyHas = hasTrait(trait, on: firstFont)
                storage.beginEditing()
                storage.enumerateAttribute(.font, in: safeRange, options: []) { value, subRange, _ in
                    let base = (value as? NSFont) ?? fallbackFont
                    let converted = convertFont(base, trait: trait, removing: alreadyHas)
                    storage.addAttribute(.font, value: converted, range: subRange)
                }
                storage.endEditing()
                controller.persistAttributedNotes(textView.attributedString())
            } else {
                let cur = (textView.typingAttributes[.font] as? NSFont) ?? fallbackFont
                let alreadyHas = hasTrait(trait, on: cur)
                textView.typingAttributes[.font] = convertFont(cur, trait: trait, removing: alreadyHas)
            }
            syncSelectionTraits()
        }

        private func toggleBulletPrefix() {
            guard let textView, let storage = textView.textStorage else { return }
            let nsString = storage.string as NSString
            let sel = textView.selectedRange()
            let lineRange = nsString.lineRange(for: sel)
            let chunk = nsString.substring(with: lineRange)
            let lines = chunk.components(separatedBy: "\n")
            let nonEmptyLines = lines.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
            let allBulleted = !nonEmptyLines.isEmpty && nonEmptyLines.allSatisfy { $0.hasPrefix("• ") }

            let transformed = lines.map { line -> String in
                if line.isEmpty { return line }
                if allBulleted {
                    return line.hasPrefix("• ") ? String(line.dropFirst(2)) : line
                } else {
                    return line.hasPrefix("• ") ? line : "• " + line
                }
            }.joined(separator: "\n")

            if textView.shouldChangeText(in: lineRange, replacementString: transformed) {
                let attrs = textView.typingAttributes
                storage.replaceCharacters(in: lineRange, with: NSAttributedString(string: transformed, attributes: attrs))
                textView.didChangeText()
                let newRange = NSRange(location: lineRange.location, length: (transformed as NSString).length)
                textView.setSelectedRange(newRange)
                controller.persistAttributedNotes(textView.attributedString())
            }
        }
    }
}

private struct NotesTeleprompterView: View {
    @ObservedObject var controller: NotesWindowController
    @ObservedObject var services: AppServicesStore
    @ObservedObject var i18n: LocalizationManager = .shared
    private let timer = Timer.publish(every: 1.0 / 30.0, on: .main, in: .common).autoconnect()

    var body: some View {
        let p = services.palette
        let isDark = services.darkMode
        let editorBg = Color(nsColor: NotesWindowAppearanceColors.resolved(darkMode: isDark).editorBackground)
        let toolbarBg = isDark ? p.bg : p.surface1
        let buttonBg = isDark ? p.surface2 : p.surface
        let buttonBorder = isDark ? p.border : p.borderHi

        VStack(spacing: 0) {
            // Row 1: Rich-text formatting toolbar + Font size -/+ + Mirror + Clear
            HStack(spacing: 5) {
                toolbarIconButton(
                    label: "B",
                    isBoldText: true,
                    active: controller.isSelectionBold,
                    palette: p,
                    buttonBg: buttonBg,
                    buttonBorder: buttonBorder,
                    help: "Bold"
                ) {
                    controller.dispatchCommand(.toggleBold)
                }

                toolbarIconButton(
                    label: "I",
                    isItalicText: true,
                    active: controller.isSelectionItalic,
                    palette: p,
                    buttonBg: buttonBg,
                    buttonBorder: buttonBorder,
                    help: "Italic"
                ) {
                    controller.dispatchCommand(.toggleItalic)
                }

                toolbarSymbolButton(
                    systemName: "list.bullet",
                    active: false,
                    palette: p,
                    buttonBg: buttonBg,
                    buttonBorder: buttonBorder,
                    help: "Bullet list"
                ) {
                    controller.dispatchCommand(.toggleBulletList)
                }

                Divider().frame(height: 16).overlay(buttonBorder).padding(.horizontal, 2)

                // Font Size - / label / +
                HStack(spacing: 2) {
                    toolbarIconButton(label: "A−", active: false, width: 28, palette: p, buttonBg: buttonBg, buttonBorder: buttonBorder, help: "Decrease font size") {
                        controller.state.adjustFontSize(by: -2)
                    }
                    Text("\(Int(controller.state.fontSize))")
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(p.fg)
                        .frame(width: 24)
                    toolbarIconButton(label: "A+", active: false, width: 28, palette: p, buttonBg: buttonBg, buttonBorder: buttonBorder, help: "Increase font size") {
                        controller.state.adjustFontSize(by: 2)
                    }
                }

                Spacer()

                // Mirror toggle (teleprompter glass flip)
                Button {
                    controller.state.isMirrored.toggle()
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.left.and.right.righttriangle.left.righttriangle.right")
                            .font(.system(size: 11, weight: .semibold))
                        Text(i18n.pick(en: "Mirror", fr: "Miroir", fa: "آینه‌ای"))
                            .font(.system(size: 11, weight: .medium))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .foregroundStyle(controller.state.isMirrored ? p.accentOn : p.fg)
                    .padding(.horizontal, 8)
                    .frame(height: 24)
                    .background(controller.state.isMirrored ? p.brand : buttonBg, in: RoundedRectangle(cornerRadius: 6))
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(controller.state.isMirrored ? p.brand : buttonBorder, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .help("Mirror text horizontally for teleprompter glass")

                toolbarSymbolButton(
                    systemName: "trash",
                    active: false,
                    tint: p.danger,
                    palette: p,
                    buttonBg: buttonBg,
                    buttonBorder: buttonBorder,
                    help: "Clear notes"
                ) {
                    controller.dispatchCommand(.clearAll)
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, 8)
            .padding(.bottom, 6)

            // Row 2: Teleprompter Play/Pause + Speed -/+ & slider + Reset scroll
            HStack(spacing: 6) {
                Button {
                    controller.state.isAutoScrolling.toggle()
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: controller.state.isAutoScrolling ? "pause.fill" : "play.fill")
                            .font(.system(size: 11, weight: .bold))
                        Text(controller.state.isAutoScrolling ? "Pause" : "Teleprompter")
                            .font(.system(size: 11.5, weight: .semibold))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .foregroundStyle(controller.state.isAutoScrolling ? p.accentOn : p.fgEmphasis)
                    .padding(.horizontal, 10)
                    .frame(height: 26)
                    .background(controller.state.isAutoScrolling ? p.brand : buttonBg, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(controller.state.isAutoScrolling ? p.brand : buttonBorder, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                HStack(spacing: 4) {
                    toolbarIconButton(label: "−", active: false, width: 22, palette: p, buttonBg: buttonBg, buttonBorder: buttonBorder, help: "Slower scroll") {
                        controller.state.adjustSpeed(by: -6)
                    }
                    Slider(value: $controller.state.scrollSpeedPxPerSec, in: 10...120)
                        .frame(width: 82)
                        .tint(p.brand)
                        .osInteractiveCursor()
                    toolbarIconButton(label: "+", active: false, width: 22, palette: p, buttonBg: buttonBg, buttonBorder: buttonBorder, help: "Faster scroll") {
                        controller.state.adjustSpeed(by: 6)
                    }
                    Text("\(Int(controller.state.scrollSpeedPxPerSec))px/s")
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(p.muted)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                        .frame(minWidth: 44, alignment: .trailing)
                }

                Spacer()

                Button {
                    controller.dispatchCommand(.resetScroll)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.counterclockwise")
                            .font(.system(size: 11, weight: .semibold))
                        Text(i18n.pick(en: "Top", fr: "Début", fa: "ابتدا"))
                            .font(.system(size: 11, weight: .medium))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .foregroundStyle(p.fg)
                    .padding(.horizontal, 8)
                    .frame(height: 24)
                    .background(buttonBg, in: RoundedRectangle(cornerRadius: 6))
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(buttonBorder, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .help("Reset teleprompter scroll to top")
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 8)

            Divider().overlay(buttonBorder)

            TeleprompterTextView(controller: controller, darkMode: isDark)
                .scaleEffect(x: controller.state.isMirrored ? -1 : 1, y: 1)
                .background(editorBg)
        }
        .frame(minWidth: 460, idealWidth: 484, minHeight: 280, idealHeight: 348)
        .background(toolbarBg)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(isDark ? .dark : .light)
        .osDefaultCursor()
        .onReceive(timer) { _ in
            guard controller.state.isAutoScrolling else { return }
            controller.state.step(deltaSec: 1.0 / 30.0)
        }
    }

    private func toolbarIconButton(
        label: String,
        isBoldText: Bool = false,
        isItalicText: Bool = false,
        active: Bool,
        width: CGFloat = 26,
        palette p: ResolvedThemePalette,
        buttonBg: Color,
        buttonBorder: Color,
        help: String,
        action: @escaping () -> Void
    ) -> some View {
        let base = Font.system(size: 12, weight: isBoldText ? .bold : .semibold)
        return Button(action: action) {
            Text(label)
                .font(isItalicText ? base.italic() : base)
                .foregroundStyle(active ? p.accentOn : p.fg)
                .frame(width: width, height: 24)
                .background(active ? p.brand : buttonBg, in: RoundedRectangle(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : buttonBorder, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
        .help(help)
    }

    private func toolbarSymbolButton(
        systemName: String,
        active: Bool,
        tint: Color? = nil,
        palette p: ResolvedThemePalette,
        buttonBg: Color,
        buttonBorder: Color,
        help: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 11.5, weight: .semibold))
                .foregroundStyle(active ? p.accentOn : (tint ?? p.fg))
                .frame(width: 26, height: 24)
                .background(active ? p.brand : buttonBg, in: RoundedRectangle(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(active ? p.brand : buttonBorder, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
        .help(help)
    }
}
