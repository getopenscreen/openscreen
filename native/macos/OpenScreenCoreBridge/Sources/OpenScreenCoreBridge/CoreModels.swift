import Foundation

public enum AudioSourceKindDTO: String, Codable, Sendable {
    case primaryRecording = "primary-recording"
    case voiceover
    case music
    case soundEffect = "sound-effect"
}

public struct ActiveAudioTrackGainDTO: Codable, Equatable, Sendable {
    public let trackId: String
    public let assetId: String
    public let kind: AudioSourceKindDTO
    public let gain: Float
    public let muted: Bool
    public let sourceTimeSec: Double
    public let playbackRate: Double
}

public struct AudioMixerPlanDTO: Codable, Equatable, Sendable {
    public let timelineSec: Double
    public let sourceTimeSec: Double?
    public let clipIndex: Int?
    public let playbackRate: Double
    public let primaryMuted: Bool
    public let primaryGain: Float
    public let tracks: [ActiveAudioTrackGainDTO]
}

public enum WireProtocolDTO: String, Codable, Sendable {
    case openAi = "openai"
    case anthropic
}

public struct AIProviderDefinitionDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let label: String
    public let defaultModel: String
    public let supportsReasoningEffort: Bool
    public let requiresBaseUrl: Bool
    public let wireProtocol: WireProtocolDTO
    public let baseUrl: String?
    public let envKeys: [String]
    public let setupHint: String
}

public struct STTModelSpecDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let cacheDir: String
    public let file: String
    public let url: String
    public let expectedSha256: String
    public let approximateBytes: UInt64
}

public struct STTModelManifestDTO: Codable, Equatable, Sendable {
    public let models: [STTModelSpecDTO]
    public let ctcAligners: [STTModelSpecDTO]
}

public struct ProjectSummaryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let title: String
    public let createdAt: String
    public let updatedAt: String
    public let filePath: String
    public let assetCount: Int
    public let clipCount: Int
    public let hasTranscript: Bool
    public let schemaVersion: UInt32
}

public struct CheckpointSummaryDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String { checkpointId }
    public let checkpointId: String
    public let projectId: String
    public let createdAt: String
    public let label: String?
}

public struct LlmConfigDTO: Codable, Equatable, Sendable {
    public var provider: String
    public var model: String
    public var baseUrl: String?
    public var reasoningEffort: String?
    public var allowAgentEdits: Bool?

    public init(
        provider: String,
        model: String,
        baseUrl: String? = nil,
        reasoningEffort: String? = nil,
        allowAgentEdits: Bool? = nil
    ) {
        self.provider = provider
        self.model = model
        self.baseUrl = baseUrl
        self.reasoningEffort = reasoningEffort
        self.allowAgentEdits = allowAgentEdits
    }
}

public struct McpSettingsDTO: Codable, Equatable, Sendable {
    public var enabled: Bool
    public var port: UInt16
    public var allowEdits: Bool

    public init(enabled: Bool = false, port: UInt16 = 47821, allowEdits: Bool = false) {
        self.enabled = enabled
        self.port = port
        self.allowEdits = allowEdits
    }
}

public struct AudioConfigDTO: Codable, Equatable, Sendable {
    public var preferredMicId: String?
    public var captureSystemAudio: Bool
    public var sampleRateHz: UInt32
    public var sttLanguage: String?

    public init(
        preferredMicId: String? = nil,
        captureSystemAudio: Bool = true,
        sampleRateHz: UInt32 = 48_000,
        sttLanguage: String? = nil
    ) {
        self.preferredMicId = preferredMicId
        self.captureSystemAudio = captureSystemAudio
        self.sampleRateHz = sampleRateHz
        self.sttLanguage = sttLanguage
    }
}

public struct DetectedLegacyFilesDTO: Codable, Equatable, Sendable {
    public let userDataDir: String
    public let llmConfigPresent: Bool
    public let llmCredentialsPresent: Bool
    public let mcpSettingsPresent: Bool
    public let mcpTokenPresent: Bool
    public let audioConfigPresent: Bool
}

public enum MigrationStatusDTO: String, Codable, Sendable {
    case migrated
    case partialHandoffRequired = "partial-handoff-required"
    case nothingToMigrate = "nothing-to-migrate"
}

public enum NativeVaultBackendDTO: String, Codable, Sendable {
    case windowsCredentialManager = "windows-credential-manager"
    case macOsKeychain = "mac-os-keychain"
    case linuxSecretService = "linux-secret-service"
    case inMemory = "in-memory"
}

public struct SafeStorageMigrationReportDTO: Codable, Equatable, Sendable {
    public let migratedAt: String
    public let vaultBackend: NativeVaultBackendDTO
    public let dryRun: Bool
    public let status: MigrationStatusDTO
    public let detected: DetectedLegacyFilesDTO
    public let llmConfig: LlmConfigDTO?
    public let mcpSettings: McpSettingsDTO?
    public let audioConfig: AudioConfigDTO?
    public let migratedProviders: [String]
    public let skippedProviders: [String]
    public let migratedMcpToken: Bool
    public let warnings: [String]
}
