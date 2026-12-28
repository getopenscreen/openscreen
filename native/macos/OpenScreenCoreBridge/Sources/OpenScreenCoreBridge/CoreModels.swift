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

/// Canonical timeline marker DTO matching `openscreen_core::markers::AxcutTimelineMarker` (PR #1575).
public struct AxcutTimelineMarkerDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var assetId: String
    public var tMs: Double
    public var label: String?
    public var color: String?

    public init(
        id: String,
        assetId: String,
        tMs: Double,
        label: String? = nil,
        color: String? = nil
    ) {
        self.id = id
        self.assetId = assetId
        self.tMs = tMs
        self.label = label
        self.color = color
    }
}

public typealias AxcutTimelineMarker = AxcutTimelineMarkerDTO

// MARK: - Unified ACP Chat Runtime (`os_app_acp_*`) DTOs

public enum AcpSandboxKindDTO: String, Codable, Equatable, Sendable {
    case none
    case flatpak
    case snap
    case macAppSandbox
    case windowsStore

    public var blocksHostHarnesses: Bool {
        self == .flatpak || self == .snap || self == .macAppSandbox
    }
}

public enum AcpDetectionSourceDTO: String, Codable, Equatable, Sendable {
    case managedInstall
    case nativeBinary
    case npxAdapter
    case customPath
}

public enum AcpHarnessStatusDTO: Codable, Equatable, Sendable {
    case ready(
        command: String,
        args: [String],
        resolvedPath: String,
        adapterPath: String?,
        source: AcpDetectionSourceDTO
    )
    case missingAdapter(
        agentBinaryPath: String,
        missingDetail: String,
        installHint: String
    )
    case notInstalled(
        installStepsForOs: [String],
        supportsManagedDownload: Bool
    )
    case sandboxBlocked(
        reason: String,
        suggestExternalMcpHttp: Bool
    )

    public var isReady: Bool {
        if case .ready = self { return true }
        return false
    }

    private enum CodingKeys: String, CodingKey {
        case status
        case command
        case args
        case resolvedPath
        case adapterPath
        case source
        case agentBinaryPath
        case missingDetail
        case installHint
        case installStepsForOs
        case supportsManagedDownload
        case reason
        case suggestExternalMcpHttp
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let status = try c.decode(String.self, forKey: .status)
        switch status {
        case "ready":
            self = .ready(
                command: try c.decode(String.self, forKey: .command),
                args: try c.decodeIfPresent([String].self, forKey: .args) ?? [],
                resolvedPath: try c.decode(String.self, forKey: .resolvedPath),
                adapterPath: try c.decodeIfPresent(String.self, forKey: .adapterPath),
                source: try c.decode(AcpDetectionSourceDTO.self, forKey: .source)
            )
        case "missingAdapter":
            self = .missingAdapter(
                agentBinaryPath: try c.decode(String.self, forKey: .agentBinaryPath),
                missingDetail: try c.decode(String.self, forKey: .missingDetail),
                installHint: try c.decode(String.self, forKey: .installHint)
            )
        case "notInstalled":
            self = .notInstalled(
                installStepsForOs: try c.decodeIfPresent([String].self, forKey: .installStepsForOs) ?? [],
                supportsManagedDownload: try c.decodeIfPresent(Bool.self, forKey: .supportsManagedDownload) ?? false
            )
        case "sandboxBlocked":
            self = .sandboxBlocked(
                reason: try c.decode(String.self, forKey: .reason),
                suggestExternalMcpHttp: try c.decodeIfPresent(Bool.self, forKey: .suggestExternalMcpHttp) ?? true
            )
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .status,
                in: c,
                debugDescription: "Unknown AcpHarnessStatusDTO status '\(status)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .ready(command, args, resolvedPath, adapterPath, source):
            try c.encode("ready", forKey: .status)
            try c.encode(command, forKey: .command)
            try c.encode(args, forKey: .args)
            try c.encode(resolvedPath, forKey: .resolvedPath)
            try c.encodeIfPresent(adapterPath, forKey: .adapterPath)
            try c.encode(source, forKey: .source)
        case let .missingAdapter(agentBinaryPath, missingDetail, installHint):
            try c.encode("missingAdapter", forKey: .status)
            try c.encode(agentBinaryPath, forKey: .agentBinaryPath)
            try c.encode(missingDetail, forKey: .missingDetail)
            try c.encode(installHint, forKey: .installHint)
        case let .notInstalled(installStepsForOs, supportsManagedDownload):
            try c.encode("notInstalled", forKey: .status)
            try c.encode(installStepsForOs, forKey: .installStepsForOs)
            try c.encode(supportsManagedDownload, forKey: .supportsManagedDownload)
        case let .sandboxBlocked(reason, suggestExternalMcpHttp):
            try c.encode("sandboxBlocked", forKey: .status)
            try c.encode(reason, forKey: .reason)
            try c.encode(suggestExternalMcpHttp, forKey: .suggestExternalMcpHttp)
        }
    }
}

