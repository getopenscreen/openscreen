import AppKit
import Foundation
import OpenScreenCoreBridge
import Security
import SwiftUI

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
    private static let defaultApiEndpoint = "https://api.github.com/repos/getopenscreen/openscreen/releases/latest"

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

    @MainActor
    public static func checkAndPresent(i18n: LocalizationManager = .shared) {
        let envEndpoint = ProcessInfo.processInfo.environment["OPENSCREEN_UPDATE_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines)
        let endpoint = (envEndpoint?.isEmpty == false) ? envEndpoint! : defaultApiEndpoint
        guard let url = URL(string: endpoint) else { return }
        var req = URLRequest(url: url, timeoutInterval: 10)
        req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        req.setValue("OpenScreen-Native/\(AppVersion.current)", forHTTPHeaderField: "User-Agent")
        Task { @MainActor in
            let alert = NSAlert()
            alert.alertStyle = .informational
            let isFr = i18n.currentLocale.hasPrefix("fr")
            do {
                let (data, resp) = try await URLSession.shared.data(for: req)
                if let http = resp as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
                    throw NSError(domain: "OpenScreenUpdate", code: http.statusCode, userInfo: [NSLocalizedDescriptionKey: "HTTP \(http.statusCode)"])
                }
                let result = try parseReleasePayload(currentVersion: AppVersion.current, data: data)
                if result.updateAvailable {
                    alert.messageText = isFr
                        ? "Mise à jour disponible : v\(result.latestVersion)"
                        : "Update available: v\(result.latestVersion)"
                    alert.informativeText = isFr
                        ? "Vous utilisez actuellement la version v\(result.currentVersion)."
                        : "You are currently running v\(result.currentVersion)."
                    alert.addButton(withTitle: isFr ? "Télécharger" : "Open Release Page")
                    alert.addButton(withTitle: isFr ? "Plus tard" : "Later")
                    if alert.runModal() == .alertFirstButtonReturn, let dl = URL(string: result.releaseURL) {
                        NSWorkspace.shared.open(dl)
                    }
                } else {
                    alert.messageText = isFr ? "OpenScreen est à jour" : "You are up to date"
                    alert.informativeText = isFr
                        ? "Version actuelle : v\(result.currentVersion)."
                        : "Current version: v\(result.currentVersion)."
                    alert.addButton(withTitle: "OK")
                    alert.runModal()
                }
            } catch {
                alert.alertStyle = .warning
                alert.messageText = isFr
                    ? "Impossible de vérifier les mises à jour"
                    : "Could not check for updates"
                alert.informativeText = error.localizedDescription
                alert.addButton(withTitle: "OK")
                alert.runModal()
            }
        }
    }
}

