import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum SettingsTab: String, CaseIterable, Identifiable, Equatable, Sendable {
    case mcp
    case chatAI
    case transcription
    case voiceLipSync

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
    public var autoTranscribe: Bool = true
    public var voiceEnhanceEnabled: Bool = true
    public var muteRecording: Bool = false
    public var mcpEnabled: Bool = false
    public var mcpPort: UInt16 = 47821

    public init() {}
}

public struct LLMProviderCardSpec: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let defaultModel: String
    public let requiresBaseUrl: Bool
    public let supportsReasoning: Bool
}

public struct WhisperModelOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let fileName: String
    public let sizeLabel: String
    public let fallbackURL: String
}

public struct FalMediaModelOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let hint: String
}

@MainActor
public final class SettingsViewModel: ObservableObject {
    public static let featuredFalProvider = LLMProviderCardSpec(
        id: "fal",
        label: "fal.ai (All-in-One)",
        defaultModel: "google/gemini-4-hydrogen",
        requiresBaseUrl: false,
        supportsReasoning: false
    )

    public static let canonicalEightProviders: [LLMProviderCardSpec] = [
        LLMProviderCardSpec(id: "anthropic", label: "Claude API", defaultModel: "claude-haiku-4-5", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "openai", label: "OpenAI API", defaultModel: "gpt-4o", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "google", label: "Gemini API", defaultModel: "gemini-3-flash-preview", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "mistral", label: "Mistral API", defaultModel: "mistral-large-latest", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "openrouter", label: "OpenRouter API", defaultModel: "anthropic/claude-3.5-sonnet", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "minimax", label: "MiniMax API", defaultModel: "MiniMax-M3", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "minimax-token-plan", label: "MiniMax Token Plan", defaultModel: "MiniMax-M3", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "openai-compatible", label: "OpenAI Compatible", defaultModel: "llama3.2", requiresBaseUrl: true, supportsReasoning: false),
    ]

    public static var allProviderSpecs: [LLMProviderCardSpec] {
        [featuredFalProvider] + canonicalEightProviders
    }