public struct AcpHarnessConfigDTO: Codable, Equatable, Sendable {
    public var harnessId: String?
    public var useFalWithOpencode: Bool
    public var modelId: String?
    public var modeId: String?
    public var customCommand: String?
    public var customArgs: [String]
    public var managedOpencodePath: String?
    public var allowOpenscreenEdits: Bool

    public init(
        harnessId: String? = nil,
        useFalWithOpencode: Bool = false,
        modelId: String? = nil,
        modeId: String? = nil,
        customCommand: String? = nil,
        customArgs: [String] = [],
        managedOpencodePath: String? = nil,
        allowOpenscreenEdits: Bool = false
    ) {
        self.harnessId = harnessId
        self.useFalWithOpencode = useFalWithOpencode
        self.modelId = modelId
        self.modeId = modeId
        self.customCommand = customCommand
        self.customArgs = customArgs
        self.managedOpencodePath = managedOpencodePath
        self.allowOpenscreenEdits = allowOpenscreenEdits
    }
}

public struct AcpHarnessEntryDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let label: String
    public let tagline: String
    public let status: AcpHarnessStatusDTO
    public let supportsFalOption: Bool
    public let supportsManagedInstall: Bool
    public let loginCommand: String?
    public let installCommands: [String]

    public init(
        id: String,
        label: String,
        tagline: String,
        status: AcpHarnessStatusDTO,
        supportsFalOption: Bool,
        supportsManagedInstall: Bool,
        loginCommand: String? = nil,
        installCommands: [String] = []
    ) {
        self.id = id
        self.label = label
        self.tagline = tagline
        self.status = status
        self.supportsFalOption = supportsFalOption
        self.supportsManagedInstall = supportsManagedInstall
        self.loginCommand = loginCommand
        self.installCommands = installCommands
    }
}

public struct AcpDetectionSnapshotDTO: Codable, Equatable, Sendable {
    public let sandboxKind: AcpSandboxKindDTO
    public let hasFalKey: Bool
    public let harnesses: [AcpHarnessEntryDTO]

    public init(
        sandboxKind: AcpSandboxKindDTO,
        hasFalKey: Bool,
        harnesses: [AcpHarnessEntryDTO]
    ) {
        self.sandboxKind = sandboxKind
        self.hasFalKey = hasFalKey
        self.harnesses = harnesses
    }
}

public struct AcpRegistryAgentDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let version: String?
    public let description: String?
    public let repository: String?
    public let distributionKind: String
    public let command: String
    public let args: [String]
    public let package: String?

    public init(
        id: String,
        name: String,
        version: String? = nil,
        description: String? = nil,
        repository: String? = nil,
        distributionKind: String,
        command: String,
        args: [String] = [],
        package: String? = nil
    ) {
        self.id = id
        self.name = name
        self.version = version
        self.description = description
        self.repository = repository
        self.distributionKind = distributionKind
        self.command = command
        self.args = args
        self.package = package
    }
}

public struct AcpModelOptionDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let description: String?

    public init(id: String, name: String, description: String? = nil) {
        self.id = id
        self.name = name
        self.description = description
    }
}

public struct AcpModeOptionDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let description: String?

    public init(id: String, name: String, description: String? = nil) {
        self.id = id
        self.name = name
        self.description = description
    }
}

public struct AcpAuthMethodDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let description: String?

    public init(id: String, name: String, description: String? = nil) {
        self.id = id
        self.name = name
        self.description = description
    }
}

public enum AcpPermissionScopeDTO: String, Codable, Equatable, Sendable {
    case openScreenMcpRead
    case openScreenMcpMutation
    case openScreenPaidMedia
    case externalLocalAction

