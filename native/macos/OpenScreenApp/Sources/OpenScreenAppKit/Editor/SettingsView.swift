import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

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

@MainActor
public final class SettingsViewModel: ObservableObject {
    public static let canonicalEightProviders: [LLMProviderCardSpec] = [
        LLMProviderCardSpec(id: "anthropic", label: "Claude API", defaultModel: "claude-sonnet-4-6", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "openai", label: "OpenAI API", defaultModel: "gpt-5.4", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "google", label: "Gemini API", defaultModel: "gemini-2.5-pro", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "mistral", label: "Mistral API", defaultModel: "mistral-large-latest", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "openrouter", label: "OpenRouter API", defaultModel: "anthropic/claude-sonnet-4", requiresBaseUrl: false, supportsReasoning: true),
        LLMProviderCardSpec(id: "minimax", label: "MiniMax API", defaultModel: "MiniMax-M2.5", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "minimax-token-plan", label: "MiniMax Token Plan", defaultModel: "MiniMax-M2.5", requiresBaseUrl: false, supportsReasoning: false),
        LLMProviderCardSpec(id: "openai-compatible", label: "OpenAI Compatible", defaultModel: "llama3.2", requiresBaseUrl: true, supportsReasoning: false),
    ]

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
    @Published public var prefs: AudioTTSHeyGenPreferences = AudioTTSHeyGenPreferences()
    @Published public var migrationReport: SafeStorageMigrationReportDTO?
    @Published public var statusBanner: String?

    public let secretStore: SecretStoreProtocol
    public let services: AppServicesStore