public enum OnnxSegmentationProbe {
    private static let modelRelativePaths: [String] = [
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

    /// Resolves the bundled MediaPipe selfie segmentation `.onnx` model from `Bundle.main.resourceURL`
    /// (`mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx`), `configDir`, or dev `public/`.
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
            let devModel = anc.appendingPathComponent(
                "public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"
            )
            if isRegularFile(devModel, fileManager: fm) {
                return devModel.path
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

/// Centralized application service store backed strictly by Rust `openscreen-app` C-ABI
/// (`os_app_*`) and macOS Keychain (`SecretStoreProtocol`).
@MainActor
public final class AppServicesStore: ObservableObject {
    public static let shared = AppServicesStore()

    public let configDir: URL
    public let projectsDir: URL
    public let secretStore: SecretStoreProtocol
    private let mcpRuntime: OpenScreenMcpRuntime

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
    @Published public private(set) var mcpStatus: McpRuntimeStatusDTO
    @Published public private(set) var sttProbe: SttProbeStatusDTO?
    @Published public private(set) var recordings: [RecordingFolderEntryDTO] = []
    @Published public var autoZoomAfterRecording: Bool = false {
        didSet {
            UserDefaults.standard.set(autoZoomAfterRecording, forKey: "openscreen-auto-zoom-after-recording")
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
    @Published public var isCapturingShortcut: Bool = false

    public var recordingsDirectory: URL {
        if let custom = settings.recordingsDir, !custom.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return URL(fileURLWithPath: custom, isDirectory: true)
        }
        return (try? OpenScreenAppServices.defaultRecordingsDir(configDir: configDir))
            ?? FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask).first!
                .appendingPathComponent("OpenScreen", isDirectory: true)
    }

    public init(
        configDir: URL? = nil,
        secretStore: SecretStoreProtocol = KeychainSecretStore()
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
        self.mcpRuntime = OpenScreenMcpRuntime(projectsDirectory: resolvedProjects)

        let savedTheme = UserDefaults.standard.string(forKey: "openscreen-theme")
        let initialDark = (savedTheme != "light")
        self.darkMode = initialDark
        self.palette = ResolvedThemePalette.loadFromRust(darkMode: initialDark)

        self.settings = (try? OpenScreenAppServices.loadSettings(configDir: resolvedConfig))
            ?? PersistedNativeSettingsDTO()
        self.stylePresets = (try? OpenScreenAppServices.listPresets(configDir: resolvedConfig)) ?? []
        self.studioPresets = (try? OpenScreenAppServices.studioPresets()) ?? []
        self.shortcuts = (try? OpenScreenAppServices.loadShortcuts(configDir: resolvedConfig))
            ?? ShortcutMapDTO()
        self.chatStore = (try? OpenScreenAppServices.loadChatStore(configDir: resolvedConfig))
            ?? ChatSessionStoreDTO(activeSessionId: "chat_1", sessions: [
                ChatSessionRecordDTO(id: "chat_1", title: "Session 1", updatedAt: ISO8601DateFormatter().string(from: Date())),
            ])
        self.mcpStatus = (try? mcpRuntime.status())
            ?? McpRuntimeStatusDTO(running: false, enabled: false, allowEdits: false, port: 47821, url: "http://127.0.0.1:47821/mcp", token: "", error: nil)
        self.onnxSegmentationAvailable = OnnxSegmentationProbe.isAvailable(configDir: resolvedConfig)
        self.autoZoomAfterRecording = UserDefaults.standard.bool(forKey: "openscreen-auto-zoom-after-recording")
        self.hideDesktopIconsDuringRecording = UserDefaults.standard.bool(forKey: "openscreen-hide-desktop-icons")

        refreshSttProbe()
        refreshRecordings()
        if settings.mcpSettings.enabled {
            applyMcpSettings()
        }
    }

    // MARK: - Settings Persistence

    public func saveSettings() {
        do {
            try OpenScreenAppServices.saveSettings(configDir: configDir, settings: settings)
            lastStatusMessage = "Settings saved"
        } catch {
            lastStatusMessage = error.localizedDescription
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
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    public func resetShortcuts() {
        do {
            shortcuts = try OpenScreenAppServices.resetShortcuts(configDir: configDir)
        } catch {
            lastStatusMessage = error.localizedDescription
        }
    }

    // MARK: - Multi-Session AI Chat (`os_app_chat_*`)

    public func saveChatStore() {
        try? OpenScreenAppServices.saveChatStore(configDir: configDir, store: chatStore)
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

    // MARK: - Recordings Manager & Diagnostics ZIP

    public func refreshRecordings() {
        let dir = recordingsDirectory
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        recordings = (try? OpenScreenAppServices.scanRecordings(in: dir)) ?? []
    }

    public func trashRecording(at url: URL) {
        do {
            try OpenScreenAppServices.trashRecording(at: url)
            refreshRecordings()
        } catch {
            lastStatusMessage = error.localizedDescription
        }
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
            llmProvider: settings.llmConfig.provider,
            modelId: settings.llmConfig.model,
            allowAgentEdits: settings.llmConfig.allowAgentEdits ?? true,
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