    public var isOpenScreen: Bool { self != .externalLocalAction }
    public var isExternal: Bool { self == .externalLocalAction }
    public var isPaid: Bool { self == .openScreenPaidMedia }
}

public enum AcpPermissionOptionKindDTO: Codable, Equatable, Sendable {
    case allowOnce
    case allowAlways
    case rejectOnce
    case rejectAlways
    case other(String)

    public var isAllow: Bool {
        self == .allowOnce || self == .allowAlways
    }

    public var isReject: Bool {
        self == .rejectOnce || self == .rejectAlways
    }

    private enum OtherKey: String, CodingKey {
        case other
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let raw = try? single.decode(String.self)
        {
            switch raw {
            case "allowOnce": self = .allowOnce
            case "allowAlways": self = .allowAlways
            case "rejectOnce": self = .rejectOnce
            case "rejectAlways": self = .rejectAlways
            default: self = .other(raw)
            }
            return
        }
        let keyed = try decoder.container(keyedBy: OtherKey.self)
        self = .other(try keyed.decode(String.self, forKey: .other))
    }

    public func encode(to encoder: Encoder) throws {
        switch self {
        case .allowOnce:
            var c = encoder.singleValueContainer()
            try c.encode("allowOnce")
        case .allowAlways:
            var c = encoder.singleValueContainer()
            try c.encode("allowAlways")
        case .rejectOnce:
            var c = encoder.singleValueContainer()
            try c.encode("rejectOnce")
        case .rejectAlways:
            var c = encoder.singleValueContainer()
            try c.encode("rejectAlways")
        case let .other(val):
            var c = encoder.container(keyedBy: OtherKey.self)
            try c.encode(val, forKey: .other)
        }
    }
}

public struct AcpPermissionOptionDTO: Codable, Equatable, Identifiable, Sendable {
    public var id: String { optionId }
    public let optionId: String
    public let name: String
    public let kind: AcpPermissionOptionKindDTO

    public init(optionId: String, name: String, kind: AcpPermissionOptionKindDTO) {
        self.optionId = optionId
        self.name = name
        self.kind = kind
    }
}

public struct AcpPlanEntryDTO: Codable, Equatable, Sendable {
    public let content: String
    public let priority: String?
    public let status: String

    public init(content: String, priority: String? = nil, status: String) {
        self.content = content
        self.priority = priority
        self.status = status
    }
}

public enum AcpErrorKindDTO: String, Codable, Equatable, Sendable {
    case authRequired
    case quotaExceeded
    case rateLimited
    case processSpawnFailed
    case processExited
    case protocolError
    case timeout
    case cancelled
    case unknown
}

public enum AcpEventDTO: Codable, Equatable, Sendable {
    case initialized(
        agentName: String,
        agentVersion: String?,
        supportsSystemPrompt: Bool,
        supportsLoadSession: Bool,
        models: [AcpModelOptionDTO],
        modes: [AcpModeOptionDTO],
        authMethods: [AcpAuthMethodDTO]
    )
    case sessionReady(sessionId: String, resumed: Bool)
    case textDelta(text: String)
    case thoughtDelta(text: String)
    case toolCallStart(
        id: String,
        name: String,
        title: String,
        scope: AcpPermissionScopeDTO,
        argsSummary: String?
    )
    case toolCallUpdate(
        id: String,
        status: String,
        resultSummary: String?,
        isError: Bool
    )
    case permissionRequest(
        requestId: String,
        toolName: String,
        title: String,
        description: String?,
        scope: AcpPermissionScopeDTO,
        options: [AcpPermissionOptionDTO]
    )
    case planUpdate(entries: [AcpPlanEntryDTO])
    case turnComplete(stopReason: String)
    case authRequired(
        harnessId: String?,
        message: String,
        loginCommand: String?,
        authMethods: [AcpAuthMethodDTO],
        suggestFalFallback: Bool
    )
    case error(
        code: AcpErrorKindDTO,
        message: String,
        remediation: String?,
        suggestFalFallback: Bool
    )

