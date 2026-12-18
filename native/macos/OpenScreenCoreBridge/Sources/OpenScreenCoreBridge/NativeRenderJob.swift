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
    func programmeTime(raw: Double) -> Double { os_mac_programme_time(handle, raw) }

    func narrationMedia(key: String, reviewID: String? = nil, authorized: Bool = false) throws -> String {
        var owned = OsOwnedStr(ptr: nil, len: 0, cap: 0)
        try key.withCString { secret in
            if let reviewID {
                try reviewID.withCString { id in
                    try checkStatus(os_mac_narration_media(handle, secret, id, authorized, &owned))
                }
            } else {
                try checkStatus(os_mac_narration_media(handle, secret, nil, false, &owned))
            }
        }
        return consumeOwnedString(owned)
    }
}
