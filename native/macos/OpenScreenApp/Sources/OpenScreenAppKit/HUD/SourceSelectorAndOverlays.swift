import AppKit
import Foundation
import SwiftUI

public struct SourceSelectorView: View {
    @ObservedObject var capture: NativeScreenCaptureManager
    @State private var activeTab: CaptureSourceDescriptor.Kind = .display
    public var onSelectAndClose: (CaptureSourceDescriptor?) -> Void

    @MainActor
    public init(
        capture: NativeScreenCaptureManager = .shared,
        onSelectAndClose: @escaping (CaptureSourceDescriptor?) -> Void
    ) {
        self.capture = capture
        self.onSelectAndClose = onSelectAndClose
    }

    private var filteredSources: [CaptureSourceDescriptor] {
        capture.availableSources.filter { $0.kind == activeTab }
    }

    public var body: some View {
        VStack(spacing: 14) {
            HStack {
                Text("Select Capture Source")
                    .font(.headline)
                Spacer()
                if PermissionsManager.usesSystemPickerByDefault() {
                    Button("macOS System Picker…") {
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
            }

            Picker("Source Type", selection: $activeTab) {
                Text("Screens").tag(CaptureSourceDescriptor.Kind.display)
                Text("Windows").tag(CaptureSourceDescriptor.Kind.window)
            }
            .pickerStyle(.segmented)

            if filteredSources.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "rectangle.dashed")
                        .font(.largeTitle)
                        .foregroundStyle(.secondary)
                    Text("No shareable sources detected yet.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Button("Refresh Sources") {
                        Task { await capture.refreshShareableSources() }
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 180), spacing: 12)], spacing: 12) {
                        ForEach(filteredSources) { source in
                            let selected = capture.selectedSource?.id == source.id
                            Button {
                                capture.selectedSource = source
                            } label: {
                                VStack(alignment: .leading, spacing: 6) {
                                    ZStack {
                                        RoundedRectangle(cornerRadius: 8)
                                            .fill(Color.secondary.opacity(0.15))
                                            .frame(height: 92)
                                        Image(systemName: source.kind == .display ? "display" : "macwindow")
                                            .font(.title)
                                            .foregroundStyle(selected ? Color.accentColor : .secondary)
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
                                        .stroke(selected ? Color.green : Color.secondary.opacity(0.25), lineWidth: selected ? 2 : 1)
                                )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            HStack {
                Button("Cancel") {
                    onSelectAndClose(nil)
                }
                Spacer()
                Button("Share Selected") {
                    onSelectAndClose(capture.selectedSource)
                }
                .buttonStyle(.borderedProminent)
                .disabled(capture.selectedSource == nil)
            }
        }
        .padding(20)
        .frame(width: 560, height: 420)
        .task {
            await capture.refreshShareableSources()
        }
    }
}

@MainActor
public final class SourceSelectorWindowController {
    public static let shared = SourceSelectorWindowController()
    private var window: NSWindow?

    public func show(capture: NativeScreenCaptureManager = .shared, onSelected: @escaping (CaptureSourceDescriptor?) -> Void) {
        let view = SourceSelectorView(capture: capture) { [weak self] chosen in
            self?.window?.close()
            self?.window = nil
            onSelected(chosen)
        }
        let hosting = NSHostingController(rootView: view)
        let win = NSWindow(contentViewController: hosting)
        win.title = "Choose Capture Source"
        win.styleMask = [.titled, .closable]
        win.center()
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
    }
}

@MainActor
public final class CountdownOverlayController {
    public static let shared = CountdownOverlayController()
    private var window: NSWindow?
    private var timer: Timer?

    public func startCountdown(seconds: Int = 3, onComplete: @escaping () -> Void) {
        cancel()
        guard seconds > 0 else {
            onComplete()
            return
        }

        let state = CountdownModel(remaining: seconds)
        let hosting = NSHostingController(rootView: CountdownOverlayView(model: state) { [weak self] in
            self?.cancel()
        })
        let screenFrame = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let win = NSWindow(
            contentRect: screenFrame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        win.level = .screenSaver
        win.isOpaque = false
        win.backgroundColor = NSColor.black.withAlphaComponent(0.35)
        win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        win.contentViewController = hosting
        win.makeKeyAndOrderFront(nil)
        self.window = win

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
    var onCancel: () -> Void

    var body: some View {
        VStack(spacing: 16) {
            Text("\(model.remaining)")
                .font(.system(size: 86, weight: .bold, design: .rounded))
                .foregroundStyle(.white)
                .frame(width: 160, height: 160)
                .background(.ultraThinMaterial, in: Circle())
                .overlay(Circle().stroke(Color.green, lineWidth: 4))
            Button("Cancel (Esc)") {
                onCancel()
            }
            .keyboardShortcut(.escape, modifiers: [])
            .buttonStyle(.bordered)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

@MainActor
public final class FloatingCameraPreviewController {
    public static let shared = FloatingCameraPreviewController()
    public private(set) var panel: NSPanel?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func show(webcam: WebcamCaptureManager = .shared) {
        if panel == nil {
            let hosting = NSHostingController(rootView: FloatingCameraBubbleView(webcam: webcam))
            let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let p = FloatingHUDPanel(
                contentRect: NSRect(x: screen.maxX - 240, y: screen.minY + 110, width: 200, height: 200),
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
    }

    public func hide() {
        panel?.orderOut(nil)
    }

    public func toggle(webcam: WebcamCaptureManager = .shared) {
        if panel?.isVisible == true {
            hide()
        } else {
            show(webcam: webcam)
        }
    }
}

private struct FloatingCameraBubbleView: View {
    @ObservedObject var webcam: WebcamCaptureManager
    @State private var mirrored = true
    @State private var circular = true

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            Group {
                if webcam.isRunning {
                    CameraPreviewLayerView(session: webcam.captureSession, mirrored: mirrored)
                } else {
                    ZStack {
                        Color.black.opacity(0.8)
                        Image(systemName: "video.slash")
                            .font(.largeTitle)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: circular ? 100 : 18))
            .overlay(
                RoundedRectangle(cornerRadius: circular ? 100 : 18)
                    .stroke(Color.white.opacity(0.28), lineWidth: 2)
            )

            HStack(spacing: 4) {
                Button { mirrored.toggle() } label: {
                    Image(systemName: "arrow.left.and.right.righttriangle.left.righttriangle.right")
                }
                Button { circular.toggle() } label: {
                    Image(systemName: circular ? "square" : "circle")
                }
            }
            .buttonStyle(.bordered)
            .controlSize(.mini)
            .padding(8)
        }
        .frame(width: 200, height: 200)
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
    @Published public var state = NotesTeleprompterState()
    public private(set) var panel: NSPanel?

    public var excludedWindowNumber: UInt32? {
        guard let num = panel?.windowNumber, num > 0 else { return nil }
        return UInt32(num)
    }

    public func toggle() {
        if panel?.isVisible == true {
            panel?.orderOut(nil)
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
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.isReleasedWhenClosed = false
            p.contentViewController = hosting
            self.panel = p
        }
        panel?.orderFrontRegardless()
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
                .padding(8)
        }
        .onReceive(timer) { _ in
            controller.state.step(deltaSec: 1.0 / 30.0)
        }
    }
}