    private enum CodingKeys: String, CodingKey {
        case kind
        case agentName
        case agentVersion
        case supportsSystemPrompt
        case supportsLoadSession
        case models
        case modes
        case authMethods
        case sessionId
        case resumed
        case text
        case id
        case name
        case title
        case scope
        case argsSummary
        case status
        case resultSummary
        case isError
        case requestId
        case toolName
        case description
        case options
        case entries
        case stopReason
        case harnessId
        case message
        case loginCommand
        case suggestFalFallback
        case code
        case remediation
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "initialized":
            self = .initialized(
                agentName: try c.decode(String.self, forKey: .agentName),
                agentVersion: try c.decodeIfPresent(String.self, forKey: .agentVersion),
                supportsSystemPrompt: try c.decodeIfPresent(Bool.self, forKey: .supportsSystemPrompt) ?? false,
                supportsLoadSession: try c.decodeIfPresent(Bool.self, forKey: .supportsLoadSession) ?? false,
                models: try c.decodeIfPresent([AcpModelOptionDTO].self, forKey: .models) ?? [],
                modes: try c.decodeIfPresent([AcpModeOptionDTO].self, forKey: .modes) ?? [],
                authMethods: try c.decodeIfPresent([AcpAuthMethodDTO].self, forKey: .authMethods) ?? []
            )
        case "sessionReady":
            self = .sessionReady(
                sessionId: try c.decode(String.self, forKey: .sessionId),
                resumed: try c.decodeIfPresent(Bool.self, forKey: .resumed) ?? false
            )
        case "textDelta":
            self = .textDelta(text: try c.decode(String.self, forKey: .text))
        case "thoughtDelta":
            self = .thoughtDelta(text: try c.decode(String.self, forKey: .text))
        case "toolCallStart":
            self = .toolCallStart(
                id: try c.decode(String.self, forKey: .id),
                name: try c.decode(String.self, forKey: .name),
                title: try c.decode(String.self, forKey: .title),
                scope: try c.decode(AcpPermissionScopeDTO.self, forKey: .scope),
                argsSummary: try c.decodeIfPresent(String.self, forKey: .argsSummary)
            )
        case "toolCallUpdate":
            self = .toolCallUpdate(
                id: try c.decode(String.self, forKey: .id),
                status: try c.decode(String.self, forKey: .status),
                resultSummary: try c.decodeIfPresent(String.self, forKey: .resultSummary),
                isError: try c.decodeIfPresent(Bool.self, forKey: .isError) ?? false
            )
        case "permissionRequest":
            self = .permissionRequest(
                requestId: try c.decode(String.self, forKey: .requestId),
                toolName: try c.decode(String.self, forKey: .toolName),
                title: try c.decode(String.self, forKey: .title),
                description: try c.decodeIfPresent(String.self, forKey: .description),
                scope: try c.decode(AcpPermissionScopeDTO.self, forKey: .scope),
                options: try c.decodeIfPresent([AcpPermissionOptionDTO].self, forKey: .options) ?? []
            )
        case "planUpdate":
            self = .planUpdate(entries: try c.decodeIfPresent([AcpPlanEntryDTO].self, forKey: .entries) ?? [])
        case "turnComplete":
            self = .turnComplete(stopReason: try c.decode(String.self, forKey: .stopReason))
        case "authRequired":
            self = .authRequired(
                harnessId: try c.decodeIfPresent(String.self, forKey: .harnessId),
                message: try c.decode(String.self, forKey: .message),
                loginCommand: try c.decodeIfPresent(String.self, forKey: .loginCommand),
                authMethods: try c.decodeIfPresent([AcpAuthMethodDTO].self, forKey: .authMethods) ?? [],
                suggestFalFallback: try c.decodeIfPresent(Bool.self, forKey: .suggestFalFallback) ?? true
            )
        case "error":
            self = .error(
                code: try c.decode(AcpErrorKindDTO.self, forKey: .code),
                message: try c.decode(String.self, forKey: .message),
                remediation: try c.decodeIfPresent(String.self, forKey: .remediation),
                suggestFalFallback: try c.decodeIfPresent(Bool.self, forKey: .suggestFalFallback) ?? false
            )
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown AcpEventDTO kind '\(kind)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .initialized(agentName, agentVersion, supportsSystemPrompt, supportsLoadSession, models, modes, authMethods):
            try c.encode("initialized", forKey: .kind)
            try c.encode(agentName, forKey: .agentName)
            try c.encodeIfPresent(agentVersion, forKey: .agentVersion)
            try c.encode(supportsSystemPrompt, forKey: .supportsSystemPrompt)
            try c.encode(supportsLoadSession, forKey: .supportsLoadSession)
            try c.encode(models, forKey: .models)
            try c.encode(modes, forKey: .modes)
            try c.encode(authMethods, forKey: .authMethods)
        case let .sessionReady(sessionId, resumed):
            try c.encode("sessionReady", forKey: .kind)
            try c.encode(sessionId, forKey: .sessionId)
            try c.encode(resumed, forKey: .resumed)
        case let .textDelta(text):
            try c.encode("textDelta", forKey: .kind)
            try c.encode(text, forKey: .text)
        case let .thoughtDelta(text):
            try c.encode("thoughtDelta", forKey: .kind)
            try c.encode(text, forKey: .text)
        case let .toolCallStart(id, name, title, scope, argsSummary):
            try c.encode("toolCallStart", forKey: .kind)
            try c.encode(id, forKey: .id)
            try c.encode(name, forKey: .name)
            try c.encode(title, forKey: .title)
            try c.encode(scope, forKey: .scope)
            try c.encodeIfPresent(argsSummary, forKey: .argsSummary)
        case let .toolCallUpdate(id, status, resultSummary, isError):
            try c.encode("toolCallUpdate", forKey: .kind)
            try c.encode(id, forKey: .id)
            try c.encode(status, forKey: .status)
            try c.encodeIfPresent(resultSummary, forKey: .resultSummary)
            try c.encode(isError, forKey: .isError)
        case let .permissionRequest(requestId, toolName, title, description, scope, options):
            try c.encode("permissionRequest", forKey: .kind)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(toolName, forKey: .toolName)
            try c.encode(title, forKey: .title)
            try c.encodeIfPresent(description, forKey: .description)
            try c.encode(scope, forKey: .scope)
            try c.encode(options, forKey: .options)
        case let .planUpdate(entries):
            try c.encode("planUpdate", forKey: .kind)
            try c.encode(entries, forKey: .entries)
        case let .turnComplete(stopReason):
            try c.encode("turnComplete", forKey: .kind)
            try c.encode(stopReason, forKey: .stopReason)
        case let .authRequired(harnessId, message, loginCommand, authMethods, suggestFalFallback):
            try c.encode("authRequired", forKey: .kind)
            try c.encodeIfPresent(harnessId, forKey: .harnessId)
            try c.encode(message, forKey: .message)
            try c.encodeIfPresent(loginCommand, forKey: .loginCommand)
            try c.encode(authMethods, forKey: .authMethods)
            try c.encode(suggestFalFallback, forKey: .suggestFalFallback)
        case let .error(code, message, remediation, suggestFalFallback):
            try c.encode("error", forKey: .kind)
            try c.encode(code, forKey: .code)
            try c.encode(message, forKey: .message)
            try c.encodeIfPresent(remediation, forKey: .remediation)
            try c.encode(suggestFalFallback, forKey: .suggestFalFallback)
        }
    }
}

