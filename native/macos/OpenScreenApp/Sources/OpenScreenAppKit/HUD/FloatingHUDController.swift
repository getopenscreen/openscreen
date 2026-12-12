import AppKit
import Foundation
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
}

public final class FloatingHUDPanel: NSPanel {
    public override var canBecomeKey: Bool { true }
    public override var canBecomeMain: Bool { false }
}

@MainActor
public final class FloatingHUDController: ObservableObject {
    public static let shared = FloatingHUDController()

    @Published public var isVertical: Bool = false
    @Published public var editableCursor: Bool = true
    @Published public var isVisible: Bool = false

    public private(set) var panel: FloatingHUDPanel?
    private var cursorPollTimer: Timer?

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
        i18n: LocalizationManager = .shared
    ) {
        if panel == nil {
            let content = FloatingHUDView(
                hud: self,
                capture: capture,
                webcam: webcam,
                i18n: i18n
            )
            let hosting = NSHostingController(rootView: content)
            let screenFrame = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
            let width: CGFloat = 780
            let height: CGFloat = 86
            let originX = screenFrame.midX - width * 0.5
            let originY = screenFrame.minY + 24

            let hudPanel = FloatingHUDPanel(
                contentRect: NSRect(x: originX, y: originY, width: width, height: height),
                styleMask: [.borderless, .nonactivatingPanel],
                backing: .buffered,
                defer: false
            )
            hudPanel.level = .floating
            hudPanel.isOpaque = false
            hudPanel.backgroundColor = .clear
            hudPanel.hasShadow = true
            hudPanel.isMovableByWindowBackground = true
            // Multi-Spaces + Fullscreen auxiliary. Never set `sharingType = .none` (macOS 26+ bug);
            // instead pass `windowNumber` to `SCContentFilter(excludingWindows:)`.
            hudPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            hudPanel.contentViewController = hosting
            hudPanel.ignoresMouseEvents = true
            self.panel = hudPanel
        }

        panel?.orderFrontRegardless()
        isVisible = true
        startCursorHitTestPoll()
    }

    public func hide() {
        stopCursorHitTestPoll()
        panel?.orderOut(nil)
        isVisible = false
    }

    private func startCursorHitTestPoll() {
        cursorPollTimer?.invalidate()
        cursorPollTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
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
        let barSize = isVertical ? CGSize(width: 72, height: 420) : CGSize(width: 760, height: 60)
        let interactiveRect = HUDHitTester.defaultInteractiveBarRect(
            panelSize: panel.frame.size,
            barSize: barSize
        )
        let hit = HUDHitTester.shouldAcceptMouseEvents(
            windowPoint: windowPoint,
            interactiveRects: [interactiveRect]
        )
        if panel.ignoresMouseEvents == hit {
            panel.ignoresMouseEvents = !hit
        }
    }
}

public struct FloatingHUDView: View {
    @ObservedObject var hud: FloatingHUDController
    @ObservedObject var capture: NativeScreenCaptureManager
    @ObservedObject var webcam: WebcamCaptureManager
    @ObservedObject var i18n: LocalizationManager

    @State private var showDevicePopover = false

