import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum SettingsTab: String, CaseIterable, Identifiable, Equatable, Sendable {
    case mcp
    case acpHarness
    case transcription
    case voiceLipSync
    case sharing
    case hotkeys

    public var id: String { rawValue }
}

public enum TTSProviderKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case system = "Apple AVSpeechSynthesizer"
    case gemini = "Gemini TTS"
    case openAI = "OpenAI TTS"
    case elevenLabs = "ElevenLabs"
    case kokoro = "Kokoro (Local ONNX)"
    case piper = "Piper (Local ONNX)"
    case azure = "Azure Speech"

    public var id: String { rawValue }
}

public struct AudioTTSHeyGenPreferences: Codable, Equatable, Sendable {
    public var preferredTTSProvider: TTSProviderKind = .gemini
    public var ttsVoiceId: String = "Kore"
    public var heygenAvatarId: String = ""
    public var heygenVoiceId: String = ""
    public var autoTranscribe: Bool = false
    public var voiceEnhanceEnabled: Bool = true
    public var muteRecording: Bool = false
    public var mcpEnabled: Bool = false
    public var mcpPort: UInt16 = 47821

    public init() {}
}

public struct WhisperModelOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let fileName: String
    public let sizeLabel: String
    public let fallbackURL: String
    public let dtwCompatible: Bool

    public init(
        id: String,
        label: String,
        fileName: String,
        sizeLabel: String,
        fallbackURL: String,
        dtwCompatible: Bool = false
    ) {
        self.id = id
        self.label = label
        self.fileName = fileName
        self.sizeLabel = sizeLabel
        self.fallbackURL = fallbackURL
        self.dtwCompatible = dtwCompatible
    }
}

public struct FalMediaModelOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let hint: String
}

@MainActor
public final class SettingsViewModel: ObservableObject {
    public static let sileroVadFileName = "ggml-silero-v6.2.0.bin"

    public static let whisperModels: [WhisperModelOption] = {
        if let manifest = try? OpenScreenEngine.sttModelManifest(),
           let catalog = manifest.whisperCatalog,
           !catalog.isEmpty {
            return catalog.map { entry in
                WhisperModelOption(
                    id: entry.id,
                    label: entry.displayName,
                    fileName: entry.targetFilename,
                    sizeLabel: entry.sizeLabel,
                    fallbackURL: entry.downloadUrl,
                    dtwCompatible: entry.dtwCompatible
                )
            }
        }
        return [
            WhisperModelOption(id: "tiny", label: "Tiny", fileName: "ggml-tiny.bin", sizeLabel: "75 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin", dtwCompatible: false),
            WhisperModelOption(id: "base", label: "Base", fileName: "ggml-base.bin", sizeLabel: "142 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin", dtwCompatible: false),
            WhisperModelOption(id: "small", label: "Small", fileName: "ggml-small-q8_0.bin", sizeLabel: "264 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q8_0.bin", dtwCompatible: true),
            WhisperModelOption(id: "medium", label: "Medium", fileName: "ggml-medium.bin", sizeLabel: "769 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin", dtwCompatible: false),
            WhisperModelOption(id: "large-v3-turbo", label: "Large v3 Turbo", fileName: "ggml-large-v3-turbo-q5_0.bin", sizeLabel: "574 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin", dtwCompatible: false),
        ]
    }()

    public static let falVoiceModels: [FalMediaModelOption] = {
        if let catalog = try? OpenScreenAppServices.uiCatalogs().falVoiceModels, !catalog.isEmpty {
            return catalog.map { FalMediaModelOption(id: $0.id, label: $0.label, hint: $0.hint) }
        }
        return [
            FalMediaModelOption(id: "minimax-2.8-hd", label: "MiniMax Speech 2.8 HD", hint: "Best voice cloning & multilingual speech"),
            FalMediaModelOption(id: "chatterbox-multilingual", label: "Chatterbox Multilingual", hint: "Fast open-source voice cloning (23 languages)"),
            FalMediaModelOption(id: "qwen3-tts-1.7b", label: "Qwen 3 TTS 1.7B", hint: "Natural voice cloning & expressive cadence"),
            FalMediaModelOption(id: "elevenlabs-v4-turbo", label: "ElevenLabs v4 Turbo", hint: "Fast preset voice (no cloning)"),
            FalMediaModelOption(id: "elevenlabs-v4", label: "ElevenLabs v4", hint: "Expressive preset voice (no cloning)"),
        ]
    }()

    public static let falLipSyncModels: [FalMediaModelOption] = {
        if let catalog = try? OpenScreenAppServices.uiCatalogs().falLipSyncModels, !catalog.isEmpty {
            return catalog.map { FalMediaModelOption(id: $0.id, label: $0.label, hint: $0.hint) }
        }
        return [
            FalMediaModelOption(id: "sync-lipsync-v2", label: "Sync LipSync v2", hint: "Clean & natural webcam lip-sync"),
            FalMediaModelOption(id: "sync-lipsync-v2-pro", label: "Sync LipSync v2 Pro", hint: "Studio-grade detail & facial alignment"),
            FalMediaModelOption(id: "sync-lipsync-1.9", label: "Sync LipSync 1.9", hint: "Fast economical lip-sync"),
        ]
    }()

    public static let falVideoResolutions: [String] = ["480p", "720p", "1080p"]

    public static func normalizeFalVoiceModel(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if falVoiceModels.contains(where: { $0.id == trimmed }) {
            return trimmed
        }
        let lower = trimmed.lowercased()
        if lower.contains("chatterbox") { return "chatterbox-multilingual" }
        if lower.contains("qwen") { return "qwen3-tts-1.7b" }
        if lower.contains("elevenlabs") && lower.contains("turbo") { return "elevenlabs-v4-turbo" }
        if lower.contains("elevenlabs") { return "elevenlabs-v4" }
        return falVoiceModels[0].id
    }

    public static func normalizeFalLipSyncModel(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if falLipSyncModels.contains(where: { $0.id == trimmed }) {
            return trimmed
        }
        let lower = trimmed.lowercased()
        if lower.contains("pro") { return "sync-lipsync-v2-pro" }
        if lower.contains("1.9") { return "sync-lipsync-1.9" }
        return falLipSyncModels[0].id
    }

