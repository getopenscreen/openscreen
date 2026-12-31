import COpenScreenApp
import COpenScreenCore
import Foundation

// MARK: - Opt-in Performance Telemetry (`os_perf_*`)

/// Thread-safe zero-overhead wrapper around `openscreen_core::perf_telemetry::PerfTelemetry`.
public final class OpenScreenPerfTelemetry: @unchecked Sendable {
    internal let handle: OpaquePointer

    public static func fromEnvironment() -> OpenScreenPerfTelemetry {
        OpenScreenPerfTelemetry(handle: os_perf_create_from_env())
    }

    public static func withLogPath(_ url: URL) -> OpenScreenPerfTelemetry {
        let path = url.path
        let ptr: OpaquePointer = path.withCString { cstr in
            os_perf_create_with_path(cstr, path.utf8.count)
        }
        return OpenScreenPerfTelemetry(handle: ptr)
    }

    internal init(handle: OpaquePointer) {
        self.handle = handle
    }

    deinit {
        os_perf_destroy(handle)
    }

    public var isEnabled: Bool {
        os_perf_is_enabled(handle)
    }

    public func recordUIFrame(
        frameMs: Double,
        playing: Bool,
        scrubbing: Bool,
        timelineSec: Double,
        mouseToPresentMs: Double = -1.0
    ) {
        os_perf_record_ui_frame(handle, frameMs, playing, scrubbing, timelineSec, mouseToPresentMs)
    }

    public func recordA11ySync(duringScrub: Bool) {
        os_perf_record_a11y_sync(handle, duringScrub)
    }

    public func recordVideoDecode(
        decodeMs: Double,
        cacheHit: Bool,
        keyframePreview: Bool,
        isHardware: Bool? = true,
        backend: String? = "videotoolbox"
    ) {
        let hwFlag: Int8
        if let isHardware {
            hwFlag = isHardware ? 1 : 0
        } else {
            hwFlag = -1
        }
        if let backend, !backend.isEmpty {
            backend.withCString { cstr in
                os_perf_record_video_decode(handle, decodeMs, cacheHit, keyframePreview, hwFlag, cstr, backend.utf8.count)
            }
        } else {
            os_perf_record_video_decode(handle, decodeMs, cacheHit, keyframePreview, hwFlag, nil, 0)
        }
    }

    public func flush() {
        os_perf_flush(handle)
    }

    public func reportJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_perf_report_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    public func report() throws -> PerfSummaryReportDTO {
        let json = try reportJSON()
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(PerfSummaryReportDTO.self, from: data)
    }
}

// MARK: - Lock-Free Single Master Playback Clock (`os_clock_*`)

/// Thread-safe lock-free playback clock backed by `openscreen_core::audio_live::AtomicPlaybackClock`.
public final class OpenScreenPlaybackClock: @unchecked Sendable {
    internal let handle: OpaquePointer

    public init() {
        self.handle = os_clock_create()
    }

    deinit {
        os_clock_destroy(handle)
    }

    public var isAudioActive: Bool {
        get { os_clock_is_audio_active(handle) }
        set { os_clock_set_audio_active(handle, newValue) }
    }

    public func requestSeek(to sec: Double) {
        os_clock_request_seek(handle, sec)
    }

    public func setPlaying(_ playing: Bool, currentSec: Double) {
        os_clock_set_playing(handle, playing, currentSec)
    }

    public func publishAudioState(
        heardSec: Double,
        writtenSec: Double,
        effectiveRate: Double,
        playing: Bool
    ) {
        os_clock_publish_audio_state(handle, heardSec, writtenSec, effectiveRate, playing)
    }

    public func readHeardState() throws -> (heardSec: Double, playing: Bool) {
        var heard: Double = 0
        var playing: Bool = false
        try checkStatus(os_clock_read_heard_state(handle, &heard, &playing))
        return (heard, playing)
    }
}

// MARK: - Embedded Loopback MCP HTTP/JSON-RPC Server (`os_app_mcp_*`)

