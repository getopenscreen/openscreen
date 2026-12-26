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
    public let primaryAssetId: String?
    public let playbackRate: Double
    public let primaryMuted: Bool
    public let primaryGain: Float
    public let tracks: [ActiveAudioTrackGainDTO]

    public init(
        timelineSec: Double,
        sourceTimeSec: Double?,
        clipIndex: Int?,
        primaryAssetId: String? = nil,
        playbackRate: Double,
        primaryMuted: Bool,
        primaryGain: Float,
        tracks: [ActiveAudioTrackGainDTO]
    ) {
        self.timelineSec = timelineSec
        self.sourceTimeSec = sourceTimeSec
        self.clipIndex = clipIndex
        self.primaryAssetId = primaryAssetId
        self.playbackRate = playbackRate
        self.primaryMuted = primaryMuted
        self.primaryGain = primaryGain
        self.tracks = tracks
    }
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

public struct WhisperCatalogEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let displayName: String
    public let filenamePrefix: String
    public let targetFilename: String
    public let sizeLabel: String
    public let sharedIndex: Int?
    public let downloadUrl: String
    public let approximateBytes: UInt64
    public let dtwCompatible: Bool
}

public struct STTModelManifestDTO: Codable, Equatable, Sendable {
    public let models: [STTModelSpecDTO]
    public let ctcAligners: [STTModelSpecDTO]
    public let whisperCatalog: [WhisperCatalogEntryDTO]?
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

// MARK: - Jalon 3 Shared Command History, Export Plan, AI Turn & STT DTOs

public struct CommandOutcomeDTO: Codable, Equatable, Sendable {
    public let label: String
    public let createdId: String?
    public let canUndo: Bool
    public let canRedo: Bool
}

public enum ExportFormatDTO: String, Codable, Sendable {
    case mp4
    case mov
    case gif
}

public enum ExportQualityDTO: String, Codable, Sendable {
    case draft
    case balanced
    case high
    case master
}

public struct ExportConfigDTO: Codable, Equatable, Sendable {
    public var width: UInt32
    public var height: UInt32
    public var fps: Double
    public var format: ExportFormatDTO
    public var quality: ExportQualityDTO
    public var outputPath: String
    public var muteRecording: Bool
    public var ffmpegBinary: String?

    public init(
        width: UInt32 = 1920,
        height: UInt32 = 1080,
        fps: Double = 60.0,
        format: ExportFormatDTO = .mp4,
        quality: ExportQualityDTO = .balanced,
        outputPath: String,
        muteRecording: Bool = false,
        ffmpegBinary: String? = nil
    ) {
        self.width = width
        self.height = height
        self.fps = fps
        self.format = format
        self.quality = quality
        self.outputPath = outputPath
        self.muteRecording = muteRecording
        self.ffmpegBinary = ffmpegBinary
    }
}

public struct ExportPlanDTO: Codable, Equatable, Sendable {
    public let outputPath: String
    public let ffmpegBinary: String
    public let ffmpegArgs: [String]
    public let totalDurationSec: Double
    public let totalFrames: UInt64
    public let initialAudioMix: AudioMixerPlanDTO
}

public struct AiChatMessageDTO: Codable, Equatable, Sendable {
    public let role: String
    public let content: String

    public init(role: String, content: String) {
        self.role = role
        self.content = content
    }
}

public struct AiChatTurnRequestDTO: Codable, Equatable, Sendable {
    public var provider: String
    public var model: String
    public var apiKey: String
    public var baseUrl: String?
    public var prompt: String
    public var allowAgentEdits: Bool
    public var history: [AiChatMessageDTO]
    public var maxTurns: Int

    public init(
        provider: String,
        model: String,
        apiKey: String = "",
        baseUrl: String? = nil,
        prompt: String,
        allowAgentEdits: Bool = true,
        history: [AiChatMessageDTO] = [],
        maxTurns: Int = 8
    ) {
        self.provider = provider
        self.model = model
        self.apiKey = apiKey
        self.baseUrl = baseUrl
        self.prompt = prompt
        self.allowAgentEdits = allowAgentEdits
        self.history = history
        self.maxTurns = maxTurns
    }
}

public struct WireToolCallRecordDTO: Codable, Equatable, Sendable {
    public let turnIndex: Int
    public let toolCallId: String
    public let name: String
    public let argsJson: String
    public let mutating: Bool
    public let ok: Bool
    public let mutatedDocument: Bool
    public let resultJson: String
}

public struct AiChatTurnResultDTO: Codable, Equatable, Sendable {
    public let answer: String
    public let mutated: Bool
    public let wireCalls: [WireToolCallRecordDTO]
    public let turns: Int
}

public struct TokenUsageDTO: Codable, Equatable, Sendable {
    public let inputTokens: UInt64?
    public let outputTokens: UInt64?

