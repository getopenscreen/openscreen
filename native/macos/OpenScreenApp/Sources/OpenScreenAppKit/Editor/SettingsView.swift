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
    public var ttsVoiceId: String = "alloy"
    public var heygenAvatarId: String = ""
    public var heygenVoiceId: String = ""
    public var autoTranscribe: Bool = true
    public var voiceEnhanceEnabled: Bool = true
    public var muteRecording: Bool = false
    public var mcpEnabled: Bool = false
    public var mcpPort: UInt16 = 47821

    public init() {}
}

@MainActor
public final class SettingsViewModel: ObservableObject {
    @Published public var providers: [AIProviderDefinitionDTO] = []
    @Published public var sttManifest: STTModelManifestDTO?
    @Published public var selectedProviderId: String = "anthropic"
    @Published public var apiKeyInput: String = ""
    @Published public var modelInput: String = ""
    @Published public var baseUrlInput: String = ""
    @Published public var ttsApiKeyInput: String = ""
    @Published public var heygenApiKeyInput: String = ""
    @Published public var prefs: AudioTTSHeyGenPreferences = AudioTTSHeyGenPreferences()
    @Published public var migrationReport: SafeStorageMigrationReportDTO?
    @Published public var statusBanner: String?

    public let secretStore: SecretStoreProtocol

    public init(secretStore: SecretStoreProtocol = KeychainSecretStore()) {
        self.secretStore = secretStore
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        self.sttManifest = try? OpenScreenEngine.sttModelManifest()
        if let first = providers.first {
            selectedProviderId = first.id
            modelInput = first.defaultModel
            baseUrlInput = first.baseUrl ?? ""
        }
    }

    public func isProviderConfigured(_ providerId: String) -> Bool {
        let acct = OpenScreenSecretAccounts.llmProvider(providerId)
        return ((try? secretStore.getSecret(account: acct)) ?? "").isEmpty == false
    }

    public func maskedPreview(for account: String) -> String {
        OpenScreenSecretAccounts.maskedPreview(try? secretStore.getSecret(account: account))
    }

