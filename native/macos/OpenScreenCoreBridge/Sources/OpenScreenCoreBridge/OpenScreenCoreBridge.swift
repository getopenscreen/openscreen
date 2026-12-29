import COpenScreenCore
import Foundation

public enum OpenScreenCoreError: Error, LocalizedError {
    case status(code: OsStatusCode, message: String)
    case invalidUtf8

    public var errorDescription: String? {
        switch self {
        case let .status(code, message):
            return "OpenScreenCore(\(code.rawValue)): \(message)"
        case .invalidUtf8:
            return "OpenScreenCore returned invalid UTF-8"
        }
    }
}

@inline(__always)
internal func consumeOwnedString(_ owned: OsOwnedStr) -> String {
    defer { os_str_free(owned) }
    guard let ptr = owned.ptr, owned.len > 0 else { return "" }
    let data = Data(bytes: ptr, count: owned.len)
    return String(data: data, encoding: .utf8) ?? ""
}

@inline(__always)
internal func consumeOwnedBytes(_ owned: OsOwnedBytes) -> Data {
    defer { os_bytes_free(owned) }
    guard let ptr = owned.ptr, owned.len > 0 else { return Data() }
    return Data(bytes: ptr, count: owned.len)
}

@inline(__always)
internal func checkStatus(_ status: OsStatus) throws {
    if status.code == Ok {
        os_str_free(status.message)
        return
    }
    let msg = consumeOwnedString(status.message)
    throw OpenScreenCoreError.status(code: status.code, message: msg)
}

internal let bridgeDecoder = JSONDecoder()
internal let bridgeEncoder = JSONEncoder()

/// Bounded Undo/Redo command history handle backed by `openscreen_core::commands::CommandHistory`.
public final class OpenScreenCommandHistory {
    internal let handle: OpaquePointer

    public init() {
        self.handle = os_history_create()
    }

    deinit {
        os_history_destroy(handle)
    }
}

public final class OpenScreenEngine {
    internal let handle: OpaquePointer

    public static var coreVersion: String {
        guard let cstr = os_core_version() else { return "unknown" }
        return String(cString: cstr)
    }

    public init() {
        self.handle = os_engine_create()
    }

    deinit {
        os_engine_destroy(handle)
    }

    public static func computeViewport(
        containerWidth: Float,
        containerHeight: Float,
        sceneWidth: Float,
        sceneHeight: Float,
        paddingPx: Float = 16
    ) throws -> OsViewportRect {
        var rect = OsViewportRect(x: 0, y: 0, width: 0, height: 0, scale: 1)
        try checkStatus(
            os_surface_compute_viewport(
                containerWidth,
                containerHeight,
                sceneWidth,
                sceneHeight,
                paddingPx,
                &rect
            )
        )
        return rect
    }

    public static func validateZeroCopySurface(_ desc: OsGpuSurfaceDesc) throws {
        var copy = desc
        try checkStatus(os_surface_validate_zero_copy(&copy))
    }

