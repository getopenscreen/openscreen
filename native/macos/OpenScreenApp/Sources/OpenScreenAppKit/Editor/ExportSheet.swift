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
}

public enum NativeExportPhase: Equatable, Sendable {
    case idle
    case preparing
    case rendering
    case writing
    case done
    case error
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
    private static var activeExportCount: Int = 0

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
    @Published public var progress: Double = 0.0
    @Published public var progressSnapshot: ExportProgressSnapshot = ExportProgressSnapshot()
    @Published public var statusText: String = ""
    @Published public var exportedURL: URL?
    /// True iff the most recently completed export was rendered with the opt-in
    /// `"Made with OpenScreen"` credit enabled (`#1702`), gating the Share on X button.
    @Published public var savedWithCredit: Bool = false
    @Published public var lastVideoDurationSec: Double = 0.0
    @Published public var lastWallDurationSec: Double = 0.0
    @Published public var showStarPrompt: Bool = false
    @Published public var lastExportPlan: ExportPlanDTO?
    @Published public var errorMessage: String?

    private let userDefaults: UserDefaults
    private var exportTask: Task<Void, Never>?
    private var activeRender: NativeRenderJob?
    private var exportStartTime: CFTimeInterval = 0

    public init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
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

    public func shareExportOnX() {
        let raw = (try? OpenScreenEngine.madeWithShareURL())
            ?? "https://x.com/intent/tweet?text=Made%20with%20OpenScreen&url=https%3A%2F%2Fgithub.com%2Fgetopenscreen%2Fopenscreen"
        if let url = URL(string: raw) {
            NSWorkspace.shared.open(url)
        }
    }

    public func cancel() {
        activeRender?.cancel()
        activeRender = nil
        exportTask?.cancel()
        exportTask = nil
        isExporting = false
        progressSnapshot.reset()
        progress = 0.0
        statusText = LocalizationManager.shared.string("export.cancelled")
    }