public typealias McpLiveSnapshotCallback = @convention(c) (UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?
public typealias McpLiveApplyCallback = @convention(c) (
    UnsafeMutableRawPointer?,
    UInt64,
    UnsafePointer<CChar>?,
    UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>?
public typealias McpLiveCaptureCallback = @convention(c) (
    UnsafeMutableRawPointer?,
    UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>?
public typealias McpLiveFreeStringCallback = @convention(c) (UnsafeMutablePointer<CChar>?) -> Void

public final class OpenScreenMcpRuntime: @unchecked Sendable {
    internal let handle: OpaquePointer

    public init(projectsDirectory: URL? = nil) {
        if let path = projectsDirectory?.path, !path.isEmpty {
            self.handle = path.withCString { cstr in
                os_app_mcp_create(cstr, path.utf8.count)
            }
        } else {
            self.handle = os_app_mcp_create(nil, 0)
        }
    }

    deinit {
        os_app_mcp_destroy(handle)
    }

    @discardableResult
    public func apply(settings: McpSettingsDTO, token: String) throws -> McpRuntimeStatusDTO {
        let cfgData = try bridgeEncoder.encode(settings)
        guard let cfgJSON = String(data: cfgData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try cfgJSON.withCString { cfgPtr in
            try token.withCString { tokPtr in
                try checkStatus(
                    os_app_mcp_apply_json(
                        handle,
                        cfgPtr,
                        cfgJSON.utf8.count,
                        tokPtr,
                        token.utf8.count,
                        &owned
                    )
                )
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(McpRuntimeStatusDTO.self, from: data)
    }

    public func status() throws -> McpRuntimeStatusDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_mcp_status_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(McpRuntimeStatusDTO.self, from: data)
    }

    public func stop() {
        os_app_mcp_stop(handle)
    }

    public func setLiveHost(
        context: UnsafeMutableRawPointer?,
        snapshot: McpLiveSnapshotCallback?,
        apply: McpLiveApplyCallback?,
        capture: McpLiveCaptureCallback? = nil,
        freeString: McpLiveFreeStringCallback?
    ) throws {
        try checkStatus(
            os_app_mcp_set_live_host(handle, context, snapshot, apply, capture, freeString)
        )
    }

    public func clearLiveHost() {
        _ = os_app_mcp_set_live_host(handle, nil, nil, nil, nil, nil)
    }

    public func startAppChannel(configDirectory: URL? = nil) throws {
        if let path = configDirectory?.path, !path.isEmpty {
            try path.withCString { ptr in
                try checkStatus(os_app_mcp_start_app_channel(handle, ptr, path.utf8.count))
            }
        } else {
            try checkStatus(os_app_mcp_start_app_channel(handle, nil, 0))
        }
    }

    public func stopAppChannel() {
        os_app_mcp_stop_app_channel(handle)
    }
}

// MARK: - Unified ACP Chat Runtime (`os_app_acp_*`)

/// Thread-safe Swift wrapper around `OsAcpController` backed by Rust `AcpChatController`
/// and wired directly to `OpenScreenMcpRuntime`'s live editor/capture hosts.
public final class OpenScreenAcpRuntime: @unchecked Sendable {
    internal let handle: OpaquePointer
    private let mcpRuntime: OpenScreenMcpRuntime?

    public init(mcpRuntime: OpenScreenMcpRuntime? = nil, configDirectory: URL? = nil) {
        self.mcpRuntime = mcpRuntime
        let mcpHandle = mcpRuntime?.handle
        if let path = configDirectory?.path, !path.isEmpty {
            self.handle = path.withCString { cstr in
                os_app_acp_create(mcpHandle, cstr, path.utf8.count)
            }
        } else {
            self.handle = os_app_acp_create(mcpHandle, nil, 0)
        }
    }

    deinit {
        os_app_acp_destroy(handle)
    }

    public static func detectHarnesses(
        configDir: URL? = nil,
        hasFalKey: Bool
    ) throws -> AcpDetectionSnapshotDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        if let path = configDir?.path, !path.isEmpty {
            try path.withCString { ptr in
                try checkStatus(
                    os_app_acp_detect_harnesses_json(ptr, path.utf8.count, hasFalKey, &owned)
                )
            }
        } else {
            try checkStatus(os_app_acp_detect_harnesses_json(nil, 0, hasFalKey, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(AcpDetectionSnapshotDTO.self, from: data)
    }

    public static func loadConfig(configDir: URL? = nil) throws -> AcpHarnessConfigDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        if let path = configDir?.path, !path.isEmpty {
            try path.withCString { ptr in
                try checkStatus(os_app_acp_load_config_json(ptr, path.utf8.count, &owned))
            }
        } else {
            try checkStatus(os_app_acp_load_config_json(nil, 0, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(AcpHarnessConfigDTO.self, from: data)
    }

    public static func saveConfig(
        _ config: AcpHarnessConfigDTO,
        configDir: URL? = nil
    ) throws {
        let payload = try bridgeEncoder.encode(config)
        guard let raw = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        try raw.withCString { rawPtr in
            if let path = configDir?.path, !path.isEmpty {
                try path.withCString { dirPtr in
                    try checkStatus(
                        os_app_acp_save_config_json(
                            dirPtr,
                            path.utf8.count,
                            rawPtr,
                            raw.utf8.count
                        )
                    )
                }
            } else {
                try checkStatus(os_app_acp_save_config_json(nil, 0, rawPtr, raw.utf8.count))
            }
        }
    }

    public static func fetchRegistry() throws -> [AcpRegistryAgentDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_acp_fetch_registry_json(&owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([AcpRegistryAgentDTO].self, from: data)
    }

    public static func installManagedOpenCode(configDir: URL? = nil) throws -> URL {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        if let path = configDir?.path, !path.isEmpty {
            try path.withCString { ptr in
                try checkStatus(os_app_acp_install_opencode(ptr, path.utf8.count, &owned))
            }
        } else {
            try checkStatus(os_app_acp_install_opencode(nil, 0, &owned))
        }
        return URL(fileURLWithPath: consumeOwnedString(owned))
    }

    public func connect(request: AcpConnectRequestDTO) throws -> AcpConnectOutcomeDTO {
        let payload = try bridgeEncoder.encode(request)
        guard let reqJSON = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try reqJSON.withCString { ptr in
            try checkStatus(os_app_acp_connect_json(handle, ptr, reqJSON.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(AcpConnectOutcomeDTO.self, from: data)
    }

    public func sendPrompt(request: AcpPromptRequestDTO) throws {
        let payload = try bridgeEncoder.encode(request)
        guard let reqJSON = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        try reqJSON.withCString { ptr in
            try checkStatus(os_app_acp_prompt_json(handle, ptr, reqJSON.utf8.count))
        }
    }

    public func sendPrompt(
        text: String,
        projectContext: AcpProjectContextSummaryDTO? = nil,
        resumeSummary: String? = nil
    ) throws {
        try sendPrompt(
            request: AcpPromptRequestDTO(
                text: text,
                projectContext: projectContext,
                resumeSummary: resumeSummary
            )
        )
    }

    public func cancel() throws {
        try checkStatus(os_app_acp_cancel(handle))
    }

    public func respondPermission(
        requestId: String,
        optionId: String? = nil,
        allow: Bool
    ) throws {
        let resp = AcpPermissionResponseDTO(
            requestId: requestId,
            optionId: optionId,
            allow: allow
        )
        let payload = try bridgeEncoder.encode(resp)
        guard let raw = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        try raw.withCString { ptr in
            try checkStatus(os_app_acp_respond_permission_json(handle, ptr, raw.utf8.count))
        }
    }

    public func setModel(_ modelId: String) throws {
        try modelId.withCString { ptr in
            try checkStatus(os_app_acp_set_model_json(handle, ptr, modelId.utf8.count))
        }
    }

    public func setMode(_ modeId: String) throws {
        try modeId.withCString { ptr in
            try checkStatus(os_app_acp_set_mode_json(handle, ptr, modeId.utf8.count))
        }
    }

    public func pollEvents() throws -> [AcpEventDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_acp_poll_events_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([AcpEventDTO].self, from: data)
    }

    public func disconnect() {
        os_app_acp_disconnect(handle)
    }
}

// MARK: - Zero-Server Sharing Async Upload Job (`os_app_share_job_*`)

/// Thread-safe Swift wrapper around `OsShareJob*` backed by Rust `openscreen_app::sharing`.
/// macOS keeps 100% of tokens in `KeychainSecretStore`, passing a snapshot map into `init`
/// and persisting `updatedVault` / purging `deletedVaultKeys` once `poll()` finishes.
public final class OpenScreenShareJob: @unchecked Sendable {
    internal let handle: OpaquePointer

    public init(
        configDir: URL? = nil,
        vault: [String: String],
        request: ShareJobRequestDTO
    ) throws {
        let vaultData = try bridgeEncoder.encode(vault)
        let reqData = try bridgeEncoder.encode(request)
        guard let vaultJSON = String(data: vaultData, encoding: .utf8),
              let reqJSON = String(data: reqData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var rawHandle: OpaquePointer?
        try vaultJSON.withCString { vaultPtr in
            try reqJSON.withCString { reqPtr in
                if let dir = configDir?.path, !dir.isEmpty {
                    try dir.withCString { dirPtr in
                        try checkStatus(
                            os_app_share_job_start(
                                dirPtr, dir.utf8.count,
                                vaultPtr, vaultJSON.utf8.count,
                                reqPtr, reqJSON.utf8.count,
                                &rawHandle
                            )
                        )
                    }
                } else {
                    try checkStatus(
                        os_app_share_job_start(
                            nil, 0,
                            vaultPtr, vaultJSON.utf8.count,
                            reqPtr, reqJSON.utf8.count,
                            &rawHandle
                        )
                    )
                }
            }
        }
        guard let rawHandle else {
            throw OpenScreenCoreError.status(
                code: Internal,
                message: "os_app_share_job_start returned null handle"
            )
        }
        self.handle = rawHandle
    }

    deinit {
        os_app_share_job_destroy(handle)
    }

    public func poll() throws -> ShareJobSnapshotDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_share_job_poll_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShareJobSnapshotDTO.self, from: data)
    }

    public func cancel() {
        os_app_share_job_cancel(handle)
    }
}

// MARK: - Shared Rust `openscreen-app` Services (`os_app_*`)

public enum OpenScreenAppServices {
    public static var appVersion: String {
        guard let cstr = os_app_version() else { return "unknown" }
        return String(cString: cstr)
    }

    public static func defaultConfigDir() throws -> URL {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_default_config_dir(&owned))
        return URL(fileURLWithPath: consumeOwnedString(owned), isDirectory: true)
    }

    public static func defaultRecordingsDir(configDir: URL? = nil) throws -> URL {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        if let path = configDir?.path, !path.isEmpty {
            try path.withCString { cstr in
                try checkStatus(os_app_default_recordings_dir(cstr, path.utf8.count, &owned))
            }
        } else {
            try checkStatus(os_app_default_recordings_dir(nil, 0, &owned))
        }
        return URL(fileURLWithPath: consumeOwnedString(owned), isDirectory: true)
    }

    // MARK: Theme, Design Profile, Locales, Icons & Curated Presets

    public static func themeTokensJSON(darkMode: Bool) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_theme_tokens_json(darkMode, &owned))
        return consumeOwnedString(owned)
    }

    public static func themeTokens(darkMode: Bool) throws -> ThemeTokensDTO {
        let json = try themeTokensJSON(darkMode: darkMode)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ThemeTokensDTO.self, from: data)
    }

    public static func designProfileJSON(
        platform: String = "macos",
        darkMode: Bool,
        reduceTransparency: Bool = false,
        highContrast: Bool = false
    ) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try platform.withCString { ptr in
            try checkStatus(
                os_app_design_profile_json(
                    ptr,
                    platform.utf8.count,
                    darkMode,
                    reduceTransparency,
                    highContrast,
                    &owned
                )
            )
        }
        return consumeOwnedString(owned)
    }

    public static func designProfile(
        platform: String = "macos",
        darkMode: Bool,
        reduceTransparency: Bool = false,
        highContrast: Bool = false
    ) throws -> DesignProfileDTO {
        let json = try designProfileJSON(
            platform: platform,
            darkMode: darkMode,
            reduceTransparency: reduceTransparency,
            highContrast: highContrast
        )
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(DesignProfileDTO.self, from: data)
    }

    public static func supportedLocales() throws -> [String] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_supported_locales_json(&owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([String].self, from: data)
    }

    public static func localeBundle(localesDir: URL? = nil, locale: String) throws -> LocaleBundleDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try locale.withCString { locPtr in
            if let dir = localesDir?.path, !dir.isEmpty {
                try dir.withCString { dirPtr in
                    try checkStatus(os_app_locale_bundle_json(dirPtr, dir.utf8.count, locPtr, locale.utf8.count, &owned))
                }
            } else {
                try checkStatus(os_app_locale_bundle_json(nil, 0, locPtr, locale.utf8.count, &owned))
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(LocaleBundleDTO.self, from: data)
    }

    public static func lucideIconShapes(name: String) throws -> [LucideSvgShapeDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try name.withCString { ptr in
            try checkStatus(os_app_lucide_icon_shapes_json(ptr, name.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([LucideSvgShapeDTO].self, from: data)
    }

    public static func studioPresets() throws -> [StudioPresetSpecDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_studio_presets_json(&owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([StudioPresetSpecDTO].self, from: data)
    }

    // MARK: Style Presets CRUD

    public static func listPresets(configDir: URL) throws -> [StylePresetEntryDTO] {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { ptr in
            try checkStatus(os_app_presets_list_json(ptr, dir.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([StylePresetEntryDTO].self, from: data)
    }

    public static func createPreset(
        configDir: URL,
        name: String,
        appearance: StylePresetAppearanceDTO
    ) throws -> StylePresetEntryDTO {
        let dir = configDir.path
        let appData = try bridgeEncoder.encode(appearance)
        guard let appJSON = String(data: appData, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try name.withCString { namePtr in
                try appJSON.withCString { appPtr in
                    try checkStatus(
                        os_app_presets_create_json(
                            dirPtr, dir.utf8.count,
                            namePtr, name.utf8.count,
                            appPtr, appJSON.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(StylePresetEntryDTO.self, from: data)
    }

    public static func renamePreset(
        configDir: URL,
        id: String,
        newName: String
    ) throws -> StylePresetEntryDTO {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try id.withCString { idPtr in
                try newName.withCString { namePtr in
                    try checkStatus(
                        os_app_presets_rename_json(
                            dirPtr, dir.utf8.count,
                            idPtr, id.utf8.count,
                            namePtr, newName.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(StylePresetEntryDTO.self, from: data)
    }

    public static func updatePreset(
        configDir: URL,
        id: String,
        appearance: StylePresetAppearanceDTO
    ) throws -> StylePresetEntryDTO {
        let dir = configDir.path
        let appData = try bridgeEncoder.encode(appearance)
        guard let appJSON = String(data: appData, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try id.withCString { idPtr in
                try appJSON.withCString { appPtr in
                    try checkStatus(
                        os_app_presets_update_json(
                            dirPtr, dir.utf8.count,
                            idPtr, id.utf8.count,
                            appPtr, appJSON.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(StylePresetEntryDTO.self, from: data)
    }

    public static func deletePreset(configDir: URL, id: String) throws {
        let dir = configDir.path
        try dir.withCString { dirPtr in
            try id.withCString { idPtr in
                try checkStatus(os_app_presets_delete(dirPtr, dir.utf8.count, idPtr, id.utf8.count))
            }
        }
    }

    public static func setDefaultPreset(configDir: URL, id: String?) throws {
        let dir = configDir.path
        try dir.withCString { dirPtr in
            if let id, !id.isEmpty {
                try id.withCString { idPtr in
                    try checkStatus(os_app_presets_set_default(dirPtr, dir.utf8.count, idPtr, id.utf8.count))
                }
            } else {
                try checkStatus(os_app_presets_set_default(dirPtr, dir.utf8.count, nil, 0))
            }
        }
    }

    // MARK: Keyboard Shortcuts

    public static func loadShortcuts(configDir: URL) throws -> ShortcutMapDTO {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try checkStatus(os_app_shortcuts_load_json(dirPtr, dir.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShortcutMapDTO.self, from: data)
    }

    public static func saveShortcuts(configDir: URL, map: ShortcutMapDTO) throws {
        let dir = configDir.path
        let payload = try bridgeEncoder.encode(map)
        guard let raw = String(data: payload, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        try dir.withCString { dirPtr in
            try raw.withCString { rawPtr in
                try checkStatus(os_app_shortcuts_save_json(dirPtr, dir.utf8.count, rawPtr, raw.utf8.count))
            }
        }
    }

    public static func rebindShortcut(
        configDir: URL,
        action: ShortcutActionIdDTO,
        binding: ShortcutBindingDTO
    ) throws -> ShortcutMapDTO {
        let dir = configDir.path
        let actionData = try bridgeEncoder.encode(action)
        let bindingData = try bridgeEncoder.encode(binding)
        guard let actionJSON = String(data: actionData, encoding: .utf8),
              let bindingJSON = String(data: bindingData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try actionJSON.withCString { actPtr in
                try bindingJSON.withCString { bindPtr in
                    try checkStatus(
                        os_app_shortcuts_rebind_json(
                            dirPtr, dir.utf8.count,
                            actPtr, actionJSON.utf8.count,
                            bindPtr, bindingJSON.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShortcutMapDTO.self, from: data)
    }

    public static func resetShortcuts(configDir: URL) throws -> ShortcutMapDTO {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try checkStatus(os_app_shortcuts_reset_json(dirPtr, dir.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShortcutMapDTO.self, from: data)
    }

    // MARK: Settings, STT Probe & Curated Models

    public static func loadSettings(configDir: URL) throws -> PersistedNativeSettingsDTO {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try checkStatus(os_app_settings_load_json(dirPtr, dir.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(PersistedNativeSettingsDTO.self, from: data)
    }

    public static func saveSettings(configDir: URL, settings: PersistedNativeSettingsDTO) throws {
        let dir = configDir.path
        let payload = try bridgeEncoder.encode(settings)
        guard let raw = String(data: payload, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        try dir.withCString { dirPtr in
            try raw.withCString { rawPtr in
                try checkStatus(os_app_settings_save_json(dirPtr, dir.utf8.count, rawPtr, raw.utf8.count))
            }
        }
    }

    public static func probeStt(modelsDir: URL) throws -> SttProbeStatusDTO {
        let dir = modelsDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try checkStatus(os_app_probe_stt_json(dirPtr, dir.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(SttProbeStatusDTO.self, from: data)
    }

    public static func curatedModels(provider: String) throws -> [String] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try provider.withCString { ptr in
            try checkStatus(os_app_curated_models_json(ptr, provider.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([String].self, from: data)
    }

    // MARK: Multi-Session AI Chat & Compaction

    public static func loadChatStore(configDir: URL, projectId: String) throws -> ChatSessionStoreDTO {
        let dir = configDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try projectId.withCString { idPtr in
                try checkStatus(os_app_chat_load_json(dirPtr, dir.utf8.count, idPtr, projectId.utf8.count, &owned))
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ChatSessionStoreDTO.self, from: data)
    }

    public static func saveChatStore(configDir: URL, projectId: String, store: ChatSessionStoreDTO) throws {
        let dir = configDir.path
        let payload = try bridgeEncoder.encode(store)
        guard let raw = String(data: payload, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        try dir.withCString { dirPtr in
            try projectId.withCString { idPtr in
                try raw.withCString { rawPtr in
                    try checkStatus(os_app_chat_save_json(
                        dirPtr, dir.utf8.count, idPtr, projectId.utf8.count, rawPtr, raw.utf8.count
                    ))
                }
            }
        }
    }

    public static func compactChatStore(_ store: ChatSessionStoreDTO) throws -> ChatCompactResultDTO {
        let payload = try bridgeEncoder.encode(store)
        guard let raw = String(data: payload, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try raw.withCString { rawPtr in
            try checkStatus(os_app_chat_compact_json(rawPtr, raw.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ChatCompactResultDTO.self, from: data)
    }

    // MARK: Recordings, Diagnostics ZIP, Scene Assets & Auto-Zoom

    public static func scanRecordings(in dir: URL) throws -> [RecordingFolderEntryDTO] {
        let path = dir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try path.withCString { ptr in
            try checkStatus(os_app_recordings_scan_json(ptr, path.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([RecordingFolderEntryDTO].self, from: data)
    }

    public static func managedRecordings(
        in dir: URL,
        projectsDir: URL,
        openDocument: OpenScreenDocument?
    ) throws -> ManagedRecordingsDTO {
        let recordings = dir.path
        let projects = projectsDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try recordings.withCString { recPtr in
            try projects.withCString { projPtr in
                try checkStatus(os_app_managed_recordings_json(
                    recPtr, recordings.utf8.count, projPtr, projects.utf8.count, openDocument?.handle, &owned
                ))
            }
        }
        return try bridgeDecoder.decode(ManagedRecordingsDTO.self, from: Data(consumeOwnedString(owned).utf8))
    }

    public static func savedProjects(
        recordingsDir: URL,
        projectsDir: URL,
        openProject: URL?,
        openDocument: OpenScreenDocument?
    ) throws -> [SavedProjectDTO] {
        let recordings = recordingsDir.path
        let projects = projectsDir.path
        let open = openProject?.path ?? ""
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try recordings.withCString { recPtr in
            try projects.withCString { projPtr in
                try open.withCString { openPtr in
                    try checkStatus(os_app_open_projects_json(
                        recPtr, recordings.utf8.count, projPtr, projects.utf8.count,
                        openPtr, open.utf8.count, openDocument?.handle, &owned
                    ))
                }
            }
        }
        return try bridgeDecoder.decode([SavedProjectDTO].self, from: Data(consumeOwnedString(owned).utf8))
    }

    public static func deleteProjectChat(configDir: URL, projectId: String) throws {
        let dir = configDir.path
        try dir.withCString { dirPtr in
            try projectId.withCString { idPtr in
                try checkStatus(os_app_delete_project_chat(dirPtr, dir.utf8.count, idPtr, projectId.utf8.count))
            }
        }
    }

    /// Free megabytes when `freeBytes` is too little to start a recording, otherwise `nil`.
    public static func lowRecordingSpaceMiB(freeBytes: UInt64) -> Int64? {
        let mib = os_app_low_recording_space_mib(freeBytes)
        return mib < 0 ? nil : mib
    }

    public static func buildDiagnosticsZip(snapshot: DiagnosticsSnapshotDTO) throws -> Data {
        let payload = try bridgeEncoder.encode(snapshot)
        guard let raw = String(data: payload, encoding: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        var owned = OsOwnedBytes(ptr: nil, len: 0, cap: 0)
        try raw.withCString { ptr in
            try checkStatus(os_app_diagnostics_zip(ptr, raw.utf8.count, &owned))
        }
        return consumeOwnedBytes(owned)
    }

    public static func resolveSceneAssetsJSON(_ sceneJSON: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try sceneJSON.withCString { ptr in
            try checkStatus(os_app_resolve_scene_assets_json(ptr, sceneJSON.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }

    public static func planAutoZooms(
        cursorJSON: String,
        clipDurationMs: Double,
        clipId: String,
        clipTimelineStartSec: Double = 0,
        clipSourceStartSec: Double = 0
    ) throws -> [PlannedZoomRegionDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try cursorJSON.withCString { curPtr in
            try clipId.withCString { clipPtr in
                try checkStatus(
                    os_app_plan_auto_zooms_json(
                        curPtr,
                        cursorJSON.utf8.count,
                        clipDurationMs,
                        clipPtr,
                        clipId.utf8.count,
                        clipTimelineStartSec,
                        clipSourceStartSec,
                        &owned
                    )
                )
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([PlannedZoomRegionDTO].self, from: data)
    }

    public static func cursorThemes() throws -> [CursorThemeCatalogEntryDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_cursor_themes_json(&owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([CursorThemeCatalogEntryDTO].self, from: data)
    }

    public static func resolveBundledAssetPath(_ relativePath: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try relativePath.withCString { ptr in
            try checkStatus(os_app_resolve_bundled_asset(ptr, relativePath.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }

    /// Atomically saves a raw copy of a media file without re-encoding (`#1817`).
    public static func saveRawCopy(from sourcePath: String, to destinationPath: String) throws {
        try sourcePath.withCString { srcPtr in
            try destinationPath.withCString { dstPtr in
                try checkStatus(
                    os_app_save_raw_copy(
                        srcPtr,
                        sourcePath.utf8.count,
                        dstPtr,
                        destinationPath.utf8.count
                    )
                )
            }
        }
    }

    /// Returns the newest primary recording in `recordingsDir`, or `nil` when none exists (`#1817`).
    public static func latestRecordingPath(in recordingsDir: URL) throws -> URL? {
        let dir = recordingsDir.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        let status = dir.withCString { ptr in
            os_app_latest_recording_path(ptr, dir.utf8.count, &owned)
        }
        if status.code == NotFound {
            os_str_free(status.message)
            os_str_free(owned)
            return nil
        }
        try checkStatus(status)
        let path = consumeOwnedString(owned)
        return path.isEmpty ? nil : URL(fileURLWithPath: path)
    }

    // MARK: Canonical UI Catalogs & Shortcut Defaults / Conflicts

    public static func uiCatalogsJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_ui_catalogs_json(&owned))
        return consumeOwnedString(owned)
    }

    public static func uiCatalogs() throws -> UiCatalogsDTO {
        let json = try uiCatalogsJSON()
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(UiCatalogsDTO.self, from: data)
    }

    public static func defaultShortcutsJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_shortcuts_defaults_json(&owned))
        return consumeOwnedString(owned)
    }

    public static func defaultShortcuts() throws -> ShortcutMapDTO {
        let json = try defaultShortcutsJSON()
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShortcutMapDTO.self, from: data)
    }

    public static func fixedShortcutConflictLabel(for binding: ShortcutBindingDTO) throws -> String? {
        let payload = try bridgeEncoder.encode(binding)
        guard let raw = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try raw.withCString { ptr in
            try checkStatus(os_app_shortcuts_fixed_conflict_json(ptr, raw.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        let trimmed = json.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == "null" {
            return nil
        }
        guard let data = trimmed.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(String.self, from: data)
    }

    // MARK: Chantier D SSOT Services (#1820, #1632, #1575, #1809, #1633)

    public static func validateRebindShortcut(
        configDir: URL,
        action: ShortcutActionIdDTO,
        binding: ShortcutBindingDTO
    ) throws -> ShortcutValidateRebindResultDTO {
        let dir = configDir.path
        let actionData = try bridgeEncoder.encode(action)
        let bindingData = try bridgeEncoder.encode(binding)
        guard let actionJSON = String(data: actionData, encoding: .utf8),
              let bindingJSON = String(data: bindingData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dir.withCString { dirPtr in
            try actionJSON.withCString { actPtr in
                try bindingJSON.withCString { bindPtr in
                    try checkStatus(
                        os_app_shortcuts_validate_rebind_json(
                            dirPtr, dir.utf8.count,
                            actPtr, actionJSON.utf8.count,
                            bindPtr, bindingJSON.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShortcutValidateRebindResultDTO.self, from: data)
    }

    public static func hudDefaultBoundsMacos(
        winW: Float,
        winH: Float,
        visX: Float,
        visY: Float,
        visW: Float,
        visH: Float
    ) throws -> HudWindowRectDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(
            os_app_hud_default_bounds_macos_json(winW, winH, visX, visY, visW, visH, &owned)
        )
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(HudWindowRectDTO.self, from: data)
    }

    public static func marqueeRingSample(elapsedMs: UInt64) throws -> MarqueeRingSampleDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_marquee_ring_sample_json(elapsedMs, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(MarqueeRingSampleDTO.self, from: data)
    }

    public static func readMarkers(videoPath: String) throws -> [SidecarMarkerEntryDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try videoPath.withCString { ptr in
            try checkStatus(os_app_markers_read_json(ptr, videoPath.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([SidecarMarkerEntryDTO].self, from: data)
    }

    public static func writeMarkers(videoPath: String, entries: [SidecarMarkerEntryDTO]) throws {
        let payload = try bridgeEncoder.encode(entries)
        guard let raw = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        try videoPath.withCString { pathPtr in
            try raw.withCString { rawPtr in
                try checkStatus(
                    os_app_markers_write_json(pathPtr, videoPath.utf8.count, rawPtr, raw.utf8.count)
                )
            }
        }
    }

    public static func projectMarkers(document: OpenScreenDocument) throws -> [ProjectedTimelineMarkerDTO] {
        try document.projectMarkers()
    }

    public static func sanitizeKeystroke(
        tMs: UInt64,
        rawVk: UInt16,
        modifiers: UInt8,
        isSecureInput: Bool,
        isPaused: Bool,
        isMacos: Bool = true
    ) throws -> KeystrokeEventDTO? {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(
            os_app_keystroke_sanitize_json(tMs, rawVk, modifiers, isSecureInput, isPaused, isMacos, &owned)
        )
        let json = consumeOwnedString(owned)
        let trimmed = json.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == "null" {
            return nil
        }
        guard let data = trimmed.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(KeystrokeEventDTO.self, from: data)
    }

    public static func writeKeystrokes(videoPath: String, track: KeystrokeTrackDTO) throws {
        let payload = try bridgeEncoder.encode(track)
        guard let raw = String(data: payload, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        try videoPath.withCString { pathPtr in
            try raw.withCString { rawPtr in
                try checkStatus(
                    os_app_keystrokes_write_json(pathPtr, videoPath.utf8.count, rawPtr, raw.utf8.count)
                )
            }
        }
    }

    public static func hotkeyNotice(
        kind: HotkeyNoticeKindDTO,
        shortcut: String? = nil,
        locale: String = "en"
    ) throws -> HotkeyNoticePayloadDTO {
        let kindData = try bridgeEncoder.encode(kind)
        guard let kindJSON = String(data: kindData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try kindJSON.withCString { kindPtr in
            try locale.withCString { locPtr in
                if let shortcut, !shortcut.isEmpty {
                    try shortcut.withCString { scPtr in
                        try checkStatus(
                            os_app_hotkey_notice_json(
                                kindPtr, kindJSON.utf8.count,
                                scPtr, shortcut.utf8.count,
                                locPtr, locale.utf8.count,
                                &owned
                            )
                        )
                    }
                } else {
                    try checkStatus(
                        os_app_hotkey_notice_json(
                            kindPtr, kindJSON.utf8.count,
                            nil, 0,
                            locPtr, locale.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(HotkeyNoticePayloadDTO.self, from: data)
    }

    // MARK: Zero-Server Sharing Engine (`os_app_share_*`)

    public static func shareStatus(
        configDir: URL? = nil,
        vault: [String: String] = [:]
    ) throws -> ShareStatusDTO {
        let vaultData = try bridgeEncoder.encode(vault)
        guard let vaultJSON = String(data: vaultData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try vaultJSON.withCString { vaultPtr in
            if let dir = configDir?.path, !dir.isEmpty {
                try dir.withCString { dirPtr in
                    try checkStatus(
                        os_app_share_status_json(
                            dirPtr, dir.utf8.count,
                            vaultPtr, vaultJSON.utf8.count,
                            &owned
                        )
                    )
                }
            } else {
                try checkStatus(
                    os_app_share_status_json(
                        nil, 0,
                        vaultPtr, vaultJSON.utf8.count,
                        &owned
                    )
                )
            }
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShareStatusDTO.self, from: data)
    }

    public static func shareDefaultQuickExportPath(
        exportsRoot: URL,
        title: String,
        format: String
    ) throws -> URL {
        let root = exportsRoot.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try root.withCString { rootPtr in
            try title.withCString { titlePtr in
                try format.withCString { fmtPtr in
                    try checkStatus(
                        os_app_share_default_quick_export_path(
                            rootPtr, root.utf8.count,
                            titlePtr, title.utf8.count,
                            fmtPtr, format.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        return URL(fileURLWithPath: consumeOwnedString(owned))
    }

    public static func shareImportOAuthJSON(
        configDir: URL? = nil,
        sourcePath: URL
    ) throws -> String {
        let src = sourcePath.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try src.withCString { srcPtr in
            if let dir = configDir?.path, !dir.isEmpty {
                try dir.withCString { dirPtr in
                    try checkStatus(
                        os_app_share_import_oauth_json(
                            dirPtr, dir.utf8.count,
                            srcPtr, src.utf8.count,
                            &owned
                        )
                    )
                }
            } else {
                try checkStatus(
                    os_app_share_import_oauth_json(
                        nil, 0,
                        srcPtr, src.utf8.count,
                        &owned
                    )
                )
            }
        }
        return consumeOwnedString(owned)
    }

    public static func shareHistory(configDir: URL? = nil) throws -> [ShareHistoryEntryDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        if let dir = configDir?.path, !dir.isEmpty {
            try dir.withCString { dirPtr in
                try checkStatus(os_app_share_history_json(dirPtr, dir.utf8.count, &owned))
            }
        } else {
            try checkStatus(os_app_share_history_json(nil, 0, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([ShareHistoryEntryDTO].self, from: data)
    }

    public static func shareRevoke(vault: [String: String]) throws -> ShareRevokeResultDTO {
        let vaultData = try bridgeEncoder.encode(vault)
        guard let vaultJSON = String(data: vaultData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try vaultJSON.withCString { vaultPtr in
            try checkStatus(os_app_share_revoke_json(vaultPtr, vaultJSON.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(ShareRevokeResultDTO.self, from: data)
    }
}

// MARK: - OpenScreenDocument Transcript Extensions (`os_app_transcript_*`)

public extension OpenScreenDocument {
    /// True when at least one clip has a separated `-voice.wav` + `-system.wav` AEC reference.
    func hasAecReference() -> Bool {
        os_document_has_aec_reference(handle)
    }

    /// Non-blocking poll/trigger of pure-Rust AEC3 computation for this document.
    func pollAecStatus() throws -> AecDocStatusDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_aec_poll_doc_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(AecDocStatusDTO.self, from: data)
    }

    /// Synchronous AEC3 barrier ensuring `-voice-aec.wav` is freshly written before STT or export.
    @discardableResult
    func ensureAecReadyJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_aec_ensure_doc_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    /// The timeline item `id`, ready for the `pasteRegion` command. `nil` when it cannot be copied.
    func copyRegion(id: String) -> [String: Any]? {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        let status = id.withCString { os_app_copy_region_json(handle, $0, id.utf8.count, &owned) }
        guard (try? checkStatus(status)) != nil else { return nil }
        let json = consumeOwnedString(owned)
        return (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any]
    }

    func transcriptWords(lane: String = "recording") throws -> [TranscriptWordItemDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try lane.withCString { lanePtr in
            try checkStatus(os_app_transcript_words_json(handle, lanePtr, lane.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([TranscriptWordItemDTO].self, from: data)
    }

    func setTranscriptWord(assetId: String, wordId: String, text: String) throws {
        try assetId.withCString { assetPtr in
            try wordId.withCString { wordPtr in
                try text.withCString { textPtr in
                    try checkStatus(
                        os_app_transcript_set_word(
                            handle,
                            assetPtr, assetId.utf8.count,
                            wordPtr, wordId.utf8.count,
                            textPtr, text.utf8.count
                        )
                    )
                }
            }
        }
    }

    func revertTranscriptWord(assetId: String, wordId: String) throws {
        try assetId.withCString { assetPtr in
            try wordId.withCString { wordPtr in
                try checkStatus(
                    os_app_transcript_revert_word(
                        handle,
                        assetPtr, assetId.utf8.count,
                        wordPtr, wordId.utf8.count
                    )
                )
            }
        }
    }

    func toggleTranscriptTrimSpan(
        assetId: String,
        startSec: Double,
        endSec: Double,
        reason: String = "Transcript cut"
    ) throws {
        try assetId.withCString { assetPtr in
            try reason.withCString { reasonPtr in
                try checkStatus(
                    os_app_transcript_toggle_trim_span(
                        handle,
                        assetPtr, assetId.utf8.count,
                        startSec,
                        endSec,
                        reasonPtr, reason.utf8.count
                    )
                )
            }
        }
    }

    @discardableResult
    func cutTranscriptFillers() throws -> Int {
        var added: Int = 0
        try checkStatus(os_app_transcript_cut_fillers(handle, &added))
        return added
    }

    @discardableResult
    func cutTranscriptSilences(minGapSec: Double = 0.8) throws -> Int {
        var added: Int = 0
        try checkStatus(os_app_transcript_cut_silences(handle, minGapSec, &added))
        return added
    }

    /// Project all timeline markers of this document onto raw timeline seconds (PR #1575).
    func projectMarkers() throws -> [ProjectedTimelineMarkerDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_markers_project_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([ProjectedTimelineMarkerDTO].self, from: data)
    }

    /// Build a YouTube description with automatic clickable chapters from timeline markers.
    func shareYouTubeDescription() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_share_youtube_description(handle, &owned))
        return consumeOwnedString(owned)
    }

    /// Pure-Rust adaptive RMS silence scan across timeline clip audio without requiring Whisper (`#1721`).
    func detectAudioSilences() throws -> AudioSilenceScanResultDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_app_detect_audio_silences_json(handle, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode(AudioSilenceScanResultDTO.self, from: data)
    }

    /// Computes zoom-aware timeline clip (and optionally added-sound) waveforms for the visible viewport (`#1715`).
    func clipWavesViewport(
        pxPerSec: Double,
        visibleStartSec: Double,
        visibleEndSec: Double,
        includeAdded: Bool = true
    ) throws -> [ClipWaveDTO] {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(
            os_app_clip_waves_viewport_json(
                handle,
                pxPerSec,
                visibleStartSec,
                visibleEndSec,
                includeAdded,
                &owned
            )
        )
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else { throw OpenScreenCoreError.invalidUtf8 }
        return try bridgeDecoder.decode([ClipWaveDTO].self, from: data)
    }
}

// MARK: - Pure-Native OS DesignProfile DTOs (`os_app_design_profile_json`)

public enum InkPolarityDTO: String, Codable, Equatable, Hashable, Sendable {
    case lightOnDark
    case darkOnLight
    case opaqueDarkInk
}

public struct AccessibilityPrefsDTO: Codable, Equatable, Hashable, Sendable {
    public let reduceTransparency: Bool
    public let highContrast: Bool

    public init(reduceTransparency: Bool = false, highContrast: Bool = false) {
        self.reduceTransparency = reduceTransparency
        self.highContrast = highContrast
    }

    public var prefersOpaque: Bool {
        reduceTransparency || highContrast
    }
}

public struct CornerRadiusScaleDTO: Codable, Equatable, Sendable {
    public let window: Float
    public let panel: Float
    public let popover: Float
    public let hudBar: Float
    public let hudPad: Float
    public let hudButton: Float
    public let control: Float
    public let timelineClip: Float
    public let timelineRegion: Float
    public let tooltip: Float
    public let badge: Float

    public init(
        window: Float,
        panel: Float,
        popover: Float,
        hudBar: Float,
        hudPad: Float,
        hudButton: Float,
        control: Float,
        timelineClip: Float,
        timelineRegion: Float,
        tooltip: Float,
        badge: Float
    ) {
        self.window = window
        self.panel = panel
        self.popover = popover
        self.hudBar = hudBar
        self.hudPad = hudPad
        self.hudButton = hudButton
        self.control = control
        self.timelineClip = timelineClip
        self.timelineRegion = timelineRegion
        self.tooltip = tooltip
        self.badge = badge
    }

    public static func concentricInner(outer: Float, pad: Float, minRadius: Float) -> Float {
        max(0.0, max(minRadius, outer - pad))
    }

    public static let macosFallback = CornerRadiusScaleDTO(
        window: 16.0,
        panel: 16.0,
        popover: 14.0,
        hudBar: 17.0,
        hudPad: 7.0,
        hudButton: 10.0,
        control: 8.0,
        timelineClip: 12.0,
        timelineRegion: 8.0,
        tooltip: 8.0,
        badge: 9999.0
    )
}

public struct TintedGlassSpecDTO: Codable, Equatable, Sendable {
    public let fillTopAlpha: Float
    public let fillBotAlpha: Float
    public let sheenTopAlpha: Float
    public let sheenStop: Float
    public let rimTopAlpha: Float
    public let rimBotAlpha: Float
    public let selectedFillTopAlpha: Float
    public let selectedFillBotAlpha: Float
    public let selectedRimWidth: Float
    public let glowAlpha: Float
    public let inkPolarity: InkPolarityDTO
    public let opaqueFallback: Bool

    public init(
        fillTopAlpha: Float,
        fillBotAlpha: Float,
        sheenTopAlpha: Float,
        sheenStop: Float,
        rimTopAlpha: Float,
        rimBotAlpha: Float,
        selectedFillTopAlpha: Float,
        selectedFillBotAlpha: Float,
        selectedRimWidth: Float,
        glowAlpha: Float,
        inkPolarity: InkPolarityDTO,
        opaqueFallback: Bool
    ) {
        self.fillTopAlpha = fillTopAlpha
        self.fillBotAlpha = fillBotAlpha
        self.sheenTopAlpha = sheenTopAlpha
        self.sheenStop = sheenStop
        self.rimTopAlpha = rimTopAlpha
        self.rimBotAlpha = rimBotAlpha
        self.selectedFillTopAlpha = selectedFillTopAlpha
        self.selectedFillBotAlpha = selectedFillBotAlpha
        self.selectedRimWidth = selectedRimWidth
        self.glowAlpha = glowAlpha
        self.inkPolarity = inkPolarity
        self.opaqueFallback = opaqueFallback
    }

    public var baseRimWidth: Float {
        opaqueFallback ? 1.5 : 1.0
    }

    public static let opaqueFallbackSpec = TintedGlassSpecDTO(
        fillTopAlpha: 1.0,
        fillBotAlpha: 1.0,
        sheenTopAlpha: 0.0,
        sheenStop: 0.0,
        rimTopAlpha: 1.0,
        rimBotAlpha: 1.0,
        selectedFillTopAlpha: 1.0,
        selectedFillBotAlpha: 1.0,
        selectedRimWidth: 2.0,
        glowAlpha: 0.0,
        inkPolarity: .opaqueDarkInk,
        opaqueFallback: true
    )

    public static func smokedFallback(darkMode: Bool, prefs: AccessibilityPrefsDTO) -> TintedGlassSpecDTO {
        if prefs.prefersOpaque {
            return .opaqueFallbackSpec
        }
        if darkMode {
            return TintedGlassSpecDTO(
                fillTopAlpha: 0.25,
                fillBotAlpha: 0.16,
                sheenTopAlpha: 0.20,
                sheenStop: 0.42,
                rimTopAlpha: 0.68,
                rimBotAlpha: 0.28,
                selectedFillTopAlpha: 0.38,
                selectedFillBotAlpha: 0.28,
                selectedRimWidth: 1.75,
                glowAlpha: 0.35,
                inkPolarity: .lightOnDark,
                opaqueFallback: false
            )
        }
        return TintedGlassSpecDTO(
            fillTopAlpha: 0.20,
            fillBotAlpha: 0.12,
            sheenTopAlpha: 0.65,
            sheenStop: 0.42,
            rimTopAlpha: 0.55,
            rimBotAlpha: 0.32,
            selectedFillTopAlpha: 0.30,
            selectedFillBotAlpha: 0.22,
            selectedRimWidth: 1.75,
            glowAlpha: 0.22,
            inkPolarity: .darkOnLight,
            opaqueFallback: false
        )
    }

    public static func gemstoneFallback(darkMode: Bool, prefs: AccessibilityPrefsDTO) -> TintedGlassSpecDTO {
        if prefs.prefersOpaque {
            return .opaqueFallbackSpec
        }
        if darkMode {
            return TintedGlassSpecDTO(
                fillTopAlpha: 0.80,
                fillBotAlpha: 0.68,
                sheenTopAlpha: 0.28,
                sheenStop: 0.42,
                rimTopAlpha: 0.48,
                rimBotAlpha: 0.12,
                selectedFillTopAlpha: 0.90,
                selectedFillBotAlpha: 0.80,
                selectedRimWidth: 2.0,
                glowAlpha: 0.30,
                inkPolarity: .opaqueDarkInk,
                opaqueFallback: false
            )
        }
        return TintedGlassSpecDTO(
            fillTopAlpha: 0.88,
            fillBotAlpha: 0.78,
            sheenTopAlpha: 0.38,
            sheenStop: 0.42,
            rimTopAlpha: 0.55,
            rimBotAlpha: 0.18,
            selectedFillTopAlpha: 0.96,
            selectedFillBotAlpha: 0.88,
            selectedRimWidth: 2.0,
            glowAlpha: 0.14,
            inkPolarity: .opaqueDarkInk,
            opaqueFallback: false
        )
    }
}

public struct DesignProfileDTO: Codable, Equatable, Sendable {
    public let platform: String
    public let darkMode: Bool
    public let accessibility: AccessibilityPrefsDTO
    public let radii: CornerRadiusScaleDTO
    public let smokedPill: TintedGlassSpecDTO
    public let gemstonePill: TintedGlassSpecDTO
    public let chromeUsesOsMaterial: Bool
    public let preferredWindowBackdrop: String

    public init(
        platform: String,
        darkMode: Bool,
        accessibility: AccessibilityPrefsDTO,
        radii: CornerRadiusScaleDTO,
        smokedPill: TintedGlassSpecDTO,
        gemstonePill: TintedGlassSpecDTO,
        chromeUsesOsMaterial: Bool,
        preferredWindowBackdrop: String
    ) {
        self.platform = platform
        self.darkMode = darkMode
        self.accessibility = accessibility
        self.radii = radii
        self.smokedPill = smokedPill
        self.gemstonePill = gemstonePill
        self.chromeUsesOsMaterial = chromeUsesOsMaterial
        self.preferredWindowBackdrop = preferredWindowBackdrop
    }

    public static func macosFallback(
        darkMode: Bool,
        reduceTransparency: Bool = false,
        highContrast: Bool = false
    ) -> DesignProfileDTO {
        let prefs = AccessibilityPrefsDTO(
            reduceTransparency: reduceTransparency,
            highContrast: highContrast
        )
        let opaque = prefs.prefersOpaque
        return DesignProfileDTO(
            platform: "macos",
            darkMode: darkMode,
            accessibility: prefs,
            radii: .macosFallback,
            smokedPill: .smokedFallback(darkMode: darkMode, prefs: prefs),
            gemstonePill: .gemstoneFallback(darkMode: darkMode, prefs: prefs),
            chromeUsesOsMaterial: !opaque,
            preferredWindowBackdrop: opaque ? "solid" : "hudWindow"
        )
    }
}
