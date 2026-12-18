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

public enum OnnxSegmentationProbe {
    /// Checks whether BOTH the macOS ONNX Runtime dylib (`libonnxruntime.dylib` or `ORT_DYLIB_PATH`)
    /// AND a selfie segmentation `.onnx` model exist in expected runtime/bundle directories.
    public static func isAvailable(configDir: URL? = nil, bundle: Bundle = .main, environment: [String: String] = ProcessInfo.processInfo.environment) -> Bool {
        let fm = FileManager.default
        let hasRuntime: Bool = {
            if let explicit = environment["ORT_DYLIB_PATH"], !explicit.isEmpty, fm.fileExists(atPath: explicit) {
                return true
            }
            var candidates: [URL] = []
            if let exeDir = bundle.executableURL?.deletingLastPathComponent() {
                candidates.append(exeDir.appendingPathComponent("libonnxruntime.dylib"))
                candidates.append(exeDir.appendingPathComponent("../Frameworks/libonnxruntime.dylib").standardizedFileURL)
                candidates.append(exeDir.appendingPathComponent("../Resources/libonnxruntime.dylib").standardizedFileURL)
            }
            if let frameworks = bundle.privateFrameworksURL {
                candidates.append(frameworks.appendingPathComponent("libonnxruntime.dylib"))
            }
            return candidates.contains { fm.fileExists(atPath: $0.path) }
        }()
        guard hasRuntime else { return false }

        let modelNames = ["selfie_segmenter.onnx", "selfie_segmentation.onnx", "selfie_multiclass_256x256.onnx"]
        var modelDirs: [URL] = []
        if let res = bundle.resourceURL {
            modelDirs.append(res.appendingPathComponent("models", isDirectory: true))
            modelDirs.append(res)
        }
        if let configDir {
            modelDirs.append(configDir.appendingPathComponent("models", isDirectory: true))
        }
        for dir in modelDirs {
            for name in modelNames where fm.fileExists(atPath: dir.appendingPathComponent(name).path) {
                return true
            }
        }
        return false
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
    @Published public var autoZoomAfterRecording: Bool = false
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