    public static func sttModelManifestJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_stt_model_manifest_json(&owned))
        return consumeOwnedString(owned)
    }

    public static func sttModelManifest() throws -> STTModelManifestDTO {
        let json = try sttModelManifestJSON()
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(STTModelManifestDTO.self, from: data)
    }

    public static func migrateSafeStorageJSON(
        userDataDirectory: URL,
        handoffJSON: String? = nil,
        dryRun: Bool = true
    ) throws -> String {
        let dirPath = userDataDirectory.path
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try dirPath.withCString { dirPtr in
            let dirLen = dirPath.utf8.count
            if let handoffJSON, !handoffJSON.isEmpty {
                try handoffJSON.withCString { handoffPtr in
                    try checkStatus(
                        os_migrate_safestorage_json(
                            dirPtr,
                            dirLen,
                            handoffPtr,
                            handoffJSON.utf8.count,
                            dryRun,
                            &owned
                        )
                    )
                }
            } else {
                try checkStatus(
                    os_migrate_safestorage_json(
                        dirPtr,
                        dirLen,
                        nil,
                        0,
                        dryRun,
                        &owned
                    )
                )
            }
        }
        return consumeOwnedString(owned)
    }

    public static func migrateSafeStorage(
        userDataDirectory: URL,
        handoffJSON: String? = nil,
        dryRun: Bool = true
    ) throws -> SafeStorageMigrationReportDTO {
        let json = try migrateSafeStorageJSON(
            userDataDirectory: userDataDirectory,
            handoffJSON: handoffJSON,
            dryRun: dryRun
        )
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(SafeStorageMigrationReportDTO.self, from: data)
    }

    public static func transcribeLoopbackJSON(_ reqJSON: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try reqJSON.withCString { cstr in
            try checkStatus(os_stt_transcribe_json(cstr, reqJSON.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }

    public static func transcribeLoopback(_ request: SttTranscribeRequestDTO) throws -> SttTranscribeResponseDTO {
        let reqData = try bridgeEncoder.encode(request)
        guard let reqJSON = String(data: reqData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        let respJSON = try transcribeLoopbackJSON(reqJSON)
        guard let respData = respJSON.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(SttTranscribeResponseDTO.self, from: respData)
    }

    // MARK: Voice Enhance DSP & Style Math (`os_audio_*`, `os_style_*`)

    public static func voiceEnhanceConstants() -> (hpfHz: Float, boost: Float) {
        var hpf: Float = 85.0
        var boost: Float = 1.496
        os_audio_voice_enhance_constants(&hpf, &boost)
        return (hpf, boost)
    }

    public static func mixPlanarStereoToMono(
        left: UnsafeMutablePointer<Float>,
        right: UnsafeMutablePointer<Float>,
        frameCount: Int
    ) {
        guard frameCount > 0 else { return }
        os_audio_mix_planar_stereo_to_mono(left, right, frameCount)
    }

    public static func mixInterleavedStereoToMono(
        _ samples: UnsafeMutablePointer<Float>,
        sampleCount: Int
    ) {
        guard sampleCount >= 2 else { return }
        os_audio_mix_interleaved_stereo_to_mono(samples, sampleCount)
    }

    /// Run pure-Rust WebRTC AEC3 on `voicePath` against `systemPath`, writing 48 kHz mono PCM16
    /// atomically to `outPath` and returning the serialized `AecReport` JSON.
    public static func processEchoCancellationJSON(
        voicePath: String,
        systemPath: String,
        outPath: String
    ) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try voicePath.withCString { vp in
            try systemPath.withCString { sp in
                try outPath.withCString { op in
                    try checkStatus(
                        os_audio_process_echo_cancellation(
                            vp, voicePath.utf8.count,
                            sp, systemPath.utf8.count,
                            op, outPath.utf8.count,
                            &owned
                        )
                    )
                }
            }
        }
        return consumeOwnedString(owned)
    }

    /// Thread-safe handle wrapping the shared Rust DeepFilterNet3 + Studio Vocal Clarity DSP.
    public final class VoiceEnhanceHandle: @unchecked Sendable {
        private var ptr: OpaquePointer?

        public init(sampleRateHz: Float) {
            self.ptr = os_voice_enhance_create(sampleRateHz)
        }

        deinit {
            if let ptr {
                os_voice_enhance_destroy(ptr)
            }
        }

        public func warmUp(channels: Int) {
            guard let ptr else { return }
            os_voice_enhance_warm_up(ptr, UInt32(max(1, min(2, channels))))
        }

        public func reset() {
            guard let ptr else { return }
            os_voice_enhance_reset(ptr)
        }

        public func processMono(_ samples: UnsafeMutablePointer<Float>, count: Int) {
            guard let ptr, count > 0 else { return }
            os_voice_enhance_process_mono(ptr, samples, count)
        }

        public func processInterleavedStereo(_ samples: UnsafeMutablePointer<Float>, sampleCount: Int) {
            guard let ptr, sampleCount > 0 else { return }
            os_voice_enhance_process_interleaved_stereo(ptr, samples, sampleCount)
        }

        public func processPlanarStereo(
            left: UnsafeMutablePointer<Float>,
            right: UnsafeMutablePointer<Float>,
            frameCount: Int
        ) {
            guard let ptr, frameCount > 0 else { return }
            os_voice_enhance_process_planar_stereo(ptr, left, right, frameCount)
        }
    }

    public static func oneColorGradientCSS(hex: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try hex.withCString { ptr in
            try checkStatus(os_style_one_color_gradient(ptr, hex.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }

    public static func gradientSeedColor(css: String) throws -> String? {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        let status = css.withCString { ptr in
            os_style_gradient_seed_color(ptr, css.utf8.count, &owned)
        }
        if status.code == NotFound {
            os_str_free(status.message)
            os_str_free(owned)
            return nil
        }
        try checkStatus(status)
        return consumeOwnedString(owned)
    }

    public static func parseGradient(css: String) throws -> GradientStopsDTO? {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        let status = css.withCString { ptr in
            os_style_parse_gradient_json(ptr, css.utf8.count, &owned)
        }
        if status.code == NotFound {
            os_str_free(status.message)
            os_str_free(owned)
            return nil
        }
        try checkStatus(status)
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(GradientStopsDTO.self, from: data)
    }

    public static func resolveWebcamRoundness(
        oldShape: String,
        newShape: String,
        current: Double
    ) -> Double {
        oldShape.withCString { oldPtr in
            newShape.withCString { newPtr in
                os_style_resolve_webcam_roundness(
                    oldPtr,
                    oldShape.utf8.count,
                    newPtr,
                    newShape.utf8.count,
                    current
                )
            }
        }
    }

    /// Prefilled X share intent URL for exports rendered with the "Made with OpenScreen" credit (`#1702`).
    public static func madeWithShareURL() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_export_made_with_share_url(&owned))
        return consumeOwnedString(owned)
    }

    /// Canonical built-in LUT presets JSON array (`#1869`).
    public static func listBuiltinLutsJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_lut_list_builtins_json(&owned))
        return consumeOwnedString(owned)
    }

    /// Validate an Adobe `.cube` LUT file on disk via `openscreen-core` SSOT parser (`#1869`).
    @discardableResult
    public static func validateCubeFile(path: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try path.withCString { cstr in
            try checkStatus(os_lut_validate_cube_file(cstr, path.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }
}

public final class OpenScreenDocument {
    internal let handle: OpaquePointer

    internal init(handle: OpaquePointer) {
        self.handle = handle
    }

    public convenience init(json: String) throws {
        var parsed: OpaquePointer?
        try json.withCString { cstr in
            let len = json.utf8.count
            try checkStatus(os_document_parse(cstr, len, &parsed))
        }
        guard let valid = parsed else {
            throw OpenScreenCoreError.status(code: Internal, message: "null OsDocument pointer")
        }
        self.init(handle: valid)
    }

    deinit {
        os_document_destroy(handle)
    }

    public func toJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_document_to_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    public func buildSceneJSON(width: UInt32, height: UInt32, fps: Double = 60.0) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_document_build_scene_json(handle, width, height, fps, &owned))
        return consumeOwnedString(owned)
    }

    public func resolveNativePosition(rawSec: Double) throws -> (clipIndex: Int32, sourceSec: Double) {
        var clipIdx: Int32 = -1
        var srcSec: Double = 0
        try checkStatus(os_document_resolve_native_position(handle, rawSec, &clipIdx, &srcSec))
        return (clipIdx, srcSec)
    }

    public func resolveAudioMixJSON(timelineSec: Double, muteRecording: Bool = false) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_audio_resolve_mix_json(handle, timelineSec, muteRecording, &owned))
        return consumeOwnedString(owned)
    }

    public func resolveAudioMix(timelineSec: Double, muteRecording: Bool = false) throws -> AudioMixerPlanDTO {
        let json = try resolveAudioMixJSON(timelineSec: timelineSec, muteRecording: muteRecording)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(AudioMixerPlanDTO.self, from: data)
    }

    @discardableResult
    public func applyCommandJSON(_ cmdJSON: String, history: OpenScreenCommandHistory? = nil) throws -> CommandOutcomeDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try cmdJSON.withCString { cstr in
            try checkStatus(os_command_apply_json(handle, history?.handle, cstr, cmdJSON.utf8.count, &owned))
        }
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(CommandOutcomeDTO.self, from: data)
    }

    @discardableResult
    public func undo(history: OpenScreenCommandHistory) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_undo(handle, history.handle, &owned))
        return consumeOwnedString(owned)
    }

    @discardableResult
    public func redo(history: OpenScreenCommandHistory) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_redo(handle, history.handle, &owned))
        return consumeOwnedString(owned)
    }

    public func exportPlanJSON(configJSON: String) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try configJSON.withCString { cstr in
            try checkStatus(os_export_plan_json(handle, cstr, configJSON.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }

    public func exportPlan(_ config: ExportConfigDTO) throws -> ExportPlanDTO {
        let cfgData = try bridgeEncoder.encode(config)
        guard let cfgJSON = String(data: cfgData, encoding: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        let planJSON = try exportPlanJSON(configJSON: cfgJSON)
        guard let planData = planJSON.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(ExportPlanDTO.self, from: planData)
    }

    public func outputFormatInfoJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_document_output_format_info_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    public func outputFormatInfo() throws -> OutputFormatInfoDTO {
        let json = try outputFormatInfoJSON()
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(OutputFormatInfoDTO.self, from: data)
    }

    public func timelinePillsJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_document_timeline_pills_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    public func timelinePills() throws -> TimelinePillsDTO {
        let json = try timelinePillsJSON()
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(TimelinePillsDTO.self, from: data)
    }

    /// What is really drawn of an annotation, in percent of the box it is measured against, `aspect`
    /// being that box's width over its height.
    public func annotationDrawnRect(id: String, aspect: Double) throws -> OsAnnotationGeometry {
        var out = OsAnnotationGeometry()
        try id.withCString { cstr in
            try checkStatus(os_annotation_drawn_rect(handle, cstr, id.utf8.count, aspect, &out))
        }
        return out
    }

    /// Where a gesture takes an annotation from `start`. `handle` is the edge held on each axis: -1
    /// left or top, 1 right or bottom, 0 none, so (0, 0) moves it. The document is not changed.
    public func annotationDrag(
        id: String,
        start: OsAnnotationGeometry,
        handle: (x: Int8, y: Int8),
        delta: (x: Double, y: Double),
        aspect: Double
    ) throws -> OsAnnotationGeometry {
        var from = start
        var out = OsAnnotationGeometry()
        try id.withCString { cstr in
            try checkStatus(os_annotation_drag(
                self.handle, cstr, id.utf8.count, &from, handle.x, handle.y, delta.x, delta.y, aspect, &out
            ))
        }
        return out
    }

    /// Computes both raw timeline and exported output clock readouts (`#1806`).
    public func transportClockReadout(rawSec: Double, outputMode: Bool) throws -> TransportClockReadoutDTO {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_document_transport_clock_json(handle, rawSec, outputMode, &owned))
        let json = consumeOwnedString(owned)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(TransportClockReadoutDTO.self, from: data)
    }

    /// Returns the number of remaining uncut `[silence]` pills in the transcript (`#1807`).
    public func transcriptSilenceCount() -> Int {
        Int(os_document_transcript_silence_count(handle))
    }

    /// Returns a cloned document with the optional "Made with OpenScreen" end-credit annotation
    /// appended over the final 3 exported seconds (`#1702`). Never mutates `self`.
    public func clonedWithMadeWithCredit() throws -> OpenScreenDocument {
        var outPtr: OpaquePointer?
        try checkStatus(os_document_clone_with_made_with_credit(handle, &outPtr))
        guard let valid = outPtr else {
            throw OpenScreenCoreError.status(code: Internal, message: "null OsDocument pointer")
        }
        return OpenScreenDocument(handle: valid)
    }
}

public final class OpenScreenProjectStore {
    internal let handle: OpaquePointer

    public init(projectsDirectory: URL) throws {
        let path = projectsDirectory.path
        var storePtr: OpaquePointer?
        try path.withCString { cstr in
            try checkStatus(os_store_open(cstr, path.utf8.count, &storePtr))
        }
        guard let valid = storePtr else {
            throw OpenScreenCoreError.status(code: Internal, message: "null OsStore pointer")
        }
        self.handle = valid
    }

    deinit {
        os_store_destroy(handle)
    }

    public func listProjectsJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_store_list_projects_json(handle, &owned))
        return consumeOwnedString(owned)
    }

    public func listProjects() throws -> [ProjectSummaryDTO] {
        let json = try listProjectsJSON()
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode([ProjectSummaryDTO].self, from: data)
    }

    public func createProject(title: String) throws -> OpenScreenDocument {
        var docPtr: OpaquePointer?
        try title.withCString { cstr in
            try checkStatus(os_store_create_project(handle, cstr, title.utf8.count, &docPtr))
        }
        guard let valid = docPtr else {
            throw OpenScreenCoreError.status(code: Internal, message: "null OsDocument pointer")
        }
        return OpenScreenDocument(handle: valid)
    }

    public func loadProject(id: String) throws -> OpenScreenDocument {
        var docPtr: OpaquePointer?
        try id.withCString { cstr in
            try checkStatus(os_store_load_project(handle, cstr, id.utf8.count, &docPtr))
        }
        guard let valid = docPtr else {
            throw OpenScreenCoreError.status(code: Internal, message: "null OsDocument pointer")
        }
        return OpenScreenDocument(handle: valid)
    }

    public func save(_ doc: OpenScreenDocument) throws {
        try checkStatus(os_store_save_document(handle, doc.handle))
    }

    public func createCheckpointJSON(for doc: OpenScreenDocument) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_store_checkpoint_create_json(handle, doc.handle, &owned))
        return consumeOwnedString(owned)
    }

    public func createCheckpoint(for doc: OpenScreenDocument) throws -> CheckpointSummaryDTO {
        let json = try createCheckpointJSON(for: doc)
        guard let data = json.data(using: .utf8) else {
            throw OpenScreenCoreError.invalidUtf8
        }
        return try bridgeDecoder.decode(CheckpointSummaryDTO.self, from: data)
    }
}
