import AppKit
import AVFoundation
import CoreGraphics
import Foundation
import OpenScreenCoreBridge
import Security
import SwiftUI
import UniformTypeIdentifiers

public enum AppVersion {
    public static let current = label(in: Bundle.main.infoDictionary ?? [:])

    static func label(in metadata: [String: Any]) -> String {
        metadata["OpenScreenVersion"] as? String
            ?? metadata["CFBundleShortVersionString"] as? String
            ?? "development"
    }
}

public struct NativeUpdateCheckResult: Equatable, Sendable {
    public let currentVersion: String
    public let latestVersion: String
    public let updateAvailable: Bool
    public let releaseURL: String
}

public enum NativeUpdateChecker {
    private static let defaultReleasePage = "https://github.com/getopenscreen/openscreen/releases/latest"

    public static func parseReleasePayload(currentVersion: String, data: Data) throws -> NativeUpdateCheckResult {
        guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rawTag = (obj["tag_name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawTag.isEmpty else {
            throw NSError(domain: "OpenScreenUpdate", code: 1, userInfo: [NSLocalizedDescriptionKey: "Release feed missing tag_name"])
        }
        let releaseURL = (obj["html_url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedURL = (releaseURL?.isEmpty == false) ? releaseURL! : defaultReleasePage
        let cur = currentVersion.trimmingCharacters(in: CharacterSet(charactersIn: "vV "))
        let latest = rawTag.trimmingCharacters(in: CharacterSet(charactersIn: "vV "))
        return NativeUpdateCheckResult(
            currentVersion: cur,
            latestVersion: latest,
            updateAvailable: compareSemver(cur, latest) == .orderedAscending,
            releaseURL: resolvedURL
        )
    }

    public static func compareSemver(_ a: String, _ b: String) -> ComparisonResult {
        func split(_ s: String) -> ([Int], [String]) {
            let clean = s.trimmingCharacters(in: CharacterSet(charactersIn: "vV "))
                .split(separator: "+", maxSplits: 1).first.map(String.init) ?? ""
            let parts = clean.split(separator: "-", maxSplits: 1)
            let nums = parts[0].split(separator: ".").map { Int($0) ?? 0 }
            let pre = parts.count > 1 ? parts[1].split(separator: ".").map(String.init) : []
            return (nums, pre)
        }
        let (an, ap) = split(a)
        let (bn, bp) = split(b)
        for i in 0..<max(an.count, bn.count) {
            let x = i < an.count ? an[i] : 0
            let y = i < bn.count ? bn[i] : 0
            if x != y { return x < y ? .orderedAscending : .orderedDescending }
        }
        if ap.isEmpty && bp.isEmpty { return .orderedSame }
        if ap.isEmpty { return .orderedDescending }
        if bp.isEmpty { return .orderedAscending }
        for i in 0..<max(ap.count, bp.count) {
            if i >= ap.count { return .orderedAscending }
            if i >= bp.count { return .orderedDescending }
            if let xi = Int(ap[i]), let yi = Int(bp[i]) {
                if xi != yi { return xi < yi ? .orderedAscending : .orderedDescending }
            } else if ap[i] != bp[i] {
                return ap[i] < bp[i] ? .orderedAscending : .orderedDescending
            }
        }
        return .orderedSame
    }
}

public enum OnnxSegmentationProbe {
    private static let modelRelativePaths: [String] = [
        "mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx",
        "public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx",
        "models/pp_humansegv2_lite_320x192.onnx",
        "pp_humansegv2_lite_320x192.onnx",
        "mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
        "public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
        "models/selfie_segmentation_landscape.onnx",
        "models/selfie_segmenter.onnx",
        "models/selfie_segmentation.onnx",
        "models/selfie_multiclass_256x256.onnx",
        "selfie_segmentation_landscape.onnx",
        "selfie_segmenter.onnx",
        "selfie_segmentation.onnx",
        "selfie_multiclass_256x256.onnx",
    ]

    private static var platformBinDirName: String {
        #if arch(arm64)
        return "darwin-arm64"
        #else
        return "darwin-x64"
        #endif
    }

    private static func isRegularFile(_ url: URL, fileManager fm: FileManager = .default) -> Bool {
        var isDir: ObjCBool = false
        return fm.fileExists(atPath: url.path, isDirectory: &isDir) && !isDir.boolValue
    }

    private static func ancestorDirectories(from bundle: Bundle) -> [URL] {
        var seeds: [URL] = []
        if let exeDir = bundle.executableURL?.deletingLastPathComponent() {
            seeds.append(exeDir)
        }
        seeds.append(bundle.bundleURL)
        var seen: Set<String> = []
        var ancestors: [URL] = []
        for seed in seeds {
            var walk = seed.standardizedFileURL
            for _ in 0..<8 {
                if seen.insert(walk.path).inserted {
                    ancestors.append(walk)
                }
                let parent = walk.deletingLastPathComponent()
                if parent.path == walk.path { break }
                walk = parent
            }
        }
        return ancestors
    }

    /// Resolves `libonnxruntime.dylib` from `ORT_DYLIB_PATH`, `Contents/Frameworks/`,
    /// `Contents/MacOS/`, `Contents/Resources/`, or a dev checkout's `electron/native/bin/`.
    public static func resolveRuntimeDylibPath(
        bundle: Bundle = .main,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> String? {
        let fm = FileManager.default
        if let explicit = environment["ORT_DYLIB_PATH"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicit.isEmpty {
            let url = URL(fileURLWithPath: explicit)
            if isRegularFile(url, fileManager: fm) {
                return url.path
            }
        }
        var candidates: [URL] = []
        if let frameworks = bundle.privateFrameworksURL {
            candidates.append(frameworks.appendingPathComponent("libonnxruntime.dylib"))
        }
        candidates.append(bundle.bundleURL.appendingPathComponent("Contents/Frameworks/libonnxruntime.dylib"))
        candidates.append(bundle.bundleURL.appendingPathComponent("Contents/MacOS/libonnxruntime.dylib"))
        candidates.append(bundle.bundleURL.appendingPathComponent("Contents/Resources/libonnxruntime.dylib"))
        if let exeDir = bundle.executableURL?.deletingLastPathComponent() {
            candidates.append(exeDir.appendingPathComponent("libonnxruntime.dylib"))
            candidates.append(exeDir.appendingPathComponent("../Frameworks/libonnxruntime.dylib").standardizedFileURL)
            candidates.append(exeDir.appendingPathComponent("../Resources/libonnxruntime.dylib").standardizedFileURL)
        }
        for anc in ancestorDirectories(from: bundle) {
            candidates.append(
                anc.appendingPathComponent("electron/native/bin/\(platformBinDirName)/libonnxruntime.dylib")
            )
        }
        for candidate in candidates where isRegularFile(candidate, fileManager: fm) {
            return candidate.path
        }
        return nil
    }

    /// Resolves the bundled webcam segmentation `.onnx` model from `Bundle.main.resourceURL`
    /// (`mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx`, falling back to
    /// `selfie_segmentation_landscape.onnx`), `configDir`, or dev `public/`.
    public static func resolveModelPath(
        configDir: URL? = nil,
        bundle: Bundle = .main,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> String? {
        let fm = FileManager.default
        if let explicit = environment["OPENSCREEN_SELFIE_MODEL_PATH"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicit.isEmpty {
            let url = URL(fileURLWithPath: explicit)
            if isRegularFile(url, fileManager: fm) {
                return url.path
            }
        }
        var roots: [URL] = []
        if let res = bundle.resourceURL {
            roots.append(res)
        }
        roots.append(bundle.bundleURL.appendingPathComponent("Contents/Resources", isDirectory: true))
        if let configDir {
            roots.append(configDir)
        }
        for root in roots {
            for rel in modelRelativePaths {
                let candidate = root.appendingPathComponent(rel)
                if isRegularFile(candidate, fileManager: fm) {
                    return candidate.path
                }
            }
        }
        for anc in ancestorDirectories(from: bundle) {
            for rel in [
                "public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx",
                "public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
            ] {
                let devModel = anc.appendingPathComponent(rel)
                if isRegularFile(devModel, fileManager: fm) {
                    return devModel.path
                }
            }
        }
        return nil
    }

    /// Checks whether BOTH the macOS ONNX Runtime dylib (`libonnxruntime.dylib` or `ORT_DYLIB_PATH`)
    /// AND a selfie segmentation `.onnx` model exist in expected runtime/bundle directories.
    public static func isAvailable(
        configDir: URL? = nil,
        bundle: Bundle = .main,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        resolveRuntimeDylibPath(bundle: bundle, environment: environment) != nil
            && resolveModelPath(configDir: configDir, bundle: bundle, environment: environment) != nil
    }
}

private final class McpLiveEditorBridgeBox: @unchecked Sendable {
    weak var controller: AppDocumentController?
    var recordingStartedAtMs: Double?
}

private func runOnMainActorSync<T: Sendable>(_ work: @MainActor () -> T) -> T {
    if Thread.isMainThread {
        return MainActor.assumeIsolated(work)
    }
    return DispatchQueue.main.sync {
        MainActor.assumeIsolated(work)
    }
}

private final class MainActorAsyncResultBox<Value>: @unchecked Sendable {
    var value: Value?
}

private func runOnMainActorAsyncSync<T: Sendable>(_ work: @escaping @MainActor () async -> T) -> T {
    let box = MainActorAsyncResultBox<T>()
    let sem = DispatchSemaphore(value: 0)
    Task { @MainActor in
        box.value = await work()
        sem.signal()
    }
    sem.wait()
    return box.value!
}

private func encodeMcpJson(_ dict: [String: Any]) -> String {
    guard JSONSerialization.isValidJSONObject(dict),
          let data = try? JSONSerialization.data(withJSONObject: dict),
          let text = String(data: data, encoding: .utf8) else {
        return "{\"error\":\"Failed to encode native capture response JSON.\"}"
    }
    return text
}

@MainActor
private func handleMacLiveCaptureOp(box: McpLiveEditorBridgeBox, opJSON: String) async -> String {
    guard let data = opJSON.data(using: .utf8),
          let payload = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
          let op = payload["op"] as? String else {
        return encodeMcpJson(["error": "Invalid native capture request JSON."])
    }

    let capture = NativeScreenCaptureManager.shared
    let webcam = WebcamCaptureManager.shared

    switch op {
    case "isRecording":
        return encodeMcpJson(["isRecording": capture.isRecording || capture.isSaving])

    case "listSources":
        let hasScreenPerm = CGPreflightScreenCaptureAccess()
        if !hasScreenPerm {
            let pickerHint = PermissionsManager.usesSystemPickerByDefault()
                ? " On macOS 15.2+, either grant Screen Recording permission in System Settings -> Privacy & Security -> Screen Recording (and launch with OPENSCREEN_MAC_SOURCE_PICKER=legacy for unattended MCP capture) or pick a source via Apple's system picker in the OpenScreen HUD."
                : " Grant OpenScreen Screen Recording permission in System Settings -> Privacy & Security -> Screen Recording and retry."
            return encodeMcpJson([
                "error": "Screen Recording permission is required to enumerate macOS displays and windows.\(pickerHint)",
            ])
        }
        await capture.refreshShareableSources()
        webcam.refreshDevices()

        var displays: [[String: Any]] = []
        var windows: [[String: Any]] = []
        var displayIdx = 0
        for src in capture.availableSources {
            switch src.kind {
            case .display:
                displays.append([
                    "index": displayIdx,
                    "id": src.id,
                    "name": src.title,
                    "width": src.width,
                    "height": src.height,
                    "primary": displayIdx == 0,
                ])
                displayIdx += 1
            case .window:
                windows.append([
                    "id": src.id,
                    "name": src.title,
                    "app": src.subtitle,
                    "width": src.width,
                    "height": src.height,
                ])
            }
        }
        let micAuth = AVCaptureDevice.authorizationStatus(for: .audio)
        let camAuth = AVCaptureDevice.authorizationStatus(for: .video)
        return encodeMcpJson([
            "displays": displays,
            "windows": windows,
            "microphones": webcam.microphones.map(\.name),
            "cameras": webcam.cameras.map(\.name),
            "microphoneLabelsUnavailable": micAuth != .authorized,
            "cameraLabelsUnavailable": camAuth != .authorized,
            "recording": capture.isRecording || capture.isSaving,
            "usesSystemPicker": PermissionsManager.usesSystemPickerByDefault(),
        ])

    case "startRecording":
        if capture.isRecording || capture.isSaving {
            return encodeMcpJson([
                "error": "A recording is already in progress. Call stopRecording or waitForRecording first.",
            ])
        }
        if !CGPreflightScreenCaptureAccess() {
            return encodeMcpJson([
                "error": "Screen Recording permission is not granted on macOS. Grant OpenScreen permission in System Settings -> Privacy & Security -> Screen Recording and retry.",
            ])
        }
        if PermissionsManager.usesSystemPickerByDefault() && capture.needsSourceSelection {
            return encodeMcpJson([
                "error": "macOS 15.2+ uses Apple's system Content Sharing Picker by default, which requires an interactive user selection in the OpenScreen HUD. Either select a source in the HUD first or relaunch OpenScreen with OPENSCREEN_MAC_SOURCE_PICKER=legacy for programmatic MCP source selection.",
            ])
        }

        let req = (payload["request"] as? [String: Any]) ?? [:]
        if capture.availableSources.isEmpty {
            await capture.refreshShareableSources()
        }
        webcam.refreshDevices()

        if let windowQuery = (req["window"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !windowQuery.isEmpty {
            let lower = windowQuery.lowercased()
            let windows = capture.availableSources.filter { $0.kind == .window }
            guard let matched = windows.first(where: {
                $0.id == windowQuery || $0.title.lowercased().contains(lower) || $0.subtitle.lowercased().contains(lower)
            }) else {
                let names = windows.prefix(12).map(\.title)
                return encodeMcpJson([
                    "error": "No shareable window matched \"\(windowQuery)\". Available windows: \(names)",
                ])
            }
            capture.selectedSource = matched
        } else if let displayNum = req["display"] as? NSNumber {
            let idx = displayNum.intValue
            let displays = capture.availableSources.filter { $0.kind == .display }
            guard idx >= 0, idx < displays.count else {
                return encodeMcpJson([
                    "error": "Display index \(idx) is out of range (\(displays.count) display(s) available). Call listSources first.",
                ])
            }
            capture.selectedSource = displays[idx]
        } else if capture.selectedSource == nil {
            capture.selectedSource = capture.availableSources.first(where: { $0.kind == .display })
                ?? capture.availableSources.first
        }

        capture.captureSystemAudio = (req["systemAudio"] as? Bool) ?? false

        if let micBool = req["microphone"] as? Bool {
            capture.captureMicrophone = micBool
        } else if let micName = (req["microphone"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !micName.isEmpty {
            let lower = micName.lowercased()
            guard let dev = webcam.microphones.first(where: { $0.name.lowercased().contains(lower) || $0.id == micName }) else {
                return encodeMcpJson([
                    "error": "No microphone matched \"\(micName)\". Call listSources to inspect available microphones.",
                ])
            }
            webcam.selectedMicrophoneId = dev.id
            capture.captureMicrophone = true
        } else {
            capture.captureMicrophone = false
        }

        if let camBool = req["camera"] as? Bool {
            capture.captureWebcam = camBool
        } else if let camName = (req["camera"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !camName.isEmpty {
            let lower = camName.lowercased()
            guard let dev = webcam.cameras.first(where: { $0.name.lowercased().contains(lower) || $0.id == camName }) else {
                return encodeMcpJson([
                    "error": "No camera matched \"\(camName)\". Call listSources to inspect available cameras.",
                ])
            }
            webcam.selectedCameraId = dev.id
            capture.captureWebcam = true
        } else {
            capture.captureWebcam = false
        }

        let cursorMode = (req["cursor"] as? String) ?? "editable"
        if cursorMode == "editable" {
            capture.captureEditableCursor = true
        } else if cursorMode == "system" {
            capture.captureEditableCursor = false
        } else {
            return encodeMcpJson([
                "error": "Unsupported `cursor` mode \"\(cursorMode)\"; expected \"editable\" or \"system\".",
            ])
        }

        await capture.startRecording(outputDirectory: nil, appendToCurrentProject: false)
        guard capture.isRecording else {
            return encodeMcpJson([
                "error": capture.lastError ?? "Failed to start macOS ScreenCaptureKit recording.",
            ])
        }
        let startedAt = Date().timeIntervalSince1970 * 1000.0
        box.recordingStartedAtMs = startedAt
        return encodeMcpJson([
            "recording": true,
            "startedAt": startedAt,
            "source": capture.selectedSource?.title ?? "Screen",
            "systemAudio": capture.captureSystemAudio,
            "microphone": capture.captureMicrophone,
            "camera": capture.captureWebcam,
            "cursor": capture.captureEditableCursor ? "editable" : "system",
        ])

    case "stopRecording":
        guard capture.isRecording || capture.isSaving else {
            return encodeMcpJson(["error": "No recording is in progress."])
        }
        if capture.isRecording {
            _ = await capture.stopRecording()
        } else {
            let deadline = Date().addingTimeInterval(60)
            while capture.isSaving && Date() < deadline {
                try? await Task.sleep(nanoseconds: 50_000_000)
            }
        }
        guard let session = capture.lastSession else {
            return encodeMcpJson([
                "error": capture.lastError ?? "Recording stopped without producing a video file.",
            ])
        }
        let projectId = box.controller?.document.project.id ?? ""
        let autoZooms = box.controller?.document.zoomRanges.count ?? 0
        let startedAt = box.recordingStartedAtMs ?? (Date().timeIntervalSince1970 * 1000.0)
        box.recordingStartedAtMs = nil
        return encodeMcpJson([
            "projectId": projectId,
            "videoPath": session.videoURL.path,
            "durationSec": session.durationSec,
            "recordingStartedAt": startedAt,
            "autoZooms": autoZooms,
            "hasWebcam": session.webcamURL != nil,
            "hasCursorTrack": session.cursorURL != nil,
        ])

    case "waitForRecording":
        guard capture.isRecording || capture.isSaving else {
            return encodeMcpJson(["error": "No recording is in progress."])
        }
        let timeoutMs = (payload["timeoutMs"] as? NSNumber)?.doubleValue ?? 300_000.0
        let deadline = Date().addingTimeInterval(max(1.0, timeoutMs / 1000.0))
        while (capture.isRecording || capture.isSaving) && Date() < deadline {
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        if capture.isRecording || capture.isSaving {
            return encodeMcpJson([
                "error": "Timed out waiting for the macOS recording to finish.",
            ])
        }
        guard let session = capture.lastSession else {
            return encodeMcpJson([
                "error": capture.lastError ?? "Recording ended without producing a video file.",
            ])
        }
        let projectId = box.controller?.document.project.id ?? ""
        let autoZooms = box.controller?.document.zoomRanges.count ?? 0
        let startedAt = box.recordingStartedAtMs ?? (Date().timeIntervalSince1970 * 1000.0)
        box.recordingStartedAtMs = nil
        return encodeMcpJson([
            "projectId": projectId,
            "videoPath": session.videoURL.path,
            "durationSec": session.durationSec,
            "recordingStartedAt": startedAt,
            "autoZooms": autoZooms,
            "hasWebcam": session.webcamURL != nil,
            "hasCursorTrack": session.cursorURL != nil,
        ])

    default:
        return encodeMcpJson(["error": "Unknown native capture op: \(op)"])
    }
}

/// Centralized application service store backed strictly by Rust `openscreen-app` C-ABI
/// (`os_app_*`) and macOS Keychain (`SecretStoreProtocol`).
@MainActor
public final class AppServicesStore: ObservableObject {
    public static let shared = AppServicesStore()

    public let configDir: URL
    public let projectsDir: URL
    public let secretStore: SecretStoreProtocol
    public let environment: [String: String]
    private let mcpRuntime: OpenScreenMcpRuntime
    private let acpRuntime: OpenScreenAcpRuntime
    private let liveEditorBox = McpLiveEditorBridgeBox()
    private var acpPollTask: Task<Void, Never>?
    private var acpConnectTask: Task<Void, Never>?
    private var acpConnectNonce: UInt64 = 0
    private var acpPendingResumeSummary: String?
    private var acpActiveTurnPreSnapshot: (turnId: String, prompt: String, snapshot: AxcutDocumentModel)?
    private weak var acpActiveController: AppDocumentController?

    @Published public var darkMode: Bool = true {
        didSet {
            palette = ResolvedThemePalette.loadFromRust(darkMode: darkMode)
            UserDefaults.standard.set(darkMode ? "dark" : "light", forKey: "openscreen-theme")
        }
    }
    @Published public private(set) var palette: ResolvedThemePalette
    @Published public var settings: PersistedNativeSettingsDTO
    @Published public private(set) var stylePresets: [StylePresetEntryDTO] = []
    @Published public private(set) var studioPresets: [StudioPresetSpecDTO] = []
    @Published public var shortcuts: ShortcutMapDTO
    @Published public var chatStore: ChatSessionStoreDTO
    public private(set) var chatProjectId = ""
    @Published public private(set) var mcpStatus: McpRuntimeStatusDTO
    @Published public private(set) var sttProbe: SttProbeStatusDTO?
    @Published public var sttDownloadApprovedForSession: Bool = false
    @Published public private(set) var recordings: [RecordingFolderEntryDTO] = []
    @Published public var acpConfig: AcpHarnessConfigDTO
    @Published public private(set) var acpDetection: AcpDetectionSnapshotDTO?
    @Published public private(set) var acpRegistryCatalog: [AcpRegistryAgentDTO] = []
    @Published public private(set) var acpRegistryLoading: Bool = false
    @Published public private(set) var acpRegistryError: String?
    @Published public private(set) var acpManagedInstallInProgress: Bool = false
    @Published public private(set) var acpManagedInstallStatus: String?
    @Published public private(set) var acpManagedInstallError: String?
    @Published public private(set) var acpIsConnected: Bool = false
    @Published public private(set) var acpIsConnecting: Bool = false
    @Published public private(set) var acpIsStreaming: Bool = false
    @Published public private(set) var acpConnectOutcome: AcpConnectOutcomeDTO?
    @Published public private(set) var acpSelectedModelId: String?
    @Published public private(set) var acpSelectedModeId: String?
    @Published public private(set) var acpActiveSessionId: String?
    @Published public private(set) var acpConnectionError: String?
    @Published public var acpChat: AcpChatTimelineState = AcpChatTimelineState()
    @Published public var autoZoomAfterRecording: Bool = false {
        didSet {
            UserDefaults.standard.set(autoZoomAfterRecording, forKey: "openscreen-auto-zoom-after-recording")
        }
    }
    @Published public var echoCancellationDuringRecording: Bool = false {
        didSet {
            UserDefaults.standard.set(echoCancellationDuringRecording, forKey: "openscreen-echo-cancellation-recording")
            if NativeScreenCaptureManager.shared.captureEchoCancellation != echoCancellationDuringRecording {
                NativeScreenCaptureManager.shared.captureEchoCancellation = echoCancellationDuringRecording
            }
        }
    }
    @Published public var hideDesktopIconsDuringRecording: Bool = false {
        didSet {
            UserDefaults.standard.set(hideDesktopIconsDuringRecording, forKey: "openscreen-hide-desktop-icons")
            if NativeScreenCaptureManager.shared.hideDesktopIcons != hideDesktopIconsDuringRecording {
                NativeScreenCaptureManager.shared.hideDesktopIcons = hideDesktopIconsDuringRecording
            }
        }
    }
    @Published public var lastStatusMessage: String?
    @Published public var onnxSegmentationAvailable: Bool = false
    @Published public var isCapturingShortcut: Bool = false {
        didSet {
            guard isCapturingShortcut != oldValue else { return }
            if isCapturingShortcut {
                GlobalShortcutManager.shared.suspendAll()
            } else {
                GlobalShortcutManager.shared.resumeAll()
            }
        }
    }
    @Published public var credentialsRevision: Int = 0
    @Published public private(set) var shareStatus: ShareStatusDTO = ShareStatusDTO()
    @Published public private(set) var shareRevoking: Bool = false
    /// Notified whenever shortcuts are saved/rebound/reset so global Carbon hotkeys re-register atomically.
    public var onGlobalShortcutsDidChange: ((ShortcutMapDTO) -> Bool)?

    public var hasFalApiKey: Bool {
        OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) != nil
    }

    public func falMaskedPlaceholder() -> String? {
        guard let resolved = OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) else {
            return nil
        }
        let preview = OpenScreenSecretAccounts.maskedPreview(resolved.key)
        return resolved.fromEnv ? "Env (\(preview))" : "Keychain (\(preview))"
    }

    public func notifyCredentialsChanged() {
        credentialsRevision &+= 1
        refreshAcpDetection()
    }

    public var recordingsDirectory: URL {
        if let custom = settings.recordingsDir, !custom.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return URL(fileURLWithPath: custom, isDirectory: true)
        }
        return (try? OpenScreenAppServices.defaultRecordingsDir(configDir: configDir))
            ?? FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask).first!
                .appendingPathComponent("OpenScreen", isDirectory: true)
    }

    public var exportsDirectory: URL {
        recordingsDirectory.appendingPathComponent("Exports", isDirectory: true)
    }

    public init(
        configDir: URL? = nil,
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        let resolvedConfig = configDir
            ?? (try? OpenScreenAppServices.defaultConfigDir())
            ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
                .appendingPathComponent("OpenScreen", isDirectory: true)
        try? FileManager.default.createDirectory(at: resolvedConfig, withIntermediateDirectories: true)

        let resolvedProjects = resolvedConfig.appendingPathComponent("projects", isDirectory: true)
        try? FileManager.default.createDirectory(at: resolvedProjects, withIntermediateDirectories: true)

        self.configDir = resolvedConfig
        self.projectsDir = resolvedProjects
        self.secretStore = secretStore
        self.environment = environment
        self.mcpRuntime = OpenScreenMcpRuntime(projectsDirectory: resolvedProjects)
        self.acpRuntime = OpenScreenAcpRuntime(mcpRuntime: mcpRuntime, configDirectory: resolvedConfig)

        let savedTheme = UserDefaults.standard.string(forKey: "openscreen-theme")
        let initialDark = (savedTheme != "light")
        self.darkMode = initialDark
        self.palette = ResolvedThemePalette.loadFromRust(darkMode: initialDark)

        self.settings = (try? OpenScreenAppServices.loadSettings(configDir: resolvedConfig))
            ?? PersistedNativeSettingsDTO()
        self.acpConfig = (try? OpenScreenAcpRuntime.loadConfig(configDir: resolvedConfig))
            ?? AcpHarnessConfigDTO()
        self.stylePresets = (try? OpenScreenAppServices.listPresets(configDir: resolvedConfig)) ?? []
        self.studioPresets = (try? OpenScreenAppServices.studioPresets()) ?? []
        self.shortcuts = (try? OpenScreenAppServices.loadShortcuts(configDir: resolvedConfig))
            ?? ShortcutMapDTO()
        self.chatStore = Self.emptyChatStore()
        self.mcpStatus = (try? mcpRuntime.status())
            ?? McpRuntimeStatusDTO(running: false, enabled: false, allowEdits: false, port: 47821, url: "http://127.0.0.1:47821/mcp", token: "", error: nil)
        self.onnxSegmentationAvailable = OnnxSegmentationProbe.isAvailable(configDir: resolvedConfig)
        self.autoZoomAfterRecording = UserDefaults.standard.bool(forKey: "openscreen-auto-zoom-after-recording")
        self.echoCancellationDuringRecording = UserDefaults.standard.bool(forKey: "openscreen-echo-cancellation-recording")
        NativeScreenCaptureManager.shared.captureEchoCancellation = self.echoCancellationDuringRecording
        self.hideDesktopIconsDuringRecording = UserDefaults.standard.bool(forKey: "openscreen-hide-desktop-icons")
        NativeScreenCaptureManager.shared.captureKeystrokes = self.settings.recordingPrefs.keystrokeOverlayEnabled

        refreshSttProbe()
        refreshRecordings()
        refreshShareStatus()
        registerMcpLiveHostCallbacks()
        if settings.mcpSettings.enabled {
            applyMcpSettings()
        }
    }

    deinit {
        acpRuntime.disconnect()
        mcpRuntime.clearLiveHost()
        mcpRuntime.stopAppChannel()
        mcpRuntime.stop()
    }

    // MARK: - Settings Persistence

    public func saveSettings() {
        // Keep mirrored RecordingPrefs fields in sync so Rust `save_persisted_settings` never restores stale values.
        settings.recordingPrefs.countdownSec = settings.recCountdownSec
        settings.recordingPrefs.recordingsDir = settings.recordingsDir
        if NativeScreenCaptureManager.shared.captureKeystrokes != settings.recordingPrefs.keystrokeOverlayEnabled {
            NativeScreenCaptureManager.shared.captureKeystrokes = settings.recordingPrefs.keystrokeOverlayEnabled
        }
        do {
            try OpenScreenAppServices.saveSettings(configDir: configDir, settings: settings)
            lastStatusMessage = "Settings saved"
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func setKeystrokeOverlayEnabled(_ enabled: Bool) {
        settings.recordingPrefs.keystrokeOverlayEnabled = enabled
        NativeScreenCaptureManager.shared.captureKeystrokes = enabled
        saveSettings()
    }

    /// Persisted timeline transport clock display mode (`timeline` vs exported `output`, #1806).
    public var transportClockMode: TransportClockModeDTO {
        get { settings.transportClock }
        set {
            guard settings.transportClock != newValue else { return }
            settings.transportClock = newValue
            do {
                try OpenScreenAppServices.saveSettings(configDir: configDir, settings: settings)
            } catch {
                lastStatusMessage = error.localizedDescription
            }
        }
    }

    public func toggleTransportClockMode() {
        transportClockMode = transportClockMode.toggled
    }

    /// Persisted opt-in `"Made with OpenScreen"` export credit toggle (#1702).
    public var exportCreditEnabled: Bool {
        get { settings.exportCredit }
        set {
            guard settings.exportCredit != newValue else { return }
            settings.exportCredit = newValue
            do {
                try OpenScreenAppServices.saveSettings(configDir: configDir, settings: settings)
            } catch {
                lastStatusMessage = error.localizedDescription
            }
        }
    }

    public func curatedModels(for providerId: String) -> [String] {
        (try? OpenScreenAppServices.curatedModels(provider: providerId)) ?? []
    }

    public func refreshSttProbe() {
        let sttModelsDir = configDir.appendingPathComponent("stt-models", isDirectory: true)
        if let probed = try? OpenScreenAppServices.probeStt(modelsDir: sttModelsDir) {
            sttProbe = probed
        } else {
            let legacyModelsDir = configDir.appendingPathComponent("models", isDirectory: true)
            sttProbe = try? OpenScreenAppServices.probeStt(modelsDir: legacyModelsDir)
        }
    }

    /// Approximate combined size of the default Whisper + Silero VAD download (~266 MB).
    public nonisolated static let approximateSttDownloadSizeLabel = "~266 MB"

    /// Returns `true` when a local Whisper speech model is already present on disk.
    public var hasLocalSttModelsInstalled: Bool {
        refreshSttProbe()
        return sttProbe?.whisperModelPresent == true
    }

    /// Gates first-time Whisper/VAD model download (~266 MB) behind an explicit localized user
    /// confirmation when no local Whisper model is installed yet (#1733).
    /// Returns `true` immediately when a model is already installed or the user already approved
    /// downloading in this session without overwriting a manual `autoTranscribeImport = false`.
    /// When transitioning from "model missing -> user confirms download", also enables and
    /// persists `autoTranscribeImport = true`.
    public func confirmSttModelDownloadIfNeeded(
        i18n: LocalizationManager? = nil,
        runAlert: ((NSAlert) -> NSApplication.ModalResponse)? = nil
    ) -> Bool {
        if hasLocalSttModelsInstalled || sttDownloadApprovedForSession {
            return true
        }
        let approved = Self.presentSttDownloadConfirmation(
            sizeLabel: Self.approximateSttDownloadSizeLabel,
            i18n: i18n,
            runAlert: runAlert
        )
        if approved {
            sttDownloadApprovedForSession = true
            if !settings.ttsAudioConfig.autoTranscribeImport {
                settings.ttsAudioConfig.autoTranscribeImport = true
                saveSettings()
            }
        }
        return approved
    }

    public static func presentSttDownloadConfirmation(
        sizeLabel: String = approximateSttDownloadSizeLabel,
        i18n: LocalizationManager? = nil,
        runAlert: ((NSAlert) -> NSApplication.ModalResponse)? = nil
    ) -> Bool {
        let resolvedI18n = i18n ?? .shared
        let alert = NSAlert()
        alert.alertStyle = .informational
        alert.messageText = resolvedI18n.string("stt.downloadConfirmTitle")
        alert.informativeText = resolvedI18n.string("stt.downloadConfirmBody")
            .replacingOccurrences(of: "{{size}}", with: sizeLabel)
        alert.addButton(withTitle: resolvedI18n.string("stt.downloadNow"))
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

    // MARK: - Style Presets CRUD (`os_app_presets_*`)

    public func refreshStylePresets() {
        stylePresets = (try? OpenScreenAppServices.listPresets(configDir: configDir)) ?? stylePresets
    }

    @discardableResult
    public func createStylePreset(name: String, appearance: StylePresetAppearanceDTO) -> StylePresetEntryDTO? {
        do {
            let entry = try OpenScreenAppServices.createPreset(configDir: configDir, name: name, appearance: appearance)
            refreshStylePresets()
            return entry
        } catch {
            lastStatusMessage = error.localizedDescription
            return nil
        }
    }

    public func renameStylePreset(id: String, newName: String) {
        do {
            _ = try OpenScreenAppServices.renamePreset(configDir: configDir, id: id, newName: newName)
            refreshStylePresets()
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func updateStylePreset(id: String, appearance: StylePresetAppearanceDTO) {
        do {
            _ = try OpenScreenAppServices.updatePreset(configDir: configDir, id: id, appearance: appearance)
            refreshStylePresets()
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func deleteStylePreset(id: String) {
        do {
            try OpenScreenAppServices.deletePreset(configDir: configDir, id: id)
            refreshStylePresets()
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func setDefaultStylePreset(id: String?) {
        do {
            try OpenScreenAppServices.setDefaultPreset(configDir: configDir, id: id)
            refreshStylePresets()
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    // MARK: - Rebindable Shortcuts (`os_app_shortcuts_*`)

    public func rebindShortcut(action: ShortcutActionIdDTO, binding: ShortcutBindingDTO) {
        do {
            shortcuts = try OpenScreenAppServices.rebindShortcut(configDir: configDir, action: action, binding: binding)
            _ = onGlobalShortcutsDidChange?(shortcuts)
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    @discardableResult
    public func validateAndRebindShortcut(
        action: ShortcutActionIdDTO,
        binding: ShortcutBindingDTO
    ) -> ShortcutValidateRebindResultDTO? {
        let previous = shortcuts
        do {
            let result = try OpenScreenAppServices.validateRebindShortcut(
                configDir: configDir,
                action: action,
                binding: binding
            )
            if result.ok, let updated = result.map {
                shortcuts = updated
                if let rebindHook = onGlobalShortcutsDidChange, !rebindHook(updated) {
                    // Roll back persisted shortcuts if macOS rejected Carbon hotkey registration.
                    shortcuts = previous
                    try? OpenScreenAppServices.saveShortcuts(configDir: configDir, map: previous)
                    _ = rebindHook(previous)
                    lastStatusMessage = "macOS could not register that global shortcut."
                    return ShortcutValidateRebindResultDTO(
                        ok: false,
                        swapped: nil,
                        map: previous,
                        error: .fixedConflict(label: "System shortcut")
                    )
                }
            }
            return result
        } catch {
            lastStatusMessage = error.localizedDescription
            return nil
        }
    }

    @discardableResult
    public func saveAndApplyShortcuts(_ nextMap: ShortcutMapDTO) -> Bool {
        let previous = shortcuts
        do {
            try OpenScreenAppServices.saveShortcuts(configDir: configDir, map: nextMap)
            let reloaded = (try? OpenScreenAppServices.loadShortcuts(configDir: configDir)) ?? nextMap
            if let rebindHook = onGlobalShortcutsDidChange, !rebindHook(reloaded) {
                try? OpenScreenAppServices.saveShortcuts(configDir: configDir, map: previous)
                _ = rebindHook(previous)
                shortcuts = previous
                lastStatusMessage = "macOS could not register one or more global shortcuts."
                return false
            }
            shortcuts = reloaded
            return true
        } catch {
            lastStatusMessage = error.localizedDescription
            return false
        }
    }

    public func resetShortcuts() {
        do {
            shortcuts = try OpenScreenAppServices.resetShortcuts(configDir: configDir)
            _ = onGlobalShortcutsDidChange?(shortcuts)
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    // MARK: - Multi-Session AI Chat (`os_app_chat_*`)

    private static func emptyChatStore() -> ChatSessionStoreDTO {
        ChatSessionStoreDTO(activeSessionId: "chat_1", sessions: [
            ChatSessionRecordDTO(id: "chat_1", title: "Session 1", updatedAt: ISO8601DateFormatter().string(from: Date())),
        ])
    }

    /// Conversations are stored per project.
    public func openChatStore(projectId: String) {
        chatProjectId = projectId
        chatStore = (try? OpenScreenAppServices.loadChatStore(configDir: configDir, projectId: projectId))
            ?? Self.emptyChatStore()
    }

    public func saveChatStore() {
        guard !chatProjectId.isEmpty else { return }
        try? OpenScreenAppServices.saveChatStore(configDir: configDir, projectId: chatProjectId, store: chatStore)
    }

    @discardableResult
    public func compactActiveChatSession() -> ChatCompactResultDTO? {
        do {
            let res = try OpenScreenAppServices.compactChatStore(chatStore)
            chatStore = res.store
            saveChatStore()
            return res
        } catch {
            lastStatusMessage = error.localizedDescription
            return nil
        }
    }

    // MARK: - Embedded Loopback MCP Server (`os_app_mcp_*`)

    public func ensureMcpBearerToken(regenerate: Bool = false) -> String {
        if !regenerate,
           let existing = try? secretStore.getSecret(account: OpenScreenSecretAccounts.mcpBearerToken),
           !existing.isEmpty {
            return existing
        }
        var bytes = [UInt8](repeating: 0, count: 24)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        let token: String
        if status == errSecSuccess {
            token = bytes.map { String(format: "%02x", $0) }.joined()
        } else {
            token = UUID().uuidString.replacingOccurrences(of: "-", with: "") + UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16)
        }
        try? secretStore.setSecret(account: OpenScreenSecretAccounts.mcpBearerToken, value: token)
        return token
    }

    @discardableResult
    public func applyMcpSettings(regenerateToken: Bool = false) -> McpRuntimeStatusDTO {
        let token = ensureMcpBearerToken(regenerate: regenerateToken)
        saveSettings()
        do {
            let st = try mcpRuntime.apply(settings: settings.mcpSettings, token: token)
            mcpStatus = st
            return st
        } catch {
            lastStatusMessage = error.localizedDescription
            return mcpStatus
        }
    }

    public func stopMcpServer() {
        mcpRuntime.stop()
        if let st = try? mcpRuntime.status() {
            mcpStatus = st
        }
    }

    private func registerMcpLiveHostCallbacks() {
        let ctxPtr = Unmanaged.passUnretained(liveEditorBox).toOpaque()
        let snapCb: McpLiveSnapshotCallback = { rawCtx in
            guard let rawCtx else { return nil }
            let box = Unmanaged<McpLiveEditorBridgeBox>.fromOpaque(rawCtx).takeUnretainedValue()
            let json = runOnMainActorSync {
                box.controller?.liveEditorSnapshotJSON()
            }
            guard let json else { return nil }
            return strdup(json)
        }
        let applyCb: McpLiveApplyCallback = { rawCtx, expectedRevision, nextDocPtr, summaryPtr in
            guard let rawCtx, let nextDocPtr else {
                return strdup("{\"status\":\"no_editor\"}")
            }
            let nextDocJSON = String(cString: nextDocPtr)
            let summary = summaryPtr.map { String(cString: $0) } ?? ""
            let box = Unmanaged<McpLiveEditorBridgeBox>.fromOpaque(rawCtx).takeUnretainedValue()
            let resp = runOnMainActorSync { () -> String in
                guard let controller = box.controller else {
                    return "{\"status\":\"no_editor\"}"
                }
                return controller.applyLiveMcpDocument(
                    expectedRevision: expectedRevision,
                    nextDocJSON: nextDocJSON,
                    summary: summary
                )
            }
            return strdup(resp)
        }
        let captureCb: McpLiveCaptureCallback = { rawCtx, opPtr in
            guard let rawCtx, let opPtr else {
                return strdup("{\"error\":\"Missing native capture context or payload.\"}")
            }
            let opJSON = String(cString: opPtr)
            let box = Unmanaged<McpLiveEditorBridgeBox>.fromOpaque(rawCtx).takeUnretainedValue()
            let resp = runOnMainActorAsyncSync {
                await handleMacLiveCaptureOp(box: box, opJSON: opJSON)
            }
            return strdup(resp)
        }
        let freeCb: McpLiveFreeStringCallback = { ptr in
            if let ptr {
                free(ptr)
            }
        }
        try? mcpRuntime.setLiveHost(
            context: ctxPtr,
            snapshot: snapCb,
            apply: applyCb,
            capture: captureCb,
            freeString: freeCb
        )
    }

    public func attachLiveEditorController(_ controller: AppDocumentController) {
        liveEditorBox.controller = controller
    }

    public func detachLiveEditorController(_ controller: AppDocumentController? = nil) {
        if let controller, liveEditorBox.controller !== controller {
            return
        }
        liveEditorBox.controller = nil
    }

    public func startMcpAppChannel() {
        do {
            try mcpRuntime.startAppChannel(configDirectory: configDir)
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func stopMcpAppChannel() {
        mcpRuntime.stopAppChannel()
    }

    // MARK: - Unified ACP Harness Runtime (`os_app_acp_*`)

    public func saveAcpConfig() {
        do {
            try OpenScreenAcpRuntime.saveConfig(acpConfig, configDir: configDir)
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func refreshAcpDetectionSync() {
        let dir = configDir
        let fal = hasFalApiKey
        if let snap = try? OpenScreenAcpRuntime.detectHarnesses(configDir: dir, hasFalKey: fal) {
            acpDetection = snap
        }
    }

    public func refreshAcpDetection() {
        let dir = configDir
        let fal = hasFalApiKey
        Task { @MainActor [weak self] in
            let snap = await Task.detached(priority: .utility) {
                try? OpenScreenAcpRuntime.detectHarnesses(configDir: dir, hasFalKey: fal)
            }.value
            guard let self, let snap else { return }
            self.acpDetection = snap
        }
    }

    /// Opt-in ACP Registry catalog fetch — invoked ONLY on explicit user click of "Browse ACP Registry".
    public func fetchAcpRegistryCatalog() {
        guard !acpRegistryLoading else { return }
        acpRegistryLoading = true
        acpRegistryError = nil
        Task { @MainActor [weak self] in
            let result: Result<[AcpRegistryAgentDTO], Error> = await Task.detached(priority: .userInitiated) {
                Result { try OpenScreenAcpRuntime.fetchRegistry() }
            }.value
            guard let self else { return }
            self.acpRegistryLoading = false
            switch result {
            case let .success(agents):
                self.acpRegistryCatalog = agents
            case let .failure(error):
                self.acpRegistryError = error.localizedDescription
            }
        }
    }

    /// Opt-in SHA-256 verified managed OpenCode install — invoked ONLY on explicit user click of "Install OpenCode".
    public func installManagedOpenCode() {
        guard !acpManagedInstallInProgress else { return }
        acpManagedInstallInProgress = true
        acpManagedInstallStatus = nil
        acpManagedInstallError = nil
        let dir = configDir
        Task { @MainActor [weak self] in
            let result: Result<URL, Error> = await Task.detached(priority: .userInitiated) {
                Result { try OpenScreenAcpRuntime.installManagedOpenCode(configDir: dir) }
            }.value
            guard let self else { return }
            self.acpManagedInstallInProgress = false
            switch result {
            case let .success(binaryURL):
                self.acpConfig.managedOpencodePath = binaryURL.path
                if self.acpConfig.harnessId == nil {
                    self.acpConfig.harnessId = "opencode"
                }
                self.saveAcpConfig()
                self.acpManagedInstallStatus = binaryURL.path
                self.refreshAcpDetectionSync()
            case let .failure(error):
                self.acpManagedInstallError = error.localizedDescription
            }
        }
    }

    public func selectRegistryAgent(_ agent: AcpRegistryAgentDTO) {
        acpConfig.harnessId = "custom"
        acpConfig.customCommand = agent.command
        acpConfig.customArgs = agent.args
        saveAcpConfig()
        refreshAcpDetectionSync()
    }

    public func acpHarnessEntry(id: String) -> AcpHarnessEntryDTO? {
        acpDetection?.harnesses.first(where: { $0.id == id })
    }

    public func buildAcpProjectContext(from controller: AppDocumentController?) -> AcpProjectContextSummaryDTO {
        guard let controller else {
            return AcpProjectContextSummaryDTO(
                projectTitle: "Current Project",
                durationSec: 0,
                clipCount: 0,
                trackCount: 0,
                allowEdits: acpConfig.allowOpenscreenEdits,
                hasTranscript: false,
                mcpServerName: "openscreen",
                alwaysInjectFirstTurnHeader: true
            )
        }
        let doc = controller.document
        let hasTranscript = !doc.transcripts.isEmpty || doc.transcript != nil
        return AcpProjectContextSummaryDTO(
            projectTitle: doc.project.title.isEmpty ? "Untitled Project" : doc.project.title,
            durationSec: controller.totalDurationSec,
            clipCount: doc.timeline.clips.count,
            trackCount: doc.audioTracks.count + (doc.timeline.clips.isEmpty ? 0 : 1),
            allowEdits: acpConfig.allowOpenscreenEdits,
            hasTranscript: hasTranscript,
            mcpServerName: "openscreen",
            alwaysInjectFirstTurnHeader: true
        )
    }

    /// Connect to the chosen ACP harness, wiring OpenScreen Live MCP and starting event polling.
    public func connectAcp(
        harnessId: String? = nil,
        useFalWithOpencode: Bool? = nil,
        controller: AppDocumentController? = nil
    ) async {
        let targetHarness = harnessId ?? acpConfig.harnessId
        guard let targetHarness, !targetHarness.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            acpConnectionError = "Choose an ACP harness first."
            return
        }
        let targetUseFal = useFalWithOpencode ?? acpConfig.useFalWithOpencode
        acpConfig.harnessId = targetHarness
        acpConfig.useFalWithOpencode = targetUseFal
        saveAcpConfig()

        if let controller {
            attachLiveEditorController(controller)
            acpActiveController = controller
        }

        acpPollTask?.cancel()
        acpPollTask = nil
        acpConnectTask?.cancel()
        acpConnectTask = nil
        acpConnectNonce &+= 1
        let nonce = acpConnectNonce

        acpIsConnecting = true
        acpIsConnected = false
        acpIsStreaming = false
        acpConnectionError = nil
        acpChat.authBanner = nil
        acpChat.lastError = nil

        let falKey: String? = (targetHarness == "opencode" && targetUseFal)
            ? OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment)?.key
            : nil

        let activeSession = chatStore.sessions.first(where: { $0.id == chatStore.activeSessionId })
        let resumeSessionId: String? = (activeSession?.harnessId == targetHarness)
            ? activeSession?.acpSessionId
            : nil

        let req = AcpConnectRequestDTO(
            harnessId: targetHarness,
            useFalWithOpencode: targetUseFal,
            falApiKey: falKey,
            modelId: acpConfig.modelId,
            modeId: acpConfig.modeId,
            customCommand: acpConfig.customCommand,
            customArgs: acpConfig.customArgs,
            extraEnv: [:],
            cwd: nil,
            resumeSessionId: resumeSessionId,
            projectContext: buildAcpProjectContext(from: controller ?? acpActiveController),
            allowOpenscreenEdits: acpConfig.allowOpenscreenEdits
        )

        let runtime = acpRuntime
        let task = Task.detached(priority: .userInitiated) { () -> Result<AcpConnectOutcomeDTO, Error> in
            Result { try runtime.connect(request: req) }
        }
        acpConnectTask = Task { _ = await task.value }
        let result = await task.value

        guard acpConnectNonce == nonce else { return }
        acpConnectTask = nil
        acpIsConnecting = false

        switch result {
        case let .success(outcome):
            acpConnectOutcome = outcome
            acpIsConnected = true
            acpActiveSessionId = outcome.sessionId
            acpChat.activeSessionId = outcome.sessionId
            acpChat.activeAgentName = outcome.agentName
            acpChat.activeAgentVersion = outcome.agentVersion
            acpChat.availableModels = outcome.models
            acpChat.availableModes = outcome.modes
            if let savedModel = acpConfig.modelId, outcome.models.contains(where: { $0.id == savedModel }) {
                acpSelectedModelId = savedModel
            } else {
                acpSelectedModelId = outcome.models.first?.id ?? acpConfig.modelId
            }
            if let savedMode = acpConfig.modeId, outcome.modes.contains(where: { $0.id == savedMode }) {
                acpSelectedModeId = savedMode
            } else {
                acpSelectedModeId = outcome.modes.first?.id ?? acpConfig.modeId
            }
            acpChat.selectedModelId = acpSelectedModelId
            acpChat.selectedModeId = acpSelectedModeId

            if !outcome.resumed && !acpChat.turns.isEmpty {
                acpPendingResumeSummary = AcpChatTimelineState.buildResumeSummary(from: acpChat.turns)
            } else {
                acpPendingResumeSummary = nil
            }
            persistActiveAcpSession()
            startAcpEventPollLoop()

        case let .failure(error):
            let desc = error.localizedDescription
            acpIsConnected = false
            acpConnectionError = desc
            let lower = desc.lowercased()
            let looksAuthOrQuota = lower.contains("auth") || lower.contains("login") || lower.contains("unauthorized")
                || lower.contains("quota") || lower.contains("rate limit") || lower.contains("429") || lower.contains("401")
            if looksAuthOrQuota {
                let loginCmd = acpHarnessEntry(id: targetHarness)?.loginCommand
                acpChat.authBanner = AcpAuthBanner(
                    harnessId: targetHarness,
                    message: desc,
                    loginCommand: loginCmd,
                    remediation: nil,
                    authMethods: [],
                    suggestFalFallback: true,
                    isQuotaOrRateLimit: lower.contains("quota") || lower.contains("rate") || lower.contains("429")
                )
            }
        }
    }

    public func switchToOpenCodeWithFal(controller: AppDocumentController? = nil) async {
        acpConfig.harnessId = "opencode"
        acpConfig.useFalWithOpencode = true
        saveAcpConfig()
        refreshAcpDetectionSync()
        await connectAcp(harnessId: "opencode", useFalWithOpencode: true, controller: controller)
    }

    public func sendAcpPrompt(_ rawText: String, controller: AppDocumentController) async {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, acpIsConnected, !acpIsStreaming else { return }

        attachLiveEditorController(controller)
        acpActiveController = controller

        let preSnapshot = controller.document
        let turnId = acpChat.beginUserPrompt(trimmed)
        acpActiveTurnPreSnapshot = (turnId: turnId, prompt: trimmed, snapshot: preSnapshot)
        acpIsStreaming = true
        acpConnectionError = nil
        persistActiveAcpSession()

        let ctx = buildAcpProjectContext(from: controller)
        let resumeSummary = acpPendingResumeSummary
        acpPendingResumeSummary = nil

        let runtime = acpRuntime
        let result: Result<Void, Error> = await Task.detached(priority: .userInitiated) {
            Result {
                try runtime.sendPrompt(
                    text: trimmed,
                    projectContext: ctx,
                    resumeSummary: resumeSummary
                )
            }
        }.value

        if case let .failure(error) = result {
            acpIsStreaming = false
            acpChat.apply(
                event: .error(
                    code: .protocolError,
                    message: error.localizedDescription,
                    remediation: nil,
                    suggestFalFallback: false
                ),
                activeHarnessId: acpConfig.harnessId,
                defaultLoginCommand: acpConfig.harnessId.flatMap { acpHarnessEntry(id: $0)?.loginCommand }
            )
            acpActiveTurnPreSnapshot = nil
            persistActiveAcpSession()
        }
    }

    public func cancelAcpTurn(stoppedLabel: String = "Stopped.") {
        guard acpIsConnected else { return }
        try? acpRuntime.cancel()
        acpIsStreaming = false
        acpChat.markCancelled(stoppedLabel: stoppedLabel)
        commitActiveTurnUndoSnapshotIfNeeded()
        persistActiveAcpSession()
    }

    public func respondAcpPermission(requestId: String, optionId: String?, allow: Bool) {
        acpChat.resolvePendingPermission(requestId: requestId)
        let runtime = acpRuntime
        Task.detached(priority: .userInitiated) {
            try? runtime.respondPermission(requestId: requestId, optionId: optionId, allow: allow)
        }
    }

    public func setAcpModel(_ modelId: String) {
        acpSelectedModelId = modelId
        acpChat.selectedModelId = modelId
        acpConfig.modelId = modelId
        saveAcpConfig()
        persistActiveAcpSession()
        if acpIsConnected {
            let runtime = acpRuntime
            Task.detached(priority: .userInitiated) {
                try? runtime.setModel(modelId)
            }
        }
    }

    public func setAcpMode(_ modeId: String) {
        acpSelectedModeId = modeId
        acpChat.selectedModeId = modeId
        acpConfig.modeId = modeId
        saveAcpConfig()
        if acpIsConnected {
            let runtime = acpRuntime
            Task.detached(priority: .userInitiated) {
                try? runtime.setMode(modeId)
            }
        }
    }

    public func disconnectAcp() {
        acpConnectNonce &+= 1
        acpPollTask?.cancel()
        acpPollTask = nil
        acpConnectTask?.cancel()
        acpConnectTask = nil
        acpRuntime.disconnect()
        acpIsConnected = false
        acpIsConnecting = false
        acpIsStreaming = false
        acpConnectOutcome = nil
        acpActiveSessionId = nil
        acpActiveTurnPreSnapshot = nil
        acpChat.isStreaming = false
        acpChat.pendingPermissions.removeAll()
        acpChat.planEntries.removeAll()
    }

    private func startAcpEventPollLoop() {
        acpPollTask?.cancel()
        acpPollTask = Task { @MainActor [weak self] in
            while let self, !Task.isCancelled, self.acpIsConnected {
                self.drainAcpEventsOnce()
                let sleepNs: UInt64 = self.acpIsStreaming ? 50_000_000 : 200_000_000
                try? await Task.sleep(nanoseconds: sleepNs)
            }
        }
    }

    public func drainAcpEventsOnce() {
        guard let events = try? acpRuntime.pollEvents(), !events.isEmpty else { return }
        let activeHarness = acpConfig.harnessId
        let defaultLogin = activeHarness.flatMap { acpHarnessEntry(id: $0)?.loginCommand }
        var shouldPersist = false

        for event in events {
            if case let .permissionRequest(requestId, _, _, _, scope, options) = event,
               AcpWizardHelper.isAutoApprovable(scope: scope, allowOpenscreenEdits: acpConfig.allowOpenscreenEdits) {
                let allowOpt = options.first(where: { $0.kind == .allowOnce })?.optionId
                    ?? options.first(where: { $0.kind.isAllow })?.optionId
                try? acpRuntime.respondPermission(requestId: requestId, optionId: allowOpt, allow: true)
                continue
            }

            let effect = acpChat.apply(
                event: event,
                activeHarnessId: activeHarness,
                defaultLoginCommand: defaultLogin
            )
            acpIsStreaming = acpChat.isStreaming
            acpSelectedModelId = acpChat.selectedModelId ?? acpSelectedModelId
            acpSelectedModeId = acpChat.selectedModeId ?? acpSelectedModeId
            if let sid = acpChat.activeSessionId {
                acpActiveSessionId = sid
            }

            switch effect {
            case .turnFinished:
                commitActiveTurnUndoSnapshotIfNeeded()
                shouldPersist = true
            case .authOrQuotaFailed:
                commitActiveTurnUndoSnapshotIfNeeded()
                shouldPersist = true
            case .none, .permissionRequested:
                break
            }
        }

        if shouldPersist {
            persistActiveAcpSession()
        }
    }

    private func commitActiveTurnUndoSnapshotIfNeeded() {
        guard let active = acpActiveTurnPreSnapshot else { return }
        acpActiveTurnPreSnapshot = nil
        if let controller = acpActiveController {
            acpChat.recordUndoSnapshotIfMutated(
                turnId: active.turnId,
                summary: active.prompt,
                before: active.snapshot,
                after: controller.document
            )
        }
    }

    private func restoreAcpDocumentSnapshot(_ snapshot: AxcutDocumentModel, onto controller: AppDocumentController) {
        let restoredLegacy = snapshot.legacyEditor
        controller.mutate { doc in
            doc = snapshot
        }
        if controller.document.legacyEditor != restoredLegacy {
            controller.document.legacyEditor = restoredLegacy
            controller.hydrateCompositionFromLegacyEditor()
            controller.syncCoreDocumentFromModel()
        }
        controller.narration.reload(controller)
        controller.selection = nil
    }

    @discardableResult
    public func undoLastAcpAiEdit(controller: AppDocumentController) -> Bool {
        guard let entry = acpChat.popLastUndoSnapshot() else { return false }
        restoreAcpDocumentSnapshot(entry.snapshot, onto: controller)
        return true
    }

    @discardableResult
    public func undoAcpAiEdit(forTurnId turnId: String, controller: AppDocumentController) -> Bool {
        guard let entry = acpChat.popUndoSnapshot(forTurnId: turnId) else { return false }
        restoreAcpDocumentSnapshot(entry.snapshot, onto: controller)
        return true
    }

    public func rewindAcpChat(toTurnId turnId: String, controller: AppDocumentController) {
        if acpIsStreaming {
            cancelAcpTurn()
        }
        if let snapshot = acpChat.rewind(toTurnId: turnId) {
            restoreAcpDocumentSnapshot(snapshot, onto: controller)
        }
        persistActiveAcpSession()
    }

    public func openAcpProject(id: String) {
        guard id != chatProjectId else { return }
        if acpIsConnected || acpIsConnecting {
            disconnectAcp()
        }
        openChatStore(projectId: id)
        hydrateAcpStateFromActiveChatSession()
    }

    public func createNewAcpSession() {
        if acpIsStreaming {
            cancelAcpTurn()
        }
        if acpIsConnected {
            disconnectAcp()
        }
        let idx = chatStore.sessions.count + 1
        let rec = ChatSessionRecordDTO(
            id: "chat_\(UUID().uuidString.prefix(8))",
            title: "Session \(idx)",
            updatedAt: ISO8601DateFormatter().string(from: Date()),
            messages: [],
            harnessId: acpConfig.harnessId,
            acpSessionId: nil,
            modelId: acpSelectedModelId ?? acpConfig.modelId,
            uiEntries: []
        )
        chatStore.sessions.append(rec)
        chatStore.activeSessionId = rec.id
        saveChatStore()
        acpChat.turns = []
        acpChat.pendingPermissions = []
        acpChat.planEntries = []
        acpChat.aiEditUndoStack = []
        acpChat.authBanner = nil
        acpPendingResumeSummary = nil
    }

    public func selectAcpSession(id: String) {
        guard chatStore.sessions.contains(where: { $0.id == id }) else { return }
        if acpIsStreaming {
            cancelAcpTurn()
        }
        if acpIsConnected {
            disconnectAcp()
        }
        chatStore.activeSessionId = id
        saveChatStore()
        hydrateAcpStateFromActiveChatSession()
    }

    public func deleteAcpSession(id: String) {
        if acpIsStreaming {
            cancelAcpTurn()
        }
        if chatStore.sessions.count <= 1 {
            chatStore.sessions[0].messages = []
            chatStore.sessions[0].uiEntries = []
            chatStore.sessions[0].acpSessionId = nil
            chatStore.sessions[0].title = "Session 1"
            acpChat.turns = []
            acpChat.aiEditUndoStack = []
            acpChat.pendingPermissions = []
            acpChat.planEntries = []
        } else {
            chatStore.sessions.removeAll { $0.id == id }
            if !chatStore.sessions.contains(where: { $0.id == chatStore.activeSessionId }) {
                chatStore.activeSessionId = chatStore.sessions[0].id
            }
            selectAcpSession(id: chatStore.activeSessionId)
            return
        }
        saveChatStore()
    }

    public func hydrateAcpStateFromActiveChatSession() {
        acpChat.pendingPermissions = []
        acpChat.planEntries = []
        acpChat.aiEditUndoStack = []
        acpChat.authBanner = nil
        acpChat.isStreaming = false
        if let active = chatStore.sessions.first(where: { $0.id == chatStore.activeSessionId }) {
            acpChat.turns = AcpChatTimelineState.hydrateTurns(from: active)
            acpPendingResumeSummary = AcpChatTimelineState.buildResumeSummary(from: acpChat.turns)
        } else {
            acpChat.turns = []
            acpPendingResumeSummary = nil
        }
    }

    public func persistActiveAcpSession() {
        guard !chatProjectId.isEmpty else { return }
        let activeId = chatStore.activeSessionId
        if let idx = chatStore.sessions.firstIndex(where: { $0.id == activeId }) {
            chatStore.sessions[idx].messages = acpChat.toLegacyMessages()
            chatStore.sessions[idx].uiEntries = acpChat.toPersistedUiEntries()
            chatStore.sessions[idx].harnessId = acpConfig.harnessId
            chatStore.sessions[idx].acpSessionId = acpActiveSessionId ?? chatStore.sessions[idx].acpSessionId
            chatStore.sessions[idx].modelId = acpSelectedModelId ?? acpConfig.modelId
            if let firstUser = acpChat.turns.first(where: { $0.role == .user }) {
                let preview = firstUser.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !preview.isEmpty {
                    chatStore.sessions[idx].title = String(preview.prefix(28))
                }
            }
            chatStore.sessions[idx].updatedAt = ISO8601DateFormatter().string(from: Date())
            saveChatStore()
        }
    }

    // MARK: - Zero-Server Sharing Vault & Status (`os_app_share_*`)

    public func readShareVaultSnapshot(from store: SecretStoreProtocol? = nil) -> [String: String] {
        let target = store ?? secretStore
        var map: [String: String] = [:]
        for key in OpenScreenShareVaultKeys.all {
            if let val = try? target.getSecret(account: key), !val.isEmpty {
                map[key] = val
            }
        }
        return map
    }

    public private(set) var shareUnlinkGeneration: UInt64 = 0
    public private(set) var lastShareUnlinkError: String?
    public private(set) var lastShareVaultSyncError: String?
    private var nextShareJobOrder: UInt64 = 0
    private var latestAppliedShareJobOrderByProvider: [ShareProviderDTO: UInt64] = [:]
    private var latestAppliedShareJobOrderGlobal: UInt64 = 0
    private var pendingShareVaultUpdates: [String: String] = [:]
    private var pendingShareVaultDeletes: Set<String> = []

    /// Mint a monotonically increasing share-job order token alongside the current unlink
    /// generation so unlink invalidation and per-provider job ordering stay strictly independent.
    public func beginShareJobSession() -> (jobOrder: UInt64, unlinkGeneration: UInt64) {
        nextShareJobOrder &+= 1
        return (nextShareJobOrder, shareUnlinkGeneration)
    }

    @discardableResult
    public func applyShareVaultDelta(
        updatedVault: [String: String],
        deletedVaultKeys: [String],
        to store: SecretStoreProtocol? = nil,
        expectedUnlinkGeneration: UInt64? = nil,
        jobOrder: UInt64? = nil,
        provider: ShareProviderDTO? = nil
    ) -> Bool {
        if let expected = expectedUnlinkGeneration, expected != shareUnlinkGeneration {
            // An explicit unlink occurred after this share job started; never write stale
            // tokens back into Keychain (CWE-613).
            refreshShareStatus(from: store)
            return true
        }
        if let order = jobOrder {
            let latestOrder = provider.map { latestAppliedShareJobOrderByProvider[$0] ?? 0 }
                ?? latestAppliedShareJobOrderGlobal
            if order < latestOrder {
                // A newer share job for the same provider already applied its credential delta;
                // skip overwriting it with an older cancelled job's drained snapshot.
                refreshShareStatus(from: store)
                return true
            }
        }
        let target = store ?? secretStore
        // Merge any previously failed pending updates/deletes so transient Keychain errors
        // can be retried cleanly without repeating a completed upload.
        var mergedUpdates = pendingShareVaultUpdates
        var mergedDeletes = pendingShareVaultDeletes
        for key in deletedVaultKeys where updatedVault[key] == nil {
            mergedUpdates.removeValue(forKey: key)
            mergedDeletes.insert(key)
        }
        for (key, value) in updatedVault {
            if value.isEmpty {
                mergedUpdates.removeValue(forKey: key)
                mergedDeletes.insert(key)
            } else {
                mergedDeletes.remove(key)
                mergedUpdates[key] = value
            }
        }

        var nextFailedUpdates: [String: String] = [:]
        var nextFailedDeletes: Set<String> = []
        var firstError: Error?

        for key in mergedDeletes {
            do {
                try target.deleteSecret(account: key)
            } catch {
                nextFailedDeletes.insert(key)
                if firstError == nil { firstError = error }
            }
        }
        for (key, value) in mergedUpdates {
            do {
                try target.setSecret(account: key, value: value)
            } catch {
                nextFailedUpdates[key] = value
                if firstError == nil { firstError = error }
            }
        }

        pendingShareVaultUpdates = nextFailedUpdates
        pendingShareVaultDeletes = nextFailedDeletes
        if let order = jobOrder, (!updatedVault.isEmpty || !deletedVaultKeys.isEmpty) {
            if let provider {
                if order > (latestAppliedShareJobOrderByProvider[provider] ?? 0) {
                    latestAppliedShareJobOrderByProvider[provider] = order
                }
            } else if order > latestAppliedShareJobOrderGlobal {
                latestAppliedShareJobOrderGlobal = order
            }
        }
        if let firstError {
            lastShareVaultSyncError = "Could not save sharing credentials to Keychain: \(firstError.localizedDescription)"
            lastStatusMessage = lastShareVaultSyncError
        } else {
            lastShareVaultSyncError = nil
        }
        refreshShareStatus(from: target)
        credentialsRevision &+= 1
        return firstError == nil
    }

    public func refreshShareStatus(from store: SecretStoreProtocol? = nil) {
        let vault = readShareVaultSnapshot(from: store)
        if let status = try? OpenScreenAppServices.shareStatus(configDir: configDir, vault: vault) {
            shareStatus = status
        }
    }

    @discardableResult
    public func revokeGoogleShare(
        from store: SecretStoreProtocol? = nil,
        isFr: Bool = false
    ) async -> ShareRevokeResultDTO? {
        guard !shareRevoking else { return nil }
        let target = store ?? secretStore
        shareUnlinkGeneration &+= 1
        pendingShareVaultUpdates.removeAll()
        pendingShareVaultDeletes.removeAll()
        lastShareUnlinkError = nil
        lastShareVaultSyncError = nil
        shareRevoking = true
        defer { shareRevoking = false }

        let vault = readShareVaultSnapshot(from: target)
        // Purge local Keychain credentials immediately BEFORE awaiting remote revocation so
        // quitting or offline errors never leave credentials behind.
        var deleteErrors: [Error] = []
        for key in OpenScreenShareVaultKeys.all {
            do {
                try target.deleteSecret(account: key)
            } catch {
                deleteErrors.append(error)
            }
        }
        refreshShareStatus(from: target)
        credentialsRevision &+= 1

        let result = await Task.detached(priority: .userInitiated) {
            try? OpenScreenAppServices.shareRevoke(vault: vault)
        }.value

        if let extraKeys = result?.deletedVaultKeys {
            for key in Set(extraKeys).subtracting(OpenScreenShareVaultKeys.all) {
                do {
                    try target.deleteSecret(account: key)
                } catch {
                    deleteErrors.append(error)
                }
            }
            refreshShareStatus(from: target)
            credentialsRevision &+= 1
        }
        if let firstErr = deleteErrors.first {
            let msg = isFr
                ? "Impossible de supprimer certains identifiants du trousseau : \(firstErr.localizedDescription)"
                : "Could not remove some credentials from Keychain: \(firstErr.localizedDescription)"
            lastShareUnlinkError = msg
            lastStatusMessage = msg
        } else {
            lastShareUnlinkError = nil
            lastStatusMessage = isFr
                ? "Liaison Google supprimée localement d’OpenScreen ; révocation distante demandée."
                : "Google account unlinked locally from OpenScreen; remote revocation requested."
        }
        return result
    }

    @discardableResult
    public func importGoogleOAuthJSON(from sourceURL: URL) throws -> String {
        let clientId = try OpenScreenAppServices.shareImportOAuthJSON(
            configDir: configDir,
            sourcePath: sourceURL
        )
        refreshShareStatus()
        credentialsRevision &+= 1
        return clientId
    }

    // MARK: - Recordings Manager & Diagnostics ZIP

    public func refreshRecordings() {
        let dir = recordingsDirectory
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        recordings = (try? OpenScreenAppServices.scanRecordings(in: dir)) ?? []
    }

    public func buildDiagnosticsZip(for controller: AppDocumentController?) throws -> Data {
        let doc = controller?.document
        let tokenPresent = ((try? secretStore.getSecret(account: OpenScreenSecretAccounts.mcpBearerToken)) ?? "").isEmpty == false
        let snap = DiagnosticsSnapshotDTO(
            appVersion: "\(AppVersion.current)-macos (\(OpenScreenAppServices.appVersion))",
            onnxReady: onnxSegmentationAvailable,
            captureHelperFound: "ScreenCaptureKit (in-process)",
            ffmpegFound: nil,
            mcpRunning: mcpStatus.running,
            mcpPort: mcpStatus.port,
            mcpTokenPresent: tokenPresent,
            recordingsDir: recordingsDirectory.path,
            settingsDir: configDir.path,
            llmProvider: acpConfig.harnessId ?? "acp-none",
            modelId: acpSelectedModelId ?? acpConfig.modelId ?? "",
            allowAgentEdits: acpConfig.allowOpenscreenEdits,
            ttsProviderIdx: 0,
            ttsVoice: settings.ttsAudioConfig.ttsVoice,
            sttLanguage: settings.ttsAudioConfig.sttLanguage,
            recCountdownSec: settings.recCountdownSec,
            projectTitle: doc?.project.title ?? "None",
            projectPath: controller?.currentProjectURL?.path,
            clips: doc?.timeline.clips.count ?? 0,
            assets: doc?.assets.count ?? 0,
            zoomRanges: doc?.zoomRanges.count ?? 0,
            annotations: doc?.annotations.count ?? 0,
            audioTracks: doc?.audioTracks.count ?? 0,
            wallpaper: controller?.composition.wallpaperValue ?? "",
            captionsEnabled: controller?.previewPlan?.style.enabled ?? false
        )
        return try OpenScreenAppServices.buildDiagnosticsZip(snapshot: snap)
    }
}

// MARK: - Native File Actions (Reveal, Copy Path, Save Raw Copy — #1817)

@MainActor
public enum NativeFileActions {
    @discardableResult
    public static func revealInFinder(
        path: String,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore? = nil
    ) -> Bool {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, FileManager.default.fileExists(atPath: trimmed) else {
            services?.lastStatusMessage = i18n.string(
                "editor.contextMenu.revealFailed",
                fallback: "Couldn't open the file's folder"
            )
            return false
        }
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: trimmed)])
        return true
    }

    @discardableResult
    public static func copyFilePath(
        _ path: String,
        pasteboard: NSPasteboard = .general,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore? = nil
    ) -> Bool {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            services?.lastStatusMessage = i18n.string(
                "editor.contextMenu.copyFailed",
                fallback: "Couldn't copy path"
            )
            return false
        }
        pasteboard.clearContents()
        let ok = pasteboard.setString(trimmed, forType: .string)
        services?.lastStatusMessage = ok
            ? i18n.string("editor.contextMenu.pathCopied", fallback: "Path copied")
            : i18n.string("editor.contextMenu.copyFailed", fallback: "Couldn't copy path")
        return ok
    }

    @discardableResult
    public static func copyFileObject(
        _ url: URL,
        pasteboard: NSPasteboard = .general,
        isFr: Bool = false,
        services: AppServicesStore? = nil
    ) -> Bool {
        guard FileManager.default.fileExists(atPath: url.path) else {
            services?.lastStatusMessage = isFr ? "Fichier introuvable" : "File not found"
            return false
        }
        pasteboard.clearContents()
        let ok = pasteboard.writeObjects([url as NSURL])
        services?.lastStatusMessage = ok
            ? (isFr ? "Vidéo copiée — collez-la avec ⌘V" : "Video copied — paste with ⌘V")
            : (isFr ? "Impossible de copier la vidéo" : "Could not copy video")
        return ok
    }

    public static func saveRawCopyWithPanel(
        sourcePath: String,
        i18n: LocalizationManager = .shared,
        services: AppServicesStore? = nil,
        onStatus: ((String) -> Void)? = nil
    ) {
        let trimmed = sourcePath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, FileManager.default.fileExists(atPath: trimmed) else {
            let msg = i18n.string(
                "editor.contextMenu.rawCopyFailed",
                fallback: "Could not save the copy"
            )
            services?.lastStatusMessage = msg
            onStatus?(msg)
            return
        }
        let sourceURL = URL(fileURLWithPath: trimmed)
        let panel = NSSavePanel()
        panel.title = i18n.string(
            "dialogs.fileDialogs.saveRawCopy",
            fallback: "Save Copy of Original"
        )
        panel.nameFieldStringValue = sourceURL.lastPathComponent
        panel.canCreateDirectories = true
        let ext = sourceURL.pathExtension
        if !ext.isEmpty, let contentType = UTType(filenameExtension: ext) {
            panel.allowedContentTypes = [contentType]
        }
        NSApp.activate(ignoringOtherApps: true)
        guard panel.runModal() == .OK, let destURL = panel.url else {
            return
        }
        let destPath = destURL.path
        Task { @MainActor in
            let result: Result<Void, Error> = await Task.detached(priority: .userInitiated) {
                Result {
                    try OpenScreenAppServices.saveRawCopy(from: trimmed, to: destPath)
                }
            }.value
            let msg: String
            switch result {
            case .success:
                msg = i18n.string(
                    "editor.contextMenu.rawCopySaved",
                    fallback: "Copy saved"
                )
            case .failure:
                msg = i18n.string(
                    "editor.contextMenu.rawCopyFailed",
                    fallback: "Could not save the copy"
                )
            }
            services?.lastStatusMessage = msg
            onStatus?(msg)
        }
    }
}