public struct AcpProjectContextSummaryDTO: Codable, Equatable, Sendable {
    public var projectTitle: String
    public var durationSec: Double
    public var clipCount: Int
    public var trackCount: Int
    public var allowEdits: Bool
    public var hasTranscript: Bool
    public var mcpServerName: String
    public var alwaysInjectFirstTurnHeader: Bool

    public init(
        projectTitle: String,
        durationSec: Double,
        clipCount: Int,
        trackCount: Int,
        allowEdits: Bool = true,
        hasTranscript: Bool = false,
        mcpServerName: String = "openscreen",
        alwaysInjectFirstTurnHeader: Bool = true
    ) {
        self.projectTitle = projectTitle
        self.durationSec = durationSec
        self.clipCount = clipCount
        self.trackCount = trackCount
        self.allowEdits = allowEdits
        self.hasTranscript = hasTranscript
        self.mcpServerName = mcpServerName
        self.alwaysInjectFirstTurnHeader = alwaysInjectFirstTurnHeader
    }
}

public struct AcpConnectRequestDTO: Codable, Equatable, Sendable {
    public var harnessId: String?
    public var useFalWithOpencode: Bool
    public var falApiKey: String?
    public var modelId: String?
    public var modeId: String?
    public var customCommand: String?
    public var customArgs: [String]
    public var extraEnv: [String: String]
    public var cwd: String?
    public var resumeSessionId: String?
    public var projectContext: AcpProjectContextSummaryDTO?
    public var allowOpenscreenEdits: Bool