    public func startExport(
        controller: AppDocumentController,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifLoop: Bool,
        gifSizePreset: NativeGifSizePreset = .medium,
        includeCredit: Bool = false,
        destinationURL: URL
    ) {
        cancel()
        // Pause live playback immediately so preview decoders & audio stop competing with export (`EXP-P0-1`).
        controller.stopPlayback()
        progress = 0
        errorMessage = nil
        exportedURL = nil
        savedWithCredit = false
        showStarPrompt = false
        lastVideoDurationSec = 0.0
        lastWallDurationSec = 0.0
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
            exportTask = Task { [weak self] in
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
                    self.progressSnapshot.finish(elapsedSec: elapsed)
                    self.progress = 1.0
                    self.lastWallDurationSec = elapsed
                    self.savedWithCredit = includeCredit
                    self.exportedURL = destinationURL
                    self.recordSuccessfulExport()
                    self.statusText = LocalizationManager.shared.string("export.complete")
                } catch {
                    guard !Task.isCancelled else { return }
                    self?.progressSnapshot.fail()
                    self?.errorMessage = error.localizedDescription
                    self?.statusText = LocalizationManager.shared.string("export.failed")
                }
                self?.activeRender = nil
                self?.isExporting = false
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

    public var body: some View {
        let p = services.palette
        let bounds = EditorResponsiveLayout.modalBounds(idealWidth: 960, idealHeight: nil, hostSize: hostSize)
        CappedModalHeightLayout(maxHeight: bounds.maxHeight) {
            VStack(alignment: .leading, spacing: 20) {
                // Pinned Header (`20_dialog_export.png`, top-aligned 960x389 card)
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(i18n.string("export.heading"))
                            .font(.system(size: 20, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(i18n.string("export.subtitle"))
                            .font(.system(size: 13))
                            .foregroundStyle(p.muted)
                    }
                    Spacer()
                    Button {
                        if coordinator.isExporting {
                            coordinator.cancel()
                        } else {
                            closeEditorModal(onClose, fallback: dismiss)
                        }
                    } label: {
                        LucideIconView("close", size: 15, strokeWidth: 2.0, fallback: "xmark")
                            .foregroundStyle(p.muted)
                            .frame(width: 28, height: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("export.cancel"))
                }

                // Middle controls: adaptive vertical scroll ONLY if host window is shorter than content
                if hostSize != nil {
                    ViewThatFits(in: .vertical) {
                        exportMiddleBody(palette: p)
                            .fixedSize(horizontal: false, vertical: true)
                        ScrollView(.vertical) {
                            exportMiddleBody(palette: p)
                                .padding(.trailing, 4)
                        }
                    }
                } else {
                    exportMiddleBody(palette: p)
                }

                // Pinned live status block (outside ScrollView so progress bar is ALWAYS visible even in compact windows)
                exportStatusSection(palette: p)

                // Pinned Footer: right-aligned Cancel + solid mint Export MP4 / GIF
                HStack(spacing: 10) {
                    Spacer()
                    Button {
                        if coordinator.isExporting {
                            coordinator.cancel()
                        } else {
                            closeEditorModal(onClose, fallback: dismiss)
                        }
                    } label: {
                        Text(coordinator.isExporting ? i18n.string("export.cancelExport") : i18n.string("export.cancel"))
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 16)
                            .frame(height: 36)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                            .contentShape(RoundedRectangle(cornerRadius: 9))
                    }
                    .buttonStyle(.osPlain)

                    Button {
                        chooseSavePathAndExport()
                    } label: {
                        HStack(spacing: 7) {
                            LucideIconView("download", size: 14, strokeWidth: 2.0, fallback: "square.and.arrow.up")
                            Text(exportPrimaryButtonTitle)
                        }
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(coordinator.isExporting ? p.muted : p.accentOn)
                        .padding(.horizontal, 16)
                        .frame(height: 36)
                        .background(coordinator.isExporting ? p.surface2 : p.brand, in: RoundedRectangle(cornerRadius: 9))
                        .overlay(
                            RoundedRectangle(cornerRadius: 9)
                                .stroke(coordinator.isExporting ? p.border : Color.clear, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.osPlain)
                    .disabled(coordinator.isExporting || controller.isEmptyProject)
                }
            }
            .padding(24)
            .frame(width: bounds.width)
        }
        .background(p.surface)
        .osDefaultCursor()
        .background {
            if !coordinator.isExporting {
                Button {
                    closeEditorModal(onClose, fallback: dismiss)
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
            guard !coordinator.isExporting else { return }
            closeEditorModal(onClose, fallback: dismiss)
        }
        .onChange(of: coordinator.exportedURL) { url in
            guard url != nil else { return }
            // Ensure focus is never stranded on a disabled Export button after completion,
            // so pressing Escape reliably dismisses the Export dialog.
            let hostWindow = NSApp.keyWindow ?? NSApp.mainWindow
            hostWindow?.makeKeyAndOrderFront(nil)
            hostWindow?.makeFirstResponder(nil)
        }
    }

    private func exportMiddleBody(palette p: ResolvedThemePalette) -> some View {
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
        }
    }

    private var exportPrimaryButtonTitle: String {
        if coordinator.isExporting {
            switch coordinator.progressSnapshot.phase {
            case .preparing:
                return i18n.string("export.starting", fallback: "Starting…")
            case .writing:
                return i18n.string("export.saving", fallback: "Saving…")
            default:
                return i18n.string("export.rendering", fallback: "Rendering…")
            }
        }
        return format == .mp4 ? i18n.string("export.exportMp4") : i18n.string("export.exportGif")
    }

    @ViewBuilder
    private func exportStatusSection(palette p: ResolvedThemePalette) -> some View {
        if coordinator.isExporting {
            let snap = coordinator.progressSnapshot
            let fraction = snap.fraction
            let pct = snap.percentage
            let isFr = i18n.currentLocale.hasPrefix("fr")
            let phaseTitle: String = {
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

            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline) {
                    Text(phaseTitle)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Spacer()
                    Text("\(pct)%")
                        .font(.system(size: 12.5, weight: .semibold).monospacedDigit())
                        .foregroundStyle(p.brand)
                }

                // Explicit 8pt rounded progress track matching v2.5 `ExportDialog.tsx` and Windows `gpu_dialogs.rs`
                GeometryReader { geo in
                    let trackW = max(20, geo.size.width)
                    let fillW = pct > 0 ? max(6, trackW * CGFloat(min(1.0, max(0.0, fraction)))) : 0
                    ZStack(alignment: .leading) {
                        Capsule()
                            .fill(p.border)
                            .frame(height: 8)
                        if fillW > 0 {
                            Capsule()
                                .fill(p.brand)
                                .frame(width: fillW, height: 8)
                                .animation(.easeOut(duration: 0.15), value: fraction)
                        }
                    }
                }
                .frame(height: 8)

                Text(detailLine)
                    .font(.system(size: 11).monospacedDigit())
                    .foregroundStyle(p.muted)
                    .lineLimit(1)
            }
            .padding(14)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderHi, lineWidth: 1))
        } else if let url = coordinator.exportedURL {
            let isFr = i18n.currentLocale.hasPrefix("fr")
            let videoHms = ExportRecapFormatter.formatHms(coordinator.lastVideoDurationSec)
            let wallHms = ExportRecapFormatter.formatHms(coordinator.lastWallDurationSec)
            let titleText = format == .gif
                ? i18n.string("export.exportedGif", fallback: isFr ? "GIF exporté" : "GIF exported")
                : i18n.string("export.exportedVideo", fallback: isFr ? "Vidéo exportée" : "Video exported")
            let ofLabel = format == .gif
                ? i18n.pick(en: "of GIF exported in", fr: "de GIF exporté en", fa: "از GIF پردازش شد در")
                : i18n.string("export.exportedVideoOf", fallback: isFr ? "de vidéo exportée en" : "of video exported in")
            let recapText = "\(videoHms) \(ofLabel) \(wallHms)"

            VStack(alignment: .leading, spacing: 10) {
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
                        exportDoneUtilityButtons(url: url, isFr: isFr, palette: p)
                        if coordinator.savedWithCredit {
                            exportDoneShareOnXButton(palette: p)
                        }
                    }
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 8) {
                            exportDoneUtilityButtons(url: url, isFr: isFr, palette: p)
                        }
                        if coordinator.savedWithCredit {
                            exportDoneShareOnXButton(palette: p)
                        }
                    }
                }

