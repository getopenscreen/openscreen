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

private final class ExportProgressThrottle: @unchecked Sendable {
    private let lock = NSLock()
    private let minIntervalSec: CFTimeInterval
    private var lastEmitHostTime: CFTimeInterval = 0

    init(minIntervalSec: CFTimeInterval = 0.10) {
        self.minIntervalSec = minIntervalSec
    }

    func shouldEmit(frame: UInt64, total: UInt64) -> Bool {
        if frame == 0 || frame >= total {
            lock.lock()
            lastEmitHostTime = CACurrentMediaTime()
            lock.unlock()
            return true
        }
        let now = CACurrentMediaTime()
        lock.lock()
        defer { lock.unlock() }
        if (now - lastEmitHostTime) >= minIntervalSec {
            lastEmitHostTime = now
            return true
        }
        return false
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
    @Published public var statusText: String = ""
    @Published public var exportedURL: URL?
    @Published public var lastExportPlan: ExportPlanDTO?
    @Published public var errorMessage: String?

    private var exportTask: Task<Void, Never>?
    private var activeRender: NativeRenderJob?

    public init() {}

    public func cancel() {
        activeRender?.cancel()
        activeRender = nil
        exportTask?.cancel()
        exportTask = nil
        isExporting = false
        statusText = LocalizationManager.shared.string("export.cancelled")
    }

    public func startExport(
        controller: AppDocumentController,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifLoop: Bool,
        gifSizePreset: NativeGifSizePreset = .medium,
        destinationURL: URL
    ) {
        cancel()
        // Pause live playback immediately so preview decoders & audio stop competing with export (`EXP-P0-1`).
        controller.stopPlayback()
        progress = 0
        errorMessage = nil
        exportedURL = nil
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
            let plan = try OpenScreenDocument(json: snapshot).exportPlan(config)
            lastExportPlan = plan
            let total = max(1, plan.totalFrames)
            let progressThrottle = ExportProgressThrottle(minIntervalSec: 0.10)
            let job = NativeRenderJob { [weak self] frame in
                guard progressThrottle.shouldEmit(frame: frame, total: total) else { return }
                Task { @MainActor [weak self] in
                    guard let self, self.isExporting else { return }
                    self.progress = min(0.99, Double(frame) / Double(total))
                    self.statusText = "Rendering \(frame) / \(total)"
                }
            }
            activeRender = job
            statusText = LocalizationManager.shared.string("export.preparing")
            isExporting = true
            exportTask = Task { [weak self] in
                do {
                    try await Task.detached(priority: .userInitiated) {
                        try job.render(snapshot: snapshot, config: config, loopGIF: gifLoop)
                    }.value
                    guard !Task.isCancelled, let self else { return }
                    self.progress = 1
                    self.exportedURL = destinationURL
                    self.statusText = LocalizationManager.shared.string("export.complete")
                } catch {
                    guard !Task.isCancelled else { return }
                    self?.errorMessage = error.localizedDescription
                    self?.statusText = LocalizationManager.shared.string("export.failed")
                }
                self?.activeRender = nil
                self?.isExporting = false
            }
        } catch {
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
                            Text(format == .mp4 ? i18n.string("export.exportMp4") : i18n.string("export.exportGif"))
                        }
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .padding(.horizontal, 16)
                        .frame(height: 36)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 9))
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
                    Text("Dismiss export")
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

            if coordinator.isExporting {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: coordinator.progress).tint(p.brand)
                    Text(coordinator.statusText).font(.caption).foregroundStyle(p.muted)
                }
            } else if let url = coordinator.exportedURL {
                HStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(p.brand)
                    Text(url.lastPathComponent).font(.caption).foregroundStyle(p.fg).lineLimit(1)
                    Spacer()
                    Button(i18n.string("recordings.open")) { NSWorkspace.shared.open(url) }
                        .buttonStyle(.osBordered)
                    Button(i18n.string("export.revealFinder")) { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                        .buttonStyle(.osBordered)
                }
            } else if let err = coordinator.errorMessage {
                Text(err).font(.caption).foregroundStyle(p.danger)
            }
        }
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
                destinationURL: url
            )
        }
    }
}
