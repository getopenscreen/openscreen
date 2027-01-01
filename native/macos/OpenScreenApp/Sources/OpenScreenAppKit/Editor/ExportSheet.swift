import AppKit
import Foundation
import OpenScreenCoreBridge
import QuartzCore
import SwiftUI
import UniformTypeIdentifiers

public extension Notification.Name {
    /// Posted on `MainActor` whenever `NativeExportCoordinator.isAnyExportActive` transitions
    /// so live Metal preview host views suspend `CADisplayLink` during export (`EXP-P0-1`).
    static let openScreenExportActivityDidChange = Notification.Name("com.getopenscreen.exportActivityDidChange")

    /// Posted by `EditorShellView` on Escape / backdrop click when `ExportSheetView`'s floating
    /// progress/result overlay is presented (and not busy) so only the overlay dismisses.
    static let openScreenDismissExportOverlay = Notification.Name("com.getopenscreen.dismissExportOverlay")
}

public enum NativeExportPhase: Equatable, Sendable {
    case idle
    case preparing
    case rendering
    case writing
    case done
    case error
}

/// Output destination chosen directly from the `Export & Share` footer row (Option C v5).
public enum NativeExportDestination: String, CaseIterable, Equatable, Sendable {
    case localFile
    case copyClipboard
    case googleDrive
    case youtubeUnlisted

    public var requiresMp4: Bool {
        self == .googleDrive || self == .youtubeUnlisted
    }

    public var shareProvider: ShareProviderDTO? {
        switch self {
        case .googleDrive: return .googleDrive
        case .youtubeUnlisted: return .youtubeUnlisted
        case .localFile, .copyClipboard: return nil
        }
    }
}

/// Live upload state for zero-server sharing (`OpenScreenShareJob`).
public enum NativeSharePhase: Equatable, Sendable {
    case idle
    case authorizing
    case initiating
    case uploading
    case finalizing
    case done
    case error

    public var isBusy: Bool {
        switch self {
        case .authorizing, .initiating, .uploading, .finalizing:
            return true
        case .idle, .done, .error:
            return false
        }
    }

    init(dto: ShareJobPhaseDTO) {
        switch dto {
        case .authorizing: self = .authorizing
        case .initiating: self = .initiating
        case .uploading: self = .uploading
        case .finalizing: self = .finalizing
        case .done: self = .done
        case .error: self = .error
        }
    }
}

/// Canonical render fingerprint preventing stale-render reuse across document edits or any
/// export setting change (including toggling the `"Made with OpenScreen"` credit).
public struct ExportRenderFingerprint: Equatable, Hashable, Sendable {
    public let docRevisionHash: UInt64
    public let format: NativeExportFormat
    public let quality: NativeExportQuality
    public let fps: Int
    public let gifSize: NativeGifSizePreset
    public let gifLoop: Bool
    public let aspectRatio: String
    public let muteRecording: Bool
    public let includeCredit: Bool

    public init(
        docRevisionHash: UInt64,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifSize: NativeGifSizePreset,
        gifLoop: Bool,
        aspectRatio: String,
        muteRecording: Bool,
        includeCredit: Bool
    ) {
        self.docRevisionHash = docRevisionHash
        self.format = format
        self.quality = quality
        self.fps = format == .gif ? min(30, fps) : fps
        self.gifSize = gifSize
        self.gifLoop = gifLoop
        self.aspectRatio = aspectRatio
        self.muteRecording = muteRecording
        self.includeCredit = includeCredit
    }

    @MainActor
    public static func current(
        controller: AppDocumentController,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifSize: NativeGifSizePreset,
        gifLoop: Bool,
        includeCredit: Bool
    ) -> ExportRenderFingerprint {
        ExportRenderFingerprint(
            docRevisionHash: controller.exportDocumentRevisionHash(),
            format: format,
            quality: quality,
            fps: fps,
            gifSize: gifSize,
            gifLoop: gifLoop,
            aspectRatio: controller.composition.aspectRatio,
            muteRecording: controller.muteRecording,
            includeCredit: includeCredit
        )
    }

    public func summaryBadge(isFr: Bool) -> String {
        let credit = includeCredit
            ? (isFr ? "Crédit : Activé" : "Credit: On")
            : (isFr ? "Crédit : Désactivé" : "Credit: Off")
        if format == .gif {
            let loopTxt = gifLoop
                ? (isFr ? "Boucle" : "Loop")
                : (isFr ? "Sans boucle" : "No loop")
            return "GIF · \(gifSize.shortBadgeLabel(isFr: isFr)) · \(fps) fps · \(loopTxt) · \(credit)"
        }
        return "MP4 · \(quality.shortBadgeLabel(isFr: isFr)) · \(fps) fps · \(credit)"
    }

    public static func canReuse(
        current: ExportRenderFingerprint,
        lastFingerprint: ExportRenderFingerprint?,
        lastURL: URL?,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> Bool {
        guard let lastFingerprint,
              lastFingerprint == current,
              let lastURL else {
            return false
        }
        return fileExists(lastURL.path)
    }
}

/// Persisted smart-cache record attached to `AppDocumentController` so reopening `Export & Share`
/// detects a matching on-disk render and skips re-rendering for Copy / Google Drive / YouTube.
public struct CachedExportRender: Equatable, Sendable {
    public let fingerprint: ExportRenderFingerprint
    public let url: URL
    public let videoDurationSec: Double
    public let wallDurationSec: Double
    public let fileSizeBytes: UInt64
    public let fileModifiedAt: Date?

    public init(
        fingerprint: ExportRenderFingerprint,
        url: URL,
        videoDurationSec: Double,
        wallDurationSec: Double,
        fileSizeBytes: UInt64,
        fileModifiedAt: Date? = nil
    ) {
        self.fingerprint = fingerprint
        self.url = url
        self.videoDurationSec = videoDurationSec
        self.wallDurationSec = wallDurationSec
        self.fileSizeBytes = fileSizeBytes
        self.fileModifiedAt = fileModifiedAt
            ?? ((try? FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate]) as? Date)
    }

    public func matchesDiskFile(
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> Bool {
        guard fileExists(url.path) else { return false }
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path) else {
            return true
        }
        if fileSizeBytes > 0,
           let actualSize = attrs[.size] as? UInt64,
           actualSize != fileSizeBytes {
            return false
        }
        if let expectedMod = fileModifiedAt,
           let actualMod = attrs[.modificationDate] as? Date,
           abs(actualMod.timeIntervalSince(expectedMod)) > 0.001 {
            return false
        }
        return true
    }
}

/// Pure, testable state snapshot for export progress (`0% -> 99% -> 100%`) with monotonic clamping
/// and ETA estimation, shared across `NativeExportCoordinator` and `ExportSheetView`.
public struct ExportProgressSnapshot: Equatable, Sendable {
    public var phase: NativeExportPhase
    public var currentFrame: UInt64
    public var totalFrames: UInt64
    public var elapsedSec: Double

    public init(
        phase: NativeExportPhase = .idle,
        currentFrame: UInt64 = 0,
        totalFrames: UInt64 = 0,
        elapsedSec: Double = 0.0
    ) {
        self.phase = phase
        self.currentFrame = currentFrame
        self.totalFrames = totalFrames
        self.elapsedSec = elapsedSec
    }

    public var isBusy: Bool {
        phase == .preparing || phase == .rendering || phase == .writing
    }

    public var fraction: Double {
        switch phase {
        case .idle, .preparing, .error:
            return 0.0
        case .writing:
            return 0.99
        case .done:
            return 1.0
        case .rendering:
            guard totalFrames > 0 else { return 0.0 }
            return min(0.99, max(0.0, Double(currentFrame) / Double(totalFrames)))
        }
    }

    public var percentage: Int {
        Int((fraction * 100.0).rounded())
    }

    public var etaSeconds: Double? {
        guard phase == .rendering, currentFrame > 0, totalFrames > currentFrame, elapsedSec >= 0.4 else {
            return nil
        }
        let fpsRate = Double(currentFrame) / max(0.05, elapsedSec)
        guard fpsRate > 0.01 else { return nil }
        return Double(totalFrames - currentFrame) / fpsRate
    }

    public mutating func begin(totalFrames: UInt64) {
        self.phase = .preparing
        self.currentFrame = 0
        self.totalFrames = max(1, totalFrames)
        self.elapsedSec = 0.0
    }

    public mutating func advance(frame: UInt64, elapsedSec: Double) {
        guard frame >= currentFrame else { return }
        let clampedTotal = max(1, totalFrames)
        self.currentFrame = min(frame, clampedTotal)
        self.elapsedSec = max(self.elapsedSec, elapsedSec)
        if frame >= clampedTotal {
            self.phase = .writing
        } else {
            self.phase = .rendering
        }
    }

    public mutating func finish(elapsedSec: Double) {
        self.phase = .done
        self.currentFrame = self.totalFrames
        self.elapsedSec = max(self.elapsedSec, elapsedSec)
    }

    public mutating func fail() {
        self.phase = .error
    }

    public mutating func reset() {
        self.phase = .idle
        self.currentFrame = 0
        self.totalFrames = 0
        self.elapsedSec = 0.0
    }
}

/// Shared `hh:mm:ss` formatter matching v2.5 `ExportDialog.tsx`'s `formatHms`.
public enum ExportRecapFormatter {
    public static func formatHms(_ totalSeconds: Double) -> String {
        let s = totalSeconds.isFinite ? max(0, Int(totalSeconds.rounded())) : 0
        let h = s / 3600
        let m = (s % 3600) / 60
        let sec = s % 60
        return String(format: "%02d:%02d:%02d", h, m, sec)
    }

    public static func formatBytes(_ bytes: UInt64) -> String {
        if bytes >= 1024 * 1024 {
            return String(format: "%.1f MB", Double(bytes) / (1024.0 * 1024.0))
        }
        if bytes > 0 {
            return String(format: "%.0f KB", max(1.0, Double(bytes) / 1024.0))
        }
        return ""
    }
}