                if coordinator.showStarPrompt {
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
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.borderHi, lineWidth: 1))
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(p.brand.opacity(0.11), in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.brand.opacity(0.55), lineWidth: 1))
        } else if let err = coordinator.errorMessage {
            Text(err).font(.caption).foregroundStyle(p.danger)
        }
    }

    @ViewBuilder
    private func exportDoneUtilityButtons(url: URL, isFr: Bool, palette p: ResolvedThemePalette) -> some View {
        Button {
            NSWorkspace.shared.activateFileViewerSelecting([url])
        } label: {
            HStack(spacing: 6) {
                LucideIconView("folder-open", size: 13, strokeWidth: 2.0, fallback: "folder")
                Text(i18n.string("export.revealFinder", fallback: isFr ? "Afficher dans le Finder" : "Show in folder"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(p.fg)
            .padding(.horizontal, 10)
            .frame(height: 26)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.border, lineWidth: 1))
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
                .frame(height: 26)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)

        Button {
            NativeFileActions.copyFilePath(url.path, i18n: i18n, services: services)
        } label: {
            HStack(spacing: 5) {
                LucideIconView("copy", size: 12.5, strokeWidth: 2.0, fallback: "doc.on.doc")
                Text(i18n.string("editor.contextMenu.copyFilePath", fallback: "Copy file path"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(p.fg)
            .padding(.horizontal, 10)
            .frame(height: 26)
            .background(p.surface2, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.border, lineWidth: 1))
        }
        .buttonStyle(.osPlain)
    }

    private func exportDoneShareOnXButton(palette p: ResolvedThemePalette) -> some View {
        Button {
            coordinator.shareExportOnX()
        } label: {
            HStack(spacing: 5) {
                LucideIconView("share-2", size: 12.5, strokeWidth: 2.0, fallback: "square.and.arrow.up")
                Text(i18n.string("editor.exportDialog.shareOnX", fallback: "Share on X"))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(p.fgEmphasis)
            .padding(.horizontal, 10)
            .frame(height: 26)
            .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).stroke(p.brand.opacity(0.55), lineWidth: 1))
        }
        .buttonStyle(.osPlain)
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
            coordinator.startExport(
                controller: controller,
                format: format,
                quality: quality,
                fps: fps,
                gifLoop: gifLoop,
                gifSizePreset: gifSizePreset,
                includeCredit: services.exportCreditEnabled,
                destinationURL: url
            )
        }
    }
}