    public init(
        harnessId: String? = nil,
        useFalWithOpencode: Bool = false,
        falApiKey: String? = nil,
        modelId: String? = nil,
        modeId: String? = nil,
        customCommand: String? = nil,
        customArgs: [String] = [],
        extraEnv: [String: String] = [:],
        cwd: String? = nil,
        resumeSessionId: String? = nil,
        projectContext: AcpProjectContextSummaryDTO? = nil,
        allowOpenscreenEdits: Bool = true
    ) {
        self.harnessId = harnessId
        self.useFalWithOpencode = useFalWithOpencode
        self.falApiKey = falApiKey
        self.modelId = modelId
        self.modeId = modeId
        self.customCommand = customCommand
        self.customArgs = customArgs
        self.extraEnv = extraEnv
        self.cwd = cwd
        self.resumeSessionId = resumeSessionId
        self.projectContext = projectContext
        self.allowOpenscreenEdits = allowOpenscreenEdits
    }
}

public struct AcpConnectOutcomeDTO: Codable, Equatable, Sendable {
    public let sessionId: String
    public let resumed: Bool
    public let agentName: String
    public let agentVersion: String?
    public let supportsSystemPrompt: Bool
    public let models: [AcpModelOptionDTO]
    public let modes: [AcpModeOptionDTO]
    public let authMethods: [AcpAuthMethodDTO]
    public let mcpUrl: String
}

public struct AcpPromptRequestDTO: Codable, Equatable, Sendable {
    public var text: String
    public var projectContext: AcpProjectContextSummaryDTO?
    public var resumeSummary: String?

    public init(
        text: String,
        projectContext: AcpProjectContextSummaryDTO? = nil,
        resumeSummary: String? = nil
    ) {
        self.text = text
        self.projectContext = projectContext
        self.resumeSummary = resumeSummary
    }
}

public struct AcpPermissionResponseDTO: Codable, Equatable, Sendable {
    public var requestId: String
    public var optionId: String?
    public var allow: Bool

    public init(requestId: String, optionId: String? = nil, allow: Bool) {
        self.requestId = requestId
        self.optionId = optionId
        self.allow = allow
    }
}

public enum PersistedChatEntryDTO: Codable, Equatable, Sendable {
    case text(role: String, text: String, createdAt: String?)
    case thinking(summary: String, collapsed: Bool)
    case toolCall(
        id: String,
        name: String,
        title: String,
        scope: AcpPermissionScopeDTO,
        status: String,
        argsSummary: String?,
        resultSummary: String?,
        isError: Bool
    )

    private enum CodingKeys: String, CodingKey {
        case kind
        case role
        case text
        case createdAt
        case summary
        case collapsed
        case id
        case name
        case title
        case scope
        case status
        case argsSummary
        case resultSummary
        case isError
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "text":
            self = .text(
                role: try c.decode(String.self, forKey: .role),
                text: try c.decode(String.self, forKey: .text),
                createdAt: try c.decodeIfPresent(String.self, forKey: .createdAt)
            )
        case "thinking":
            self = .thinking(
                summary: try c.decode(String.self, forKey: .summary),
                collapsed: try c.decodeIfPresent(Bool.self, forKey: .collapsed) ?? true
            )
        case "toolCall":
            self = .toolCall(
                id: try c.decode(String.self, forKey: .id),
                name: try c.decode(String.self, forKey: .name),
                title: try c.decode(String.self, forKey: .title),
                scope: try c.decode(AcpPermissionScopeDTO.self, forKey: .scope),
                status: try c.decode(String.self, forKey: .status),
                argsSummary: try c.decodeIfPresent(String.self, forKey: .argsSummary),
                resultSummary: try c.decodeIfPresent(String.self, forKey: .resultSummary),
                isError: try c.decodeIfPresent(Bool.self, forKey: .isError) ?? false
            )
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: c,
                debugDescription: "Unknown PersistedChatEntryDTO kind '\(kind)'"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .text(role, text, createdAt):
            try c.encode("text", forKey: .kind)
            try c.encode(role, forKey: .role)
            try c.encode(text, forKey: .text)
            try c.encodeIfPresent(createdAt, forKey: .createdAt)
        case let .thinking(summary, collapsed):
            try c.encode("thinking", forKey: .kind)
            try c.encode(summary, forKey: .summary)
            try c.encode(collapsed, forKey: .collapsed)
        case let .toolCall(id, name, title, scope, status, argsSummary, resultSummary, isError):
            try c.encode("toolCall", forKey: .kind)
            try c.encode(id, forKey: .id)
            try c.encode(name, forKey: .name)
            try c.encode(title, forKey: .title)
            try c.encode(scope, forKey: .scope)
            try c.encode(status, forKey: .status)
            try c.encodeIfPresent(argsSummary, forKey: .argsSummary)
            try c.encodeIfPresent(resultSummary, forKey: .resultSummary)
            try c.encode(isError, forKey: .isError)
        }
    }
}