/// One-time GitHub star prompt policy matching v2.5 `electron/star-prompt.ts`.
public enum ExportStarPromptPolicy {
    public static let repoURL = URL(string: "https://github.com/getopenscreen/openscreen")!
    public static let successfulExportsKey = "openscreen-successful-exports"
    public static let starPromptDismissedKey = "openscreen-star-prompt-dismissed"

    public static func shouldOffer(
        successfulExports: Int,
        dismissed: Bool,
        recording: Bool = false
    ) -> Bool {
        !dismissed && !recording && successfulExports == 1
    }
}

public enum NativeExportFormat: String, CaseIterable, Identifiable, Sendable {
    case mp4 = "MP4 (VideoToolbox)"
    case gif = "Animated GIF"

    public var id: String { rawValue }
}

public enum NativeGifSizePreset: String, CaseIterable, Identifiable, Sendable {
    case small
    case medium
    case large
    case original

    public var id: String { rawValue }

    public func shortBadgeLabel(isFr: Bool) -> String {
        switch self {
        case .small: return isFr ? "Petit" : "Small"
        case .medium: return isFr ? "Moyen" : "Medium"
        case .large: return isFr ? "Grand" : "Large"
        case .original: return "Original"
        }
    }

    public func resolvedDimensions(source: (width: UInt32, height: UInt32)) -> (width: UInt32, height: UInt32) {
        resolvedDimensions(aspectRatio: "native", source: source)
    }

    public func resolvedDimensions(
        aspectRatio: String,
        source: (width: UInt32, height: UInt32)
    ) -> (width: UInt32, height: UInt32) {
        let base = NativeExportQuality.matchRecording.resolvedDimensions(aspectRatio: aspectRatio, source: source)
        let srcW = max(UInt32(2), base.width)
        let srcH = max(UInt32(2), base.height)
        let maxW: UInt32
        switch self {
        case .small: maxW = 640
        case .medium: maxW = 960
        case .large: maxW = 1280
        case .original: return (srcW & ~UInt32(1), srcH & ~UInt32(1))
        }
        guard srcW > maxW else { return (srcW & ~UInt32(1), srcH & ~UInt32(1)) }
        let ratio = Double(maxW) / Double(srcW)
        let scaledH = max(UInt32(2), UInt32((Double(srcH) * ratio).rounded()) & ~UInt32(1))
        return (maxW & ~UInt32(1), scaledH)
    }
}

public enum NativeExportQuality: String, CaseIterable, Identifiable, Sendable {
    case matchRecording = "Match recording"
    case p2160 = "4K (2160p)"
    case p1080 = "1080p"
    case p720 = "720p"

    public var id: String { rawValue }

    public func shortBadgeLabel(isFr: Bool) -> String {
        switch self {
        case .matchRecording: return "Source"
        case .p2160: return "4K"
        case .p1080: return "1080p"
        case .p720: return "720p"
        }
    }

    public var dimensions: (width: UInt32, height: UInt32) {
        switch self {
        case .matchRecording, .p1080: return (1920, 1080)
        case .p2160: return (3840, 2160)
        case .p720: return (1280, 720)
        }
    }

    public var coreQualityToken: String {
        switch self {
        case .matchRecording: return "source"
        case .p2160: return "2160p"
        case .p1080: return "1080p"
        case .p720: return "720p"
        }
    }

    /// Exact parity with `openscreen_core::scene::compute_export_dimensions` for aspect-ratio-aware
    /// even pixel export dimensions across portrait (`9:16`, `4:5`), square (`1:1`), and widescreen.
    public func resolvedDimensions(
        aspectRatio: String,
        source: (width: UInt32, height: UInt32)
    ) -> (width: UInt32, height: UInt32) {
        func evenFloor(_ v: Double) -> UInt32 {
            UInt32(max(1, Int(floor(v / 2.0))) * 2)
        }
        let srcW = max(UInt32(2), source.width)
        let srcH = max(UInt32(2), source.height)
        let srcAR = Double(srcW) / Double(srcH)
        let token = aspectRatio.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let parsedAR: Double = {
            switch token {
            case "", "auto", "native", "original": return srcAR
            case "16:9": return 16.0 / 9.0
            case "16:10": return 16.0 / 10.0
            case "9:16": return 9.0 / 16.0
            case "1:1": return 1.0
            case "4:3": return 4.0 / 3.0
            case "4:5": return 4.0 / 5.0
            case "3:4": return 3.0 / 4.0
            case "21:9": return 21.0 / 9.0
            default:
                let parts = token.split(separator: ":")
                if parts.count == 2, let w = Double(parts[0]), let h = Double(parts[1]), w > 0, h > 0 {
                    return w / h
                }
                return 16.0 / 9.0
            }
        }()
        let ar = min(10.0, max(0.1, parsedAR))
        func shortSideDims(_ shortSide: UInt32) -> (width: UInt32, height: UInt32) {
            if ar >= 1.0 {
                let h = evenFloor(Double(shortSide))
                let w = evenFloor(Double(h) * ar)
                return (max(16, w), max(16, h))
            } else {
                let w = evenFloor(Double(shortSide))
                let h = evenFloor(Double(w) / ar)
                return (max(16, w), max(16, h))
            }
        }
        switch self {
        case .p720: return shortSideDims(720)
        case .p1080: return shortSideDims(1080)
        case .p2160: return shortSideDims(2160)
        case .matchRecording:
            let longDim = Double(max(srcW, srcH))
            if abs(ar - 1.0) < 1e-4 {
                let base = max(UInt32(16), evenFloor(Double(min(srcW, srcH))))
                return (base, base)
            }
            if ar > 1.0 {
                let baseW = max(UInt32(16), evenFloor(longDim))
                var w = baseW
                while w >= 100 {
                    let h = UInt32((Double(w) / ar).rounded())
                    if h >= 2, h.isMultiple(of: 2), abs((Double(w) / Double(h)) - ar) < 0.0001 {
                        return (w, h)
                    }
                    if w <= 100 { break }
                    w -= 2
                }
                return (baseW, max(UInt32(16), evenFloor(Double(baseW) / ar)))
            }
            let baseH = max(UInt32(16), evenFloor(longDim))
            var h = baseH
            while h >= 100 {
                let w = UInt32((Double(h) * ar).rounded())
                if w >= 2, w.isMultiple(of: 2), abs((Double(w) / Double(h)) - ar) < 0.0001 {
                    return (w, h)
                }
                if h <= 100 { break }
                h -= 2
            }
            return (max(UInt32(16), evenFloor(Double(baseH) * ar)), baseH)
        }
    }
}

@MainActor
public final class NativeExportCoordinator: ObservableObject {
    public static var isAnyExportActive: Bool { activeExportCount > 0 }
    public static var isAnyShareActive: Bool { activeShareCount > 0 }
    public static var isAnyOverlayPresented: Bool { activeOverlayCount > 0 }
    public static var isAnyExportOrShareBusy: Bool { isAnyExportActive || isAnyShareActive }

    private static var activeExportCount: Int = 0
    private static var activeShareCount: Int = 0
    private static var activeOverlayCount: Int = 0

    @Published public var isExporting: Bool = false {
        didSet {
            if isExporting && !oldValue {
                Self.activeExportCount += 1
                NotificationCenter.default.post(name: .openScreenExportActivityDidChange, object: self)
            } else if !isExporting && oldValue {
                Self.activeExportCount = max(0, Self.activeExportCount - 1)
                NotificationCenter.default.post(name: .openScreenExportActivityDidChange, object: self)
            }
        }
    }
    @Published public var isOverlayPresented: Bool = false {
        didSet {
            if isOverlayPresented && !oldValue {
                Self.activeOverlayCount += 1
            } else if !isOverlayPresented && oldValue {
                Self.activeOverlayCount = max(0, Self.activeOverlayCount - 1)
            }
        }
    }
    @Published public var sharePhase: NativeSharePhase = .idle {
        didSet {
            if sharePhase.isBusy && !oldValue.isBusy {
                Self.activeShareCount += 1
            } else if !sharePhase.isBusy && oldValue.isBusy {
                Self.activeShareCount = max(0, Self.activeShareCount - 1)
            }
        }
    }

    @Published public var activeDestination: NativeExportDestination = .localFile
    @Published public var progress: Double = 0.0
    @Published public var progressSnapshot: ExportProgressSnapshot = ExportProgressSnapshot()
    @Published public var statusText: String = ""
    @Published public var exportedURL: URL?
    /// True iff the most recently completed export was rendered with the opt-in
    /// `"Made with OpenScreen"` credit enabled (`#1702`).
    @Published public var savedWithCredit: Bool = false
    @Published public var lastRenderFingerprint: ExportRenderFingerprint?
    @Published public var lastCachedURL: URL?
    @Published public var lastOutputBytes: UInt64 = 0
    @Published public var lastVideoDurationSec: Double = 0.0
    @Published public var lastWallDurationSec: Double = 0.0
    @Published public var showStarPrompt: Bool = false
    @Published public var lastExportPlan: ExportPlanDTO?
    @Published public var errorMessage: String?

    @Published public var shareUploadedBytes: UInt64 = 0
    @Published public var shareTotalBytes: UInt64 = 0
    @Published public var shareURL: String?
    @Published public var shareErrorMessage: String?
    @Published public var shareOAuthMissing: Bool = false
    @Published public var copyFeedbackTag: String?
    @Published public var copyClipboardSucceeded: Bool = true

    private let userDefaults: UserDefaults
    private var exportTask: Task<Void, Never>?
    private var activeRender: NativeRenderJob?
    private var exportStartTime: CFTimeInterval = 0
    private var sharePollTask: Task<Void, Never>?
    private var activeShareJob: OpenScreenShareJob?
    private weak var activeShareServices: AppServicesStore?
    private var activeShareUnlinkGeneration: UInt64 = 0
    private var activeShareJobOrder: UInt64 = 0
    private var activeShareProvider: ShareProviderDTO?
    private var lastCommittedCache: CachedExportRender?

