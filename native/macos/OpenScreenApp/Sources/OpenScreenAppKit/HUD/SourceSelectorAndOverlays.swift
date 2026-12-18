import AppKit
import Foundation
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
                    .buttonStyle(.bordered)
                }
                Button {
                    Task { await capture.refreshShareableSources() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .help(i18n.string("rec.picker.refreshHint"))
            }

            Picker(i18n.string("rec.picker.type"), selection: $activeTab) {
                Text("\(i18n.string("rec.picker.screens")) (\(screenCount))").tag(CaptureSourceDescriptor.Kind.display)
                Text("\(i18n.string("rec.picker.windows")) (\(windowCount))").tag(CaptureSourceDescriptor.Kind.window)
            }
            .pickerStyle(.segmented)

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
                    } else {
                        Text(i18n.string("rec.picker.empty"))
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                    Button(i18n.string("rec.picker.refresh")) {
                        Task { await capture.refreshShareableSources() }
                    }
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
                                                .foregroundStyle(selected ? Color(hex: "#10b981") : .secondary)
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
                                        .stroke(selected ? Color(hex: "#10b981") : Color.secondary.opacity(0.25), lineWidth: selected ? 2 : 1)
                                )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            HStack {
                Button(i18n.string("rec.cancel")) {
                    onSelectAndClose(nil)
                }
                Spacer()
                Button(i18n.string("rec.picker.share")) {
                    onSelectAndClose(capture.selectedSource)
                }
                .buttonStyle(.borderedProminent)
                .tint(Color(hex: "#10b981"))
                .disabled(capture.selectedSource == nil)
            }
        }
        .padding(20)
        .frame(width: 600, height: 450)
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
        let view = SourceSelectorView(capture: capture, i18n: i18n) { [weak self] chosen in
            self?.window?.close()
            self?.window = nil
            onSelected(chosen)
        }
        let hosting = NSHostingController(rootView: view)
        let win = NSWindow(contentViewController: hosting)
        win.title = i18n.string("rec.picker.windowTitle")
        win.styleMask = [.titled, .closable]
        win.center()
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
    }
}

/// Floating click-through 3 -> 2 -> 1 countdown overlay (`Escape` cancels; excluded via SCContentFilter, never sharingType=.none).
@MainActor
public final class CountdownOverlayController {
    public static let shared = CountdownOverlayController()
    private var window: NSWindow?
    private var timer: Timer?
    private var escapeMonitor: Any?

    public var excludedWindowNumber: UInt32? {
        guard let num = window?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func startCountdown(seconds: Int = 3, onComplete: @escaping () -> Void) {
        cancel()
        guard seconds > 0 else {
            onComplete()
            return
        }

        let state = CountdownModel(remaining: seconds)
        let hosting = NSHostingController(rootView: CountdownOverlayView(model: state))
        let screenFrame = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let win = NSWindow(
            contentRect: screenFrame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        win.level = .screenSaver
        win.isOpaque = false
        win.backgroundColor = .clear
        win.ignoresMouseEvents = true
        win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        win.contentViewController = hosting
        win.orderFrontRegardless()
        self.window = win

        escapeMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] ev in
            if ev.keyCode == 53 { // Escape
                Task { @MainActor [weak self] in
                    self?.cancel()
                }
            }
        }

        timer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if state.remaining > 1 {
                    state.remaining -= 1
                } else {
                    self.cancel()
                    onComplete()
                }
            }
        }
    }

    public func cancel() {
        timer?.invalidate()
        timer = nil
        if let escapeMonitor {
            NSEvent.removeMonitor(escapeMonitor)
            self.escapeMonitor = nil
        }
        window?.orderOut(nil)
        window = nil
    }
}

@MainActor
private final class CountdownModel: ObservableObject {
    @Published var remaining: Int
    init(remaining: Int) { self.remaining = remaining }
}

private struct CountdownOverlayView: View {
    @ObservedObject var model: CountdownModel