// MARK: - Transport Clock, Audio Silence Detection & Viewport Waveforms (`#1806`, `#1721`, `#1715`)

public enum TransportClockModeDTO: String, Codable, Equatable, Sendable {
    case timeline
    case output

    public var toggled: TransportClockModeDTO {
        self == .timeline ? .output : .timeline
    }

    public var isOutput: Bool {
        self == .output
    }
}

public struct TransportClockReadoutDTO: Codable, Equatable, Sendable {
    public let mode: TransportClockModeDTO
    public let shownCurrentSec: Double
    public let shownTotalSec: Double
    public let rawCurrentSec: Double
    public let rawTotalSec: Double
    public let outputCurrentSec: Double
    public let outputTotalSec: Double

    public init(
        mode: TransportClockModeDTO,
        shownCurrentSec: Double,
        shownTotalSec: Double,
        rawCurrentSec: Double,
        rawTotalSec: Double,
        outputCurrentSec: Double,
        outputTotalSec: Double
    ) {
        self.mode = mode
        self.shownCurrentSec = shownCurrentSec
        self.shownTotalSec = shownTotalSec
        self.rawCurrentSec = rawCurrentSec
        self.rawTotalSec = rawTotalSec
        self.outputCurrentSec = outputCurrentSec
        self.outputTotalSec = outputTotalSec
    }
}

public struct AudioSilenceCutDTO: Codable, Equatable, Sendable {
    public let assetId: String
    public let clipId: String?
    public let startSec: Double
    public let endSec: Double
    public let reason: String

    public init(
        assetId: String,
        clipId: String?,
        startSec: Double,
        endSec: Double,
        reason: String = "silence"
    ) {
        self.assetId = assetId
        self.clipId = clipId
        self.startSec = startSec
        self.endSec = endSec
        self.reason = reason
    }
}

public struct AudioSilenceScanResultDTO: Codable, Equatable, Sendable {
    public let cuts: [AudioSilenceCutDTO]
    public let totalCutSec: Double
    public let scannedAssets: Int
    public let audioAssetsFound: Int
    public let skippedReason: String?

    public init(
        cuts: [AudioSilenceCutDTO] = [],
        totalCutSec: Double = 0,
        scannedAssets: Int = 0,
        audioAssetsFound: Int = 0,
        skippedReason: String? = nil
    ) {
        self.cuts = cuts
        self.totalCutSec = totalCutSec
        self.scannedAssets = scannedAssets
        self.audioAssetsFound = audioAssetsFound
        self.skippedReason = skippedReason
    }
}

public struct ClipWaveDTO: Codable, Equatable, Sendable {
    public let clipId: String
    public let levels: [Double]
    public let others: [Double]
    public let startFrac: Double
    public let endFrac: Double
    public let samplesPerSec: Double

    enum CodingKeys: String, CodingKey {
        case clipId, levels, others, startFrac, endFrac, samplesPerSec
    }

    public init(
        clipId: String,
        levels: [Double],
        others: [Double] = [],
        startFrac: Double = 0.0,
        endFrac: Double = 1.0,
        samplesPerSec: Double = 0.0
    ) {
        self.clipId = clipId
        self.levels = levels
        self.others = others
        self.startFrac = startFrac
        self.endFrac = endFrac
        self.samplesPerSec = samplesPerSec
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.clipId = try c.decode(String.self, forKey: .clipId)
        self.levels = try c.decode([Double].self, forKey: .levels)
        self.others = try c.decodeIfPresent([Double].self, forKey: .others) ?? []
        self.startFrac = try c.decodeIfPresent(Double.self, forKey: .startFrac) ?? 0.0
        self.endFrac = try c.decodeIfPresent(Double.self, forKey: .endFrac) ?? 1.0
        self.samplesPerSec = try c.decodeIfPresent(Double.self, forKey: .samplesPerSec) ?? 0.0
    }
}
