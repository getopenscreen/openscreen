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
    case requested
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

    private static let requestedKeyPrefix = "openscreen.permissions.requested."
    private static let completedKey = "openscreen.permissions.completed"

    @Published public private(set) var snapshot: PermissionsSnapshot
    @Published public private(set) var isPolling: Bool = false
    private var pollTimer: Timer?
    private var freshScreenGranted: Bool?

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

    public static func hasRequested(_ kind: PermissionKind, defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: requestedKeyPrefix + kind.rawValue)
    }

    public static func markRequested(_ kind: PermissionKind, defaults: UserDefaults = .standard) {
        defaults.set(true, forKey: requestedKeyPrefix + kind.rawValue)
    }

    public static func isCompleted(defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: completedKey)
    }

    public static func markCompleted(defaults: UserDefaults = .standard) {
        defaults.set(true, forKey: completedKey)
    }

    public static func clearCompleted(defaults: UserDefaults = .standard) {
        defaults.removeObject(forKey: completedKey)
    }

    /// Returns true when the permissions window should reopen at launch.
    /// On macOS 15.2+ (`screenRequired == false`) or after legacy Screen Recording is granted,
    /// keeps reopening until either all permissions are granted or the user explicitly closes
    /// the window (`completed == true`). App termination (e.g. System Settings' "Quit & Reopen")
    /// does not mark `completed`.
    public static func shouldShowAtLaunch(
        snapshot: PermissionsSnapshot,
        requestedScreen: Bool,
        completed: Bool
    ) -> Bool {
        let missingOptionalOrSystem =
            snapshot.accessibility != .granted
            || snapshot.microphone != .granted
            || snapshot.camera != .granted
            || snapshot.systemAudio == .notDetermined
        if !snapshot.screenRequired {
            if completed { return false }
            return missingOptionalOrSystem
        }
        if snapshot.screen != .granted || snapshot.screenRequiresRelaunch {
            return true
        }
        return !completed && (missingOptionalOrSystem || requestedScreen)
    }

    static func beginReviewIfNeeded(snapshot: PermissionsSnapshot, defaults: UserDefaults = .standard) -> Bool {
        // A newly required grant starts a new review. System Settings may relaunch
        // us without the legacy picker override that made the grant mandatory.
        if snapshot.screenRequired && (snapshot.screen != .granted || snapshot.screenRequiresRelaunch) {
            defaults.removeObject(forKey: completedKey)
        }
        return shouldShowAtLaunch(
            snapshot: snapshot,
            requestedScreen: hasRequested(.screen, defaults: defaults),
            completed: isCompleted(defaults: defaults)
        )
    }

    public func noteWindowClosed(snapshot overrideSnapshot: PermissionsSnapshot? = nil, defaults: UserDefaults = .standard) {
        let effective = overrideSnapshot ?? snapshot
        if !effective.screenRequired || (effective.screen == .granted && !effective.screenRequiresRelaunch) {
            Self.markCompleted(defaults: defaults)
        }
    }

    /// Computes a full macOS permission snapshot matching v2.5.0 `macPermissions.ts`:
    /// - `screen` honors a fresh subprocess probe so a grant made while running is visible immediately.
    /// - `accessibility` transitions from `.notDetermined` to `.denied` once requested so clicks open System Settings.
    /// - `systemAudio` on macOS 15.2+ uses `.requested` once asked (Apple exposes no public read API for
    ///   "System Audio Recording Only", though granting full Screen Recording also satisfies it).
    public static func evaluateSnapshot(
        appScreenGranted: Bool,
        freshScreenGranted: Bool?,
        accessibilityTrusted: Bool,
        microphoneStatus: PermissionStatus,
        cameraStatus: PermissionStatus,
        usesSystemPicker: Bool,
        requestedScreen: Bool,
        requestedAccessibility: Bool,
        requestedSystemAudio: Bool,
        macOSMajorVersion: Int = ProcessInfo.processInfo.operatingSystemVersion.majorVersion
    ) -> PermissionsSnapshot {
        let effectiveScreenGranted = freshScreenGranted ?? appScreenGranted
        let screenStatus: PermissionStatus = effectiveScreenGranted
            ? .granted
            : (requestedScreen ? .denied : .notDetermined)
        let screenRequiresRelaunch = effectiveScreenGranted && !appScreenGranted && !usesSystemPicker
        let axStatus: PermissionStatus = accessibilityTrusted
            ? .granted
            : (requestedAccessibility ? .denied : .notDetermined)
        let sysAudioStatus: PermissionStatus
        if !usesSystemPicker {
            sysAudioStatus = screenStatus
        } else if effectiveScreenGranted {
            sysAudioStatus = .granted
        } else if requestedSystemAudio {
            sysAudioStatus = .requested
        } else {
            sysAudioStatus = .notDetermined
        }

        return PermissionsSnapshot(
            screen: screenStatus,
            systemAudio: sysAudioStatus,
            accessibility: axStatus,
            microphone: microphoneStatus,
            camera: cameraStatus,
            screenRequired: !usesSystemPicker,
            screenRequiresRelaunch: screenRequiresRelaunch,
            macOSMajorVersion: macOSMajorVersion
        )
    }

    public static func readCurrentSnapshot(
        freshScreenGranted: Bool? = nil,
        defaults: UserDefaults = .standard
    ) -> PermissionsSnapshot {
        let appScreenGranted = CGPreflightScreenCaptureAccess()
        return evaluateSnapshot(
            appScreenGranted: appScreenGranted,
            freshScreenGranted: freshScreenGranted,
            accessibilityTrusted: AXIsProcessTrusted(),
            microphoneStatus: mapAVAuth(AVCaptureDevice.authorizationStatus(for: .audio)),
            cameraStatus: mapAVAuth(AVCaptureDevice.authorizationStatus(for: .video)),
            usesSystemPicker: usesSystemPickerByDefault(),
            requestedScreen: hasRequested(.screen, defaults: defaults),
            requestedAccessibility: hasRequested(.accessibility, defaults: defaults),
            requestedSystemAudio: hasRequested(.systemAudio, defaults: defaults)
        )
    }

    /// Spawns a fresh instance of our own executable with `--probe-screen-access` so
    /// `CGPreflightScreenCaptureAccess()` is not masked by this process's startup cache.
    private static func probeFreshScreenAccessAsync() async -> Bool? {
        guard let exeURL = Bundle.main.executableURL,
              exeURL.path.hasSuffix(".app/Contents/MacOS/OpenScreenApp") else {
            return nil
        }
        return await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                let proc = Process()
                proc.executableURL = exeURL
                proc.arguments = ["--probe-screen-access"]
                proc.standardOutput = Pipe()
                proc.standardError = Pipe()
                do {
                    try proc.run()
                    proc.waitUntilExit()
                    continuation.resume(returning: proc.terminationStatus == 0)
                } catch {
                    continuation.resume(returning: nil)
                }
            }
        }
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

    public func startPolling() {
        guard pollTimer == nil else { return }
        isPolling = true
        refreshWithFreshProbe()
        pollTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshWithFreshProbe()
            }
        }
    }

    public func stopPolling() {
        pollTimer?.invalidate()
        pollTimer = nil
        isPolling = false
    }

    public func refresh() {
        snapshot = Self.readCurrentSnapshot(freshScreenGranted: freshScreenGranted)
    }

    public func refreshWithFreshProbe() {
        refresh()
        if !CGPreflightScreenCaptureAccess() {
            Task { @MainActor [weak self] in
                let probed = await Self.probeFreshScreenAccessAsync()
                guard let self else { return }
                self.freshScreenGranted = probed
                self.snapshot = Self.readCurrentSnapshot(freshScreenGranted: probed)
            }
        } else {
            freshScreenGranted = true
        }
    }

    public func request(_ kind: PermissionKind) async {
        let current = snapshot.status(for: kind)
        if current == .granted || current == .restricted {
            return
        }
        if current == .denied || current == .requested {
            openSystemSettings(for: kind)
            return
        }
        switch kind {
        case .screen:
            Self.markRequested(.screen)
            _ = CGRequestScreenCaptureAccess()
            openSystemSettings(for: .screen)
        case .systemAudio:
            Self.markRequested(.systemAudio)
            if snapshot.screenRequired {
                _ = CGRequestScreenCaptureAccess()
            }
            openSystemSettings(for: .systemAudio)
        case .accessibility:
            Self.markRequested(.accessibility)
            let opts = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
            if !AXIsProcessTrustedWithOptions(opts) {
                openSystemSettings(for: .accessibility)
            }
        case .microphone:
            _ = await AVCaptureDevice.requestAccess(for: .audio)
        case .camera:
            _ = await AVCaptureDevice.requestAccess(for: .video)
        }
        refreshWithFreshProbe()
    }

    public func openSystemSettings(for kind: PermissionKind) {
        // Sending the user to System Settings may trigger macOS's "Quit & Reopen" prompt;
        // clear `completed` so the review resumes automatically on relaunch if other
        // permissions (such as Accessibility) still need attention.
        Self.clearCompleted()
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
    @ObservedObject var services: AppServicesStore

    @MainActor
    public init(
        manager: PermissionsManager = .shared,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore? = nil
    ) {
        self.manager = manager
        self.i18n = i18n
        self.services = services ?? AppServicesStore.shared
    }

    private var rows: [(kind: PermissionKind, title: String, subtitle: String, icon: String, level: PermissionLevel)] {
        let first: (PermissionKind, String, String, String, PermissionLevel) = manager.snapshot.screenRequired
            ? (
                .screen,
                i18n.pick(en: "Screen Recording", fr: "Screen Recording", fa: "ضبط صفحه‌نمایش"),
                i18n.pick(en: "Capture displays, windows, and system audio via ScreenCaptureKit.", fr: "Capture displays, windows, and system audio via ScreenCaptureKit.", fa: "ضبط نمایشگرها، پنجره‌ها و صدای سیستم از طریق ScreenCaptureKit."),
                "display",
                .required
            )
            : (
                .systemAudio,
                i18n.pick(en: "System Audio", fr: "System Audio", fa: "صدای سیستم"),
                i18n.pick(en: "Capture desktop audio alongside Apple's system picker (macOS 15.2+).", fr: "Capture desktop audio alongside Apple's system picker (macOS 15.2+).", fa: "ضبط صدای دسکتاپ همراه با انتخابگر سیستم اپل (macOS 15.2 به بالا)."),
                "speaker.wave.2",
                .optional
            )
        return [
            first,
            (
                .accessibility,
                i18n.pick(en: "Accessibility", fr: "Accessibility", fa: "دسترس‌پذیری"),
                i18n.pick(en: "Track cursor clicks and global shortcut Cmd+Shift+O for smart auto-zoom.", fr: "Track cursor clicks and global shortcut Cmd+Shift+O for smart auto-zoom.", fa: "ردیابی کلیک‌های نشانگر و میان‌بر سراسری Cmd+Shift+O برای بزرگ‌نمایی خودکار هوشمند."),
                "accessibility",
                .recommended
            ),
            (
                .microphone,
                i18n.pick(en: "Microphone", fr: "Microphone", fa: "میکروفون"),
                i18n.pick(en: "Record narration and voiceovers synchronized to the timeline.", fr: "Record narration and voiceovers synchronized to the timeline.", fa: "ضبط روایت و صداگذاری همگام با خط زمان."),
                "mic.fill",
                .optional
            ),
            (
                .camera,
                i18n.pick(en: "Camera", fr: "Camera", fa: "دوربین"),
                i18n.pick(en: "Show live webcam PiP overlay and record camera sidecar track.", fr: "Show live webcam PiP overlay and record camera sidecar track.", fa: "نمایش تصویر زندهٔ وب‌کم به‌صورت تصویر در تصویر و ضبط فایل جداگانهٔ دوربین."),
                "video.fill",
                .optional
            ),
        ]
    }

    private func levelLabel(_ level: PermissionLevel) -> String {
        switch level {
        case .required: return i18n.pick(en: "Required", fr: "Required", fa: "الزامی")
        case .recommended: return i18n.pick(en: "Recommended", fr: "Recommended", fa: "پیشنهادی")
        case .optional: return i18n.pick(en: "Optional", fr: "Optional", fa: "اختیاری")
        }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(i18n.string("permissions.title"))
                .font(.title3.weight(.semibold))
            Text(i18n.pick(
                en: "Grant native macOS access for capture, cursor telemetry, mic, and camera. OpenScreen excludes its own HUD via SCContentFilter(excludingWindows:) without hiding windows.",
                fr: "Grant native macOS access for capture, cursor telemetry, mic, and camera. OpenScreen excludes its own HUD via SCContentFilter(excludingWindows:) without hiding windows.",
                fa: "دسترسی‌های بومی macOS را برای ضبط، ردیابی نشانگر، میکروفون و دوربین فعال کنید. OpenScreen نوار ضبط خود را بدون پنهان کردن پنجره‌ها از تصویر ضبط‌شده حذف می‌کند."
            ))
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)

            ForEach(rows, id: \.kind) { row in
                let status = manager.snapshot.status(for: row.kind)
                HStack(alignment: .center, spacing: 12) {
                    Image(systemName: row.icon)
                        .font(.title3)
                        .foregroundStyle(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
                        .frame(width: 28)

                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text(row.title)
                                .font(.headline)
                                .lineLimit(1)
                            Text(levelLabel(row.level))
                                .font(.caption2.weight(.medium))
                                .lineLimit(1)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Color.secondary.opacity(0.18), in: Capsule())
                        }
                        Text(row.subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    Group {
                        if status == .granted {
                            Label(i18n.pick(en: "Granted", fr: "Granted", fa: "مجاز"), systemImage: "checkmark.circle.fill")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.green)
                        } else if status == .requested {
                            HStack(spacing: 8) {
                                Label(i18n.pick(en: "Requested", fr: "Requested", fa: "درخواست شده"), systemImage: "checkmark.circle")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(.teal)
                                Button(i18n.pick(en: "Open Settings", fr: "Open Settings", fa: "باز کردن تنظیمات")) {
                                    manager.openSystemSettings(for: row.kind)
                                }
                                .buttonStyle(.osBordered)
                                .controlSize(.small)
                            }
                        } else if status == .denied {
                            Button(i18n.pick(en: "Open Settings", fr: "Open Settings", fa: "باز کردن تنظیمات")) {
                                manager.openSystemSettings(for: row.kind)
                            }
                            .buttonStyle(.osBordered)
                        } else if status == .restricted {
                            Text(i18n.pick(en: "Restricted", fr: "Restricted", fa: "محدودشده"))
                                .font(.caption.weight(.medium))
                                .foregroundStyle(.secondary)
                        } else {
                            Button(i18n.pick(en: "Grant Access", fr: "Grant Access", fa: "اعطای دسترسی")) {
                                Task { await manager.request(row.kind) }
                            }
                            .buttonStyle(.osBorderedProminent)
                        }
                    }
                    .fixedSize(horizontal: true, vertical: false)
                }
                .padding(12)
                .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
            }

            if manager.snapshot.screenRequiresRelaunch {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "arrow.clockwise.circle.fill")
                        .foregroundStyle(.green)
                        .padding(.top, 1)
                    Text(i18n.pick(
                        en: "Screen Recording is granted. Quit and reopen OpenScreen for macOS to apply the new permission.",
                        fr: "Screen Recording is granted. Quit and reopen OpenScreen for macOS to apply the new permission.",
                        fa: "مجوز ضبط صفحه‌نمایش داده شد. برای اعمال آن، OpenScreen را ببندید و دوباره باز کنید."
                    ))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.top, 4)
            } else if manager.snapshot.macOSMajorVersion >= 15 {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "info.circle")
                        .foregroundStyle(.orange)
                        .padding(.top, 1)
                    Text(i18n.pick(
                        en: "macOS 15+: System Audio uses macOS's 'System Audio Recording Only' list (macOS does not expose a live read-back API). Once enabled in System Settings, audio records normally.",
                        fr: "macOS 15+: System Audio uses macOS's 'System Audio Recording Only' list (macOS does not expose a live read-back API). Once enabled in System Settings, audio records normally.",
                        fa: "در macOS 15 و بالاتر، صدای سیستم از فهرست «فقط ضبط صدای سیستم» استفاده می‌کند. پس از فعال‌سازی در تنظیمات سیستم، صدا به‌درستی ضبط می‌شود."
                    ))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.top, 4)
            }
        }
        .padding(24)
        .frame(width: 600)
        .fixedSize(horizontal: false, vertical: true)
        .environment(\.layoutDirection, i18n.layoutDirection)
        .preferredColorScheme(services.darkMode ? .dark : .light)
        .osDefaultCursor()
        .onAppear {
            manager.startPolling()
        }
        .onDisappear {
            manager.stopPolling()
        }
    }
}