    public func saveSelectedProviderKey() {
        let account = OpenScreenSecretAccounts.llmProvider(selectedProviderId)
        do {
            try secretStore.setSecret(account: account, value: apiKeyInput.trimmingCharacters(in: .whitespacesAndNewlines))
            apiKeyInput = ""
            statusBanner = "Saved \(selectedProviderId) credential in macOS Keychain."
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    public func saveTTSKey() {
        let account: String
        switch prefs.preferredTTSProvider {
        case .gemini: account = OpenScreenSecretAccounts.llmProvider("gemini")
        case .openAI: account = OpenScreenSecretAccounts.ttsOpenAI
        case .elevenLabs: account = OpenScreenSecretAccounts.ttsElevenLabs
        case .azure: account = OpenScreenSecretAccounts.ttsAzure
        case .system, .kokoro, .piper:
            statusBanner = "\(prefs.preferredTTSProvider.rawValue) runs locally and does not require an API key."
            return
        }
        do {
            try secretStore.setSecret(account: account, value: ttsApiKeyInput.trimmingCharacters(in: .whitespacesAndNewlines))
            ttsApiKeyInput = ""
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

public struct SettingsView: View {
    @ObservedObject var i18n: LocalizationManager
    @StateObject private var vm: SettingsViewModel
    @State private var importedHandoffJSON: String = ""
    @Environment(\.dismiss) private var dismiss

    @MainActor
    public init(i18n: LocalizationManager = .shared, secretStore: SecretStoreProtocol = KeychainSecretStore()) {
        self.i18n = i18n
        self._vm = StateObject(wrappedValue: SettingsViewModel(secretStore: secretStore))
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(i18n.string("settings.title"))
                    .font(.title3.weight(.semibold))
                Spacer()
                Button("Done") { dismiss() }
            }
            .padding(16)

            TabView {
                aiProvidersTab
                    .tabItem { Label("AI & Keychain", systemImage: "key.fill") }

                safeStorageMigrationTab
                    .tabItem { Label("safeStorage Migration", systemImage: "arrow.triangle.2.circlepath") }

                audioTTSHeyGenTab
                    .tabItem { Label("Audio · TTS · HeyGen", systemImage: "waveform.circle") }
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 16)

            if let banner = vm.statusBanner {
                Text(banner)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.bottom, 10)
            }
        }
        .frame(width: 640, height: 470)
    }

    private var aiProvidersTab: some View {
        Form {
            Picker("Provider", selection: $vm.selectedProviderId) {
                ForEach(vm.providers) { p in
                    let badge = vm.isProviderConfigured(p.id) ? " ✓" : ""
                    Text("\(p.label)\(badge)").tag(p.id)
                }
            }
            .onChange(of: vm.selectedProviderId) { newId in
                if let p = vm.providers.first(where: { $0.id == newId }) {
                    vm.modelInput = p.defaultModel
                    vm.baseUrlInput = p.baseUrl ?? ""
                }
            }

            TextField("Model", text: $vm.modelInput)
            TextField("Base URL", text: $vm.baseUrlInput)
            SecureField("API Key (stored in macOS Keychain)", text: $vm.apiKeyInput)

            HStack {
                let preview = vm.maskedPreview(for: OpenScreenSecretAccounts.llmProvider(vm.selectedProviderId))
                Text(preview.isEmpty ? "Not stored in Keychain" : "Keychain: \(preview)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Save to Keychain") {
                    vm.saveSelectedProviderKey()
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(16)
    }

    private var safeStorageMigrationTab: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Migrate Electron v2.x `safeStorage` Credentials")
                .font(.headline)
            Text("Inspects `~/Library/Application Support/OpenScreen` or imports an Electron handoff JSON into macOS Keychain via `os_migrate_safestorage_json`.")
                .font(.caption)
                .foregroundStyle(.secondary)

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
            }

            if let rep = vm.migrationReport {
                GroupBox("Migration Report (\(rep.status.rawValue))") {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Backend: \(rep.vaultBackend.rawValue) · Dry-run: \(rep.dryRun ? "yes" : "no")")
                        Text("Migrated providers: \(rep.migratedProviders.isEmpty ? "none" : rep.migratedProviders.joined(separator: ", "))")
                        if !rep.warnings.isEmpty {
                            Text("Warnings: \(rep.warnings.joined(separator: "; "))")
                                .foregroundStyle(.orange)
                        }
                    }
                    .font(.caption)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            Spacer()
        }
        .padding(16)
    }

    private var audioTTSHeyGenTab: some View {
        Form {
            Section("Audio & Whisper STT") {
                Toggle("Automatically transcribe new media", isOn: $vm.prefs.autoTranscribe)
                Toggle("Studio AI Voice Enhance (Noise reduction)", isOn: $vm.prefs.voiceEnhanceEnabled)
                Toggle("Mute original recording audio", isOn: $vm.prefs.muteRecording)
                if let manifest = vm.sttManifest {
                    Text("Pinned models: \(manifest.models.map(\.file).joined(separator: ", "))")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            Section("Text-to-Speech (TTS)") {
                Picker("TTS Provider", selection: $vm.prefs.preferredTTSProvider) {
                    ForEach(TTSProviderKind.allCases) { kind in
                        Text(kind.rawValue).tag(kind)
                    }
                }
                TextField("Voice ID", text: $vm.prefs.ttsVoiceId)
                SecureField("TTS Provider API Key", text: $vm.ttsApiKeyInput)
                Button("Save TTS Key to Keychain") { vm.saveTTSKey() }
            }

            Section("HeyGen Avatar Dubbing") {
                TextField("HeyGen Avatar ID", text: $vm.prefs.heygenAvatarId)
                TextField("HeyGen Voice ID", text: $vm.prefs.heygenVoiceId)
                SecureField("HeyGen API Key", text: $vm.heygenApiKeyInput)
                Button("Save HeyGen Key to Keychain") { vm.saveHeyGenKey() }
            }
        }
        .padding(16)
    }
}