    public init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
    }

    deinit {
        activeRender?.cancel()
        activeShareJob?.cancel()
        exportTask?.cancel()
        sharePollTask?.cancel()
    }

    public var isShareBusy: Bool {
        sharePhase.isBusy
    }

    public var isBusy: Bool {
        isExporting || isShareBusy
    }

    public func cleanupOnDisappear() {
        if isExporting {
            cancel()
        }
        if isShareBusy {
            cancelShareUpload()
        }
        if isOverlayPresented {
            isOverlayPresented = false
        }
    }

    public func resolvedCachedRender(
        for fingerprint: ExportRenderFingerprint,
        controller: AppDocumentController? = nil,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> CachedExportRender? {
        if let committed = lastCommittedCache,
           committed.fingerprint == fingerprint,
           committed.matchesDiskFile(fileExists: fileExists) {
            return committed
        }
        if let localFP = lastRenderFingerprint,
           let localURL = lastCachedURL,
           lastCommittedCache == nil,
           ExportRenderFingerprint.canReuse(
               current: fingerprint,
               lastFingerprint: localFP,
               lastURL: localURL,
               fileExists: fileExists
           ) {
            return CachedExportRender(
                fingerprint: localFP,
                url: localURL,
                videoDurationSec: lastVideoDurationSec,
                wallDurationSec: lastWallDurationSec,
                fileSizeBytes: lastOutputBytes
            )
        }
        if let cached = controller?.lastExportCache,
           cached.fingerprint == fingerprint,
           cached.matchesDiskFile(fileExists: fileExists) {
            return cached
        }
        return nil
    }

    public func canReuseCachedExport(
        for fingerprint: ExportRenderFingerprint,
        controller: AppDocumentController? = nil,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> Bool {
        resolvedCachedRender(for: fingerprint, controller: controller, fileExists: fileExists) != nil
    }

    public func recordSuccessfulExport(recording: Bool = false) {
        let next = userDefaults.integer(forKey: ExportStarPromptPolicy.successfulExportsKey) + 1
        userDefaults.set(next, forKey: ExportStarPromptPolicy.successfulExportsKey)
        let dismissed = userDefaults.bool(forKey: ExportStarPromptPolicy.starPromptDismissedKey)
        showStarPrompt = ExportStarPromptPolicy.shouldOffer(
            successfulExports: next,
            dismissed: dismissed,
            recording: recording
        )
    }

    public func openGitHubRepoAndDismissStarPrompt() {
        dismissStarPrompt()
        NSWorkspace.shared.open(ExportStarPromptPolicy.repoURL)
    }

    public func dismissStarPrompt() {
        userDefaults.set(true, forKey: ExportStarPromptPolicy.starPromptDismissedKey)
        showStarPrompt = false
    }

    public func flashCopyFeedback(_ tag: String) {
        copyFeedbackTag = tag
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 1_800_000_000)
            if self?.copyFeedbackTag == tag {
                self?.copyFeedbackTag = nil
            }
        }
    }

    public func dismissOverlay() {
        guard !isBusy else { return }
        isOverlayPresented = false
        errorMessage = nil
        shareErrorMessage = nil
        shareOAuthMissing = false
        showStarPrompt = false
        copyFeedbackTag = nil
        sharePhase = .idle
        shareUploadedBytes = 0
        shareTotalBytes = 0
        shareURL = nil
        progressSnapshot.reset()
        progress = 0.0
    }

    private func cancelAndDrainShareJob() {
        let job = activeShareJob
        let services = activeShareServices
        let expectedUnlinkGen = activeShareUnlinkGeneration
        let expectedJobOrder = activeShareJobOrder
        let jobProvider = activeShareProvider
        activeShareJob = nil
        activeShareServices = nil
        activeShareProvider = nil
        sharePollTask?.cancel()
        sharePollTask = nil
        guard let job else { return }
        job.cancel()
        guard let services else { return }
        // Drain the cancelled job to its terminal snapshot off the main actor so any OAuth
        // token additions/refreshes/deletions performed before cancellation persist to Keychain
        // (unless the user unlinked Google or a newer job for the same provider saved credentials)
        // without touching dismissed UI or clipboard.
        Task.detached(priority: .utility) {
            for _ in 0..<250 {
                guard let snap = try? job.poll() else { break }
                if snap.phase == .done || snap.phase == .error {
                    if !snap.updatedVault.isEmpty || !snap.deletedVaultKeys.isEmpty {
                        await MainActor.run {
                            services.applyShareVaultDelta(
                                updatedVault: snap.updatedVault,
                                deletedVaultKeys: snap.deletedVaultKeys,
                                expectedUnlinkGeneration: expectedUnlinkGen,
                                jobOrder: expectedJobOrder,
                                provider: jobProvider
                            )
                        }
                    }
                    break
                }
                try? await Task.sleep(nanoseconds: 40_000_000)
            }
        }
    }

    public func cancelShareUpload() {
        cancelAndDrainShareJob()
        sharePhase = .idle
        shareUploadedBytes = 0
        shareTotalBytes = 0
        shareErrorMessage = nil
        shareOAuthMissing = false
        isOverlayPresented = false
    }

    public func cancel() {
        activeRender?.cancel()
        activeRender = nil
        exportTask?.cancel()
        exportTask = nil
        cancelAndDrainShareJob()
        isExporting = false
        sharePhase = .idle
        progressSnapshot.reset()
        progress = 0.0
        isOverlayPresented = false
        statusText = LocalizationManager.shared.string("export.cancelled")
    }

    /// Executes one of the 4 direct Option C v5 actions (`Copy`, `Google Drive`, `YouTube Unlisted`,
    /// or `Export MP4/GIF`), reusing a matching on-disk render whenever safe and opening the unified
    /// centered floating progress/result overlay immediately.
    public func executeDestination(
        _ destination: NativeExportDestination,
        controller: AppDocumentController,
        services: AppServicesStore,
        i18n: LocalizationManager,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifLoop: Bool,
        gifSizePreset: NativeGifSizePreset,
        includeCredit: Bool,
        localDestinationURL: URL? = nil
    ) {
        guard !isBusy else { return }
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let effectiveFormat: NativeExportFormat = (destination.requiresMp4 && format == .gif) ? .mp4 : format
        let effectiveFps: Int = {
            if effectiveFormat == .mp4 {
                return ExportSheetView.canonicalMp4FrameRates.contains(fps) ? fps : 60
            }
            return min(30, fps)
        }()

        let fingerprint = ExportRenderFingerprint.current(
            controller: controller,
            format: effectiveFormat,
            quality: quality,
            fps: effectiveFps,
            gifSize: gifSizePreset,
            gifLoop: gifLoop,
            includeCredit: includeCredit
        )

        activeDestination = destination
        errorMessage = nil
        shareErrorMessage = nil
        shareOAuthMissing = false
        shareURL = nil
        sharePhase = .idle
        shareUploadedBytes = 0
        shareTotalBytes = 0
        copyFeedbackTag = nil

        // Smart cache hit for non-LocalFile destinations: skip re-rendering completely!
        if destination != .localFile,
           let cached = resolvedCachedRender(for: fingerprint, controller: controller) {
            exportedURL = cached.url
            lastCachedURL = cached.url
            lastRenderFingerprint = cached.fingerprint
            lastVideoDurationSec = cached.videoDurationSec
            lastWallDurationSec = cached.wallDurationSec
            lastOutputBytes = cached.fileSizeBytes
            savedWithCredit = cached.fingerprint.includeCredit
            progressSnapshot.finish(elapsedSec: cached.wallDurationSec)
            progress = 1.0
            isOverlayPresented = true

            switch destination {
            case .copyClipboard:
                let ok = NativeFileActions.copyFileObject(cached.url, isFr: isFr, services: services)
                copyClipboardSucceeded = ok
                if ok {
                    flashCopyFeedback("copyVideo")
                }
            case .googleDrive:
                startShareUpload(
                    provider: .googleDrive,
                    fileURL: cached.url,
                    controller: controller,
                    services: services,
                    i18n: i18n
                )
            case .youtubeUnlisted:
                startShareUpload(
                    provider: .youtubeUnlisted,
                    fileURL: cached.url,
                    controller: controller,
                    services: services,
                    i18n: i18n
                )
            case .localFile:
                break
            }
            return
        }

        let targetURL: URL
        if destination == .localFile {
            guard let localDestinationURL else { return }
            targetURL = localDestinationURL
        } else {
            let fmtToken = effectiveFormat == .gif ? "gif" : "mp4"
            let title = controller.document.project.title.trimmingCharacters(in: .whitespacesAndNewlines)
            let safeTitle = title.isEmpty ? "OpenScreen Export" : title
            if let quickURL = try? OpenScreenAppServices.shareDefaultQuickExportPath(
                exportsRoot: services.exportsDirectory,
                title: safeTitle,
                format: fmtToken
            ) {
                targetURL = quickURL
            } else {
                let fallbackDir = services.exportsDirectory
                try? FileManager.default.createDirectory(at: fallbackDir, withIntermediateDirectories: true)
                targetURL = fallbackDir.appendingPathComponent("openscreen-export-\(Int(Date().timeIntervalSince1970)).\(fmtToken)")
            }
        }

        startExport(
            controller: controller,
            format: effectiveFormat,
            quality: quality,
            fps: effectiveFps,
            gifLoop: gifLoop,
            gifSizePreset: gifSizePreset,
            includeCredit: includeCredit,
            destinationURL: targetURL,
            destination: destination,
            fingerprint: fingerprint
        ) { [weak self] renderedURL in
            guard let self else { return }
            switch destination {
            case .localFile:
                break
            case .copyClipboard:
                let ok = NativeFileActions.copyFileObject(renderedURL, isFr: isFr, services: services)
                self.copyClipboardSucceeded = ok
                if ok {
                    self.flashCopyFeedback("copyVideo")
                }
            case .googleDrive:
                self.startShareUpload(
                    provider: .googleDrive,
                    fileURL: renderedURL,
                    controller: controller,
                    services: services,
                    i18n: i18n
                )
            case .youtubeUnlisted:
                self.startShareUpload(
                    provider: .youtubeUnlisted,
                    fileURL: renderedURL,
                    controller: controller,
                    services: services,
                    i18n: i18n
                )
            }
        }
    }

    public func startShareUpload(
        provider: ShareProviderDTO,
        fileURL: URL,
        controller: AppDocumentController,
        services: AppServicesStore,
        i18n: LocalizationManager
    ) {
        cancelAndDrainShareJob()

        let isFr = i18n.currentLocale.hasPrefix("fr")
        let titleRaw = controller.document.project.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let title = titleRaw.isEmpty ? "OpenScreen Recording" : titleRaw
        let description = (provider == .youtubeUnlisted) ? controller.shareYouTubeDescription() : ""
        let fileBytes = (try? FileManager.default.attributesOfItem(atPath: fileURL.path)[.size] as? UInt64)
            ?? lastOutputBytes

        activeDestination = (provider == .youtubeUnlisted) ? .youtubeUnlisted : .googleDrive
        isOverlayPresented = true
        sharePhase = .authorizing
        shareUploadedBytes = 0
        shareTotalBytes = fileBytes
        shareURL = nil
        shareErrorMessage = nil
        shareOAuthMissing = false

        let session = services.beginShareJobSession()
        let unlinkGen = session.unlinkGeneration
        let jobOrder = session.jobOrder
        let vault = services.readShareVaultSnapshot()
        let request = ShareJobRequestDTO(
            provider: provider,
            filePath: fileURL.path,
            title: title,
            description: description
        )

        do {
            let job = try OpenScreenShareJob(
                configDir: services.configDir,
                vault: vault,
                request: request
            )
            activeShareJob = job
            activeShareServices = services
            activeShareUnlinkGeneration = unlinkGen
            activeShareJobOrder = jobOrder
            activeShareProvider = provider

            sharePollTask = Task { @MainActor [weak self, weak services] in
                while !Task.isCancelled {
                    guard let self else { return }
                    let snapshotResult: Result<ShareJobSnapshotDTO, Error> = await Task.detached(priority: .userInitiated) {
                        Result { try job.poll() }
                    }.value
                    guard !Task.isCancelled else { return }

                    switch snapshotResult {
                    case let .success(snap):
                        self.sharePhase = NativeSharePhase(dto: snap.phase)
                        self.shareUploadedBytes = snap.uploadedBytes
                        if snap.totalBytes > 0 {
                            self.shareTotalBytes = snap.totalBytes
                        }

                        if snap.phase == .done || snap.phase == .error {
                            if !snap.updatedVault.isEmpty || !snap.deletedVaultKeys.isEmpty {
                                services?.applyShareVaultDelta(
                                    updatedVault: snap.updatedVault,
                                    deletedVaultKeys: snap.deletedVaultKeys,
                                    expectedUnlinkGeneration: unlinkGen,
                                    jobOrder: jobOrder,
                                    provider: provider
                                )
                            } else {
                                services?.refreshShareStatus()
                            }

                            if snap.phase == .done {
                                if let url = snap.outcome?.url, !url.isEmpty {
                                    self.shareURL = url
                                    NSPasteboard.general.clearContents()
                                    NSPasteboard.general.setString(url, forType: .string)
                                    self.flashCopyFeedback("shareUrl")
                                }
                            } else {
                                self.shareErrorMessage = snap.error
                                    ?? (isFr ? "L’envoi a échoué" : "Upload failed")
                                self.shareOAuthMissing = snap.oauthMissing ?? false
                            }
                            self.activeShareJob = nil
                            self.activeShareServices = nil
                            self.activeShareProvider = nil
                            self.sharePollTask = nil
                            return
                        }

                    case let .failure(error):
                        self.sharePhase = .error
                        self.shareErrorMessage = error.localizedDescription
                        self.activeShareJob = nil
                        self.activeShareServices = nil
                        self.activeShareProvider = nil
                        self.sharePollTask = nil
                        return
                    }

                    try? await Task.sleep(nanoseconds: 80_000_000)
                }
            }
        } catch {
            sharePhase = .error
            shareErrorMessage = error.localizedDescription
        }
    }

    public func startExport(
        controller: AppDocumentController,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifLoop: Bool,
        gifSizePreset: NativeGifSizePreset = .medium,
        includeCredit: Bool = false,
        destinationURL: URL,
        destination: NativeExportDestination = .localFile,
        fingerprint: ExportRenderFingerprint? = nil,
        onRendered: (@MainActor (URL) -> Void)? = nil
    ) {
        cancel()
        // Pause live playback immediately so preview decoders & audio stop competing with export (`EXP-P0-1`).
        controller.stopPlayback()
        activeDestination = destination
        isOverlayPresented = true
        progress = 0
        errorMessage = nil
        exportedURL = nil
        savedWithCredit = false
        showStarPrompt = false
        lastVideoDurationSec = 0.0
        lastWallDurationSec = 0.0
        lastOutputBytes = 0
        sharePhase = .idle
        shareUploadedBytes = 0
        shareTotalBytes = 0
        shareURL = nil
        shareErrorMessage = nil
        shareOAuthMissing = false

        let effectiveFingerprint = fingerprint ?? ExportRenderFingerprint.current(
            controller: controller,
            format: format,
            quality: quality,
            fps: fps,
            gifSize: gifSizePreset,
            gifLoop: gifLoop,
            includeCredit: includeCredit
        )
        // Commit `lastRenderFingerprint` ONLY after the render succeeds (beside `lastCachedURL`)
        // so a failed or cancelled export never pairs a new fingerprint with a previous file.

        let dims: (width: UInt32, height: UInt32) = {
            if format == .gif {
                return controller.resolvedGifExportDimensions(preset: gifSizePreset)
            }
            return controller.resolvedExportDimensions(quality: quality)
        }()
        let config = ExportConfigDTO(
            width: dims.width, height: dims.height,
            fps: Double(format == .gif ? min(30, fps) : fps),
            format: format == .gif ? .gif : .mp4,
            quality: quality == .p720 ? .balanced : ((quality == .matchRecording || quality == .p2160) ? .master : .high),
            outputPath: destinationURL.path,
            muteRecording: controller.muteRecording
        )
        do {
            let snapshot = try controller.makeSnapshot()
            let basePlanDoc = try OpenScreenDocument(json: snapshot)
            let planDoc = includeCredit ? (try basePlanDoc.clonedWithMadeWithCredit()) : basePlanDoc
            let plan = try planDoc.exportPlan(config)
            lastExportPlan = plan
            let total = max(1, plan.totalFrames)
            lastVideoDurationSec = max(0.0, plan.totalDurationSec)
            exportStartTime = CACurrentMediaTime()
            progressSnapshot.begin(totalFrames: total)
            // Rust `export_project_native_cancellable` already applies `ExportProgressThrottle` (100ms).
            // Avoid a second 100ms throttle here so clock jitter never drops alternating progress ticks.
            let job = NativeRenderJob { [weak self] frame in
                Task { @MainActor [weak self] in
                    guard let self, self.isExporting else { return }
                    let elapsed = max(0.0, CACurrentMediaTime() - self.exportStartTime)
                    self.progressSnapshot.advance(frame: frame, elapsedSec: elapsed)
                    self.progress = self.progressSnapshot.fraction
                    if self.progressSnapshot.phase == .writing {
                        self.statusText = LocalizationManager.shared.string(
                            "export.writingFile",
                            fallback: "Finalizing file…"
                        )
                    } else {
                        self.statusText = "Rendering \(self.progressSnapshot.currentFrame) / \(total)"
                    }
                }
            }
            activeRender = job
            statusText = LocalizationManager.shared.string("export.preparing")
            isExporting = true
            exportTask = Task { [weak self, weak controller] in
                do {
                    try await Task.detached(priority: .userInitiated) {
                        try job.render(
                            snapshot: snapshot,
                            config: config,
                            loopGIF: gifLoop,
                            includeCredit: includeCredit
                        )
                    }.value
                    guard !Task.isCancelled, let self else { return }
                    let elapsed = max(0.0, CACurrentMediaTime() - self.exportStartTime)
                    let bytes = (try? FileManager.default.attributesOfItem(atPath: destinationURL.path)[.size] as? UInt64) ?? 0
                    self.progressSnapshot.finish(elapsedSec: elapsed)
                    self.progress = 1.0
                    self.lastWallDurationSec = elapsed
                    self.lastOutputBytes = bytes
                    self.savedWithCredit = includeCredit
                    self.exportedURL = destinationURL
                    self.lastRenderFingerprint = effectiveFingerprint
                    self.lastCachedURL = destinationURL
                    let committed = CachedExportRender(
                        fingerprint: effectiveFingerprint,
                        url: destinationURL,
                        videoDurationSec: self.lastVideoDurationSec,
                        wallDurationSec: elapsed,
                        fileSizeBytes: bytes
                    )
                    self.lastCommittedCache = committed
                    controller?.lastExportCache = committed
                    self.recordSuccessfulExport()
                    self.statusText = LocalizationManager.shared.string("export.complete")
                    self.activeRender = nil
                    self.isExporting = false
                    onRendered?(destinationURL)
                } catch {
                    guard !Task.isCancelled else { return }
                    self?.progressSnapshot.fail()
                    self?.errorMessage = error.localizedDescription
                    self?.statusText = LocalizationManager.shared.string("export.failed")
                    self?.activeRender = nil
                    self?.isExporting = false
                }
            }
        } catch {
            progressSnapshot.fail()
            errorMessage = error.localizedDescription
            statusText = LocalizationManager.shared.string("export.failed")
        }
    }
}

