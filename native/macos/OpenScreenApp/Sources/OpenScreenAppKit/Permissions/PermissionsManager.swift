import AppKit
import ApplicationServices
import AVFoundation
import CoreGraphics
import Foundation
import SwiftUI

public enum PermissionKind: String, CaseIterable, Identifiable, Sendable {
    case screen
    case systemAudio
    case accessibility
    case microphone
    case camera

    public var id: String { rawValue }
}

public enum PermissionStatus: String, Equatable, Sendable {
    case granted
    case denied
    case notDetermined
    case restricted
}

public enum PermissionLevel: String, Equatable, Sendable {
    case required
    case recommended
    case optional
}

public struct PermissionsSnapshot: Equatable, Sendable {
    public var screen: PermissionStatus
    public var systemAudio: PermissionStatus
    public var accessibility: PermissionStatus
    public var microphone: PermissionStatus
    public var camera: PermissionStatus
    public var screenRequired: Bool
    public var screenRequiresRelaunch: Bool
    public var macOSMajorVersion: Int

    public init(
        screen: PermissionStatus,
        systemAudio: PermissionStatus,
        accessibility: PermissionStatus,
        microphone: PermissionStatus,
        camera: PermissionStatus,
        screenRequired: Bool,
        screenRequiresRelaunch: Bool = false,
        macOSMajorVersion: Int = ProcessInfo.processInfo.operatingSystemVersion.majorVersion
    ) {
        self.screen = screen
        self.systemAudio = systemAudio
        self.accessibility = accessibility
        self.microphone = microphone
        self.camera = camera
        self.screenRequired = screenRequired
        self.screenRequiresRelaunch = screenRequiresRelaunch
        self.macOSMajorVersion = macOSMajorVersion
    }

    public func status(for kind: PermissionKind) -> PermissionStatus {
        switch kind {
        case .screen: return screen
        case .systemAudio: return systemAudio
        case .accessibility: return accessibility
        case .microphone: return microphone
        case .camera: return camera
        }
    }
}

@MainActor
public final class PermissionsManager: ObservableObject {
    public static let shared = PermissionsManager()

    @Published public private(set) var snapshot: PermissionsSnapshot

    public init() {
        self.snapshot = Self.readCurrentSnapshot()
    }

    public static func usesSystemPickerByDefault() -> Bool {
        if ProcessInfo.processInfo.environment["OPENSCREEN_MAC_SOURCE_PICKER"] == "legacy" {
            return false
        }
        let ver = ProcessInfo.processInfo.operatingSystemVersion
        return ver.majorVersion > 15 || (ver.majorVersion == 15 && ver.minorVersion >= 2)
    }

    public static func readCurrentSnapshot() -> PermissionsSnapshot {
        let screenGranted = CGPreflightScreenCaptureAccess()
        let screenStatus: PermissionStatus = screenGranted ? .granted : .notDetermined
        let axStatus: PermissionStatus = AXIsProcessTrusted() ? .granted : .notDetermined
        let micStatus = mapAVAuth(AVCaptureDevice.authorizationStatus(for: .audio))
        let camStatus = mapAVAuth(AVCaptureDevice.authorizationStatus(for: .video))
        let usesSystemPicker = usesSystemPickerByDefault()

        return PermissionsSnapshot(
            screen: screenStatus,
            systemAudio: screenGranted ? .granted : .notDetermined,
            accessibility: axStatus,
            microphone: micStatus,
            camera: camStatus,
            screenRequired: !usesSystemPicker
        )
    }

    private static func mapAVAuth(_ status: AVAuthorizationStatus) -> PermissionStatus {
        switch status {
        case .authorized: return .granted
        case .denied: return .denied
        case .restricted: return .restricted
        case .notDetermined: return .notDetermined
        @unknown default: return .notDetermined
        }
    }

    public func refresh() {
        snapshot = Self.readCurrentSnapshot()
    }

    public func request(_ kind: PermissionKind) async {
        switch kind {
        case .screen, .systemAudio:
            _ = CGRequestScreenCaptureAccess()
        case .accessibility:
            let opts = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
            _ = AXIsProcessTrustedWithOptions(opts)
        case .microphone:
            _ = await AVCaptureDevice.requestAccess(for: .audio)
        case .camera:
            _ = await AVCaptureDevice.requestAccess(for: .video)
        }
        refresh()
    }

