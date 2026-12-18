import COpenScreenApp
import COpenScreenCore
import Foundation

/// Rendering owns a snapshot of the document. The only cross-thread mutation is
/// the compositor's atomic cancellation token. No editor handle leaves the UI.
public final class NativeRenderJob: @unchecked Sendable {
    private let control: OpaquePointer
    private let handler: @Sendable (UInt64) -> Void

    public init(progress: @escaping @Sendable (UInt64) -> Void) {
        control = os_mac_export_create()
        handler = progress
    }

    deinit { os_mac_export_destroy(control) }

    public func cancel() { os_mac_export_cancel(control) }

    public func render(snapshot: String, config: ExportConfigDTO, loopGIF: Bool) throws {
        let document = try OpenScreenDocument(json: snapshot)
        let json = String(decoding: try JSONEncoder().encode(config), as: UTF8.self)
        try json.withCString { ptr in
            try checkStatus(os_mac_export_run(
                control, document.handle, ptr, json.utf8.count, loopGIF,
                Unmanaged.passUnretained(self).toOpaque()
            ) { context, frame in
                guard let context else { return }
                Unmanaged<NativeRenderJob>.fromOpaque(context).takeUnretainedValue().handler(frame)
            })
        }
    }
}

public final class NarrationCursor {
    private let handle: OpaquePointer

    public init() { handle = os_mac_cursor_create() }
    deinit { os_mac_cursor_destroy(handle) }

    public func step(document: OpenScreenDocument, request: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: request)
        let json = String(decoding: data, as: UTF8.self)
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try json.withCString { ptr in
            try checkStatus(os_mac_narration_step(document.handle, handle, ptr, json.utf8.count, &owned))
        }
        return consumeOwnedString(owned)
    }
}

public extension OpenScreenDocument {
    /// Current project documents keep strict validation. Only the original
    /// v2 recording envelope goes through the dedicated import path.
    static func parseProject(_ raw: String, title: String) throws -> OpenScreenDocument {
        do {
            return try OpenScreenDocument(json: raw)
        } catch {
            guard let header = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
                  header["schemaVersion"] == nil, header["version"] as? Int == 2 else { throw error }
            var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
            try raw.withCString { ptr in
                try title.withCString { stem in
                    try checkStatus(os_mac_migrate_v2(ptr, raw.utf8.count, stem, &owned))
                }
            }
            return try OpenScreenDocument(json: consumeOwnedString(owned))
        }
    }

    func programmeTime(raw: Double) -> Double { os_mac_programme_time(handle, raw) }
}

public final class NativeNarrationBatch: @unchecked Sendable {
    private let handle: OpaquePointer
    private let report: @Sendable (String) -> Void

    public init(report: @escaping @Sendable (String) -> Void = { _ in }) {
        handle = os_mac_batch_create()
        self.report = report
    }

    deinit { os_mac_batch_destroy(handle) }
    public func cancel() { os_mac_batch_cancel(handle) }

    public func run(document: OpenScreenDocument, key: String, reviewID: String? = nil, authorized: Bool = false, fr: Bool = false) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        let progress: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void = { context, message in
            guard let context, let message else { return }
            Unmanaged<NativeNarrationBatch>.fromOpaque(context).takeUnretainedValue().report(String(cString: message))
        }
        let context = Unmanaged.passUnretained(self).toOpaque()
        try key.withCString { secret in
            if let reviewID {
                try reviewID.withCString { id in
                    try checkStatus(os_mac_narration_media(document.handle, secret, id, authorized, fr, handle, context, progress, &owned))
                }
            } else {
                try checkStatus(os_mac_narration_media(document.handle, secret, nil, false, fr, handle, context, progress, &owned))
            }
        }
        return consumeOwnedString(owned)
    }

    public struct Application: Decodable {
        public let applied: Bool
        public let skipped: Bool
    }

    public func apply(to document: OpenScreenDocument) throws -> Application {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try checkStatus(os_mac_narration_apply(handle, document.handle, &owned))
        let response = consumeOwnedString(owned)
        return try JSONDecoder().decode(Application.self, from: Data(response.utf8))
    }
}

public struct NativePresenter: Decodable, Sendable {
    public let script: String
    public let instruction: String
    public let seconds: Double
    public let ready: Bool

    public static func profile(locale: String, capture: URL? = nil) throws -> NativePresenter {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try locale.withCString { code in
            if let capture {
                try capture.path.withCString { file in
                    try checkStatus(os_mac_presenter(code, file, &owned))
                }
            } else {
                try checkStatus(os_mac_presenter(code, nil, &owned))
            }
        }
        let json = consumeOwnedString(owned)
        return try JSONDecoder().decode(NativePresenter.self, from: Data(json.utf8))
    }
}
