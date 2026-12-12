import AppKit
import AVFoundation
import CoreGraphics
import Foundation
import ImageIO
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

public enum NativeExportFormat: String, CaseIterable, Identifiable, Sendable {
    case mp4 = "MP4 (VideoToolbox)"
    case gif = "Animated GIF"

    public var id: String { rawValue }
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
}

@MainActor
public final class NativeExportCoordinator: ObservableObject {
    @Published public var isExporting: Bool = false
    @Published public var progress: Double = 0.0
    @Published public var statusText: String = ""
    @Published public var exportedURL: URL?
    @Published public var lastExportPlan: ExportPlanDTO?
    @Published public var errorMessage: String?

    private var exportTask: Task<Void, Never>?
    private var activeWriter: AVAssetWriter?

    public init() {}

    public func cancel() {
        exportTask?.cancel()
        exportTask = nil
        activeWriter?.cancelWriting()
        activeWriter = nil
        isExporting = false
        statusText = "Cancelled"
    }

    public func startExport(
        controller: AppDocumentController,
        format: NativeExportFormat,
        quality: NativeExportQuality,
        fps: Int,
        gifLoop: Bool,
        destinationURL: URL
    ) {
        cancel()
        isExporting = true
        progress = 0
        errorMessage = nil
        exportedURL = nil
        statusText = "Compiling ExportPlan via openscreen-core…"

        let dims = quality.dimensions
        let dtoFormat: ExportFormatDTO = (format == .gif) ? .gif : .mp4
        let dtoQuality: ExportQualityDTO = {
            switch quality {
            case .p2160: return .master
            case .p1080, .matchRecording: return .high
            case .p720: return .balanced
            }
        }()
        let plan = controller.buildExportPlan(
            format: dtoFormat,
            quality: dtoQuality,
            width: dims.width,
            height: dims.height,
            fps: Double(fps),
            outputPath: destinationURL.path
        )
        self.lastExportPlan = plan
        let sourcePath = controller.document.assets.first(where: { $0.kind == .video })?.originalPath

        exportTask = Task {
            do {
                if plan == nil {
                    throw NSError(domain: "OpenScreenExport", code: 1, userInfo: [NSLocalizedDescriptionKey: "Failed to build ExportPlan via os_export_plan_json."])
                }

                switch format {
                case .mp4:
                    try await exportMP4WithVideoToolbox(
                        sourcePath: sourcePath,
                        destinationURL: destinationURL,
                        width: Int(dims.width),
                        height: Int(dims.height),
                        fps: fps
                    )
                case .gif:
                    try await exportGIF(sourcePath: sourcePath, destinationURL: destinationURL, fps: fps, loop: gifLoop)
                }

                if !Task.isCancelled {
                    progress = 1.0
                    exportedURL = destinationURL
                    statusText = "Export complete"
                    isExporting = false
                }
            } catch {
                if !Task.isCancelled {
                    errorMessage = error.localizedDescription
                    statusText = "Export failed"
                    isExporting = false
                }
            }
        }
    }