    public static let whisperModels: [WhisperModelOption] = [
        WhisperModelOption(id: "tiny", label: "Tiny", fileName: "ggml-tiny.bin", sizeLabel: "75 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin"),
        WhisperModelOption(id: "base", label: "Base", fileName: "ggml-base.bin", sizeLabel: "142 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin"),
        WhisperModelOption(id: "small", label: "Small", fileName: "ggml-small.bin", sizeLabel: "264 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin"),
        WhisperModelOption(id: "medium", label: "Medium", fileName: "ggml-medium.bin", sizeLabel: "769 MB", fallbackURL: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin"),
    ]

    public static let falVoiceModels: [FalMediaModelOption] = [
        FalMediaModelOption(id: "resemble-ai/chatterboxhd/text-to-speech", label: "Chatterbox HD", hint: "High-fidelity English voice cloning"),
        FalMediaModelOption(id: "fal-ai/chatterbox/text-to-speech/turbo", label: "Chatterbox Turbo", hint: "Fast voice cloning"),
        FalMediaModelOption(id: "fal-ai/chatterbox/text-to-speech/multilingual", label: "Chatterbox Multilingual", hint: "23 languages including French"),
        FalMediaModelOption(id: "fal-ai/minimax/speech-02-hd", label: "MiniMax Speech-02 HD", hint: "Expressive studio speech"),
        FalMediaModelOption(id: "fal-ai/qwen-3-tts/text-to-speech/1.7b", label: "Qwen 3 TTS", hint: "Multilingual voice clone"),
    ]

    public static let falLipSyncModels: [FalMediaModelOption] = [
        FalMediaModelOption(id: "fal-ai/pixverse/lipsync", label: "PixVerse LipSync", hint: "Balanced quality and speed"),
        FalMediaModelOption(id: "fal-ai/sync-lipsync/v2/pro", label: "Sync LipSync v2 Pro", hint: "Studio-grade lip alignment"),
        FalMediaModelOption(id: "fal-ai/sync-lipsync/react-1", label: "Sync LipSync React-1", hint: "Expressive facial dynamics"),
        FalMediaModelOption(id: "fal-ai/kling-video/lipsync/audio-to-video", label: "Kling LipSync", hint: "Natural head motion"),
    ]

    public static let transcriptionLanguages: [(code: String, label: String)] = [
        ("auto", "AUTO"),
        ("en", "EN"),
        ("fr", "FR"),
        ("es", "ES"),
        ("de", "DE"),
        ("it", "IT"),
        ("pt", "PT"),
    ]

    /// Pure subtitle resolver preventing stale cross-provider models (e.g. `deepseek-v4-pro` on `OpenAI API`)
    /// from appearing on provider cards.
    public static func displayModel(
        for spec: LLMProviderCardSpec,
        activeProvider: String,
        activeModel: String,
        isConfigured: Bool
    ) -> String {
        let trimmed = activeModel.trimmingCharacters(in: .whitespacesAndNewlines)
        guard activeProvider == spec.id, isConfigured, !trimmed.isEmpty else {
            return spec.defaultModel
        }
        if spec.id == "openai" && trimmed.lowercased().contains("deepseek") {
            return spec.defaultModel
        }
        return trimmed
    }

    @Published public var providers: [AIProviderDefinitionDTO] = []
    @Published public var sttManifest: STTModelManifestDTO?
    @Published public var selectedProviderId: String = "anthropic"
    @Published public var editingProviderId: String?
    @Published public var apiKeyInput: String = ""
    @Published public var modelInput: String = ""
    @Published public var baseUrlInput: String = ""
    @Published public var reasoningEffort: String = "medium"
    @Published public var allowAgentEdits: Bool = true
    @Published public var ttsApiKeyInput: String = ""
    @Published public var heygenApiKeyInput: String = ""
    @Published public var falKeyInput: String = ""
    @Published public var falVoiceModel: String = falVoiceModels[0].id
    @Published public var falLipSyncModel: String = falLipSyncModels[0].id
    @Published public var falLipSyncTiming: String = "bounce"
    @Published public var downloadingWhisperModelId: String?
    @Published public var whisperDownloadProgress: Double = 0
    @Published public var installedWhisperFiles: Set<String> = []
    @Published public var prefs: AudioTTSHeyGenPreferences = AudioTTSHeyGenPreferences()
    @Published public var migrationReport: SafeStorageMigrationReportDTO?
    @Published public var statusBanner: String?

    public let secretStore: SecretStoreProtocol
    public let services: AppServicesStore

    private let falVoiceDefaultsKey = "openscreen-fal-voice-model"
    private let falLipSyncDefaultsKey = "openscreen-fal-lipsync-model"
    private let falTimingDefaultsKey = "openscreen-fal-lipsync-timing"

    public init(secretStore: SecretStoreProtocol = KeychainSecretStore(), services: AppServicesStore = .shared) {
        self.secretStore = secretStore
        self.services = services
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        self.sttManifest = try? OpenScreenEngine.sttModelManifest()

        var persisted = services.settings
        if persisted.llmConfig.provider == "openai" && persisted.llmConfig.model.lowercased().contains("deepseek") {
            persisted.llmConfig.model = "gpt-4o"
            services.settings = persisted
            services.saveSettings()
        }

        self.selectedProviderId = persisted.llmConfig.provider
        self.modelInput = persisted.llmConfig.model
        self.baseUrlInput = persisted.llmConfig.baseUrl ?? ""
        self.reasoningEffort = persisted.llmConfig.reasoningEffort ?? "medium"
        self.allowAgentEdits = persisted.llmConfig.allowAgentEdits ?? true
        self.prefs.autoTranscribe = persisted.ttsAudioConfig.autoTranscribeImport
        self.prefs.voiceEnhanceEnabled = persisted.ttsAudioConfig.voiceEnhanceEnabled
        self.prefs.muteRecording = persisted.ttsAudioConfig.muteRecording
        self.prefs.ttsVoiceId = persisted.ttsAudioConfig.ttsVoice
        self.prefs.mcpEnabled = persisted.mcpSettings.enabled
        self.prefs.mcpPort = persisted.mcpSettings.port

        if let savedVoice = UserDefaults.standard.string(forKey: falVoiceDefaultsKey), !savedVoice.isEmpty {
            self.falVoiceModel = savedVoice
        }
        if let savedLip = UserDefaults.standard.string(forKey: falLipSyncDefaultsKey), !savedLip.isEmpty {
            self.falLipSyncModel = savedLip
        }
        if let savedTiming = UserDefaults.standard.string(forKey: falTimingDefaultsKey), !savedTiming.isEmpty {
            self.falLipSyncTiming = savedTiming
        }
        refreshInstalledWhisperModels()
    }

    public func isProviderConfigured(_ providerId: String) -> Bool {
        let acct = OpenScreenSecretAccounts.llmProvider(providerId)
        return ((try? secretStore.getSecret(account: acct)) ?? "").isEmpty == false
    }

    public func maskedPreview(for account: String) -> String {
        OpenScreenSecretAccounts.maskedPreview(try? secretStore.getSecret(account: account))
    }

    public func openProviderForm(_ spec: LLMProviderCardSpec) {
        selectedProviderId = spec.id
        editingProviderId = spec.id
        apiKeyInput = ""
        if services.settings.llmConfig.provider == spec.id {
            modelInput = Self.displayModel(
                for: spec,
                activeProvider: services.settings.llmConfig.provider,
                activeModel: services.settings.llmConfig.model,
                isConfigured: isProviderConfigured(spec.id)
            )
            baseUrlInput = services.settings.llmConfig.baseUrl ?? ""
        } else {
            modelInput = services.curatedModels(for: spec.id).first ?? spec.defaultModel
            baseUrlInput = providers.first(where: { $0.id == spec.id })?.baseUrl ?? ""
        }
    }

    public func saveSelectedProviderKey() {
        let account = OpenScreenSecretAccounts.llmProvider(selectedProviderId)
        let trimmed = apiKeyInput.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            if !trimmed.isEmpty {
                try secretStore.setSecret(account: account, value: trimmed)
            }
            apiKeyInput = ""
            let fallbackModel = Self.allProviderSpecs.first(where: { $0.id == selectedProviderId })?.defaultModel ?? ""
            services.settings.llmConfig = LlmConfigDTO(
                provider: selectedProviderId,
                model: modelInput.isEmpty ? fallbackModel : modelInput,
                baseUrl: baseUrlInput.isEmpty ? nil : baseUrlInput,
                reasoningEffort: reasoningEffort,
                allowAgentEdits: allowAgentEdits
            )
            services.saveSettings()
            statusBanner = "Saved \(selectedProviderId) configuration in macOS Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func disconnectSelectedProvider() {
        let account = OpenScreenSecretAccounts.llmProvider(selectedProviderId)
        try? secretStore.deleteSecret(account: account)
        statusBanner = "Removed \(selectedProviderId) key from macOS Keychain."
    }

    public func saveFalKey() {
        let trimmed = falKeyInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        do {
            try secretStore.setSecret(account: OpenScreenSecretAccounts.llmProvider("fal"), value: trimmed)
            falKeyInput = ""
            services.settings.ttsAudioConfig.ttsProvider = "fal"
            services.saveSettings()
            statusBanner = "Saved fal.ai API key in macOS Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func removeFalKey() {
        try? secretStore.deleteSecret(account: OpenScreenSecretAccounts.llmProvider("fal"))
        statusBanner = "Removed fal.ai API key from macOS Keychain."
    }

    public func persistFalMediaPreferences() {
        UserDefaults.standard.set(falVoiceModel, forKey: falVoiceDefaultsKey)
        UserDefaults.standard.set(falLipSyncModel, forKey: falLipSyncDefaultsKey)
        UserDefaults.standard.set(falLipSyncTiming, forKey: falTimingDefaultsKey)
        services.settings.ttsAudioConfig.ttsProvider = "fal"
        services.saveSettings()
    }

    // MARK: - Local Whisper Models

    public func refreshInstalledWhisperModels() {
        let fm = FileManager.default
        let primaryDir = services.configDir.appendingPathComponent("stt-models", isDirectory: true)
        let legacyDir = services.configDir.appendingPathComponent("models", isDirectory: true)
        var found = Set<String>()
        for opt in Self.whisperModels {
            if fm.fileExists(atPath: primaryDir.appendingPathComponent(opt.fileName).path)
                || fm.fileExists(atPath: legacyDir.appendingPathComponent(opt.fileName).path) {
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

    public func downloadWhisperModel(_ option: WhisperModelOption) {
        guard downloadingWhisperModelId == nil else { return }
        let urlString = sttManifest?.models.first(where: { $0.id.lowercased() == option.id || $0.file == option.fileName })?.url ?? option.fallbackURL
        guard let url = URL(string: urlString) else { return }
        downloadingWhisperModelId = option.id
        whisperDownloadProgress = 0.1
        statusBanner = "Downloading Whisper \(option.label) (\(option.sizeLabel))…"
        let destDir = services.configDir.appendingPathComponent("stt-models", isDirectory: true)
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
                refreshInstalledWhisperModels()
                selectWhisperModel(option)
                statusBanner = "Downloaded Whisper \(option.label)."
            } catch {
                statusBanner = "Whisper download failed: \(error.localizedDescription)"
            }
        }
    }

    public func deleteWhisperModel(_ option: WhisperModelOption) {
        let fm = FileManager.default
        let dirs = [
            services.configDir.appendingPathComponent("stt-models", isDirectory: true),
            services.configDir.appendingPathComponent("models", isDirectory: true),
        ]
        for dir in dirs {
            try? fm.removeItem(at: dir.appendingPathComponent(option.fileName))
        }
        refreshInstalledWhisperModels()
        services.refreshSttProbe()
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
}

/// V3 4-tab AI Settings modal (`MCP` | `Chat AI` | `Transcription` | `Voice & Lip-Sync`)
/// matching Windows native parity without vertical clipping on Port 47821 or MCP URL.
public struct SettingsView: View {
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @StateObject private var vm: SettingsViewModel
    @State private var selectedTab: SettingsTab
    @State private var mcpPortDraft: String = "47821"
    @State private var revealMcpToken: Bool = false
    @State private var showAudioTtsHeyGen: Bool = false
    @State private var importedHandoffJSON: String = ""
    @Environment(\.dismiss) private var dismiss
    public var onClose: (() -> Void)?

    @MainActor
    public init(
        i18n: LocalizationManager = .shared,
        services: AppServicesStore = .shared,
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        initialTab: SettingsTab = .chatAI,
        onClose: (() -> Void)? = nil
    ) {
        self.i18n = i18n
        self.services = services
        self._vm = StateObject(wrappedValue: SettingsViewModel(secretStore: secretStore, services: services))
        self._selectedTab = State(initialValue: initialTab)
        self.onClose = onClose
    }

    private func tabTitle(_ tab: SettingsTab) -> String {
        switch tab {
        case .mcp: return i18n.string("settings.tab.mcp")
        case .chatAI: return i18n.string("settings.tab.chatAi")
        case .transcription: return i18n.string("settings.tab.transcription")
        case .voiceLipSync: return i18n.string("settings.tab.voiceLipSync")
        }
    }

    private func tabIcon(_ tab: SettingsTab) -> (lucide: String, fallback: String) {
        switch tab {
        case .mcp: return ("plug", "network")
        case .chatAI: return ("sparkles", "sparkles")
        case .transcription: return ("file-text", "captions.bubble")
        case .voiceLipSync: return ("audio-lines", "waveform")
        }
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            // Modal header
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(i18n.string("settings.aiTitle"))
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(i18n.string("settings.aiSubtitle"))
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
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 24)
            .padding(.top, 18)
            .padding(.bottom, 12)

            // V3 4-Tab Bar (`MCP` | `Chat AI` | `Transcription` | `Voice & Lip-Sync`)
            HStack(spacing: 4) {
                ForEach(SettingsTab.allCases) { tab in
                    let active = selectedTab == tab
                    let icon = tabIcon(tab)
                    Button {
                        selectedTab = tab
                        if tab != .chatAI {
                            vm.editingProviderId = nil
                        }
                    } label: {
                        HStack(spacing: 5) {
                            LucideIconView(icon.lucide, size: 13.0, strokeWidth: 2.0, fallback: icon.fallback)
                            Text(tabTitle(tab))
                                .font(.system(size: 12.0, weight: active ? .semibold : .medium))
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                        }
                        .foregroundStyle(active ? p.fgEmphasis : p.muted)
                        .frame(maxWidth: .infinity, minHeight: 34)
                        .padding(.horizontal, 6)
                        .background(active ? p.surfaceHi : Color.clear, in: RoundedRectangle(cornerRadius: 9))
                        .overlay(
                            RoundedRectangle(cornerRadius: 9)
                                .stroke(active ? p.brand.opacity(0.55) : Color.clear, lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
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
                    case .chatAI:
                        chatAiTabContent(palette: p)
                    case .transcription:
                        transcriptionSection(palette: p)
                    case .voiceLipSync:
                        voiceLipSyncSection(palette: p)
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
        .frame(width: 760, height: 640)
        .background(p.surface)
        .onAppear {
            mcpPortDraft = String(services.settings.mcpSettings.port)
            vm.refreshInstalledWhisperModels()
            services.refreshSttProbe()
        }
    }

    // MARK: - Tab 2: Chat AI (Featured fal.ai + 8 LLM Provider Cards)

    @ViewBuilder
    private func chatAiTabContent(palette p: ResolvedThemePalette) -> some View {
        if let editId = vm.editingProviderId,
           let spec = SettingsViewModel.allProviderSpecs.first(where: { $0.id == editId }) {
            providerFormView(spec, palette: p)
        } else {
            featuredFalCard(palette: p)
            providerGridView(palette: p)
        }
    }

    private func featuredFalCard(palette p: ResolvedThemePalette) -> some View {
        let spec = SettingsViewModel.featuredFalProvider
        let isActive = services.settings.llmConfig.provider == spec.id
        let isReady = vm.isProviderConfigured(spec.id)
        let modelLabel = SettingsViewModel.displayModel(
            for: spec,
            activeProvider: services.settings.llmConfig.provider,
            activeModel: services.settings.llmConfig.model,
            isConfigured: isReady
        )
        return Button {
            vm.openProviderForm(spec)
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text(spec.label)
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(modelLabel)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(p.brand)
                            .lineLimit(1)
                    }
                    Text(i18n.string("settings.allInOneDesc"))
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                }
                Spacer()
                Text(isReady ? i18n.string("settings.connected") : i18n.string("settings.apiKeyChip"))
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(isReady ? p.brand : p.muted)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3)
                    .background(isReady ? p.accentSoft : p.surface2, in: Capsule())
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 13)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .stroke((isActive && isReady) ? p.brand : p.brand.opacity(0.35), lineWidth: (isActive && isReady) ? 1.5 : 1)
            )
        }
        .buttonStyle(.plain)
    }

    private func providerGridView(palette p: ResolvedThemePalette) -> some View {
        let cols = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]
        return LazyVGrid(columns: cols, spacing: 10) {
            ForEach(SettingsViewModel.canonicalEightProviders) { spec in
                let isActive = services.settings.llmConfig.provider == spec.id
                let isReady = vm.isProviderConfigured(spec.id)
                let statusText = isReady ? i18n.string("settings.connected") : i18n.string("settings.apiKeyChip")
                let statusColor = isReady ? p.brand : p.muted
                let modelLabel = SettingsViewModel.displayModel(
                    for: spec,
                    activeProvider: services.settings.llmConfig.provider,
                    activeModel: services.settings.llmConfig.model,
                    isConfigured: isReady
                )

                Button {
                    vm.openProviderForm(spec)
                } label: {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(spec.label)
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(p.fgEmphasis)
                            Spacer()
                            Text(statusText)
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(statusColor)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 2)
                                .background(
                                    (isReady ? p.accentSoft : p.surface2),
                                    in: Capsule()
                                )
                        }
                        Text(modelLabel)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(p.muted)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 12)
                            .stroke((isActive && isReady) ? p.brand : p.border, lineWidth: (isActive && isReady) ? 1.5 : 1)
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }

    private func providerFormView(_ spec: LLMProviderCardSpec, palette p: ResolvedThemePalette) -> some View {
        let curated = services.curatedModels(for: spec.id)
        let preview = vm.maskedPreview(for: OpenScreenSecretAccounts.llmProvider(spec.id))

        return VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Button {
                    vm.editingProviderId = nil
                } label: {
                    HStack(spacing: 4) {
                        LucideIconView("chevron-left", size: 14, strokeWidth: 2.0, fallback: "chevron.left")
                        Text(i18n.string("settings.back"))
                    }
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)

                Text(spec.label)
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)

                Spacer()

                Text(vm.isProviderConfigured(spec.id) ? i18n.string("settings.ready") : i18n.string("settings.notSet"))
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(vm.isProviderConfigured(spec.id) ? p.brand : p.muted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(vm.isProviderConfigured(spec.id) ? p.accentSoft : p.surface2, in: Capsule())
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("settings.apiKey"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(p.muted)
                SecureField(preview.isEmpty ? i18n.string("settings.enterApiKey") : "Keychain (\(preview))", text: $vm.apiKeyInput)
                    .textFieldStyle(.roundedBorder)
            }

            if spec.requiresBaseUrl {
                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("settings.baseUrl"))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(p.muted)
                    TextField("http://127.0.0.1:11434/v1", text: $vm.baseUrlInput)
                        .textFieldStyle(.roundedBorder)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(i18n.string("settings.model"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(p.muted)
                HStack(spacing: 8) {
                    TextField(spec.defaultModel, text: $vm.modelInput)
                        .textFieldStyle(.roundedBorder)
                    if !curated.isEmpty {
                        Menu(i18n.string("settings.curated")) {
                            ForEach(curated, id: \.self) { m in
                                Button(m) { vm.modelInput = m }
                            }
                        }
                        .fixedSize()
                    }
                }
            }

            if spec.supportsReasoning {
                Picker(i18n.string("settings.reasoningEffort"), selection: $vm.reasoningEffort) {
                    Text("Low").tag("low")
                    Text("Medium").tag("medium")
                    Text("High").tag("high")
                }
                .pickerStyle(.segmented)
            }

            Toggle(i18n.string("settings.allowAgentEdits"), isOn: $vm.allowAgentEdits)
                .toggleStyle(.switch)
                .tint(p.brand)

            HStack {
                if vm.isProviderConfigured(spec.id) {
                    Button(i18n.string("settings.disconnect")) {
                        vm.disconnectSelectedProvider()
                        vm.editingProviderId = nil
                    }
                    .buttonStyle(.bordered)
                    .foregroundStyle(p.danger)
                }
                Spacer()
                Button(i18n.string("settings.cancel")) {
                    vm.editingProviderId = nil
                }
                .buttonStyle(.bordered)

                Button(i18n.string("settings.save")) {
                    vm.saveSelectedProviderKey()
                    vm.editingProviderId = nil
                }
                .buttonStyle(.borderedProminent)
                .tint(p.brand)
            }
        }
        .padding(16)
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
                        services.settings.ttsAudioConfig.autoTranscribeImport = val
                        vm.prefs.autoTranscribe = val
                        services.saveSettings()
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .tint(p.brand)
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
                                .buttonStyle(.bordered)
                                .controlSize(.small)
                            }
                            Button {
                                vm.deleteWhisperModel(opt)
                            } label: {
                                Image(systemName: "trash")
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.danger)
                            }
                            .buttonStyle(.plain)
                            .help(i18n.string("presets.delete"))
                        } else {
                            Button(i18n.string("settings.download")) {
                                vm.downloadWhisperModel(opt)
                            }
                            .buttonStyle(.borderedProminent)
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
                        Button(item.label) {
                            services.settings.ttsAudioConfig.sttLanguage = item.code
                            services.settings.audioConfig.sttLanguage = item.code
                            services.saveSettings()
                        }
                        .font(.system(size: 12, weight: selected ? .semibold : .medium))
                        .foregroundStyle(selected ? p.fgEmphasis : p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(selected ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(selected ? p.brand : p.border, lineWidth: 1))
                        .buttonStyle(.plain)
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
                        .frame(width: 96)
                    if let parsed = UInt16(mcpPortDraft), parsed >= 1024, parsed != services.settings.mcpSettings.port {
                        Button(i18n.string("settings.apply")) {
                            services.settings.mcpSettings.port = parsed
                            vm.prefs.mcpPort = parsed
                            _ = services.applyMcpSettings()
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(p.brand)
                        .controlSize(.small)
                    }
                    Spacer()
                    Text(status.url)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.brand)
                        .textSelection(.enabled)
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
                            .controlSize(.mini)
                        Button(i18n.string("settings.copy")) {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(status.token, forType: .string)
                        }
                        .controlSize(.mini)
                        Button(i18n.string("settings.regenerate")) {
                            _ = services.applyMcpSettings(regenerateToken: true)
                        }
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
                .controlSize(.mini)
            }
            Text(command)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(p.fg2)
                .textSelection(.enabled)
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
        }
    }

    // MARK: - Tab 4: Voice & Lip-Sync (fal.ai Key, Voice Model, Lip-Sync Model, Timing & Presenter Reference)

    private func voiceLipSyncSection(palette p: ResolvedThemePalette) -> some View {
        let falConfigured = vm.isProviderConfigured("fal")
        let falPreview = vm.maskedPreview(for: OpenScreenSecretAccounts.llmProvider("fal"))

        return VStack(alignment: .leading, spacing: 16) {
            // fal.ai API Key card
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("fal.ai API Key")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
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
                        falConfigured ? "Keychain (\(falPreview))" : i18n.string("settings.enterApiKey"),
                        text: $vm.falKeyInput
                    )
                    .textFieldStyle(.roundedBorder)

                    Button(i18n.string("settings.save")) {
                        vm.saveFalKey()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(p.brand)
                    .disabled(vm.falKeyInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    if falConfigured {
                        Button(i18n.string("settings.disconnect")) {
                            vm.removeFalKey()
                        }
                        .buttonStyle(.bordered)
                        .foregroundStyle(p.danger)
                    }
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Voice Model + Lip-Sync Model + Timing Mode
            VStack(alignment: .leading, spacing: 12) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(i18n.string("settings.voiceModel"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    Picker("", selection: $vm.falVoiceModel) {
                        ForEach(SettingsViewModel.falVoiceModels) { opt in
                            Text("\(opt.label) — \(opt.hint)").tag(opt.id)
                        }
                    }
                    .labelsHidden()
                    .onChange(of: vm.falVoiceModel) { _ in vm.persistFalMediaPreferences() }
                }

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
                    .onChange(of: vm.falLipSyncModel) { _ in vm.persistFalMediaPreferences() }
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text(i18n.string("settings.lipSyncTiming"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg2)
                    HStack(spacing: 6) {
                        ForEach([
                            ("bounce", i18n.string("settings.timingBounce")),
                            ("loop", i18n.string("settings.timingLoop")),
                            ("cut", i18n.string("settings.timingCutOff")),
                        ], id: \.0) { tag, label in
                            let active = vm.falLipSyncTiming == tag
                            Button(label) {
                                vm.falLipSyncTiming = tag
                                vm.persistFalMediaPreferences()
                            }
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(active ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? p.brand : p.border, lineWidth: 1))
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // 10s Video & Voice Reference capture card
            VStack(alignment: .leading, spacing: 8) {
                NarrationSettingsView(settings: vm, locale: i18n.currentLocale, showKeyField: false)
            }
            .padding(14)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))

            // Collapsible T-002 Audio AI / HeyGen & Electron safeStorage Migration
            DisclosureGroup(isExpanded: $showAudioTtsHeyGen) {
                audioTtsHeyGenAndMigrationSection(palette: p)
                    .padding(.top, 10)
            } label: {
                HStack(spacing: 8) {
                    LucideIconView("audio-lines", size: 15, strokeWidth: 2.0, fallback: "waveform")
                        .foregroundStyle(p.brand)
                    Text(i18n.string("settings.audioKeychainMigration"))
                        .font(.system(size: 13.5, weight: .semibold))
                        .foregroundStyle(p.fg)
                }
            }
        }
    }

    // MARK: - Advanced T-002 Audio AI / TTS / HeyGen + Electron safeStorage Migration

    private func audioTtsHeyGenAndMigrationSection(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            GroupBox("Text-to-Speech (TTS) & Voice Enhance (T-002)") {
                VStack(alignment: .leading, spacing: 8) {
                    Toggle("Studio AI Voice Enhance (Noise reduction)", isOn: $vm.prefs.voiceEnhanceEnabled)
                    Picker("TTS Provider", selection: $vm.prefs.preferredTTSProvider) {
                        ForEach(TTSProviderKind.allCases) { kind in
                            Text(kind.rawValue).tag(kind)
                        }
                    }
                    TextField("Voice ID", text: $vm.prefs.ttsVoiceId)
                        .textFieldStyle(.roundedBorder)
                    HStack {
                        SecureField("TTS Provider API Key (macOS Keychain)", text: $vm.ttsApiKeyInput)
                            .textFieldStyle(.roundedBorder)
                        Button("Save TTS Key") { vm.saveTTSKey() }
                            .buttonStyle(.borderedProminent)
                            .tint(p.brand)
                            .controlSize(.small)
                    }
                }
                .padding(8)
            }

            GroupBox("HeyGen Avatar Dubbing (T-002)") {
                VStack(alignment: .leading, spacing: 8) {
                    TextField("HeyGen Avatar ID", text: $vm.prefs.heygenAvatarId)
                        .textFieldStyle(.roundedBorder)
                    TextField("HeyGen Voice ID", text: $vm.prefs.heygenVoiceId)
                        .textFieldStyle(.roundedBorder)
                    HStack {
                        SecureField("HeyGen API Key (macOS Keychain)", text: $vm.heygenApiKeyInput)
                            .textFieldStyle(.roundedBorder)
                        Button("Save HeyGen Key") { vm.saveHeyGenKey() }
                            .buttonStyle(.borderedProminent)
                            .tint(p.brand)
                            .controlSize(.small)
                    }
                }
                .padding(8)
            }

            GroupBox("Migrate Electron v2.x safeStorage Credentials") {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Button("Scan / Dry-Run") {
                            vm.runMigrationDryRun(handoffJSON: importedHandoffJSON.isEmpty ? nil : importedHandoffJSON)
                        }
                        Button("Import Handoff JSON…") {
                            let panel = NSOpenPanel()
                            panel.allowedContentTypes = [.json]
                            if panel.runModal() == .OK, let url = panel.url,
                               let text = try? String(contentsOf: url, encoding: .utf8) {
                                importedHandoffJSON = text
                                vm.runMigrationDryRun(handoffJSON: text)
                            }
                        }
                        Spacer()
                        Button("Commit to Keychain") {
                            vm.runMigrationCommit(handoffJSON: importedHandoffJSON.isEmpty ? nil : importedHandoffJSON)
                        }
                        .buttonStyle(.borderedProminent)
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
    }
}
