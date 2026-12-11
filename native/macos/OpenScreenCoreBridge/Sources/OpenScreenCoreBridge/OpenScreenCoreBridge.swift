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
private func consumeOwnedString(_ owned: OsOwnedStr) -> String {
    defer { os_str_free(owned) }
    guard let ptr = owned.ptr, owned.len > 0 else { return "" }
    let data = Data(bytes: ptr, count: owned.len)
    return String(data: data, encoding: .utf8) ?? ""
}

@inline(__always)
private func checkStatus(_ status: OsStatus) throws {
    if status.code == Ok {
        os_str_free(status.message)
        return
    }
    let msg = consumeOwnedString(status.message)
    throw OpenScreenCoreError.status(code: status.code, message: msg)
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

    public static func aiProvidersJSON() throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_ai_providers_json(&owned))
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
}