    var body: some View {
        VStack(spacing: 12) {
            Text("\(model.remaining)")
                .font(.system(size: 86, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
                .frame(width: 164, height: 164)
                .background(Color(hex: "#14171c").opacity(0.88), in: Circle())
                .overlay(Circle().stroke(Color(hex: "#10b981"), lineWidth: 4))
                .shadow(color: .black.opacity(0.45), radius: 24)
            Text("Press Esc to cancel")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(.white.opacity(0.9))
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(Color(hex: "#14171c").opacity(0.8), in: Capsule())
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Floating draggable & resizable camera preview (`160 / 224 / 320` sizes + hover controls).
@MainActor
public final class FloatingCameraPreviewController: ObservableObject {
    public static let shared = FloatingCameraPreviewController()
    public static let allowedSizes: [CGFloat] = [160, 224, 320]

    @Published public var bubbleSize: CGFloat = 224
    @Published public var mirrored: Bool = true
    @Published public var circular: Bool = true
    @Published public var isVisible: Bool = false

    public private(set) var panel: NSPanel?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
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
            let newFrame = NSRect(
                x: oldFrame.midX - size * 0.5,
                y: oldFrame.midY - size * 0.5,
                width: size,
                height: size
            )
            p.setFrame(newFrame, display: true, animate: true)
        }
    }

    public func show(webcam: WebcamCaptureManager = .shared) {
        if panel == nil {
            let hosting = NSHostingController(rootView: FloatingCameraBubbleView(controller: self, webcam: webcam))
            let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let p = FloatingHUDPanel(
                contentRect: NSRect(x: screen.maxX - bubbleSize - 32, y: screen.minY + 110, width: bubbleSize, height: bubbleSize),
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.level = .floating
            p.isOpaque = false
            p.backgroundColor = .clear
            p.isMovableByWindowBackground = true
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.contentViewController = hosting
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

private struct FloatingCameraBubbleView: View {
    @ObservedObject var controller: FloatingCameraPreviewController
    @ObservedObject var webcam: WebcamCaptureManager
    @State private var hovered = false

    var body: some View {
        let radius = controller.circular ? controller.bubbleSize * 0.5 : 18
        ZStack(alignment: .bottom) {
            Group {
                if webcam.isRunning {
                    CameraPreviewLayerView(session: webcam.captureSession, mirrored: controller.mirrored)
                } else {
                    ZStack {
                        Color(hex: "#14171c")
                        Image(systemName: "video.slash")
                            .font(.largeTitle)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: radius))
            .overlay(
                RoundedRectangle(cornerRadius: radius)
                    .stroke(Color.white.opacity(0.28), lineWidth: 2)
            )

            if hovered {
                HStack(spacing: 6) {
                    Button { controller.cycleSize() } label: {
                        Text("\(Int(controller.bubbleSize))")
                            .font(.system(size: 10, weight: .semibold, design: .monospaced))
                    }
                    .help("Cycle size (160 / 224 / 320)")

                    Button { controller.mirrored.toggle() } label: {
                        Image(systemName: "arrow.left.and.right.righttriangle.left.righttriangle.right")
                    }
                    .help("Mirror camera")

                    Button { controller.circular.toggle() } label: {
                        Image(systemName: controller.circular ? "square" : "circle")
                    }
                    .help("Toggle circle / rounded")

                    Button { controller.hide() } label: {
                        Image(systemName: "xmark")
                    }
                    .help("Hide camera bubble")
                }
                .font(.system(size: 11))
                .foregroundStyle(.white)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(Color(hex: "#14171c").opacity(0.88), in: Capsule())
                .overlay(Capsule().stroke(Color.white.opacity(0.14), lineWidth: 1))
                .buttonStyle(.plain)
                .padding(.bottom, 12)
                .transition(.opacity)
            }
        }
        .frame(width: controller.bubbleSize, height: controller.bubbleSize)
        .onHover { hovered = $0 }
    }
}

/// Pure testable teleprompter scrolling logic for `NotesWindow`.
public struct NotesTeleprompterState: Equatable, Sendable {
    public var text: String
    public var fontSize: Double
    public var scrollSpeedPxPerSec: Double
    public var scrollOffset: Double
    public var isAutoScrolling: Bool

    public init(
        text: String = "Welcome! Introduce the key workflow and press Record when ready.",
        fontSize: Double = 18,
        scrollSpeedPxPerSec: Double = 28,
        scrollOffset: Double = 0,
        isAutoScrolling: Bool = false
    ) {
        self.text = text
        self.fontSize = fontSize
        self.scrollSpeedPxPerSec = scrollSpeedPxPerSec
        self.scrollOffset = scrollOffset
        self.isAutoScrolling = isAutoScrolling
    }

    public mutating func step(deltaSec: Double) {
        guard isAutoScrolling, deltaSec > 0 else { return }
        scrollOffset = max(0, scrollOffset + scrollSpeedPxPerSec * deltaSec)
    }
}

@MainActor
public final class NotesWindowController: ObservableObject {
    public static let shared = NotesWindowController()
    @Published public var state: NotesTeleprompterState
    @Published public var isVisible: Bool = false
    public private(set) var panel: NSPanel?

    private var notesFileURL: URL {
        AppServicesStore.shared.configDir.appendingPathComponent("notes.txt")
    }

    public init() {
        let url = AppServicesStore.shared.configDir.appendingPathComponent("notes.txt")
        let saved = (try? String(contentsOf: url, encoding: .utf8))
            ?? "Welcome! Introduce the key workflow and press Record when ready."
        self.state = NotesTeleprompterState(text: saved)
    }

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func persistNotes() {
        try? state.text.write(to: notesFileURL, atomically: true, encoding: .utf8)
    }

    public func toggle() {
        if panel?.isVisible == true {
            persistNotes()
            panel?.orderOut(nil)
            isVisible = false
            return
        }
        if panel == nil {
            let hosting = NSHostingController(rootView: NotesTeleprompterView(controller: self))
            let p = FloatingHUDPanel(
                contentRect: NSRect(x: 100, y: 180, width: 380, height: 280),
                styleMask: [.titled, .closable, .resizable, .utilityWindow, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            p.title = "OpenScreen Notes"
            p.level = .floating
            p.appearance = NSAppearance(named: .darkAqua)
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.isReleasedWhenClosed = false
            p.contentViewController = hosting
            self.panel = p
        }
        panel?.orderFrontRegardless()
        isVisible = true
    }
}

private struct NotesTeleprompterView: View {
    @ObservedObject var controller: NotesWindowController
    private let timer = Timer.publish(every: 1.0 / 30.0, on: .main, in: .common).autoconnect()

    var body: some View {
        VStack(spacing: 8) {
            HStack {
                Button {
                    controller.state.isAutoScrolling.toggle()
                } label: {
                    Label(
                        controller.state.isAutoScrolling ? "Pause" : "Teleprompter",
                        systemImage: controller.state.isAutoScrolling ? "pause.fill" : "play.fill"
                    )
                }
                .buttonStyle(.bordered)

                Slider(value: $controller.state.scrollSpeedPxPerSec, in: 10...90)
                    .frame(width: 90)
                Stepper("Aa \(Int(controller.state.fontSize))", value: $controller.state.fontSize, in: 12...36, step: 2)
                    .font(.caption)
            }
            .padding(.horizontal, 10)
            .padding(.top, 8)

            TextEditor(text: $controller.state.text)
                .font(.system(size: controller.state.fontSize))
                .scrollContentBackground(.hidden)
                .background(Color(hex: "#14181f"))
                .foregroundStyle(Color(hex: "#e6e9ef"))
                .padding(8)
                .onChange(of: controller.state.text) { _ in
                    controller.persistNotes()
                }
        }
        .background(Color(hex: "#0a0d12"))
        .preferredColorScheme(.dark)
        .onReceive(timer) { _ in
            controller.state.step(deltaSec: 1.0 / 30.0)
        }
    }
}