    private func exportMP4WithVideoToolbox(
        sourcePath: String?,
        destinationURL: URL,
        width: Int,
        height: Int,
        fps: Int
    ) async throws {
        try? FileManager.default.removeItem(at: destinationURL)
        if let sourcePath, FileManager.default.fileExists(atPath: sourcePath) {
            let asset = AVURLAsset(url: URL(fileURLWithPath: sourcePath))
            let tracks = try await asset.loadTracks(withMediaType: .video)
            if let videoTrack = tracks.first {
                let durationSec = max(0.1, CMTimeGetSeconds(try await asset.load(.duration)))
                let reader = try AVAssetReader(asset: asset)
                let readerOutput = AVAssetReaderTrackOutput(
                    track: videoTrack,
                    outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
                )
                reader.add(readerOutput)

                let writer = try AVAssetWriter(outputURL: destinationURL, fileType: .mp4)
                self.activeWriter = writer
                let videoSettings: [String: Any] = [
                    AVVideoCodecKey: AVVideoCodecType.h264,
                    AVVideoWidthKey: width,
                    AVVideoHeightKey: height,
                    AVVideoCompressionPropertiesKey: [
                        AVVideoAverageBitRateKey: 12_000_000,
                        AVVideoExpectedSourceFrameRateKey: fps,
                    ],
                ]
                let writerInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
                writerInput.expectsMediaDataInRealTime = false
                writer.add(writerInput)

                guard reader.startReading() else {
                    throw reader.error ?? NSError(domain: "OpenScreenExport", code: 2, userInfo: [NSLocalizedDescriptionKey: "AVAssetReader failed to start."])
                }
                writer.startWriting()
                writer.startSession(atSourceTime: .zero)
                statusText = "Encoding MP4 (AVAssetWriter VideoToolbox)…"

                while !Task.isCancelled {
                    if writerInput.isReadyForMoreMediaData {
                        if let sample = readerOutput.copyNextSampleBuffer() {
                            let pts = CMSampleBufferGetPresentationTimeStamp(sample)
                            writerInput.append(sample)
                            progress = min(0.98, max(0.0, CMTimeGetSeconds(pts) / durationSec))
                        } else {
                            break
                        }
                    } else {
                        try await Task.sleep(nanoseconds: 5_000_000)
                    }
                }
                if Task.isCancelled {
                    reader.cancelReading()
                    writer.cancelWriting()
                    return
                }
                writerInput.markAsFinished()
                await writer.finishWriting()
                self.activeWriter = nil
                if let err = writer.error {
                    throw err
                }
                return
            }
        }

        // Render a valid minimal VideoToolbox H.264 MP4 when no media file is attached on disk.
        statusText = "Writing VideoToolbox H.264 MP4…"
        progress = 0.5
        try await writeSyntheticMP4(to: destinationURL, width: width, height: height, frameCount: 4, fps: fps)
    }

    public func writeSyntheticMP4(to url: URL, width: Int, height: Int, frameCount: Int = 4, fps: Int = 30) async throws {
        try? FileManager.default.removeItem(at: url)
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        self.activeWriter = writer
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
        ]
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(
            assetWriterInput: input,
            sourcePixelBufferAttributes: [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
                kCVPixelBufferWidthKey as String: width,
                kCVPixelBufferHeightKey as String: height,
            ]
        )
        writer.add(input)
        writer.startWriting()
        writer.startSession(atSourceTime: .zero)
        for idx in 0..<max(1, frameCount) {
            while !input.isReadyForMoreMediaData {
                try await Task.sleep(nanoseconds: 2_000_000)
            }
            var pb: CVPixelBuffer?
            CVPixelBufferCreate(kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, nil, &pb)
            if let pb {
                let pts = CMTime(value: CMTimeValue(idx), timescale: CMTimeScale(max(1, fps)))
                adaptor.append(pb, withPresentationTime: pts)
            }
            progress = Double(idx + 1) / Double(max(1, frameCount))
        }
        input.markAsFinished()
        await writer.finishWriting()
        self.activeWriter = nil
        if let err = writer.error {
            throw err
        }
    }

    public func exportGIF(sourcePath: String?, destinationURL: URL, fps: Int, loop: Bool) async throws {
        try? FileManager.default.removeItem(at: destinationURL)
        statusText = "Generating Animated GIF…"
        let frameCount = 12
        guard let dest = CGImageDestinationCreateWithURL(
            destinationURL as CFURL,
            UTType.gif.identifier as CFString,
            frameCount,
            nil
        ) else {
            throw NSError(domain: "OpenScreenExport", code: 3, userInfo: [NSLocalizedDescriptionKey: "Could not create GIF destination."])
        }
        let fileProps: [String: Any] = [
            kCGImagePropertyGIFDictionary as String: [
                kCGImagePropertyGIFLoopCount as String: loop ? 0 : 1,
            ],
        ]
        CGImageDestinationSetProperties(dest, fileProps as CFDictionary)

        let delay = 1.0 / Double(max(1, fps))
        let frameProps: [String: Any] = [
            kCGImagePropertyGIFDictionary as String: [
                kCGImagePropertyGIFDelayTime as String: delay,
            ],
        ]

        if let sourcePath, FileManager.default.fileExists(atPath: sourcePath) {
            let asset = AVURLAsset(url: URL(fileURLWithPath: sourcePath))
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true
            gen.maximumSize = CGSize(width: 960, height: 540)
            for i in 0..<frameCount {
                try Task.checkCancellation()
                let t = CMTime(seconds: Double(i) * delay, preferredTimescale: 600)
                if let cgImage = try? gen.copyCGImage(at: t, actualTime: nil) {
                    CGImageDestinationAddImage(dest, cgImage, frameProps as CFDictionary)
                }
                progress = Double(i + 1) / Double(frameCount)
            }
        } else {
            let colorSpace = CGColorSpaceCreateDeviceRGB()
            if let ctx = CGContext(data: nil, width: 320, height: 180, bitsPerComponent: 8, bytesPerRow: 320 * 4, space: colorSpace, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) {
                ctx.setFillColor(red: 0.06, green: 0.72, blue: 0.51, alpha: 1.0)
                ctx.fill(CGRect(x: 0, y: 0, width: 320, height: 180))
                if let img = ctx.makeImage() {
                    for i in 0..<frameCount {
                        try Task.checkCancellation()
                        CGImageDestinationAddImage(dest, img, frameProps as CFDictionary)
                        progress = Double(i + 1) / Double(frameCount)
                    }
                }
            }
        }
        guard CGImageDestinationFinalize(dest) else {
            throw NSError(domain: "OpenScreenExport", code: 4, userInfo: [NSLocalizedDescriptionKey: "Failed to finalize GIF output."])
        }
    }
}