    public var body: some View {
        let layout = hud.isVertical
            ? AnyLayout(VStackLayout(spacing: 10))
            : AnyLayout(HStackLayout(spacing: 10))

        layout {
            Button {
                hud.isVertical.toggle()
            } label: {
                Image(systemName: hud.isVertical ? "rectangle.split.3x1" : "rectangle.split.1x2")
            }
            .buttonStyle(.borderless)
            .help("Toggle HUD orientation")

            Divider().frame(width: hud.isVertical ? 28 : 1, height: hud.isVertical ? 1 : 24)

            Button {
                hud.onOpenSourceSelector?()
            } label: {
                Label(capture.selectedSource?.title ?? i18n.string("hud.source"), systemImage: "display")
                    .lineLimit(1)
            }
            .buttonStyle(.bordered)

            Toggle(isOn: $capture.captureSystemAudio) {
                Image(systemName: capture.captureSystemAudio ? "speaker.wave.2.fill" : "speaker.slash")
            }
            .toggleStyle(.button)
            .help("System Audio")

            Toggle(isOn: $capture.captureMicrophone) {
                Image(systemName: capture.captureMicrophone ? "mic.fill" : "mic.slash")
            }
            .toggleStyle(.button)
            .help("Microphone")

            Button {
                if webcam.isRunning {
                    webcam.stopPreview()
                } else {
                    webcam.startPreview()
                }
                hud.onToggleCameraPreview?()
            } label: {
                Image(systemName: webcam.isRunning ? "video.fill" : "video.slash")
            }
            .buttonStyle(.bordered)
            .help("Camera Preview")

            Button {
                showDevicePopover.toggle()
            } label: {
                Image(systemName: "gearshape")
            }
            .buttonStyle(.borderless)
            .popover(isPresented: $showDevicePopover) {
                deviceSettingsPopover
            }

            Toggle(isOn: $hud.editableCursor) {
                Image(systemName: "cursorarrow.motionlines")
            }
            .toggleStyle(.button)
            .help("Editable Cursor")

            Divider().frame(width: hud.isVertical ? 28 : 1, height: hud.isVertical ? 1 : 24)

            if capture.isRecording {
                Button {
                    Task { _ = await capture.stopRecording() }
                } label: {
                    Label(i18n.string("hud.stop"), systemImage: "stop.circle.fill")
                        .foregroundStyle(.white)
                }
                .buttonStyle(.borderedProminent)
                .tint(.red)

                Button {
                    capture.togglePause()
                } label: {
                    Image(systemName: capture.isPaused ? "play.fill" : "pause.fill")
                }
                .buttonStyle(.bordered)

                Text(formatElapsed(capture.elapsedSeconds))
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.red)
            } else {
                Button {
                    hud.onStartCountdownAndRecord?()
                } label: {
                    Label(i18n.string("hud.record"), systemImage: "record.circle")
                        .foregroundStyle(.black)
                }
                .buttonStyle(.borderedProminent)
                .tint(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))

                Button(i18n.string("hud.studio")) {
                    hud.onOpenStudio?()
                }
                .buttonStyle(.bordered)
            }

            Button {
                hud.onToggleNotes?()
            } label: {
                Image(systemName: "note.text")
            }
            .buttonStyle(.borderless)
            .help("Notes / Teleprompter")

            Button {
                hud.hide()
            } label: {
                Image(systemName: "eye.slash")
            }
            .buttonStyle(.borderless)
            .help("Hide Bar")

            Button {
                hud.onQuit?()
            } label: {
                Image(systemName: "xmark.circle")
            }
            .buttonStyle(.borderless)
            .help("Quit OpenScreen")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.ultraThickMaterial, in: RoundedRectangle(cornerRadius: 16))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .stroke(Color.white.opacity(0.14), lineWidth: 1)
        )
        .padding(8)
    }

    private var deviceSettingsPopover: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Device Settings").font(.headline)
            Picker("Microphone", selection: $webcam.selectedMicrophoneId) {
                ForEach(webcam.microphones) { mic in
                    Text(mic.name).tag(Optional(mic.id))
                }
            }
            Picker("Camera", selection: $webcam.selectedCameraId) {
                ForEach(webcam.cameras) { cam in
                    Text(cam.name).tag(Optional(cam.id))
                }
            }
            HStack {
                Text("Mic level").font(.caption)
                ProgressView(value: Double(webcam.micInputLevel), total: 1.0)
            }
        }
        .padding(14)
        .frame(width: 280)
    }

    private func formatElapsed(_ sec: TimeInterval) -> String {
        let total = max(0, Int(sec))
        return String(format: "%02d:%02d", total / 60, total % 60)
    }
}