    public init(inputTokens: UInt64? = nil, outputTokens: UInt64? = nil) {
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
    }
}

public struct AppAiChatTurnRequestDTO: Codable, Equatable, Sendable {
    public var configDir: String
    public var documentJson: String
    public var provider: String
    public var model: String
    public var apiKey: String
    public var falApiKey: String?
    public var baseUrl: String?
    public var prompt: String
    public var allowAgentEdits: Bool
    public var reasoningEffort: String?
    public var history: [AiChatMessageDTO]
    public var maxTurns: Int

    public init(
        configDir: String,
        documentJson: String,
        provider: String,
        model: String,
        apiKey: String = "",
        falApiKey: String? = nil,
        baseUrl: String? = nil,
        prompt: String,
        allowAgentEdits: Bool = true,
        reasoningEffort: String? = nil,
        history: [AiChatMessageDTO] = [],
        maxTurns: Int = 12
    ) {
        self.configDir = configDir
        self.documentJson = documentJson
        self.provider = provider
        self.model = model
        self.apiKey = apiKey
        self.falApiKey = falApiKey
        self.baseUrl = baseUrl
        self.prompt = prompt
        self.allowAgentEdits = allowAgentEdits
        self.reasoningEffort = reasoningEffort
        self.history = history
        self.maxTurns = maxTurns
    }
}

public struct AppAiChatTurnResultDTO: Codable, Equatable, Sendable {
    public let answer: String
    public let mutated: Bool
    public let documentJson: String?
    public let wireCalls: [WireToolCallRecordDTO]
    public let turns: Int
    public let usage: TokenUsageDTO?
}

public struct SttTranscribeRequestDTO: Codable, Equatable, Sendable {
    public var wavPath: String
    public var host: String
    public var port: UInt16
    public var language: String?
    public var prompt: String?
    public var backend: String?
    public var durationSec: Double?

    public init(
        wavPath: String,
        host: String = "127.0.0.1",
        port: UInt16,
        language: String? = nil,
        prompt: String? = nil,
        backend: String? = "whispercpp-metal",
        durationSec: Double? = nil
    ) {
        self.wavPath = wavPath
        self.host = host
        self.port = port
        self.language = language
        self.prompt = prompt
        self.backend = backend
        self.durationSec = durationSec
    }
}

public struct SttWordSegmentDTO: Codable, Equatable, Sendable {
    public let id: String
    public let text: String
    public let startSec: Double
    public let endSec: Double
    public let confidence: Double?
}

public struct SttPhraseSegmentDTO: Codable, Equatable, Sendable {
    public let id: String
    public let startSec: Double
    public let endSec: Double
    public let text: String
    public let words: [SttWordSegmentDTO]
    public let confidence: Double?
}

public struct SttTranscribeResponseDTO: Codable, Equatable, Sendable {
    public let assetPath: String
    public let detectedLanguage: String?
    public let segments: [SttPhraseSegmentDTO]
}

// MARK: - Canonical Style Math, Output Format & Coalesced Timeline Pills DTOs

public struct GradientStopsDTO: Codable, Equatable, Sendable {
    public let angleDeg: Float
    public let startRgb: UInt32
    public let endRgb: UInt32
}

public struct NativeFormatEntryDTO: Codable, Equatable, Sendable {
    public let token: String
    public let ratio: Double
    public let width: UInt32
    public let height: UInt32
    public let clipCount: Int
}

public enum FormatFillAvailabilityDTO: String, Codable, Equatable, Sendable {
    case none
    case mixed
    case layout
    case frame
    case available

    public var isAvailable: Bool { self == .available }
}

public struct OutputFormatInfoDTO: Codable, Equatable, Sendable {
    public let nativeFormats: [NativeFormatEntryDTO]
    public let autoDims: [UInt32]?
    public let formatFillAvailability: FormatFillAvailabilityDTO
    public let isAutoAvailable: Bool
}

public struct RegionPillDTO: Codable, Equatable, Sendable {
    public let start: Double
    public let end: Double
    public let ids: [String]
    public let identity: String
}

public struct TrimPillDTO: Codable, Equatable, Sendable {
    public let start: Double
    public let end: Double
    public let ids: [String]
}

public struct SpeedPillDTO: Codable, Equatable, Sendable {
    public let start: Double
    public let end: Double
    public let ids: [String]
    public let identity: String
}

public struct TimelinePillsDTO: Codable, Equatable, Sendable {
    public let zooms: [RegionPillDTO]
    public let annotations: [RegionPillDTO]
    public let layouts: [RegionPillDTO]
    public let trims: [TrimPillDTO]
    public let speeds: [SpeedPillDTO]
    public let coalesceEpsilonSec: Double
}