    public static func normalizeFalTiming(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "loop": return "loop"
        case "cut", "cut_off", "cutoff": return "cut_off"
        default: return "bounce"
        }
    }

    public static let transcriptionLanguages: [(code: String, label: String)] = [
        ("auto", "AUTO"),
        ("en", "EN"),
        ("fr", "FR"),
        ("es", "ES"),
        ("de", "DE"),
        ("it", "IT"),
        ("pt", "PT"),
    ]

    @Published public var sttManifest: STTModelManifestDTO?
    @Published public var ttsApiKeyInput: String = ""
    @Published public var heygenApiKeyInput: String = ""
    @Published public var falKeyInput: String = ""
    @Published public var falVoiceModel: String = falVoiceModels[0].id
    @Published public var falLipSyncModel: String = falLipSyncModels[0].id
    @Published public var falVideoResolution: String = "720p"
    @Published public var falLipSyncTiming: String = "bounce"
    @Published public var hasCachedClonedVoice: Bool = false
    @Published public var downloadingWhisperModelId: String?
    @Published public var whisperDownloadProgress: Double = 0
    @Published public var installedWhisperFiles: Set<String> = []
    @Published public var prefs: AudioTTSHeyGenPreferences = AudioTTSHeyGenPreferences()
    @Published public var migrationReport: SafeStorageMigrationReportDTO?
    @Published public var statusBanner: String?
    @Published public var shareStatus: ShareStatusDTO = ShareStatusDTO()
    @Published public var isRevokingGoogleShare: Bool = false

    public let secretStore: SecretStoreProtocol
    public let services: AppServicesStore
    public let environment: [String: String]

    private let falVoiceDefaultsKey = "openscreen-fal-voice-model"
    private let falLipSyncDefaultsKey = "openscreen-fal-lipsync-model"
    private let falResolutionDefaultsKey = "openscreen-fal-video-resolution"
    private let falTimingDefaultsKey = "openscreen-fal-lipsync-timing"

    public init(
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        services: AppServicesStore = .shared,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        self.secretStore = secretStore
        self.services = services
        self.environment = environment
        self.sttManifest = try? OpenScreenEngine.sttModelManifest()

        let persisted = services.settings
        self.prefs.autoTranscribe = persisted.ttsAudioConfig.autoTranscribeImport
        self.prefs.voiceEnhanceEnabled = persisted.ttsAudioConfig.voiceEnhanceEnabled
        self.prefs.muteRecording = persisted.ttsAudioConfig.muteRecording
        self.prefs.ttsVoiceId = persisted.ttsAudioConfig.ttsVoice
        self.prefs.mcpEnabled = persisted.mcpSettings.enabled
        self.prefs.mcpPort = persisted.mcpSettings.port

        let diskFal = AvatarProfileDiskStore.readTtsConfigFalFields(configDir: services.configDir)
        if let savedVoice = diskFal.voiceModel ?? UserDefaults.standard.string(forKey: falVoiceDefaultsKey), !savedVoice.isEmpty {
            self.falVoiceModel = Self.normalizeFalVoiceModel(savedVoice)
        }
        if let savedLip = diskFal.videoModel ?? UserDefaults.standard.string(forKey: falLipSyncDefaultsKey), !savedLip.isEmpty {
            self.falLipSyncModel = Self.normalizeFalLipSyncModel(savedLip)
        }
        if let savedRes = diskFal.resolution ?? UserDefaults.standard.string(forKey: falResolutionDefaultsKey), !savedRes.isEmpty {
            self.falVideoResolution = AvatarProfileRecord.normalizeVideoResolution(savedRes)
        }
        if let savedTiming = diskFal.lipsyncMode ?? UserDefaults.standard.string(forKey: falTimingDefaultsKey), !savedTiming.isEmpty {
            self.falLipSyncTiming = Self.normalizeFalTiming(savedTiming)
        }
        refreshVoiceCloneStatus()
        refreshInstalledWhisperModels()
        refreshShareStatus()
    }

    public var hasFalKey: Bool {
        OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) != nil
    }

    public func maskedPreview(for account: String) -> String {
        OpenScreenSecretAccounts.maskedPreview(try? secretStore.getSecret(account: account))
    }

    public func falMaskedPlaceholder() -> String? {
        guard let resolved = OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) else {
            return nil
        }
        let preview = OpenScreenSecretAccounts.maskedPreview(resolved.key)
        return resolved.fromEnv ? "Env (\(preview))" : "Keychain (\(preview))"
    }

    public func saveFalKey() {
        let trimmed = falKeyInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        do {
            try secretStore.setSecret(account: OpenScreenSecretAccounts.llmProvider("fal"), value: trimmed)
            falKeyInput = ""
            services.settings.ttsAudioConfig.ttsProvider = "fal"
            services.saveSettings()
            services.notifyCredentialsChanged()
            statusBanner = "Saved fal.ai API key in macOS Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func removeFalKey() {
        try? secretStore.deleteSecret(account: OpenScreenSecretAccounts.llmProvider("fal"))
        try? secretStore.deleteSecret(account: OpenScreenSecretAccounts.legacyTtsFal)
        services.notifyCredentialsChanged()
        statusBanner = "Removed fal.ai API key from macOS Keychain."
    }

    public func persistFalMediaPreferences() {
        let normVoice = Self.normalizeFalVoiceModel(falVoiceModel)
        let normLip = Self.normalizeFalLipSyncModel(falLipSyncModel)
        let normRes = AvatarProfileRecord.normalizeVideoResolution(falVideoResolution)
        let normTiming = Self.normalizeFalTiming(falLipSyncTiming)
        UserDefaults.standard.set(normVoice, forKey: falVoiceDefaultsKey)
        UserDefaults.standard.set(normLip, forKey: falLipSyncDefaultsKey)
        UserDefaults.standard.set(normRes, forKey: falResolutionDefaultsKey)
        UserDefaults.standard.set(normTiming, forKey: falTimingDefaultsKey)
        services.settings.ttsAudioConfig.ttsProvider = "fal"
        services.saveSettings()
        AvatarProfileDiskStore.patchTtsConfigFalFields(
            configDir: services.configDir,
            voiceModel: normVoice,
            videoModel: normLip,
            resolution: normRes,
            lipsyncMode: normTiming
        )
    }

    public func refreshVoiceCloneStatus() {
        let avatarProfile = AvatarProfileDiskStore.load(configDir: services.configDir)
        let diskFal = AvatarProfileDiskStore.readTtsConfigFalFields(configDir: services.configDir)
        let hasTtsClone = !(diskFal.minimaxVoiceId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        hasCachedClonedVoice = avatarProfile.hasAnyCachedVoiceClone || hasTtsClone
    }

    public func resetClonedVoice() {
        do {
            _ = try AvatarProfileDiskStore.clearVoiceCloneCaches(configDir: services.configDir)
            refreshVoiceCloneStatus()
            statusBanner = "Cached cloned voice cleared — next generation will re-clone from your reference audio."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    /// Canonical DTW-safe Whisper model downloaded when enabling automatic transcription
    /// before any local Whisper model is installed (#1733).
    public static var defaultDownloadWhisperModel: WhisperModelOption {
        whisperModels.first(where: \.dtwCompatible)
            ?? whisperModels.first(where: { $0.id == "small" })
            ?? whisperModels[0]
    }

    // MARK: - Local Whisper Models

    private var whisperModelDirectories: [URL] {
        [
            services.configDir.appendingPathComponent("stt-models/whisper-ggml", isDirectory: true),
            services.configDir.appendingPathComponent("stt-models", isDirectory: true),
            services.configDir.appendingPathComponent("models", isDirectory: true),
        ]
    }

    public func refreshInstalledWhisperModels() {
        let fm = FileManager.default
        let dirs = whisperModelDirectories
        var found = Set<String>()
        for opt in Self.whisperModels {
            if dirs.contains(where: { fm.fileExists(atPath: $0.appendingPathComponent(opt.fileName).path) }) {
                found.insert(opt.fileName)
            }
        }
        installedWhisperFiles = found
    }

    public func selectWhisperModel(_ option: WhisperModelOption) {
        services.settings.ttsAudioConfig.whisperModel = option.label
        services.saveSettings()
        services.refreshSttProbe()
    }

    /// Finalizes an explicit Settings model download: activates the model and enables
    /// `autoTranscribeImport` so future recordings/imports auto-transcribe (#1733).
    public func completeWhisperModelDownload(_ option: WhisperModelOption) {
        refreshInstalledWhisperModels()
        selectWhisperModel(option)
        services.sttDownloadApprovedForSession = true
        if !services.settings.ttsAudioConfig.autoTranscribeImport {
            services.settings.ttsAudioConfig.autoTranscribeImport = true
            prefs.autoTranscribe = true
            services.saveSettings()
        }
        statusBanner = "Downloaded Whisper \(option.label)."
    }

    /// Bidirectional Settings toggle for `autoTranscribeImport` (#1733):
    /// enabling while no Whisper model is installed prompts for the ~266 MB download;
    /// accepting persists `true` and starts downloading immediately, while cancelling reverts
    /// the toggle to `false`.
    @discardableResult
    public func setAutoTranscribeImport(
        _ enabled: Bool,
        i18n: LocalizationManager = .shared,
        runAlert: ((NSAlert) -> NSApplication.ModalResponse)? = nil,
        startDownload: ((WhisperModelOption) -> Void)? = nil
    ) -> Bool {
        if !enabled {
            services.settings.ttsAudioConfig.autoTranscribeImport = false
            prefs.autoTranscribe = false
            services.saveSettings()
            return false
        }
        let missingModels = !services.hasLocalSttModelsInstalled
        if missingModels {
            guard services.confirmSttModelDownloadIfNeeded(i18n: i18n, runAlert: runAlert) else {
                services.settings.ttsAudioConfig.autoTranscribeImport = false
                prefs.autoTranscribe = false
                return false
            }
        }
        services.settings.ttsAudioConfig.autoTranscribeImport = true
        prefs.autoTranscribe = true
        services.saveSettings()
        if missingModels {
            let model = Self.defaultDownloadWhisperModel
            if let startDownload {
                startDownload(model)
            } else {
                downloadWhisperModel(model)
            }
        }
        return true
    }

    public func downloadWhisperModel(_ option: WhisperModelOption) {
        guard downloadingWhisperModelId == nil else { return }
        let urlString = sttManifest?.models.first(where: { $0.id.lowercased() == option.id || $0.file == option.fileName })?.url ?? option.fallbackURL
        guard let url = URL(string: urlString) else { return }
        downloadingWhisperModelId = option.id
        whisperDownloadProgress = 0.1
        statusBanner = "Downloading Whisper \(option.label) (\(option.sizeLabel))…"
        let destDir = services.configDir.appendingPathComponent("stt-models/whisper-ggml", isDirectory: true)
        let destURL = destDir.appendingPathComponent(option.fileName)
        Task {
            defer {
                downloadingWhisperModelId = nil
                whisperDownloadProgress = 0
            }
            do {
                try FileManager.default.createDirectory(at: destDir, withIntermediateDirectories: true)
                let (tmpURL, response) = try await URLSession.shared.download(from: url)
                if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
                    throw NSError(domain: "WhisperDownload", code: http.statusCode, userInfo: [NSLocalizedDescriptionKey: "HTTP \(http.statusCode)"])
                }
                try? FileManager.default.removeItem(at: destURL)
                try FileManager.default.moveItem(at: tmpURL, to: destURL)
                completeWhisperModelDownload(option)
            } catch {
                statusBanner = "Whisper download failed: \(error.localizedDescription)"
            }
        }
    }

    public func deleteWhisperModel(_ option: WhisperModelOption) {
        let fm = FileManager.default
        for dir in whisperModelDirectories {
            try? fm.removeItem(at: dir.appendingPathComponent(option.fileName))
        }
        refreshInstalledWhisperModels()
        services.refreshSttProbe()
        if !services.hasLocalSttModelsInstalled {
            services.sttDownloadApprovedForSession = false
            if services.settings.ttsAudioConfig.autoTranscribeImport {
                services.settings.ttsAudioConfig.autoTranscribeImport = false
                prefs.autoTranscribe = false
                services.saveSettings()
            }
        }
    }

    // MARK: - Legacy T-002 & Keychain Migration

    public func saveTTSKey() {
        let account: String
        switch prefs.preferredTTSProvider {
        case .gemini: account = OpenScreenSecretAccounts.llmProvider("gemini")
        case .openAI: account = OpenScreenSecretAccounts.ttsOpenAI
        case .elevenLabs: account = OpenScreenSecretAccounts.ttsElevenLabs
        case .azure: account = OpenScreenSecretAccounts.ttsAzure
        case .system, .kokoro, .piper:
            services.settings.ttsAudioConfig.ttsProvider = prefs.preferredTTSProvider.rawValue
            services.settings.ttsAudioConfig.ttsVoice = prefs.ttsVoiceId
            services.saveSettings()
            statusBanner = "\(prefs.preferredTTSProvider.rawValue) runs locally and does not require an API key."
            return
        }
        do {
            try secretStore.setSecret(account: account, value: ttsApiKeyInput.trimmingCharacters(in: .whitespacesAndNewlines))
            ttsApiKeyInput = ""
            services.settings.ttsAudioConfig.ttsProvider = prefs.preferredTTSProvider.rawValue
            services.settings.ttsAudioConfig.ttsVoice = prefs.ttsVoiceId
            services.saveSettings()
            statusBanner = "Saved \(prefs.preferredTTSProvider.rawValue) key in Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func saveHeyGenKey() {
        do {
            try secretStore.setSecret(
                account: OpenScreenSecretAccounts.heygenApiKey,
                value: heygenApiKeyInput.trimmingCharacters(in: .whitespacesAndNewlines)
            )
            heygenApiKeyInput = ""
            statusBanner = "Saved HeyGen API key in Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func runMigrationDryRun(handoffJSON: String? = nil) {
        let assistant = SafeStorageMigrationAssistant(secretStore: secretStore)
        do {
            migrationReport = try assistant.inspectOrMigrate(handoffJSON: handoffJSON, dryRun: true)
            statusBanner = "Inspected Electron safeStorage state."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func runMigrationCommit(handoffJSON: String? = nil) {
        let assistant = SafeStorageMigrationAssistant(secretStore: secretStore)
        do {
            migrationReport = try assistant.inspectOrMigrate(handoffJSON: handoffJSON, dryRun: false)
            statusBanner = "Migrated credentials into macOS Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    // MARK: - Zero-Server Sharing Account Status & Revocation (`dlg.settings.sharing`)

    public func refreshShareStatus() {
        let vault = services.readShareVaultSnapshot(from: secretStore)
        if let status = try? OpenScreenAppServices.shareStatus(
            configDir: services.configDir,
            vault: vault
        ) {
            shareStatus = status
        }
        services.refreshShareStatus(from: secretStore)
    }

    public func unlinkGoogleAccount(isFr: Bool = false) async {
        guard !isRevokingGoogleShare else { return }
        isRevokingGoogleShare = true
        defer { isRevokingGoogleShare = false }
        _ = await services.revokeGoogleShare(from: secretStore, isFr: isFr)
        refreshShareStatus()
        if let unlinkErr = services.lastShareUnlinkError {
            statusBanner = unlinkErr
        } else {
            statusBanner = isFr
                ? "Liaison Google supprimée localement d’OpenScreen ; révocation distante demandée."
                : "Google account unlinked locally from OpenScreen; remote revocation requested."
        }
    }

    @discardableResult
    public func importGoogleOAuthJSON(from url: URL, isFr: Bool = false) -> Bool {
        do {
            let clientId = try services.importGoogleOAuthJSON(from: url)
            refreshShareStatus()
            statusBanner = isFr
                ? "Identifiants OAuth Google importés (\(clientId.prefix(18))…)."
                : "Imported Google OAuth credentials (\(clientId.prefix(18))…)."
            return true
        } catch {
            statusBanner = error.localizedDescription
            return false
        }
    }
}

/// V3 6-tab Settings modal (`MCP` | `ACP Harness` | `Transcription` | `Voice, Lip-Sync & Translation` | `Sharing` | `Hotkeys`)
/// without vertical clipping on Port 47821 or MCP URL.
public struct SettingsView: View {
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @StateObject private var vm: SettingsViewModel
    @State private var selectedTab: SettingsTab
    @State private var mcpPortDraft: String = "47821"
    @State private var revealMcpToken: Bool = false
    @State private var showKeychainMigration: Bool = false
    @State private var showSyncModeHelpPopover: Bool = false
    @State private var importedHandoffJSON: String = ""
    @State private var customAcpCommandDraft: String = ""
    @State private var customAcpArgsDraft: String = ""
    @State private var showAcpRegistry: Bool = false
    @State private var acpRegistrySearch: String = ""
    @State private var copiedAcpTag: String?
    @State private var capturingHotkeyAction: ShortcutActionIdDTO?
    @State private var hotkeyKeyMonitor: Any?
    @State private var hotkeyErrorMessage: String?
    @State private var hotkeySwapNotice: String?
    @Environment(\.dismiss) private var dismiss
    public let controller: AppDocumentController?
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?

    @MainActor
    public init(
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        initialTab: SettingsTab = .acpHarness,
        controller: AppDocumentController? = nil,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.i18n = i18n
        self.services = services
        self._vm = StateObject(wrappedValue: SettingsViewModel(secretStore: secretStore, services: services))
        self._selectedTab = State(initialValue: initialTab)
        self.controller = controller
        self.hostSize = hostSize
        self.onClose = onClose
    }

    private func tabTitle(_ tab: SettingsTab) -> String {
        switch tab {
        case .mcp: return i18n.string("settings.tab.mcp")
        case .acpHarness: return i18n.string("settings.tab.acpHarness")
        case .transcription: return i18n.string("settings.tab.transcription")
        case .voiceLipSync: return i18n.string("settings.tab.voiceLipSync")
        case .sharing: return i18n.string("settings.tab.sharing")
        case .hotkeys: return i18n.string("settings.tab.hotkeys")
        }
    }

    private func tabIcon(_ tab: SettingsTab) -> (lucide: String, fallback: String) {
        switch tab {
        case .mcp: return ("plug", "network")
        case .acpHarness: return ("sparkles", "sparkles")
        case .transcription: return ("file-text", "captions.bubble")
        case .voiceLipSync: return ("audio-lines", "waveform")
        case .sharing: return ("share-2", "square.and.arrow.up")
        case .hotkeys: return ("keyboard", "keyboard")
        }
    }

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 760, idealHeight: 640, hostSize: hostSize)
        VStack(spacing: 0) {
            // Modal header
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        LucideIconView("settings", size: 18, strokeWidth: 2.0, fallback: "gearshape")
                            .foregroundStyle(p.brand)
                        Text(i18n.string("settings.modalTitle"))
                            .font(.system(size: 20, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                    }
                    Text(i18n.string("settings.modalSubtitle"))
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                Button { closeEditorModal(onClose, fallback: dismiss) } label: {
                    LucideIconView("close", size: 16, strokeWidth: 2.0, fallback: "xmark")
                        .foregroundStyle(p.muted)
                        .frame(width: 32, height: 32)
                        .background(p.surface2.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.string("settings.cancel"))
            }
            .padding(.horizontal, 24)
            .padding(.top, 18)
            .padding(.bottom, 12)

            // V3 6-Tab Bar (`MCP` | `ACP Harness` | `Transcription` | `Voice, Lip-Sync & Translation` | `Sharing` | `Hotkeys`)
            HStack(spacing: 4) {
                ForEach(SettingsTab.allCases) { tab in
                    let active = selectedTab == tab
                    let icon = tabIcon(tab)
                    Button {
                        selectedTab = tab
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView(icon.lucide, size: 12.5, strokeWidth: 2.0, fallback: icon.fallback)
                            Text(tabTitle(tab))
                                .font(.system(size: 11.5, weight: active ? .semibold : .medium))
                                .lineLimit(1)
                                .minimumScaleFactor(0.75)
                        }
                        .foregroundStyle(active ? p.fgEmphasis : p.muted)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .padding(.horizontal, 5)
                        .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 9))
                        .overlay(
                            RoundedRectangle(cornerRadius: 9)
                                .stroke(active ? p.brand.opacity(0.55) : Color.clear, lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                }
            }
            .padding(4)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
            .padding(.horizontal, 24)
            .padding(.bottom, 12)

            Divider().overlay(p.borderSoft)

            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    switch selectedTab {
                    case .mcp:
                        mcpServerSection(palette: p)
                    case .acpHarness:
                        acpHarnessTabContent(palette: p)
                    case .transcription:
                        transcriptionSection(palette: p)
                    case .voiceLipSync:
                        voiceLipSyncSection(palette: p)
                    case .sharing:
                        sharingSection(palette: p)
                    case .hotkeys:
                        hotkeysSection(palette: p)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.top, 16)
                .padding(.bottom, 28)
            }

            if let banner = vm.statusBanner {
                Divider().overlay(p.border)
                HStack {
                    Text(banner)
                        .font(.caption)
                        .foregroundStyle(p.muted)
                    Spacer()
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 8)
                .background(p.surface1)
            }
        }
        .frame(width: bounds.width, height: bounds.height ?? 640)
        .background(p.surface)
        .osDefaultCursor()
        .onAppear {
            mcpPortDraft = String(services.settings.mcpSettings.port)
            customAcpCommandDraft = services.acpConfig.customCommand ?? ""
            customAcpArgsDraft = AcpWizardHelper.formatCustomArgs(services.acpConfig.customArgs)
            vm.refreshVoiceCloneStatus()
            vm.refreshInstalledWhisperModels()
            vm.refreshShareStatus()
            services.refreshSttProbe()
            services.refreshAcpDetection()
        }
        .onChange(of: selectedTab) { newTab in
            if newTab != .hotkeys {
                stopCapturingGlobalHotkey()
            }
            if newTab == .sharing {
                vm.refreshShareStatus()
            }
        }
        .onDisappear {
            stopCapturingGlobalHotkey()
        }
    }

    // MARK: - Tab 2: ACP Harness (OpenCode + fal.ai, Host CLIs, Managed Install, Custom ACP & Permissions)

    private func copyAcpSnippet(_ text: String, tag: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        copiedAcpTag = tag
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            if copiedAcpTag == tag {
                copiedAcpTag = nil
            }
        }
    }

    private func acpHarnessTabContent(palette p: ResolvedThemePalette) -> some View {
        let _ = services.credentialsRevision
        let detection = services.acpDetection
        let harnesses = detection?.harnesses ?? []
        let hasFal = vm.hasFalKey || services.hasFalApiKey
        let isSandboxed = detection?.sandboxKind.blocksHostHarnesses == true
        let activeHarnessId = services.acpConfig.harnessId
        let activeLabel = services.acpChat.activeAgentName
            ?? activeHarnessId.flatMap { id in harnesses.first(where: { $0.id == id })?.label }
            ?? activeHarnessId
            ?? i18n.string("acp.wizard.notConnected")

        return VStack(alignment: .leading, spacing: 16) {
            // Connection status header card
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(services.acpIsConnected ? p.brand : (services.acpIsConnecting ? p.warn : p.muted))
                            .frame(width: 8, height: 8)
                        Text(activeLabel)
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                    }
                    Text(services.acpIsConnected
                         ? (services.acpConnectOutcome?.mcpUrl ?? i18n.string("acp.wizard.connected"))
                         : i18n.string("acp.wizard.subtitle"))
                        .font(.system(size: 11.5, design: services.acpIsConnected ? .monospaced : .default))
                        .foregroundStyle(p.muted)
                        .lineLimit(2)
                }
                Spacer()

                Button {
                    services.refreshAcpDetection()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.clockwise")
                        Text(i18n.string("acp.wizard.checkAgain"))
                    }
                    .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(.osBordered)
                .controlSize(.small)

                if services.acpIsConnected {
                    Button(i18n.string("acp.wizard.disconnect")) {
                        services.disconnectAcp()
                    }
                    .buttonStyle(.osBordered)
                    .foregroundStyle(p.danger)
                    .controlSize(.small)
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(services.acpIsConnected ? p.brand : p.border, lineWidth: 1))

            if isSandboxed {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 6) {
                        Image(systemName: "lock.shield.fill")
                            .foregroundStyle(p.warn)
                        Text(i18n.string("acp.wizard.sandboxTitle"))
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Spacer()
                        Button {
                            copyAcpSnippet(
                                AcpWizardHelper.mcpHttpConfigSnippet(
                                    url: services.mcpStatus.url,
                                    token: services.mcpStatus.token
                                ),
                                tag: "settings-sandbox-mcp"
                            )
                        } label: {
                            Text(copiedAcpTag == "settings-sandbox-mcp"
                                 ? i18n.string("acp.wizard.copied")
                                 : i18n.string("acp.wizard.copyMcpSnippet"))
                        }
                        .buttonStyle(.osBordered)
                        .controlSize(.small)
                    }
                    Text(i18n.string("acp.wizard.sandboxBody"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(12)
                .background(p.warnSoft, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.warn.opacity(0.45), lineWidth: 1))
            }

            if let err = services.acpConnectionError, !err.isEmpty {
                Text(err)
                    .font(.system(size: 12))
                    .foregroundStyle(p.danger)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.danger.opacity(0.4), lineWidth: 1))
            }

            // OpenCode 1st-class card (Use fal.ai key + Managed install + Connect)
            if let openCode = harnesses.first(where: { $0.id == "opencode" }) {
                settingsOpenCodeCard(openCode, hasFalKey: hasFal, palette: p)
            }

            // Built-in host CLI harnesses (2-column grid)
            let otherBuiltins = harnesses.filter { $0.id != "opencode" && $0.id != "custom" }
            if !otherBuiltins.isEmpty {
                let cols = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]
                LazyVGrid(columns: cols, spacing: 10) {
                    ForEach(otherBuiltins) { entry in
                        settingsHarnessCard(entry, palette: p)
                    }
                }
            }

            // Custom ACP command & args + Opt-in Registry
            settingsCustomAcpCard(palette: p)

            // Auto-allow OpenScreen MCP edits toggle
            HStack(alignment: .top, spacing: 14) {
                Toggle("", isOn: Binding(
                    get: { services.acpConfig.allowOpenscreenEdits },
                    set: { val in
                        services.acpConfig.allowOpenscreenEdits = val
                        services.saveAcpConfig()
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .tint(p.brand)
                .osInteractiveCursor()

                VStack(alignment: .leading, spacing: 3) {
                    Text(i18n.string("acp.settings.allowEdits"))
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(i18n.string("acp.settings.allowEditsDesc"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
        }
    }

    private func settingsAcpBadge(_ badge: AcpWizardBadgeKind, palette p: ResolvedThemePalette) -> some View {
        let label: String
        let fg: Color
        let bg: Color
        switch badge {
        case .ready:
            label = i18n.string("acp.wizard.badge.ready")
            fg = p.brand
            bg = p.accentSoft
        case .missingAdapter:
            label = i18n.string("acp.wizard.badge.missingAdapter")
            fg = p.warn
            bg = p.warnSoft
        case .notInstalled:
            label = i18n.string("acp.wizard.badge.notInstalled")
            fg = p.muted
            bg = p.surface2
        case .sandboxBlocked:
            label = i18n.string("acp.wizard.badge.sandbox")
            fg = p.warn
            bg = p.warnSoft
        }
        return Text(label)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(fg)
            .padding(.horizontal, 9)
            .padding(.vertical, 3)
            .background(bg, in: Capsule())
    }

    private func settingsOpenCodeCard(
        _ entry: AcpHarnessEntryDTO,
        hasFalKey: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let badge = AcpWizardHelper.badgeKind(for: entry)
        let isActive = services.acpIsConnected && services.acpConfig.harnessId == "opencode"
        let canConnect = AcpWizardHelper.canConnect(
            entry: entry,
            config: services.acpConfig,
            hasFalKey: hasFalKey
        )

        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(entry.label)
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(i18n.string("acp.wizard.zeroNode"))
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(p.brand)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(p.accentSoft, in: Capsule())
                    }
                    Text(entry.tagline)
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                settingsAcpBadge(badge, palette: p)
            }

            HStack(spacing: 12) {
                Toggle(
                    i18n.string("acp.wizard.useFalKey"),
                    isOn: Binding(
                        get: { services.acpConfig.useFalWithOpencode },
                        set: { val in
                            services.acpConfig.useFalWithOpencode = val
                            services.saveAcpConfig()
                        }
                    )
                )
                .toggleStyle(.switch)
                .tint(p.brand)
                .font(.system(size: 12.5, weight: .medium))
                .osInteractiveCursor()

                Spacer()

                if hasFalKey {
                    Text(vm.falMaskedPlaceholder() ?? i18n.string("acp.wizard.falKeyReady"))
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(p.brand)
                } else {
                    Button {
                        selectedTab = .voiceLipSync
                    } label: {
                        Text(i18n.string("acp.wizard.openFalSettings"))
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(p.brand)
                    }
                    .buttonStyle(.osPlain)
                }
            }
            .padding(10)
            .background(p.surface2.opacity(0.65), in: RoundedRectangle(cornerRadius: 9))

            if let managedPath = services.acpConfig.managedOpencodePath, !managedPath.isEmpty {
                HStack(spacing: 6) {
                    Text("\(i18n.string("acp.settings.managedBinary")):")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(p.muted)
                    Text(managedPath)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(p.fg2)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }

            HStack(spacing: 10) {
                if !badge.isReady {
                    Button {
                        services.installManagedOpenCode()
                    } label: {
                        HStack(spacing: 6) {
                            if services.acpManagedInstallInProgress {
                                ProgressView().controlSize(.mini)
                            }
                            Text(services.acpManagedInstallInProgress
                                 ? i18n.string("acp.wizard.installingOpencode")
                                 : i18n.string("acp.wizard.installOpencode"))
                        }
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                    .disabled(services.acpManagedInstallInProgress)
                } else {
                    Button {
                        Task {
                            await services.connectAcp(
                                harnessId: "opencode",
                                useFalWithOpencode: services.acpConfig.useFalWithOpencode,
                                controller: controller
                            )
                        }
                    } label: {
                        Text(isActive ? i18n.string("acp.wizard.connected") : i18n.string("acp.wizard.connect"))
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                    .disabled(!canConnect || services.acpIsConnecting)
                }
                Spacer()
            }

            if let installErr = services.acpManagedInstallError {
                Text(installErr)
                    .font(.caption)
                    .foregroundStyle(p.danger)
            }
        }
        .padding(15)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(isActive ? p.brand : p.accentBorder, lineWidth: isActive ? 1.5 : 1))
    }

    private func settingsHarnessCard(
        _ entry: AcpHarnessEntryDTO,
        palette p: ResolvedThemePalette
    ) -> some View {
        let badge = AcpWizardHelper.badgeKind(for: entry)
        let isActive = services.acpIsConnected && services.acpConfig.harnessId == entry.id

        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(entry.label)
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                settingsAcpBadge(badge, palette: p)
            }
            Text(entry.tagline)
                .font(.system(size: 11.2))
                .foregroundStyle(p.muted)
                .lineLimit(2)

            switch badge {
            case .ready:
                Button {
                    Task {
                        await services.connectAcp(harnessId: entry.id, controller: controller)
                    }
                } label: {
                    Text(isActive ? i18n.string("acp.wizard.connected") : i18n.string("acp.wizard.connect"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(isActive ? p.brand : p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(isActive ? p.accentSoft : p.brand, in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)
                .disabled(services.acpIsConnecting)

            case let .missingAdapter(_, missingDetail, installHint):
                Text(missingDetail)
                    .font(.system(size: 10.8))
                    .foregroundStyle(p.warn)
                    .fixedSize(horizontal: false, vertical: true)
                if !installHint.isEmpty {
                    Text(installHint)
                        .font(.system(size: 10.2, design: .monospaced))
                        .foregroundStyle(p.fg2)
                        .textSelection(.enabled)
                }

            case let .notInstalled(steps, _):
                if let first = steps.first {
                    Text(first)
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(p.muted)
                        .textSelection(.enabled)
                        .lineLimit(3)
                }

            case let .sandboxBlocked(reason, _):
                Text(reason)
                    .font(.system(size: 10.8))
                    .foregroundStyle(p.warn)
                    .lineLimit(3)
            }
        }
        .padding(13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(isActive ? p.brand : p.border, lineWidth: isActive ? 1.5 : 1))
    }

    private func settingsCustomAcpCard(palette p: ResolvedThemePalette) -> some View {
        let trimmedCmd = customAcpCommandDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let filteredAgents = services.acpRegistryCatalog.filter { agent in
            let q = acpRegistrySearch.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !q.isEmpty else { return true }
            return agent.name.lowercased().contains(q) || agent.id.lowercased().contains(q)
        }

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(i18n.string("acp.wizard.customTitle"))
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Button {
                    showAcpRegistry.toggle()
                    if showAcpRegistry && services.acpRegistryCatalog.isEmpty && !services.acpRegistryLoading {
                        services.fetchAcpRegistryCatalog()
                    }
                } label: {
                    Text(i18n.string("acp.wizard.browseRegistry"))
                }
                .buttonStyle(.osBordered)
                .controlSize(.small)
            }

            HStack(spacing: 8) {
                TextField(i18n.string("acp.wizard.customCommand"), text: $customAcpCommandDraft)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12, design: .monospaced))
                    .osTextCursor()
                TextField(i18n.string("acp.wizard.customArgs"), text: $customAcpArgsDraft)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12, design: .monospaced))
                    .osTextCursor()
            }

            HStack(spacing: 8) {
                Button(i18n.string("acp.wizard.saveCustom")) {
                    services.acpConfig.customCommand = trimmedCmd.isEmpty ? nil : trimmedCmd
                    services.acpConfig.customArgs = AcpWizardHelper.parseCustomArgs(customAcpArgsDraft)
                    services.saveAcpConfig()
                    services.refreshAcpDetectionSync()
                }
                .buttonStyle(.osBordered)
                .controlSize(.small)

                Button(i18n.string("acp.wizard.connect")) {
                    services.acpConfig.customCommand = trimmedCmd.isEmpty ? nil : trimmedCmd
                    services.acpConfig.customArgs = AcpWizardHelper.parseCustomArgs(customAcpArgsDraft)
                    services.saveAcpConfig()
                    Task {
                        await services.connectAcp(harnessId: "custom", controller: controller)
                    }
                }
                .buttonStyle(.osBorderedProminent)
                .tint(p.brand)
                .controlSize(.small)
                .disabled(trimmedCmd.isEmpty || services.acpIsConnecting)
                Spacer()
            }

            if showAcpRegistry {
                Divider().overlay(p.borderSoft)
                if services.acpRegistryLoading {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(i18n.string("acp.wizard.loadingRegistry"))
                            .font(.caption)
                            .foregroundStyle(p.muted)
                    }
                } else if let err = services.acpRegistryError {
                    Text(err)
                        .font(.caption)
                        .foregroundStyle(p.danger)
                } else {
                    TextField(i18n.string("acp.wizard.registrySearch"), text: $acpRegistrySearch)
                        .textFieldStyle(.roundedBorder)
                        .osTextCursor()
                    ForEach(filteredAgents.prefix(12)) { agent in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(agent.name)
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(p.fgEmphasis)
                                Text("\(agent.command) \(agent.args.joined(separator: " "))")
                                    .font(.system(size: 10.5, design: .monospaced))
                                    .foregroundStyle(p.muted)
                                    .lineLimit(1)
                            }
                            Spacer()
                            Button(i18n.string("acp.wizard.useAgent")) {
                                services.selectRegistryAgent(agent)
                                customAcpCommandDraft = agent.command
                                customAcpArgsDraft = AcpWizardHelper.formatCustomArgs(agent.args)
                            }
                            .buttonStyle(.osBordered)
                            .controlSize(.mini)
                        }
                    }
                }
            }
        }
        .padding(14)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
    }

    // MARK: - Tab 3: Transcription (Local Whisper runtime, model downloads & default language)

    private func transcriptionSection(palette p: ResolvedThemePalette) -> some View {
        let probe = services.sttProbe
        let runtimeReady = probe?.ready == true
        let activeModelLabel = services.settings.ttsAudioConfig.whisperModel.lowercased()
        let activeLang = services.settings.ttsAudioConfig.sttLanguage.lowercased()

        return VStack(alignment: .leading, spacing: 16) {
            // Runtime status header card
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(i18n.string("settings.whisperRuntime"))
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text((probe?.summary.isEmpty == false ? probe?.summary : nil) ?? "whisper.cpp · Metal")
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                Text(runtimeReady ? i18n.string("settings.ready") : i18n.string("settings.notSet"))
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(runtimeReady ? p.brand : p.warn)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background((runtimeReady ? p.accentSoft : p.surface2), in: Capsule())
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Auto-transcribe toggle
            HStack(spacing: 14) {
                Toggle("", isOn: Binding(
                    get: { services.settings.ttsAudioConfig.autoTranscribeImport },
                    set: { val in
                        _ = vm.setAutoTranscribeImport(val, i18n: i18n)
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .tint(p.brand)
                .osInteractiveCursor()
                VStack(alignment: .leading, spacing: 2) {
                    Text(i18n.string("settings.autoTranscribe"))
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(i18n.string("settings.autoTranscribeDesc"))
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                }
                Spacer()
            }

            Divider().overlay(p.borderSoft)

            // Whisper models list (Tiny / Base / Small / Medium)
            VStack(alignment: .leading, spacing: 8) {
                Text(i18n.string("settings.whisperModels"))
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)

                ForEach(SettingsViewModel.whisperModels) { opt in
                    let installed = vm.installedWhisperFiles.contains(opt.fileName)
                    let isSelected = activeModelLabel == opt.id || activeModelLabel == opt.label.lowercased()
                    let isDownloading = vm.downloadingWhisperModelId == opt.id
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(opt.label)
                                    .font(.system(size: 13.5, weight: .semibold))
                                    .foregroundStyle(p.fgEmphasis)
                                Text(opt.sizeLabel)
                                    .font(.system(size: 11.5, design: .monospaced))
                                    .foregroundStyle(p.muted)
                            }
                            Text(opt.fileName)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(p.muted)
                        }
                        Spacer()
                        if isDownloading {
                            ProgressView().controlSize(.small)
                            Text(i18n.string("settings.downloading"))
                                .font(.caption)
                                .foregroundStyle(p.muted)
                        } else if installed {
                            if isSelected {
                                Text(i18n.string("settings.active"))
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(p.brand)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(p.accentSoft, in: Capsule())
                            } else {
                                Button(i18n.string("settings.use")) {
                                    vm.selectWhisperModel(opt)
                                }
                                .buttonStyle(.osBordered)
                                .controlSize(.small)
                            }
                            Button {
                                vm.deleteWhisperModel(opt)
                            } label: {
                                Image(systemName: "trash")
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.danger)
                            }
                            .buttonStyle(.osPlain)
                            .help(osNative: i18n.string("presets.delete"))
                        } else {
                            Button(i18n.string("settings.download")) {
                                vm.downloadWhisperModel(opt)
                            }
                            .buttonStyle(.osBorderedProminent)
                            .tint(p.brand)
                            .controlSize(.small)
                            .disabled(vm.downloadingWhisperModelId != nil)
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .stroke(isSelected && installed ? p.brand : p.border, lineWidth: 1)
                    )
                }
            }

            Divider().overlay(p.borderSoft)

            // Default transcription language pills
            VStack(alignment: .leading, spacing: 8) {
                Text(i18n.string("settings.whisperLanguage"))
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                HStack(spacing: 6) {
                    ForEach(SettingsViewModel.transcriptionLanguages, id: \.code) { item in
                        let selected = activeLang == item.code
                        Button {
                            services.settings.ttsAudioConfig.sttLanguage = item.code
                            services.settings.audioConfig.sttLanguage = item.code
                            services.saveSettings()
                        } label: {
                            Text(item.label)
                                .font(.system(size: 12, weight: selected ? .semibold : .medium))
                                .foregroundStyle(selected ? p.fgEmphasis : p.fg2)
                                .frame(maxWidth: .infinity, minHeight: 30)
                                .background(selected ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).stroke(selected ? p.brand : p.border, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            }
        }
    }

    // MARK: - Tab 1: Live MCP Server (`os_app_mcp_*`)

    private func mcpServerSection(palette p: ResolvedThemePalette) -> some View {
        let status = services.mcpStatus
        let statusLabel = status.running
            ? i18n.string("settings.mcpRunning")
            : (status.error != nil ? i18n.string("settings.mcpNotRunning") : i18n.string("settings.mcpOff"))
        let statusColor = status.running ? p.brand : (status.error != nil ? p.danger : p.muted)
        let claudeCmd = "claude mcp add --transport http openscreen \(status.url) --header \"Authorization: Bearer \(status.token)\""
        let codexCmd = "codex mcp add openscreen --url \(status.url) --bearer-token-env-var OPENSCREEN_MCP_TOKEN"

        return VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(i18n.string("settings.mcpTitle"))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Text(statusLabel)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(statusColor)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3)
                    .background((status.running ? p.accentSoft : p.surface2), in: Capsule())
            }

            Text(i18n.string("settings.mcpDesc"))
                .font(.system(size: 12.5))
                .foregroundStyle(p.muted)

            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 16) {
                    Text(i18n.string("settings.mcpServer"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg)
                        .frame(width: 108, alignment: .leading)
                    Toggle("", isOn: Binding(
                        get: { services.settings.mcpSettings.enabled },
                        set: { enabled in
                            services.settings.mcpSettings.enabled = enabled
                            vm.prefs.mcpEnabled = enabled
                            _ = services.applyMcpSettings()
                        }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .tint(p.brand)
                    .osInteractiveCursor()
                    Text(i18n.string("settings.mcpEnable"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg)
                    Spacer()
                }

                HStack(spacing: 16) {
                    Text(i18n.string("settings.mcpEdits"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg)
                        .frame(width: 108, alignment: .leading)
                    Toggle("", isOn: Binding(
                        get: { services.settings.mcpSettings.allowEdits },
                        set: { allow in
                            services.settings.mcpSettings.allowEdits = allow
                            _ = services.applyMcpSettings()
                        }
                    ))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .tint(p.brand)
                    .osInteractiveCursor()
                    Text(i18n.string("settings.mcpAllowEdits"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg)
                    Spacer()
                }

                Divider().overlay(p.borderSoft)

                HStack(spacing: 10) {
                    Text(i18n.string("settings.port"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                    TextField("47821", text: $mcpPortDraft)
                        .textFieldStyle(.roundedBorder)
                        .osTextCursor()
                        .frame(width: 96)
                    if let parsed = UInt16(mcpPortDraft), parsed >= 1024, parsed != services.settings.mcpSettings.port {
                        Button(i18n.string("settings.apply")) {
                            services.settings.mcpSettings.port = parsed
                            vm.prefs.mcpPort = parsed
                            _ = services.applyMcpSettings()
                        }
                        .buttonStyle(.osBorderedProminent)
                        .tint(p.brand)
                        .controlSize(.small)
                    }
                    Spacer()
                    Text(status.url)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.brand)
                        .textSelection(.enabled)
                        .osTextCursor()
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            if status.running && !status.token.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 8) {
                        Text(i18n.string("settings.accessToken"))
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(p.muted)
                        Text(revealMcpToken ? status.token : "••••••••••••••••••••••••")
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(p.fg)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        Button(revealMcpToken ? i18n.string("settings.hide") : i18n.string("settings.reveal")) { revealMcpToken.toggle() }
                            .buttonStyle(.osBordered)
                            .controlSize(.mini)
                        Button(i18n.string("settings.copy")) {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(status.token, forType: .string)
                        }
                        .buttonStyle(.osBordered)
                        .controlSize(.mini)
                        Button(i18n.string("settings.regenerate")) {
                            _ = services.applyMcpSettings(regenerateToken: true)
                        }
                        .buttonStyle(.osBordered)
                        .controlSize(.mini)
                    }

                    copyableSnippet("Claude Code", command: claudeCmd, palette: p)
                    copyableSnippet("Codex", command: codexCmd, palette: p)
                }
                .padding(12)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
            }
        }
    }

    private func copyableSnippet(_ label: String, command: String, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(label)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(p.muted)
                Spacer()
                Button(i18n.string("settings.copy")) {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(command, forType: .string)
                }
                .buttonStyle(.osBordered)
                .controlSize(.mini)
            }
            Text(command)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(p.fg2)
                .textSelection(.enabled)
                .osTextCursor()
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
        }
    }

    // MARK: - Tab 4: Voice & Lip-Sync (My video reference 10s capture, fal.ai Key, Voice Model, Lip-Sync Model, Resolution & Sync Mode)

    private func voiceLipSyncSection(palette p: ResolvedThemePalette) -> some View {
        let _ = services.credentialsRevision
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let falConfigured = vm.hasFalKey
        let falPlaceholder = vm.falMaskedPlaceholder()
        let usesCloning = AvatarProfileRecord.voiceModelUsesCloning(vm.falVoiceModel)

        return VStack(alignment: .leading, spacing: 16) {
            // Inline 10s Video & Voice Reference capture card (matches Windows Voice & Lip-Sync top section)
            VStack(alignment: .leading, spacing: 8) {
                NarrationSettingsView(
                    settings: vm,
                    locale: i18n.currentLocale,
                    showKeyField: false,
                    onProfileChanged: {
                        vm.refreshVoiceCloneStatus()
                    }
                )
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // fal.ai API Key card
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    Text(i18n.pick(en: "fal.ai API Key", fr: "Clé API fal.ai", fa: "کلید API سایت fal.ai"))
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    if let falURL = URL(string: "https://fal.ai/dashboard/keys") {
                        Button(i18n.pick(en: "Get key ↗", fr: "Obtenir une clé ↗", fa: "دریافت کلید ↗")) {
                            NSWorkspace.shared.open(falURL)
                        }
                        .buttonStyle(.osPlain)
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(p.brand)
                    }
                    Spacer()
                    Text(falConfigured ? i18n.string("settings.connected") : i18n.string("settings.notSet"))
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(falConfigured ? p.brand : p.muted)
                        .padding(.horizontal, 9)
                        .padding(.vertical, 3)
                        .background((falConfigured ? p.accentSoft : p.surface2), in: Capsule())
                }

                HStack(spacing: 8) {
                    SecureField(
                        falPlaceholder ?? i18n.string("settings.enterApiKey"),
                        text: $vm.falKeyInput
                    )
                    .textFieldStyle(.roundedBorder)
                    .osTextCursor()

                    Button(i18n.string("settings.save")) {
                        vm.saveFalKey()
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                    .disabled(vm.falKeyInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    if falConfigured {
                        Button(i18n.string("settings.disconnect")) {
                            vm.removeFalKey()
                        }
                        .buttonStyle(.osBordered)
                        .foregroundStyle(p.danger)
                    }
                }

                if falConfigured {
                    Text(i18n.string("settings.falSharedVoiceNote"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Voice Model, Reset Cloned Voice, Lip-Sync Model, Resolution (480p / 720p / 1080p) & Sync Mode
            VStack(alignment: .leading, spacing: 13) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(i18n.string("settings.voiceModel"))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Spacer()
                        Button {
                            vm.resetClonedVoice()
                        } label: {
                            HStack(spacing: 5) {
                                LucideIconView("rotate-ccw", size: 11.5, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                Text(i18n.pick(en: "Reset Cloned Voice", fr: "Réinitialiser la voix clonée", fa: "بازنشانی صدای شبیه‌سازی‌شده"))
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(vm.hasCachedClonedVoice ? p.fgEmphasis : p.muted)
                            .padding(.horizontal, 9)
                            .frame(height: 26)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)
                        .disabled(!vm.hasCachedClonedVoice)
                        .help(osNative: isFr
                            ? "Efface l'identifiant de voix clonée en cache pour re-cloner depuis votre référence."
                            : "Clears cached cloned voice IDs so the next synthesis re-clones from your voice reference.")
                    }

                    Picker("", selection: $vm.falVoiceModel) {
                        ForEach(SettingsViewModel.falVoiceModels) { opt in
                            Text("\(opt.label) — \(opt.hint)").tag(opt.id)
                        }
                    }
                    .labelsHidden()
                    .osInteractiveCursor()
                    .onChange(of: vm.falVoiceModel) { _ in vm.persistFalMediaPreferences() }

                    Text(usesCloning
                        ? (vm.hasCachedClonedVoice
                            ? i18n.pick(en: "Cached voice clone ready · subsequent syntheses reuse this clone.", fr: "Voix clonée en cache prête · les générations suivantes réutilisent ce clone.", fa: "نسخهٔ ذخیره‌شدهٔ صدای شبیه‌سازی‌شده آماده است · تولیدهای بعدی از همین صدا استفاده می‌کنند.")
                            : i18n.pick(en: "Automatically clones your voice from your local reference on first synthesis.", fr: "Clone automatiquement votre voix depuis votre référence locale lors de la première génération.", fa: "در اولین تولید، صدای شما را به‌طور خودکار از نمونهٔ محلی شبیه‌سازی می‌کند."))
                        : i18n.pick(en: "This model uses a preset voice (no voice cloning).", fr: "Ce modèle utilise une voix prédéfinie (sans clonage vocal).", fa: "این مدل از یک صدای از‌پیش‌تعیین‌شده استفاده می‌کند (بدون شبیه‌سازی صدا)."))
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                }

                Divider().overlay(p.borderSoft)

                VStack(alignment: .leading, spacing: 5) {
                    Text(i18n.string("settings.lipSyncModel"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    Picker("", selection: $vm.falLipSyncModel) {
                        ForEach(SettingsViewModel.falLipSyncModels) { opt in
                            Text("\(opt.label) — \(opt.hint)").tag(opt.id)
                        }
                    }
                    .labelsHidden()
                    .osInteractiveCursor()
                    .onChange(of: vm.falLipSyncModel) { _ in vm.persistFalMediaPreferences() }
                }

                // fal.ai Video Resolution (`480p` | `720p` | `1080p`)
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.pick(en: "fal.ai Video Resolution", fr: "Résolution vidéo fal.ai", fa: "وضوح ویدیوی fal.ai"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach(SettingsViewModel.falVideoResolutions, id: \.self) { res in
                            let active = vm.falVideoResolution == res
                            Button {
                                vm.falVideoResolution = res
                                vm.persistFalMediaPreferences()
                            } label: {
                                Text(res)
                                    .font(.system(size: 12, weight: active ? .semibold : .medium, design: .monospaced))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }

                // Lip-Sync Timing Mode (`bounce` | `loop` | `cut_off`)
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        Text(i18n.string("settings.lipSyncTiming"))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(p.fg2)
                        Button {
                            showSyncModeHelpPopover.toggle()
                        } label: {
                            LucideIconView("help-circle", size: 13.5, strokeWidth: 2.0, fallback: "questionmark.circle")
                                .foregroundStyle(showSyncModeHelpPopover ? p.brand : p.muted)
                                .frame(width: 20, height: 20)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: isFr
                            ? "Explique comment la vidéo de référence s'adapte à la durée audio"
                            : "Explains how the reference video adapts to the synthesized audio duration")
                        .popover(isPresented: $showSyncModeHelpPopover, arrowEdge: .trailing) {
                            VStack(alignment: .leading, spacing: 8) {
                                Text(i18n.string("settings.lipSyncTiming"))
                                    .font(.system(size: 12.5, weight: .semibold))
                                    .foregroundStyle(p.fgEmphasis)
                                VStack(alignment: .leading, spacing: 6) {
                                    Text(isFr
                                        ? "• Rebond (Bounce) : inverse la lecture en aller-retour lorsque l'audio dépasse la vidéo de référence (évite les sauts brusques)."
                                        : "• Bounce: plays the reference video forward then backward when audio is longer than the video (smooth turnaround).")
                                    Text(isFr
                                        ? "• Boucle (Loop) : répète la vidéo de référence depuis le début si l'audio est plus long."
                                        : "• Loop: repeats the reference video from the start when audio is longer.")
                                    Text(isFr
                                        ? "• Couper (Cut off) : arrête la vidéo dès que la référence ou l'audio se termine."
                                        : "• Cut off: trims the output to the shorter of the reference video or audio.")
                                }
                                .font(.system(size: 11.5))
                                .foregroundStyle(p.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(12)
                            .frame(width: 290, alignment: .leading)
                            .openScreenNativePopoverBackground(solidFill: p.surface1)
                        }
                    }
                    HStack(spacing: 6) {
                        ForEach([
                            ("bounce", i18n.string("settings.timingBounce")),
                            ("loop", i18n.string("settings.timingLoop")),
                            ("cut_off", i18n.string("settings.timingCutOff")),
                        ], id: \.0) { tag, label in
                            let active = vm.falLipSyncTiming == tag
                            Button {
                                vm.falLipSyncTiming = tag
                                vm.persistFalMediaPreferences()
                            } label: {
                                Text(label)
                                    .font(.system(size: 12, weight: active ? .semibold : .medium))
                                    .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                                    .frame(maxWidth: .infinity, minHeight: 30)
                                    .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Collapsible Electron v2.x Keychain Credential Migration
            DisclosureGroup(isExpanded: $showKeychainMigration) {
                keychainMigrationSection(palette: p)
                    .padding(.top, 10)
            } label: {
                HStack(spacing: 8) {
                    LucideIconView("key-round", size: 15, strokeWidth: 2.0, fallback: "key")
                        .foregroundStyle(p.brand)
                    Text(i18n.pick(en: "Migrate Electron v2.x Credentials to Keychain", fr: "Migrer les clés Electron v2.x vers le Trousseau", fa: "انتقال کلیدهای نسخهٔ ۲.x Electron به Keychain"))
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fg)
                }
            }
        }
    }

    // MARK: - Electron safeStorage Keychain Migration

    private func keychainMigrationSection(palette p: ResolvedThemePalette) -> some View {
        GroupBox("Migrate Electron v2.x safeStorage Credentials") {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Button(i18n.pick(en: "Scan / Dry-Run", fr: "Scanner (simulation)", fa: "بررسی آزمایشی")) {
                        vm.runMigrationDryRun(handoffJSON: importedHandoffJSON.isEmpty ? nil : importedHandoffJSON)
                    }
                    .buttonStyle(.osBordered)
                    Button(i18n.pick(en: "Import Handoff JSON…", fr: "Importer le JSON…", fa: "وارد کردن فایل JSON…")) {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.json]
                        if panel.runModal() == .OK, let url = panel.url,
                           let text = try? String(contentsOf: url, encoding: .utf8) {
                            importedHandoffJSON = text
                            vm.runMigrationDryRun(handoffJSON: text)
                        }
                    }
                    .buttonStyle(.osBordered)
                    Spacer()
                    Button(i18n.pick(en: "Commit to Keychain", fr: "Enregistrer dans le Trousseau", fa: "ذخیره در Keychain")) {
                        vm.runMigrationCommit(handoffJSON: importedHandoffJSON.isEmpty ? nil : importedHandoffJSON)
                    }
                    .buttonStyle(.osBorderedProminent)
                    .tint(p.brand)
                }
                if let rep = vm.migrationReport {
                    Text("Status: \(rep.status.rawValue) · Migrated: \(rep.migratedProviders.joined(separator: ", "))")
                        .font(.caption)
                        .foregroundStyle(p.muted)
                }
            }
            .padding(8)
        }
    }

    // MARK: - Tab 5: Sharing (`dlg.settings.sharing`)

    private func sharingSection(palette p: ResolvedThemePalette) -> some View {
        let _ = services.credentialsRevision
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let status = vm.shareStatus
        let showYouTube = status.youtubeEnabled || status.youtubeConnected
        var linkedServices: [String] = []
        if status.driveConnected {
            linkedServices.append("Google Drive")
        }
        if showYouTube && status.youtubeConnected {
            linkedServices.append(isFr ? "YouTube (Non répertorié)" : "YouTube (Unlisted)")
        }

        return VStack(alignment: .leading, spacing: 16) {
            // Section header
            HStack(alignment: .firstTextBaseline) {
                HStack(spacing: 8) {
                    LucideIconView("share-2", size: 15, strokeWidth: 2.0, fallback: "square.and.arrow.up")
                        .foregroundStyle(p.brand)
                    Text(
                        showYouTube
                            ? (isFr ? "Compte Google (Drive & YouTube)" : "Google Account (Drive & YouTube)")
                            : (isFr ? "Compte Google (Google Drive)" : "Google Account (Google Drive)")
                    )
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                }
                Spacer()
                Text(
                    status.googleConnected
                        ? (isFr ? "Lié ✓" : "Linked ✓")
                        : (isFr ? "Non lié" : "Not linked")
                )
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(status.googleConnected ? p.brand : p.muted)
            }

            // Account link status & macOS Keychain privacy card
            VStack(alignment: .leading, spacing: 8) {
                if status.googleConnected {
                    let headline: String = {
                        if linkedServices.isEmpty {
                            return isFr
                                ? "OpenScreen est lié à votre compte Google"
                                : "OpenScreen is linked to your Google account"
                        }
                        let joined = linkedServices.joined(separator: " · ")
                        return isFr ? "Lié pour : \(joined)" : "Linked for: \(joined)"
                    }()
                    HStack(spacing: 6) {
                        Image(systemName: "checkmark.circle.fill")
                            .font(.system(size: 13))
                            .foregroundStyle(p.brand)
                        Text(headline)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.brand)
                    }
                    Text(
                        isFr
                            ? "Les jetons OAuth restent strictement dans le Trousseau macOS (aucun serveur OpenScreen). Dissocier retire uniquement l’accès d’OpenScreen sans vous déconnecter de Google dans votre navigateur."
                            : "OAuth tokens stay strictly in macOS Keychain (zero OpenScreen servers). Unlinking removes OpenScreen’s access only — it never signs you out of Google in your browser."
                    )
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(isFr ? "Aucun compte Google lié" : "No Google account linked")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(
                        showYouTube
                            ? (isFr
                                ? "La connexion s’effectue automatiquement la première fois que vous partagez une vidéo vers Google Drive ou YouTube depuis Exporter et partager. Les jetons OAuth restent strictement dans le Trousseau macOS (aucun serveur OpenScreen)."
                                : "Sign-in happens automatically the first time you share a video to Google Drive or YouTube from Export & Share. OAuth tokens stay strictly in macOS Keychain (zero OpenScreen servers).")
                            : (isFr
                                ? "La connexion s’effectue automatiquement la première fois que vous partagez une vidéo vers Google Drive depuis Exporter et partager. Les jetons OAuth restent strictement dans le Trousseau macOS (aucun serveur OpenScreen)."
                                : "Sign-in happens automatically the first time you share a video to Google Drive from Export & Share. OAuth tokens stay strictly in macOS Keychain (zero OpenScreen servers).")
                    )
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                status.googleConnected ? p.brand.opacity(0.09) : p.surface1,
                in: RoundedRectangle(cornerRadius: 12)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .stroke(status.googleConnected ? p.brand.opacity(0.45) : p.border, lineWidth: 1)
            )

            // Primary Sharing actions (`Unlink Google from OpenScreen` + `Google permissions ↗`)
            HStack(spacing: 10) {
                if status.googleConnected {
                    Button {
                        Task { @MainActor in
                            await vm.unlinkGoogleAccount(isFr: isFr)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("close", size: 12.5, strokeWidth: 2.0, fallback: "xmark.circle")
                            Text(
                                vm.isRevokingGoogleShare
                                    ? (isFr ? "Dissociation…" : "Unlinking…")
                                    : (isFr ? "Dissocier Google d’OpenScreen" : "Unlink Google from OpenScreen")
                            )
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                        }
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.danger)
                        .padding(.horizontal, 14)
                        .frame(height: 34)
                        .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .stroke(p.danger.opacity(0.5), lineWidth: 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                    .disabled(vm.isRevokingGoogleShare)
                }

                Button {
                    if let url = URL(string: "https://myaccount.google.com/permissions") {
                        NSWorkspace.shared.open(url)
                    }
                } label: {
                    Text(isFr ? "Accès Google ↗" : "Google permissions ↗")
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fg)
                        .padding(.horizontal, 14)
                        .frame(height: 34)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .stroke(p.border, lineWidth: 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
            }

            // Dev-build OAuth JSON import when no embedded CI OAuth client ID is present
            if !status.oauthClientConfigured {
                VStack(alignment: .leading, spacing: 10) {
                    Text(
                        isFr
                            ? "Configuration OAuth Google (build de développement)"
                            : "Google OAuth Configuration (Development Build)"
                    )
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)

                    Text(
                        isFr
                            ? (status.missingOAuthMessageFr.isEmpty
                                ? "Ce build local n’embarque pas d’identifiant client OAuth Google. Importez un fichier client_secret_*.json (Application de bureau) depuis Google Cloud Console."
                                : status.missingOAuthMessageFr)
                            : (status.missingOAuthMessageEn.isEmpty
                                ? "This local build does not embed a Google OAuth client ID. Import a Desktop App client_secret_*.json file from Google Cloud Console."
                                : status.missingOAuthMessageEn)
                    )
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.muted)
                    .fixedSize(horizontal: false, vertical: true)

                    Button {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.json]
                        panel.allowsMultipleSelection = false
                        panel.canChooseDirectories = false
                        NSApp.activate(ignoringOtherApps: true)
                        if panel.runModal() == .OK, let url = panel.url {
                            _ = vm.importGoogleOAuthJSON(from: url, isFr: isFr)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("folder-open", size: 13, strokeWidth: 2.0, fallback: "folder")
                            Text(isFr ? "Importer JSON OAuth Google…" : "Import Google OAuth JSON…")
                        }
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(p.fgEmphasis)
                        .padding(.horizontal, 14)
                        .frame(height: 34)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .stroke(p.border, lineWidth: 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
            }
        }
        .accessibilityIdentifier("dlg.settings.sharing")
    }

    // MARK: - Tab 6: Global Recording Hotkeys (`dlg.settings.hotkeys`, PR #1809)

    private func hotkeysSection(palette p: ResolvedThemePalette) -> some View {
        let isFr = i18n.currentLocale.hasPrefix("fr")
        return VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    HStack(spacing: 8) {
                        LucideIconView("keyboard", size: 16, strokeWidth: 2.0, fallback: "keyboard")
                            .foregroundStyle(p.brand)
                        Text(i18n.string("shortcuts.recordingGlobal"))
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                    }
                    Spacer()
                    Button {
                        resetGlobalHotkeysToDefaults()
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                            Text(i18n.string("shortcuts.resetDefaults"))
                        }
                        .font(.system(size: 12, weight: .medium))
                    }
                    .buttonStyle(.osBordered)
                    .controlSize(.small)
                }
                Text(
                    isFr
                        ? "Ces raccourcis fonctionnent dans n’importe quelle application. Ils doivent inclure au moins un modificateur (Cmd, Option ou Shift) ou une touche de fonction (F1–F24)."
                        : "These shortcuts work from any app. Global hotkeys require at least one modifier (Cmd, Option, or Shift) or a function key (F1–F24)."
                )
                .font(.system(size: 12))
                .foregroundStyle(p.muted)
                .fixedSize(horizontal: false, vertical: true)
            }

            if let errorMsg = hotkeyErrorMessage {
                HStack(spacing: 8) {
                    LucideIconView("alert-circle", size: 14, strokeWidth: 2.0, fallback: "exclamationmark.circle")
                        .foregroundStyle(p.danger)
                    Text(errorMsg)
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button {
                        hotkeyErrorMessage = nil
                    } label: {
                        LucideIconView("close", size: 12, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                }
                .padding(10)
                .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.danger.opacity(0.45), lineWidth: 1))
            } else if let swapMsg = hotkeySwapNotice {
                HStack(spacing: 8) {
                    LucideIconView("check-circle-2", size: 14, strokeWidth: 2.0, fallback: "checkmark.circle")
                        .foregroundStyle(p.brand)
                    Text(swapMsg)
                        .font(.system(size: 12))
                        .foregroundStyle(p.fgEmphasis)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button {
                        hotkeySwapNotice = nil
                    } label: {
                        LucideIconView("close", size: 12, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                }
                .padding(10)
                .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.brand.opacity(0.4), lineWidth: 1))
            }

            VStack(spacing: 8) {
                ForEach(ShortcutActionIdDTO.globalActions) { action in
                    let current = ShortcutsModalView.binding(in: services.shortcuts, for: action)
                        ?? ShortcutsModalView.defaultBinding(for: action)
                    let defaultVal = ShortcutsModalView.defaultBinding(for: action)
                    let isCustomized = current != defaultVal
                    let isCapturing = capturingHotkeyAction == action

                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(ShortcutsModalView.localizedActionLabel(action, isFr: isFr))
                                .font(.system(size: 13, weight: .medium))
                                .foregroundStyle(p.fg)
                            Text(globalHotkeyDescription(action, isFr: isFr))
                                .font(.system(size: 11))
                                .foregroundStyle(p.muted)
                        }
                        Spacer()

                        Button {
                            if isCapturing {
                                stopCapturingGlobalHotkey()
                            } else {
                                startCapturingGlobalHotkey(action)
                            }
                        } label: {
                            Text(isCapturing ? i18n.string("shortcuts.pressKey") : current.macOSKeycap)
                                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                .foregroundStyle(isCapturing ? p.brand : p.fg2)
                                .padding(.horizontal, 11)
                                .padding(.vertical, 6)
                                .background(isCapturing ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 7)
                                        .stroke(isCapturing ? p.brand : p.border, lineWidth: 1)
                                )
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            stopCapturingGlobalHotkey()
                            applyValidatedGlobalRebind(action: action, binding: defaultVal)
                        } label: {
                            LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.counterclockwise")
                                .foregroundStyle(isCustomized ? p.fg2 : p.muted.opacity(0.3))
                                .frame(width: 26, height: 26)
                                .background(isCustomized ? p.surface2 : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                        }
                        .buttonStyle(.osPlain)
                        .disabled(!isCustomized)
                        .help(osNative: isFr ? "Réinitialiser (\(defaultVal.macOSKeycap))" : "Reset to default (\(defaultVal.macOSKeycap))")
                    }
                    .padding(12)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(isCapturing ? p.brand : p.border, lineWidth: 1))
                }
            }
        }
        .accessibilityIdentifier("dlg.settings.hotkeys")
    }

    private func globalHotkeyDescription(_ action: ShortcutActionIdDTO, isFr: Bool) -> String {
        switch action {
        case .startRecording:
            return isFr ? "Lance la capture immédiatement (ou ouvre le sélecteur de source)." : "Starts capture immediately (or opens source picker)."
        case .pauseResumeRecording:
            return isFr ? "Met en pause ou reprend l’enregistrement en cours." : "Pauses or resumes an active recording."
        case .stopRecording:
            return isFr ? "Termine l’enregistrement et ouvre le Studio." : "Stops the active recording and opens Studio."
        case .addMarker:
            return isFr ? "Place un repère sur la timeline pendant la capture." : "Drops a timeline bookmark while recording."
        case .toggleRecording:
            return isFr ? "Affiche ou masque la barre d’enregistrement flottante." : "Shows or hides the floating recording bar."
        default:
            return ""
        }
    }

    private func startCapturingGlobalHotkey(_ action: ShortcutActionIdDTO) {
        stopCapturingGlobalHotkey()
        hotkeyErrorMessage = nil
        hotkeySwapNotice = nil
        capturingHotkeyAction = action
        services.isCapturingShortcut = true
        hotkeyKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            MainActor.assumeIsolated {
                if event.keyCode == 53 {
                    stopCapturingGlobalHotkey()
                    return
                }
                let vk = ShortcutsModalView.mapKeyEventToVirtualKey(
                    keyCode: event.keyCode,
                    character: event.charactersIgnoringModifiers
                )
                guard vk != 0 else { return }
                let mods = event.modifierFlags
                let binding = ShortcutBindingDTO(
                    vk: vk,
                    ctrl: mods.contains(.command) || mods.contains(.control),
                    shift: mods.contains(.shift),
                    alt: mods.contains(.option)
                )
                stopCapturingGlobalHotkey()
                applyValidatedGlobalRebind(action: action, binding: binding)
            }
            return nil
        }
    }

    private func stopCapturingGlobalHotkey() {
        capturingHotkeyAction = nil
        services.isCapturingShortcut = false
        if let hotkeyKeyMonitor {
            NSEvent.removeMonitor(hotkeyKeyMonitor)
            self.hotkeyKeyMonitor = nil
        }
    }

    private func applyValidatedGlobalRebind(action: ShortcutActionIdDTO, binding: ShortcutBindingDTO) {
        let isFr = i18n.currentLocale.hasPrefix("fr")
        guard let result = services.validateAndRebindShortcut(action: action, binding: binding) else {
            hotkeySwapNotice = nil
            hotkeyErrorMessage = services.lastStatusMessage
            return
        }
        if result.ok {
            hotkeyErrorMessage = nil
            if let swapped = result.swapped {
                let swappedLabel = ShortcutsModalView.localizedActionLabel(swapped, isFr: isFr)
                hotkeySwapNotice = isFr
                    ? "Raccourci mis à jour et échangé avec « \(swappedLabel) »."
                    : "Shortcut updated and swapped with \"\(swappedLabel)\"."
            } else {
                hotkeySwapNotice = nil
            }
        } else {
            hotkeySwapNotice = nil
            switch result.error {
            case .modifierRequiredForGlobal:
                hotkeyErrorMessage = isFr
                    ? "Les raccourcis globaux nécessitent au moins un modificateur (Cmd, Option ou Shift) ou une touche de fonction (F1–F24)."
                    : "Global hotkeys require at least one modifier (Cmd, Option, or Shift) or a function key (F1–F24)."
            case let .unsafeGlobalSwap(conflicting):
                let name = ShortcutsModalView.localizedActionLabel(conflicting, isFr: isFr)
                hotkeyErrorMessage = isFr
                    ? "Impossible d’échanger avec « \(name) » : le raccourci résultant serait sans modificateur."
                    : "Cannot swap with \"\(name)\" because the resulting global hotkey would lack a modifier."
            case let .fixedConflict(label):
                let macLabel = label.replacingOccurrences(of: "Ctrl + ", with: "Cmd + ")
                hotkeyErrorMessage = isFr
                    ? "Impossible d’utiliser « \(binding.macOSKeycap) » : réservé pour \(macLabel)."
                    : "Cannot bind \"\(binding.macOSKeycap)\" — reserved by \(macLabel)."
            case nil:
                hotkeyErrorMessage = services.lastStatusMessage
            }
        }
    }

    private func resetGlobalHotkeysToDefaults() {
        stopCapturingGlobalHotkey()
        hotkeyErrorMessage = nil
        hotkeySwapNotice = nil
        for action in ShortcutActionIdDTO.globalActions {
            let def = ShortcutsModalView.defaultBinding(for: action)
            _ = services.validateAndRebindShortcut(action: action, binding: def)
        }
    }
}