    public func openSystemSettings(for kind: PermissionKind) {
        let anchor: String
        switch kind {
        case .screen: anchor = "Privacy_ScreenCapture"
        case .systemAudio: anchor = "Privacy_AudioCapture"
        case .accessibility: anchor = "Privacy_Accessibility"
        case .microphone: anchor = "Privacy_Microphone"
        case .camera: anchor = "Privacy_Camera"
        }
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)") {
            NSWorkspace.shared.open(url)
        }
    }
}

public struct PermissionsView: View {
    @ObservedObject var manager: PermissionsManager
    @ObservedObject var i18n: LocalizationManager

    private let timer = Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()

    @MainActor
    public init(manager: PermissionsManager = .shared, i18n: LocalizationManager = .shared) {
        self.manager = manager
        self.i18n = i18n
    }

    private var rows: [(kind: PermissionKind, title: String, subtitle: String, icon: String, level: PermissionLevel)] {
        let first: (PermissionKind, String, String, String, PermissionLevel) = manager.snapshot.screenRequired
            ? (.screen, "Screen Recording", "Capture displays, windows, and system audio via ScreenCaptureKit.", "display", .required)
            : (.systemAudio, "System Audio", "Capture desktop audio alongside Apple's system picker (macOS 15.2+).", "speaker.wave.2", .optional)
        return [
            first,
            (.accessibility, "Accessibility", "Track cursor clicks and global shortcut Cmd+Shift+O for smart auto-zoom.", "accessibility", .recommended),
            (.microphone, "Microphone", "Record narration and voiceovers synchronized to the timeline.", "mic.fill", .optional),
            (.camera, "Camera", "Show live webcam PiP overlay and record camera sidecar track.", "video.fill", .optional),
        ]
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(i18n.string("permissions.title"))
                .font(.title3.weight(.semibold))
            Text("Grant native macOS access for capture, cursor telemetry, mic, and camera. OpenScreen excludes its own HUD via SCContentFilter(excludingWindows:) without hiding windows.")
                .font(.subheadline)
                .foregroundStyle(.secondary)

            ForEach(rows, id: \.kind) { row in
                let status = manager.snapshot.status(for: row.kind)
                HStack(spacing: 12) {
                    Image(systemName: row.icon)
                        .font(.title3)
                        .foregroundStyle(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
                        .frame(width: 28)

                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text(row.title).font(.headline)
                            Text(row.level.rawValue.capitalized)
                                .font(.caption2.weight(.medium))
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Color.secondary.opacity(0.18), in: Capsule())
                        }
                        Text(row.subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }

                    Spacer()

                    if status == .granted {
                        Label("Granted", systemImage: "checkmark.circle.fill")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.green)
                    } else {
                        Button(status == .denied ? "Open Settings" : "Grant Access") {
                            if status == .denied {
                                manager.openSystemSettings(for: row.kind)
                            } else {
                                Task { await manager.request(row.kind) }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
                .padding(12)
                .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
            }

            if manager.snapshot.macOSMajorVersion >= 15 {
                HStack(spacing: 8) {
                    Image(systemName: "info.circle")
                        .foregroundStyle(.orange)
                    Text("macOS 15+: If macOS asks to bypass the private window picker, click Allow to keep direct capture active.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                .padding(.top, 4)
            }
        }
        .padding(24)
        .frame(width: 560)
        .onReceive(timer) { _ in
            manager.refresh()
        }
    }
}

@MainActor
public final class PermissionsWindowController {
    public static let shared = PermissionsWindowController()
    private var window: NSWindow?

    public func show() {
        if let existing = window {
            existing.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        let hosting = NSHostingController(rootView: PermissionsView())
        let win = NSWindow(contentViewController: hosting)
        win.title = "OpenScreen Permissions"
        win.styleMask = [.titled, .closable]
        win.isReleasedWhenClosed = false
        win.center()
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        self.window = win
    }
}