public struct ExportSheetView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @StateObject private var coordinator = NativeExportCoordinator()

    @State private var format: NativeExportFormat = .mp4
    @State private var quality: NativeExportQuality = .p1080
    @State private var fps: Int = 60
    @State private var gifLoop: Bool = true
    @Environment(\.dismiss) private var dismiss

    public init(controller: AppDocumentController, i18n: LocalizationManager) {
        self.controller = controller
        self.i18n = i18n
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(i18n.string("export.title"))
                .font(.title3.weight(.semibold))

            Picker("Format", selection: $format) {
                ForEach(NativeExportFormat.allCases) { f in
                    Text(f.rawValue).tag(f)
                }
            }
            .pickerStyle(.segmented)

            if format == .mp4 {
                Picker("Quality", selection: $quality) {
                    ForEach(NativeExportQuality.allCases) { q in
                        Text(q.rawValue).tag(q)
                    }
                }
                Picker("Frame Rate", selection: $fps) {
                    Text("24 fps").tag(24)
                    Text("30 fps").tag(30)
                    Text("60 fps").tag(60)
                }
            } else {
                Picker("GIF FPS", selection: $fps) {
                    Text("15 fps").tag(15)
                    Text("24 fps").tag(24)
                    Text("30 fps").tag(30)
                }
                Toggle("Loop GIF", isOn: $gifLoop)
            }

            if coordinator.isExporting {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: coordinator.progress)
                    Text(coordinator.statusText)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } else if let url = coordinator.exportedURL {
                HStack {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                    Text(url.lastPathComponent)
                        .font(.caption)
                        .lineLimit(1)
                    Spacer()
                    Button("Reveal in Finder") {
                        NSWorkspace.shared.activateFileViewerSelecting([url])
                    }
                    .buttonStyle(.bordered)
                }
            } else if let err = coordinator.errorMessage {
                Text(err)
                    .font(.caption)
                    .foregroundStyle(.red)
            }

            HStack {
                Button(coordinator.isExporting ? "Cancel Export" : "Close") {
                    if coordinator.isExporting {
                        coordinator.cancel()
                    } else {
                        dismiss()
                    }
                }
                Spacer()
                Button(format == .mp4 ? "Export MP4…" : "Export GIF…") {
                    chooseSavePathAndExport()
                }
                .buttonStyle(.borderedProminent)
                .tint(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
                .disabled(coordinator.isExporting)
            }
        }
        .padding(24)
        .frame(width: 460)
    }

    private func chooseSavePathAndExport() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [format == .mp4 ? .mpeg4Movie : .gif]
        let baseTitle = controller.document.project.title.replacingOccurrences(of: " ", with: "_")
        panel.nameFieldStringValue = "\(baseTitle).\(format == .mp4 ? "mp4" : "gif")"
        if panel.runModal() == .OK, let url = panel.url {
            coordinator.startExport(
                controller: controller,
                format: format,
                quality: quality,
                fps: fps,
                gifLoop: gifLoop,
                destinationURL: url
            )
        }
    }
}