@MainActor
public final class PermissionsWindowController: NSObject, NSWindowDelegate {
    public static let shared = PermissionsWindowController()
    private var window: NSWindow?
    private var isAppTerminating = false
    private var terminateObserver: NSObjectProtocol?

    private override init() {
        super.init()
        terminateObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.isAppTerminating = true
            }
        }
    }

    public func markAppTerminating() {
        isAppTerminating = true
    }

    public func show() {
        // An active review session must resume after System Settings triggers "Quit & Reopen"
        // until all permissions are granted or the user explicitly closes this window.
        PermissionsManager.clearCompleted()
        let appearance = NSAppearance(named: AppServicesStore.shared.darkMode ? .darkAqua : .aqua)
        if let existing = window {
            existing.appearance = appearance
            PermissionsManager.shared.startPolling()
            presentWindowInFront(existing)
            return
        }
        let hosting = NSHostingController(rootView: PermissionsView())
        let win = NSWindow(contentViewController: hosting)
        win.title = "OpenScreen Permissions"
        win.styleMask = [.titled, .closable]
        win.appearance = appearance
        win.isReleasedWhenClosed = false
        win.allowsToolTipsWhenApplicationIsInactive = true
        win.delegate = self
        hosting.view.layoutSubtreeIfNeeded()
        let fitting = hosting.sizeThatFits(in: CGSize(width: 600, height: 900))
        win.setContentSize(NSSize(width: max(600, ceil(fitting.width)), height: max(420, ceil(fitting.height))))
        win.center()
        PermissionsManager.shared.startPolling()
        self.window = win
        presentWindowInFront(win)
    }

    private func presentWindowInFront(_ win: NSWindow) {
        win.makeKeyAndOrderFront(nil)
        win.orderFrontRegardless()
        NSApp.activate(ignoringOtherApps: true)
        // Re-assert z-order one beat later when relaunched by System Settings ("Quit & Reopen"),
        // where System Settings can still hold activation during `applicationDidFinishLaunching`.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak win] in
            guard let win, win.isVisible else { return }
            win.orderFrontRegardless()
            win.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    public func showIfNeeded() {
        let snapshot = PermissionsManager.readCurrentSnapshot()
        if PermissionsManager.beginReviewIfNeeded(snapshot: snapshot) {
            show()
        }
    }

    /// AppKit calls `windowShouldClose` ONLY for explicit user closes (`×` / `Cmd+W`), never
    /// when System Settings quits the app during "Quit & Reopen".
    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        if !isAppTerminating {
            PermissionsManager.shared.noteWindowClosed()
        }
        return true
    }

    public func windowWillClose(_ notification: Notification) {
        PermissionsManager.shared.stopPolling()
    }
}