public struct ExportSheetView: View {
    public static let canonicalMp4FrameRates: [Int] = [24, 30, 60]
    public static let canonicalGifFrameRates: [Int] = [15, 20, 25, 30]

    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @StateObject private var coordinator: NativeExportCoordinator

    @State private var format: NativeExportFormat = .mp4
    @State private var quality: NativeExportQuality = .p1080
    @State private var gifSizePreset: NativeGifSizePreset = .medium
    @State private var fps: Int = 60
    @State private var gifLoop: Bool = true
    @Environment(\.dismiss) private var dismiss
    public var hostSize: CGSize?
    public var onClose: (() -> Void)?

    @MainActor
    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        coordinator: NativeExportCoordinator? = nil,
        initialFormat: NativeExportFormat = .mp4,
        hostSize: CGSize? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._coordinator = StateObject(wrappedValue: coordinator ?? NativeExportCoordinator())
        self._format = State(initialValue: initialFormat)
        self.hostSize = hostSize
        self.onClose = onClose
    }

    private func gifSizeLabel(_ preset: NativeGifSizePreset) -> String {
        switch preset {
        case .small: return i18n.string("export.sizeSmall")
        case .medium: return i18n.string("export.sizeMedium")
        case .large: return i18n.string("export.sizeLarge")
        case .original: return i18n.string("export.sizeOriginal")
        }
    }

    private var currentFingerprint: ExportRenderFingerprint {
        ExportRenderFingerprint.current(
            controller: controller,
            format: format,
            quality: quality,
            fps: fps,
            gifSize: gifSizePreset,
            gifLoop: gifLoop,
            includeCredit: services.exportCreditEnabled
        )
    }

    private var canReuseCurrentExport: Bool {
        coordinator.canReuseCachedExport(for: currentFingerprint, controller: controller)
    }

    public var body: some View {
        let p = services.palette
        let isFr = i18n.currentLocale.hasPrefix("fr")
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 960, idealHeight: nil, hostSize: hostSize)
        let overlayWidth = min(620, max(420, bounds.width - 48))

        CappedModalHeightLayout(maxHeight: bounds.maxHeight) {
            ZStack {
                // Base `Export & Share` configuration card (visibly framed behind the floating overlay)
                VStack(alignment: .leading, spacing: 20) {
                    // Pinned Header
                    HStack(alignment: .top) {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(i18n.string("export.shareHeading"))
                                .font(.system(size: 20, weight: .semibold))
                                .foregroundStyle(p.fgEmphasis)
                            Text(i18n.string("export.shareSubtitle"))
                                .font(.system(size: 13))
                                .foregroundStyle(p.muted)
                        }
                        Spacer()
                        Button {
                            if coordinator.isBusy {
                                return
                            }
                            closeEditorModal(onClose, fallback: dismiss)
                        } label: {
                            LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                                .foregroundStyle(p.muted)
                                .frame(width: 28, height: 28)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.osPlain)
                        .disabled(coordinator.isBusy)
                        .help(osNative: i18n.string("export.cancel"))
                    }

                    // Middle controls: adaptive vertical scroll ONLY if host window is shorter than content
                    if hostSize != nil {
                        ViewThatFits(in: .vertical) {
                            exportMiddleBody(palette: p, isFr: isFr)
                                .fixedSize(horizontal: false, vertical: true)
                            ScrollView(.vertical) {
                                exportMiddleBody(palette: p, isFr: isFr)
                                    .padding(.trailing, 4)
                            }
                        }
                    } else {
                        exportMiddleBody(palette: p, isFr: isFr)
                    }

                    // Pinned Option C v5 Footer: Left Cancel + 1 clean horizontal row of direct actions
                    exportFooterRow(palette: p, isFr: isFr, availableWidth: bounds.width - 48)
                }
                .padding(24)
                .frame(width: bounds.width)
                .allowsHitTesting(!coordinator.isOverlayPresented)

                // Unified Floating Progress & Result Overlay (`620pt` card centered over dimmed `Export & Share`)
                if coordinator.isOverlayPresented {
                    Color.black.opacity(0.54)
                        .contentShape(Rectangle())
                        .onTapGesture {
                            if !coordinator.isBusy {
                                coordinator.dismissOverlay()
                            }
                        }

                    floatingProgressAndResultOverlay(
                        palette: p,
                        isFr: isFr,
                        cardWidth: overlayWidth
                    )
                    .padding(.vertical, 16)
                }
            }
        }
        .background(p.surface)
        .osDefaultCursor()
        .onAppear {
            services.refreshShareStatus()
        }
        .onDisappear {
            coordinator.cleanupOnDisappear()
        }
        .onReceive(NotificationCenter.default.publisher(for: .openScreenDismissExportOverlay)) { _ in
            if coordinator.isOverlayPresented && !coordinator.isBusy {
                coordinator.dismissOverlay()
            }
        }
        .background {
            if !coordinator.isBusy {
                Button {
                    if coordinator.isOverlayPresented {
                        coordinator.dismissOverlay()
                    } else {
                        closeEditorModal(onClose, fallback: dismiss)
                    }
                } label: {
                    Text(i18n.pick(en: "Dismiss export", fr: "Fermer l’export", fa: "بستن پنجرهٔ خروجی"))
                        .frame(width: 0, height: 0)
                }
                .buttonStyle(.osPlain)
                .keyboardShortcut(.cancelAction)
                .opacity(0)
                .accessibilityHidden(true)
            }
        }
        .onExitCommand {
            guard !coordinator.isBusy else { return }
            if coordinator.isOverlayPresented {
                coordinator.dismissOverlay()
            } else {
                closeEditorModal(onClose, fallback: dismiss)
            }
        }
        .onChange(of: coordinator.exportedURL) { url in
            guard url != nil else { return }
            // Ensure focus is never stranded on a disabled Export button after completion,
            // so pressing Escape reliably dismisses the floating overlay.
            let hostWindow = NSApp.keyWindow ?? NSApp.mainWindow
            hostWindow?.makeKeyAndOrderFront(nil)
            hostWindow?.makeFirstResponder(nil)
        }
    }

    // MARK: - Configure Body & Smart-Cache Banner

    private func exportMiddleBody(palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            // Format choice row (`MP4 | GIF`)
            HStack(spacing: 10) {
                exportChoiceButton(
                    icon: "film",
                    fallback: "film",
                    title: "MP4",
                    subtitle: nil,
                    active: format == .mp4,
                    height: 44,
                    palette: p
                ) { format = .mp4; fps = 60 }

                exportChoiceButton(
                    icon: "download",
                    fallback: "photo.on.rectangle",
                    title: "GIF",
                    subtitle: nil,
                    active: format == .gif,
                    height: 44,
                    palette: p
                ) { format = .gif; fps = 20 }
            }

            if format == .mp4 {
                // Quality row (`720p | 1080p | 4K | Source`) resolved from Rust SSOT `compute_export_dimensions`
                let d720 = controller.resolvedExportDimensions(quality: .p720)
                let d1080 = controller.resolvedExportDimensions(quality: .p1080)
                let d2160 = controller.resolvedExportDimensions(quality: .p2160)
                let dSource = controller.resolvedExportDimensions(quality: .matchRecording)
                VStack(alignment: .leading, spacing: 8) {
                    Text(i18n.string("export.quality"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg)

                    HStack(spacing: 10) {
                        exportChoiceButton(
                            icon: nil,
                            fallback: "",
                            title: "720p",
                            subtitle: "\(d720.width) × \(d720.height)",
                            active: quality == .p720,
                            height: 54,
                            palette: p
                        ) { quality = .p720 }

                        exportChoiceButton(
                            icon: nil,
                            fallback: "",
                            title: "1080p",
                            subtitle: "\(d1080.width) × \(d1080.height)",
                            active: quality == .p1080,
                            height: 54,
                            palette: p
                        ) { quality = .p1080 }

                        exportChoiceButton(
                            icon: nil,
                            fallback: "",
                            title: "4K",
                            subtitle: "\(d2160.width) × \(d2160.height)",
                            active: quality == .p2160,
                            height: 54,
                            palette: p
                        ) { quality = .p2160 }

                        exportChoiceButton(
                            icon: nil,
                            fallback: "",
                            title: i18n.string("export.source"),
                            subtitle: "\(dSource.width) × \(dSource.height)",
                            active: quality == .matchRecording,
                            height: 54,
                            palette: p
                        ) { quality = .matchRecording }
                    }
                }
            } else {
                // GIF Size row (`Small` | `Medium` | `Large` | `Original`)
                VStack(alignment: .leading, spacing: 8) {
                    Text(i18n.string("export.size"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg)

                    HStack(spacing: 10) {
                        ForEach(NativeGifSizePreset.allCases) { preset in
                            let dims = controller.resolvedGifExportDimensions(preset: preset)
                            exportChoiceButton(
                                icon: nil,
                                fallback: "",
                                title: gifSizeLabel(preset),
                                subtitle: "\(dims.width) × \(dims.height)",
                                active: gifSizePreset == preset,
                                height: 54,
                                palette: p
                            ) { gifSizePreset = preset }
                        }
                    }
                }
            }

            // Frame rate row (`24 | 30 | 60` for MP4, `15 | 20 | 25 | 30` for GIF)
            VStack(alignment: .leading, spacing: 8) {
                Text(i18n.string("export.frameRate"))
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(p.fg)

                HStack(spacing: 10) {
                    ForEach(format == .mp4 ? Self.canonicalMp4FrameRates : Self.canonicalGifFrameRates, id: \.self) { rate in
                        exportChoiceButton(
                            icon: nil,
                            fallback: "",
                            title: "\(rate)",
                            subtitle: nil,
                            active: fps == rate,
                            height: 36,
                            palette: p
                        ) { fps = rate }
                    }
                }
            }

            if format == .gif {
                HStack {
                    Text(i18n.string("export.loopGif"))
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fg)
                    Spacer()
                    Toggle("", isOn: $gifLoop)
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .tint(p.brand)
                        .osInteractiveCursor()
                }
            }

            // Opt-in "Made with OpenScreen" export credit toggle (`dlg.export.made_with_credit`, #1702)
            HStack {
                Text(i18n.string(
                    "editor.exportDialog.madeWithCredit",
                    fallback: "“Made with OpenScreen” credit"
                ))
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(p.fg)
                Spacer()
                Toggle("", isOn: Binding(
                    get: { services.exportCreditEnabled },
                    set: { val in
                        services.exportCreditEnabled = val
                        controller.onPreviewNeedsRender?()
                    }
                ))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .tint(p.brand)
                .osInteractiveCursor()
            }

            // Subtle green smart-cache banner when a matching on-disk render already exists
            if !coordinator.isOverlayPresented && canReuseCurrentExport {
                let badge = currentFingerprint.summaryBadge(isFr: isFr)
                HStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.brand)
                    Text(
                        isFr
                            ? "Rendu identique prêt (\(badge)) — partage instantané sans ré-encoder"
                            : "Matching render already ready (\(badge)) — skips re-rendering"
                    )
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(p.brand)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(p.brand.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(p.brand.opacity(0.45), lineWidth: 1)
                )
            }
        }
    }

    // MARK: - Direct Footer Destinations (`dlg.export.share_destinations`)

    private func exportFooterRow(
        palette p: ResolvedThemePalette,
        isFr: Bool,
        availableWidth: CGFloat
    ) -> some View {
        let disabled = coordinator.isBusy || controller.isEmptyProject
        let compact = availableWidth < 740
        let showYouTube = services.shareStatus.youtubeEnabled && format != .gif

        return HStack(spacing: 8) {
            // Left: Cancel
            Button {
                closeEditorModal(onClose, fallback: dismiss)
            } label: {
                Text(i18n.string("export.cancel"))
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 14)
                    .frame(height: 36)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                    .contentShape(RoundedRectangle(cornerRadius: 9))
            }
            .buttonStyle(.osPlain)
            .disabled(coordinator.isBusy)

            Spacer(minLength: 8)

            // Right: 1 clean horizontal row of direct 1-click destinations
            HStack(spacing: 8) {
                Button {
                    triggerQuickDestination(.copyClipboard)
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("copy", size: 13.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                        Text(compact
                            ? (isFr ? "Copier" : "Copy")
                            : (isFr ? "Copier (⌘V)" : "Copy (⌘V)"))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(disabled ? p.muted : p.fgEmphasis)
                    .padding(.horizontal, compact ? 10 : 12)
                    .frame(height: 36)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                    .contentShape(RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(.osPlain)
                .disabled(disabled)
                .accessibilityIdentifier("dlg.export.copy_video")

                Button {
                    triggerQuickDestination(.googleDrive)
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("share-2", size: 13.5, strokeWidth: 2.0, fallback: "icloud.and.arrow.up")
                        Text(compact ? "Drive" : "Google Drive")
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(disabled ? p.muted : p.fgEmphasis)
                    .padding(.horizontal, compact ? 10 : 12)
                    .frame(height: 36)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                    .contentShape(RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(.osPlain)
                .disabled(disabled)

                if showYouTube {
                    Button {
                        triggerQuickDestination(.youtubeUnlisted)
                    } label: {
                        HStack(spacing: 6) {
                            LucideIconView("play", size: 13, strokeWidth: 2.0, fallback: "play.rectangle")
                            Text(compact
                                ? "YouTube"
                                : (isFr ? "YouTube (Non répertorié)" : "YouTube (Unlisted)"))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(disabled ? p.muted : p.fgEmphasis)
                        .padding(.horizontal, compact ? 10 : 12)
                        .frame(height: 36)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                        .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                        .contentShape(RoundedRectangle(cornerRadius: 9))
                    }
                    .buttonStyle(.osPlain)
                    .disabled(disabled)
                }

                // Primary Emerald CTA: Export MP4 / Export GIF (opens NSSavePanel)
                Button {
                    chooseSavePathAndExport()
                } label: {
                    HStack(spacing: 7) {
                        LucideIconView("download", size: 14, strokeWidth: 2.0, fallback: "square.and.arrow.up")
                        Text(format == .mp4 ? i18n.string("export.exportMp4") : i18n.string("export.exportGif"))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(disabled ? p.muted : p.accentOn)
                    .padding(.horizontal, 16)
                    .frame(height: 36)
                    .background(disabled ? p.surface2 : p.brand, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(
                        RoundedRectangle(cornerRadius: 9)
                            .stroke(disabled ? p.border : Color.clear, lineWidth: 1)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(.osPlain)
                .disabled(disabled)
            }
            .accessibilityIdentifier("dlg.export.share_destinations")
        }
    }

    // MARK: - Unified Floating Progress & Result Overlay (`620pt`)

    private func overlayTitle(isFr: Bool) -> String {
        if coordinator.isExporting {
            switch coordinator.activeDestination {
            case .googleDrive:
                return isFr ? "Rendu pour Google Drive…" : "Rendering for Google Drive…"
            case .youtubeUnlisted:
                return isFr ? "Rendu pour YouTube…" : "Rendering for YouTube…"
            case .copyClipboard:
                if format == .gif {
                    return isFr ? "Préparation du GIF…" : "Preparing GIF to copy…"
                }
                return isFr ? "Préparation de la copie…" : "Preparing video to copy…"
            case .localFile:
                if format == .gif {
                    return isFr ? "Export du GIF…" : "Exporting GIF…"
                }
                return isFr ? "Export de la vidéo…" : "Exporting MP4…"
            }
        }
        if coordinator.errorMessage != nil {
            return isFr ? "Échec de l’export" : "Export failed"
        }
        switch coordinator.activeDestination {
        case .googleDrive:
            if coordinator.isShareBusy {
                return isFr ? "Envoi vers Google Drive…" : "Uploading to Google Drive…"
            }
            if coordinator.sharePhase == .error {
                return isFr ? "Échec de l’envoi Google Drive" : "Google Drive upload failed"
            }
            return isFr ? "Partagé sur Google Drive" : "Shared on Google Drive"
        case .youtubeUnlisted:
            if coordinator.isShareBusy {
                return isFr ? "Envoi vers YouTube…" : "Uploading to YouTube…"
            }
            if coordinator.sharePhase == .error {
                return isFr ? "Échec de l’envoi YouTube" : "YouTube upload failed"
            }
            return isFr ? "Envoyé sur YouTube (Non répertorié)" : "Uploaded to YouTube (Unlisted)"
        case .copyClipboard:
            if !coordinator.copyClipboardSucceeded {
                return isFr ? "Copie dans le presse-papiers impossible" : "Clipboard copy failed"
            }
            if format == .gif {
                return isFr ? "GIF copié dans le presse-papiers" : "GIF copied to clipboard"
            }
            return isFr ? "Vidéo copiée dans le presse-papiers" : "Video copied to clipboard"
        case .localFile:
            return isFr ? "Export terminé" : "Export complete"
        }
    }

    private func floatingProgressAndResultOverlay(
        palette p: ResolvedThemePalette,
        isFr: Bool,
        cardWidth: CGFloat
    ) -> some View {
        let badge = (coordinator.isExporting ? currentFingerprint : (coordinator.lastRenderFingerprint ?? currentFingerprint))
            .summaryBadge(isFr: isFr)

        return VStack(alignment: .leading, spacing: 16) {
            // Overlay header
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(overlayTitle(isFr: isFr))
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(badge)
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .lineLimit(1)
                }
                Spacer()
                if !coordinator.isBusy {
                    Button {
                        coordinator.dismissOverlay()
                    } label: {
                        LucideIconView("close", size: 14, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: isFr ? "Fermer" : "Close")
                }
            }

            // Focused single status / result card
            overlayBodyCard(palette: p, isFr: isFr)

            // Optional first-export GitHub Star prompt
            if !coordinator.isBusy && coordinator.errorMessage == nil && coordinator.showStarPrompt {
                starPromptCard(palette: p, isFr: isFr)
            }

            // Overlay Footer
            HStack {
                Spacer()
                if coordinator.isExporting {
                    Button {
                        coordinator.cancel()
                    } label: {
                        Text(i18n.string("export.cancel"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 16)
                            .frame(height: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                } else if coordinator.isShareBusy {
                    Button {
                        coordinator.cancelShareUpload()
                    } label: {
                        Text(i18n.string("export.cancel"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 16)
                            .frame(height: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                } else if coordinator.errorMessage != nil {
                    Button {
                        coordinator.dismissOverlay()
                    } label: {
                        Text(isFr ? "Fermer" : "Close")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 16)
                            .frame(height: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                } else {
                    Button {
                        coordinator.dismissOverlay()
                    } label: {
                        Text(isFr ? "Terminé" : "Done")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.accentOn)
                            .padding(.horizontal, 18)
                            .frame(height: 34)
                            .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                            .contentShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                }
            }
        }
        .padding(22)
        .frame(width: cardWidth)
        .background(p.surface, in: RoundedRectangle(cornerRadius: 16))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .stroke(p.borderHi, lineWidth: 1)
        )
        .shadow(color: .black.opacity(0.45), radius: 28, y: 12)
    }

    @ViewBuilder
    private func overlayBodyCard(palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        if coordinator.isExporting {
            renderProgressCard(palette: p, isFr: isFr)
        } else if let err = coordinator.errorMessage {
            renderErrorCard(error: err, palette: p, isFr: isFr)
        } else if let url = coordinator.exportedURL {
            switch coordinator.activeDestination {
            case .googleDrive, .youtubeUnlisted:
                cloudShareCard(fileURL: url, palette: p, isFr: isFr)
            case .copyClipboard:
                copyClipboardResultCard(url: url, palette: p, isFr: isFr)
            case .localFile:
                localExportResultCard(url: url, palette: p, isFr: isFr)
            }
        }
    }

    private func renderProgressCard(palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        let snap = coordinator.progressSnapshot
        let fraction = snap.fraction
        let pct = snap.percentage
        let stepPrefix = coordinator.activeDestination.shareProvider != nil
            ? (isFr ? "Étape 1/2 · " : "Step 1/2 · ")
            : ""
        let phaseBase: String = {
            switch snap.phase {
            case .preparing:
                return i18n.string("export.preparing")
            case .writing:
                return i18n.string("export.writingFile", fallback: isFr ? "Finalisation du fichier…" : "Finalizing file…")
            default:
                return format == .gif
                    ? i18n.string("export.renderingGif", fallback: isFr ? "Rendu du GIF…" : "Rendering GIF…")
                    : i18n.string("export.renderingFrames", fallback: isFr ? "Rendu de la vidéo…" : "Rendering video…")
            }
        }()
        let detailLine: String = {
            if snap.phase == .preparing {
                return i18n.string(
                    "export.preparingEncoder",
                    fallback: i18n.pick(
                        en: "Preparing timeline and encoder…",
                        fr: "Préparation de la timeline et de l’encodeur…",
                        fa: "در حال آماده‌سازی خط زمان و کدگذار…"
                    )
                )
            }
            if snap.phase == .writing {
                let total = snap.totalFrames
                return isFr
                    ? "\(total) images · Finalisation…"
                    : "Frame \(total) of \(total) · Finalizing…"
            }
            if let eta = snap.etaSeconds {
                if eta < 1.5 {
                    return isFr
                        ? "\(snap.currentFrame) / \(snap.totalFrames) images · Presque terminé"
                        : "Frame \(snap.currentFrame) of \(snap.totalFrames) · Almost done"
                }
                let etaInt = Int(eta.rounded())
                return isFr
                    ? "\(snap.currentFrame) / \(snap.totalFrames) images · environ \(etaInt) s restantes"
                    : "Frame \(snap.currentFrame) of \(snap.totalFrames) · about \(etaInt)s left"
            }
            return "\(snap.currentFrame) / \(snap.totalFrames)"
        }()

        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(stepPrefix)\(phaseBase)")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Text("\(pct)%")
                    .font(.system(size: 12.5, weight: .semibold).monospacedDigit())
                    .foregroundStyle(p.brand)
            }

            progressTrack(fraction: fraction, minimumVisible: pct > 0, palette: p)

            Text(detailLine)
                .font(.system(size: 11).monospacedDigit())
                .foregroundStyle(p.muted)
                .lineLimit(1)
        }
        .padding(14)
        .background(p.surface2, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderHi, lineWidth: 1))
    }

    private func renderErrorCard(error: String, palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(isFr ? "L’export a échoué" : "Export failed")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(p.danger)
            Text(error)
                .font(.system(size: 12))
                .foregroundStyle(p.fg)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.danger.opacity(0.55), lineWidth: 1))
    }

    private func cloudShareCard(fileURL: URL, palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        let provider: ShareProviderDTO = coordinator.activeDestination == .youtubeUnlisted
            ? .youtubeUnlisted
            : .googleDrive
        let provLabel = provider == .youtubeUnlisted
            ? (isFr ? "YouTube (Non répertorié)" : "YouTube (Unlisted)")
            : "Google Drive"
        let shortMeta = shortDurationAndSizeMeta()

        return Group {
            if coordinator.isShareBusy || coordinator.sharePhase == .idle {
                let pct: Double = coordinator.shareTotalBytes > 0
                    ? min(1.0, max(0.0, Double(coordinator.shareUploadedBytes) / Double(coordinator.shareTotalBytes)))
                    : 0.0
                let pctInt = Int((pct * 100.0).rounded())
                let stepPrefix = isFr ? "Étape 2/2 · " : "Step 2/2 · "
                let statusMsg: String = {
                    if coordinator.sharePhase == .authorizing {
                        return isFr
                            ? "\(stepPrefix)Connexion à \(provLabel) dans votre navigateur…"
                            : "\(stepPrefix)Sign in to \(provLabel) in your browser…"
                    }
                    if coordinator.shareTotalBytes > 0 && coordinator.sharePhase == .uploading {
                        return isFr
                            ? "\(stepPrefix)Envoi vers \(provLabel)… \(pctInt)%"
                            : "\(stepPrefix)Uploading to \(provLabel)… \(pctInt)%"
                    }
                    if coordinator.sharePhase == .finalizing {
                        return isFr
                            ? "\(stepPrefix)Finalisation du lien \(provLabel)…"
                            : "\(stepPrefix)Finalizing \(provLabel) link…"
                    }
                    return isFr
                        ? "\(stepPrefix)Préparation de l’envoi vers \(provLabel)…"
                        : "\(stepPrefix)Preparing upload to \(provLabel)…"
                }()

                VStack(alignment: .leading, spacing: 10) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(statusMsg)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                            .lineLimit(1)
                        Spacer()
                        Text(shortMeta)
                            .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(p.muted)
                    }

                    let barFrac = (coordinator.sharePhase == .authorizing || coordinator.shareTotalBytes == 0)
                        ? 0.22
                        : pct
                    progressTrack(fraction: barFrac, minimumVisible: true, palette: p)

                    Text(
                        isFr
                            ? "Envoi direct depuis votre ordinateur — aucun serveur OpenScreen"
                            : "Uploading directly from your computer — zero OpenScreen server"
                    )
                    .font(.system(size: 11))
                    .foregroundStyle(p.muted)
                }
                .padding(14)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderHi, lineWidth: 1))
            } else if coordinator.sharePhase == .done, let sharedURL = coordinator.shareURL {
                let linkCopied = coordinator.copyFeedbackTag == "shareUrl"
                VStack(alignment: .leading, spacing: 10) {
                    HStack(alignment: .firstTextBaseline) {
                        HStack(spacing: 6) {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(p.brand)
                            Text(isFr ? "Lien copié dans le presse-papiers" : "Link copied to clipboard")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(p.brand)
                        }
                        Spacer()
                        Text(shortMeta)
                            .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                            .foregroundStyle(p.muted)
                    }

                    Text(sharedURL)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(p.fgEmphasis)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    HStack(spacing: 8) {
                        Button {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(sharedURL, forType: .string)
                            coordinator.flashCopyFeedback("shareUrl")
                        } label: {
                            HStack(spacing: 5) {
                                LucideIconView("copy", size: 12.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                                Text(linkCopied
                                    ? (isFr ? "✓ Lien copié !" : "✓ Link copied!")
                                    : (isFr ? "Copier le lien" : "Copy link"))
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)
                            }
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(linkCopied ? p.brand : p.fgEmphasis)
                            .padding(.horizontal, 12)
                            .frame(height: 28)
                            .background(linkCopied ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(
                                RoundedRectangle(cornerRadius: 7)
                                    .stroke(linkCopied ? p.brand.opacity(0.6) : p.border, lineWidth: 1)
                            )
                        }
                        .buttonStyle(.osPlain)

                        Button {
                            if let parsed = URL(string: sharedURL) {
                                NSWorkspace.shared.open(parsed)
                            }
                        } label: {
                            Text(isFr ? "Ouvrir le lien" : "Open link")
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(p.fg)
                                .padding(.horizontal, 12)
                                .frame(height: 28)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.brand.opacity(0.11), in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.brand.opacity(0.55), lineWidth: 1))
            } else {
                // Share error state
                VStack(alignment: .leading, spacing: 10) {
                    Text(isFr ? "Impossible d’envoyer vers \(provLabel)" : "Couldn’t upload to \(provLabel)")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.danger)
                    Text(coordinator.shareErrorMessage ?? (isFr ? "L’envoi a échoué" : "Upload failed"))
                        .font(.system(size: 12))
                        .foregroundStyle(p.fg)
                        .fixedSize(horizontal: false, vertical: true)

                    HStack(spacing: 8) {
                        Button {
                            coordinator.startShareUpload(
                                provider: provider,
                                fileURL: fileURL,
                                controller: controller,
                                services: services,
                                i18n: i18n
                            )
                        } label: {
                            Text(isFr ? "Réessayer" : "Retry")
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(p.fgEmphasis)
                                .padding(.horizontal, 12)
                                .frame(height: 28)
                                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.brand.opacity(0.55), lineWidth: 1))
                        }
                        .buttonStyle(.osPlain)

                        if coordinator.shareOAuthMissing {
                            Button {
                                let panel = NSOpenPanel()
                                panel.allowedContentTypes = [.json]
                                panel.allowsMultipleSelection = false
                                panel.canChooseDirectories = false
                                NSApp.activate(ignoringOtherApps: true)
                                if panel.runModal() == .OK, let jsonURL = panel.url {
                                    do {
                                        _ = try services.importGoogleOAuthJSON(from: jsonURL)
                                        coordinator.startShareUpload(
                                            provider: provider,
                                            fileURL: fileURL,
                                            controller: controller,
                                            services: services,
                                            i18n: i18n
                                        )
                                    } catch {
                                        coordinator.shareErrorMessage = isFr
                                            ? "JSON OAuth Google invalide : \(error.localizedDescription)"
                                            : "Invalid Google OAuth JSON: \(error.localizedDescription)"
                                    }
                                }
                            } label: {
                                Text(isFr ? "Importer JSON OAuth…" : "Import OAuth JSON…")
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(p.fg)
                                    .padding(.horizontal, 12)
                                    .frame(height: 28)
                                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.danger.opacity(0.55), lineWidth: 1))
            }
        }
    }

    private func copyClipboardResultCard(url: URL, palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        let copied = coordinator.copyFeedbackTag == "copyVideo"
        let copyOk = coordinator.copyClipboardSucceeded
        let shortMeta = shortDurationAndSizeMeta()

        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                HStack(spacing: 6) {
                    Image(systemName: copyOk ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                        .foregroundStyle(copyOk ? p.brand : p.danger)
                    Text(
                        copyOk
                            ? (isFr
                                ? "Prêt à coller (⌘V) dans Slack, Discord, Mail, GitHub…"
                                : "Ready to paste (⌘V) into Slack, Discord, Mail, GitHub…")
                            : (isFr
                                ? "Fichier prêt — copie dans le presse-papiers échouée, cliquez sur Copier à nouveau"
                                : "File ready — clipboard copy failed, click Copy again")
                    )
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(copyOk ? p.brand : p.danger)
                }
                Spacer()
                Text(shortMeta)
                    .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(p.muted)
            }

            Text("\(i18n.string("export.savedTo", fallback: isFr ? "Enregistré dans" : "Saved to")) \(url.path)")
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(p.muted)
                .lineLimit(1)
                .truncationMode(.middle)

            HStack(spacing: 8) {
                Button {
                    let ok = NativeFileActions.copyFileObject(url, isFr: isFr, services: services)
                    coordinator.copyClipboardSucceeded = ok
                    if ok {
                        coordinator.flashCopyFeedback("copyVideo")
                    }
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("copy", size: 12.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                        Text(copied
                            ? (isFr ? "✓ Copié ! (⌘V)" : "✓ Copied! (⌘V)")
                            : (isFr ? "Copier à nouveau (⌘V)" : "Copy again (⌘V)"))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.brand.opacity(0.55), lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .accessibilityIdentifier("dlg.export.copy_video")

                Button {
                    NSWorkspace.shared.activateFileViewerSelecting([url])
                } label: {
                    HStack(spacing: 6) {
                        LucideIconView("folder-open", size: 12.5, strokeWidth: 2.0, fallback: "folder")
                        Text(i18n.string("export.revealFinder", fallback: isFr ? "Afficher dans le Finder" : "Show in Finder"))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.fg)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.brand.opacity(0.11), in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.brand.opacity(0.55), lineWidth: 1))
    }

    private func localExportResultCard(url: URL, palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        let videoHms = ExportRecapFormatter.formatHms(coordinator.lastVideoDurationSec)
        let wallHms = ExportRecapFormatter.formatHms(coordinator.lastWallDurationSec)
        let sizeStr = ExportRecapFormatter.formatBytes(coordinator.lastOutputBytes)
        let titleText = format == .gif
            ? i18n.string("export.exportedGif", fallback: isFr ? "GIF exporté" : "GIF exported")
            : i18n.string("export.exportedVideo", fallback: isFr ? "Vidéo exportée" : "Video exported")
        let ofLabel = format == .gif
            ? i18n.pick(en: "of GIF exported in", fr: "de GIF exporté en", fa: "از GIF پردازش شد در")
            : i18n.string("export.exportedVideoOf", fallback: isFr ? "de vidéo exportée en" : "of video exported in")
        let recapBase = "\(videoHms) \(ofLabel) \(wallHms)"
        let recapText = sizeStr.isEmpty ? recapBase : "\(recapBase) · \(sizeStr)"

        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(p.brand)
                    Text(titleText)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.brand)
                }
                Spacer()
                Text(recapText)
                    .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(p.muted)
            }

            Text("\(i18n.string("export.savedTo", fallback: isFr ? "Enregistré dans" : "Saved to")) \(url.path)")
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(p.fg)
                .lineLimit(1)
                .truncationMode(.middle)

            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    exportDonePrimaryActions(url: url, isFr: isFr, palette: p)
                    exportDoneSecondaryActions(url: url, isFr: isFr, palette: p)
                }
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 8) {
                        exportDonePrimaryActions(url: url, isFr: isFr, palette: p)
                    }
                    HStack(spacing: 8) {
                        exportDoneSecondaryActions(url: url, isFr: isFr, palette: p)
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.brand.opacity(0.11), in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.brand.opacity(0.55), lineWidth: 1))
    }

    @ViewBuilder
    private func exportDonePrimaryActions(url: URL, isFr: Bool, palette p: ResolvedThemePalette) -> some View {
        let videoCopied = coordinator.copyFeedbackTag == "copyVideo"
        Button {
            if NativeFileActions.copyFileObject(url, isFr: isFr, services: services) {
                coordinator.flashCopyFeedback("copyVideo")
            }
        } label: {
            HStack(spacing: 5) {
                LucideIconView("copy", size: 12.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                Text(videoCopied
                    ? (isFr ? "✓ Copié !" : "✓ Copied!")
                    : (isFr ? "Copier la vidéo (⌘V)" : "Copy video (⌘V)"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(p.fgEmphasis)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.brand.opacity(0.55), lineWidth: 1))
        }
        .buttonStyle(.osPlain)
        .accessibilityIdentifier("dlg.export.copy_video")

        ShareLink(item: url) {
            HStack(spacing: 5) {
                LucideIconView("share-2", size: 12.5, strokeWidth: 2.0, fallback: "square.and.arrow.up")
                Text(isFr ? "Partager…" : "Share…")
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(p.fg)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)

        Button {
            NSWorkspace.shared.activateFileViewerSelecting([url])
        } label: {
            HStack(spacing: 5) {
                LucideIconView("folder-open", size: 12.5, strokeWidth: 2.0, fallback: "folder")
                Text(i18n.string("export.revealFinder", fallback: isFr ? "Afficher dans le Finder" : "Show in Finder"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(p.fg)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
    }

    @ViewBuilder
    private func exportDoneSecondaryActions(url: URL, isFr: Bool, palette p: ResolvedThemePalette) -> some View {
        let pathCopied = coordinator.copyFeedbackTag == "copyPath"
        Button {
            if NativeFileActions.copyFilePath(url.path, i18n: i18n, services: services) {
                coordinator.flashCopyFeedback("copyPath")
            }
        } label: {
            HStack(spacing: 5) {
                LucideIconView("copy", size: 12.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                Text(pathCopied
                    ? (isFr ? "✓ Chemin copié !" : "✓ Path copied!")
                    : i18n.string("editor.contextMenu.copyFilePath", fallback: "Copy file path"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(pathCopied ? p.brand : p.fg)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).stroke(pathCopied ? p.brand.opacity(0.55) : p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)

        Button {
            NSWorkspace.shared.open(url)
        } label: {
            Text(i18n.string("recordings.open"))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(p.fg)
                .padding(.horizontal, 10)
                .frame(height: 28)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
    }

    private func starPromptCard(palette p: ResolvedThemePalette, isFr: Bool) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(
                i18n.string(
                    "export.starPrompt",
                    fallback: isFr
                        ? "OpenScreen est gratuit et sous licence MIT. Une étoile sur GitHub aide d’autres personnes à le découvrir."
                        : "OpenScreen is free and MIT licensed. A star on GitHub helps other people find it."
                )
            )
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(p.fgEmphasis)

            HStack(spacing: 8) {
                Button {
                    coordinator.openGitHubRepoAndDismissStarPrompt()
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "star.fill")
                            .font(.system(size: 11))
                        Text(
                            i18n.string(
                                "export.starOnGithub",
                                fallback: i18n.pick(
                                    en: "Star on GitHub",
                                    fr: "Mettre une étoile sur GitHub",
                                    fa: "ستاره دادن در GitHub"
                                )
                            )
                        )
                    }
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.accentOn)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(p.brand, in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)

                Button {
                    coordinator.dismissStarPrompt()
                } label: {
                    Text(
                        i18n.string(
                            "export.starPromptNoThanks",
                            fallback: i18n.pick(
                                en: "No thanks",
                                fr: "Non merci",
                                fa: "نه، ممنون"
                            )
                        )
                    )
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.surface2, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderHi, lineWidth: 1))
    }

    private func progressTrack(
        fraction: Double,
        minimumVisible: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        GeometryReader { geo in
            let trackW = max(20, geo.size.width)
            let clamped = min(1.0, max(0.0, fraction))
            let fillW = minimumVisible ? max(6, trackW * CGFloat(clamped)) : 0
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(p.border)
                    .frame(height: 8)
                if fillW > 0 {
                    Capsule()
                        .fill(p.brand)
                        .frame(width: fillW, height: 8)
                        .animation(.easeOut(duration: 0.15), value: clamped)
                }
            }
        }
        .frame(height: 8)
    }

    private func shortDurationAndSizeMeta() -> String {
        let videoHms = ExportRecapFormatter.formatHms(coordinator.lastVideoDurationSec)
        let sizeStr = ExportRecapFormatter.formatBytes(coordinator.lastOutputBytes)
        return sizeStr.isEmpty ? videoHms : "\(videoHms) · \(sizeStr)"
    }

    private func exportChoiceButton(
        icon: String?,
        fallback: String,
        title: String,
        subtitle: String?,
        active: Bool,
        height: CGFloat,
        palette p: ResolvedThemePalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            VStack(spacing: 2) {
                HStack(spacing: 7) {
                    if let icon {
                        LucideIconView(icon, size: 15, strokeWidth: 2.0, fallback: fallback)
                            .foregroundStyle(active ? p.fgEmphasis : p.muted)
                    }
                    Text(title)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(active ? p.fgEmphasis : p.fg2)
                }
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                }
            }
            .frame(maxWidth: .infinity, minHeight: height, maxHeight: height)
            .background(active ? p.accentSoft : p.surface2.opacity(0.85), in: RoundedRectangle(cornerRadius: 9))
            .overlay(
                RoundedRectangle(cornerRadius: 9)
                    .stroke(active ? p.brand : p.border, lineWidth: 1)
            )
        }
        .buttonStyle(.osPlain)
    }

    private func triggerQuickDestination(_ destination: NativeExportDestination) {
        if destination.requiresMp4 && format == .gif {
            format = .mp4
            if !Self.canonicalMp4FrameRates.contains(fps) {
                fps = 60
            }
        }
        coordinator.executeDestination(
            destination,
            controller: controller,
            services: services,
            i18n: i18n,
            format: format,
            quality: quality,
            fps: fps,
            gifLoop: gifLoop,
            gifSizePreset: gifSizePreset,
            includeCredit: services.exportCreditEnabled
        )
    }

    private func chooseSavePathAndExport() {
        let hostWindow = NSApp.keyWindow ?? NSApp.mainWindow
        let panel = NSSavePanel()
        panel.allowedContentTypes = [format == .mp4 ? .mpeg4Movie : .gif]
        let baseTitle = controller.document.project.title.replacingOccurrences(of: " ", with: "_")
        panel.nameFieldStringValue = "\(baseTitle).\(format == .mp4 ? "mp4" : "gif")"
        let response = panel.runModal()
        hostWindow?.makeKeyAndOrderFront(nil)
        hostWindow?.makeFirstResponder(nil)
        if response == .OK, let url = panel.url {
            coordinator.executeDestination(
                .localFile,
                controller: controller,
                services: services,
                i18n: i18n,
                format: format,
                quality: quality,
                fps: fps,
                gifLoop: gifLoop,
                gifSizePreset: gifSizePreset,
                includeCredit: services.exportCreditEnabled,
                localDestinationURL: url
            )
        }
    }
}