    public init(secretStore: SecretStoreProtocol = KeychainSecretStore(), services: AppServicesStore = .shared) {
        self.secretStore = secretStore
        self.services = services
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        self.sttManifest = try? OpenScreenEngine.sttModelManifest()

        let persisted = services.settings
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
            modelInput = services.settings.llmConfig.model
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
            services.settings.llmConfig = LlmConfigDTO(
                provider: selectedProviderId,
                model: modelInput.isEmpty ? (Self.canonicalEightProviders.first(where: { $0.id == selectedProviderId })?.defaultModel ?? "") : modelInput,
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

/// Single-page scrollable AI Settings modal matching v2.5.0 `21_dialog_ai_settings.png`
/// (8 LLM Provider cards + Transcription + Live MCP Server) + collapsible T-002 Audio AI / TTS / HeyGen & Migration section.
public struct SettingsView: View {
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @StateObject private var vm: SettingsViewModel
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
        onClose: (() -> Void)? = nil
    ) {
        self.i18n = i18n
        self.services = services
        self._vm = StateObject(wrappedValue: SettingsViewModel(secretStore: secretStore, services: services))
        self.onClose = onClose
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            // Modal header
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("AI settings")
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text("Choose a provider. Your keys are stored securely on this computer.")
                        .font(.system(size: 13))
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
            .padding(.bottom, 10)

            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    NarrationSettingsView(settings: vm, locale: i18n.currentLocale)
                    Divider().overlay(p.borderSoft)

                    // Section 1: 8 LLM Providers (grid or drill-down form)
                    if let editId = vm.editingProviderId,
                       let spec = SettingsViewModel.canonicalEightProviders.first(where: { $0.id == editId }) {
                        providerFormView(spec, palette: p)
                    } else {
                        providerGridView(palette: p)
                    }

                    Divider().overlay(p.borderSoft)

                    // Section 2: Transcription
                    transcriptionSection(palette: p)

                    Divider().overlay(p.borderSoft)

                    // Section 3: Live MCP Server (`os_app_mcp_*`)
                    mcpServerSection(palette: p)

                    Divider().overlay(p.borderSoft)

                    // Section 4 (T-002 + safeStorage Migration): Audio AI, TTS & HeyGen
                    DisclosureGroup(isExpanded: $showAudioTtsHeyGen) {
                        audioTtsHeyGenAndMigrationSection(palette: p)
                            .padding(.top, 10)
                    } label: {
                        HStack(spacing: 8) {
                            LucideIconView("audio-lines", size: 15, strokeWidth: 2.0, fallback: "waveform")
                                .foregroundStyle(p.brand)
                            Text("Audio · Keychain migration")
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(p.fg)
                        }
                    }
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 12)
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
        .frame(width: 708, height: 786)
        .background(p.surface)
        .onAppear {
            mcpPortDraft = String(services.settings.mcpSettings.port)
        }
    }

    // MARK: - Section 1: 8 LLM Provider Cards

    private func providerGridView(palette p: ResolvedThemePalette) -> some View {
        let cols = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]
        return LazyVGrid(columns: cols, spacing: 10) {
            ForEach(SettingsViewModel.canonicalEightProviders) { spec in
                let isActive = services.settings.llmConfig.provider == spec.id
                let isReady = vm.isProviderConfigured(spec.id)
                let statusText = isReady ? "✓ Connected" : "••• API key"
                let statusColor = isReady ? p.brand : p.muted
                let modelLabel = isActive ? services.settings.llmConfig.model : spec.defaultModel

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
                        Text("Back")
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

                Text(vm.isProviderConfigured(spec.id) ? "Ready" : "Not set")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(vm.isProviderConfigured(spec.id) ? p.brand : p.muted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(vm.isProviderConfigured(spec.id) ? p.accentSoft : p.surface2, in: Capsule())
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("API Key")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(p.muted)
                SecureField(preview.isEmpty ? "Enter API key…" : "Saved in Keychain (\(preview))", text: $vm.apiKeyInput)
                    .textFieldStyle(.roundedBorder)
            }

            if spec.requiresBaseUrl {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Base URL")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(p.muted)
                    TextField("http://127.0.0.1:11434/v1", text: $vm.baseUrlInput)
                        .textFieldStyle(.roundedBorder)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Model")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(p.muted)
                HStack(spacing: 8) {
                    TextField("Model ID", text: $vm.modelInput)
                        .textFieldStyle(.roundedBorder)
                    if !curated.isEmpty {
                        Menu("Curated") {
                            ForEach(curated, id: \.self) { m in
                                Button(m) { vm.modelInput = m }
                            }
                        }
                        .fixedSize()
                    }
                }
            }

            if spec.supportsReasoning {
                Picker("Reasoning effort", selection: $vm.reasoningEffort) {
                    Text("Low").tag("low")
                    Text("Medium").tag("medium")
                    Text("High").tag("high")
                }
                .pickerStyle(.segmented)
            }

            Toggle("Allow the agent to edit the project", isOn: $vm.allowAgentEdits)
                .toggleStyle(.switch)
                .tint(p.brand)

            HStack {
                if vm.isProviderConfigured(spec.id) {
                    Button("Disconnect") {
                        vm.disconnectSelectedProvider()
                        vm.editingProviderId = nil
                    }
                    .buttonStyle(.bordered)
                    .foregroundStyle(p.danger)
                }
                Spacer()
                Button("Cancel") {
                    vm.editingProviderId = nil
                }
                .buttonStyle(.bordered)

                Button("Save") {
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

    // MARK: - Section 2: Transcription

    private func transcriptionSection(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Transcription")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)

            HStack(spacing: 16) {
                Text("Automatic\ntranscription")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(p.fg)
                    .frame(width: 108, alignment: .leading)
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
                Text("Transcribe new media automatically")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg)
                Spacer()
            }
        }
    }

    // MARK: - Section 3: Live MCP Server (`os_app_mcp_*`)

    private func mcpServerSection(palette p: ResolvedThemePalette) -> some View {
        let status = services.mcpStatus
        let statusLabel = status.running ? "Running" : (status.error != nil ? "Not running" : "Off")
        let statusColor = status.running ? p.brand : (status.error != nil ? p.danger : p.muted)
        let claudeCmd = "claude mcp add --transport http openscreen \(status.url) --header \"Authorization: Bearer \(status.token)\""
        let codexCmd = "codex mcp add openscreen --url \(status.url) --bearer-token-env-var OPENSCREEN_MCP_TOKEN"

        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("MCP server")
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

            Text("Let external AI coding clients (Claude Code, Codex) inspect and edit OpenScreen projects over local Streamable HTTP.")
                .font(.system(size: 12.5))
                .foregroundStyle(p.muted)

            HStack(spacing: 16) {
                Text("Server")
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
                Text("Enable MCP server")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg)
                Spacer()
            }

            HStack(spacing: 16) {
                Text("MCP edits")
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
                Text("Allow MCP clients to edit your projects, record and export")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg)
                Spacer()
            }

            HStack(spacing: 8) {
                Text("Port")
                    .font(.system(size: 13))
                    .foregroundStyle(p.fg2)
                TextField("47821", text: $mcpPortDraft)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 96)
                if let parsed = UInt16(mcpPortDraft), parsed >= 1024, parsed != services.settings.mcpSettings.port {
                    Button("Apply") {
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
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(p.muted)
            }

            if status.running && !status.token.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 8) {
                        Text("Access token")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(p.muted)
                        Text(revealMcpToken ? status.token : "••••••••••••••••••••••••")
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(p.fg)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        Button(revealMcpToken ? "Hide" : "Reveal") { revealMcpToken.toggle() }
                            .controlSize(.mini)
                        Button("Copy") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(status.token, forType: .string)
                        }
                        .controlSize(.mini)
                        Button("Regenerate") {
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
                Button("Copy") {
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

    // MARK: - Section 4 (T-002 Audio AI / TTS / HeyGen + Electron safeStorage Migration)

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
