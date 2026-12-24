import AVFoundation
import OpenScreenCoreBridge
import XCTest
@testable import OpenScreenAppKit

/// Nothing the user recorded disappears without their asking, and a take starts only if it fits.
@MainActor
final class RecordingSafetyTests: XCTestCase {
    private var root: URL!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("safety-\(UUID().uuidString)").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private struct Refused: Error {}

    /// A closed project titled "Démo" that uses one take, next to the project open in the controller.
    private func makeProject() throws -> (AppDocumentController, AppServicesStore, ProjectSummaryDTO, [String]) {
        let services = AppServicesStore(configDir: root)
        services.settings.recordingsDir = root.appendingPathComponent("recs").path
        services.refreshRecordings()
        let take = services.recordingsDirectory.appendingPathComponent("recording-1.mp4")
        let files = [take.path, take.path + ".cursor.json"]
            + ["-webcam.mp4", "-voice.wav"].map { services.recordingsDirectory.path + "/recording-1" + $0 }
        for file in files { try Data([1, 2, 3]).write(to: URL(fileURLWithPath: file)) }

        let store = try OpenScreenProjectStore(projectsDirectory: services.projectsDir)
        var closed = AppDocumentController.makeSampleDemoDocument()
        closed.project.id = "closed"
        closed.project.title = "Démo"
        closed.assets[0].originalPath = take.path
        try store.save(OpenScreenDocument(json: String(decoding: JSONEncoder().encode(closed), as: UTF8.self)))
        try OpenScreenAppServices.saveChatStore(
            configDir: root, projectId: "closed", store: ChatSessionStoreDTO(activeSessionId: "s", sessions: [])
        )

        var open = AppDocumentController.makeSampleDemoDocument()
        open.project.id = "open"
        let controller = AppDocumentController(document: open, projectsDirectory: services.projectsDir)
        controller.refreshProjects()
        let summary = try XCTUnwrap(controller.projects.first { $0.id == "closed" })
        return (controller, services, summary, files)
    }

    func testDeletingAProjectOffersItsTakesAndTrashesItLast() throws {
        let (controller, services, project, files) = try makeProject()
        let details = try XCTUnwrap(controller.savedProject(project, services: services))
        XCTAssertEqual(Set(details.ownedRecordings), Set(files))
        XCTAssertFalse(details.isCurrentlyOpen)

        // A take that cannot move leaves the project, and its chat, in place.
        controller.moveToTrash = { if $0.path == files[1] { throw Refused() } }
        XCTAssertThrowsError(try controller.deleteProject(
            id: project.id, recordings: details.ownedRecordings, configDir: services.configDir
        ))
        XCTAssertTrue(FileManager.default.fileExists(atPath: project.filePath))
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appendingPathComponent("closed.chat.json").path))

        var trashed: [String] = []
        controller.moveToTrash = { trashed.append($0.path); try FileManager.default.removeItem(at: $0) }
        try controller.deleteProject(id: project.id, configDir: services.configDir)
        XCTAssertEqual(trashed, [project.filePath])
        XCTAssertFalse(controller.projects.contains { $0.id == project.id })
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("closed.chat.json").path))
        for file in files { XCTAssertTrue(FileManager.default.fileExists(atPath: file), file) }
    }

    func testManagedRecordingsNameTheProjectAndCarryTheirSidecars() throws {
        let (controller, services, _, files) = try makeProject()
        let take = try XCTUnwrap(controller.managedRecordings(services: services).bundles.first)
        XCTAssertEqual(take.usedBy, ["Démo"])
        XCTAssertFalse(take.inOpenProject)
        XCTAssertEqual(Set([take.primaryPath] + take.sidecars), Set(files))

        // The open project protects its takes even before it is saved.
        controller.document.assets[0].originalPath = files[0]
        XCTAssertTrue(try XCTUnwrap(controller.managedRecordings(services: services).bundles.first).inOpenProject)
    }

    func testUnsavedEditsAreAskedAboutBeforeAnotherProjectOpens() throws {
        let (controller, _, _, _) = try makeProject()
        var asked = 0
        func confirm(_ answer: NSApplication.ModalResponse) -> Bool {
            EditorMainWindowController.confirmUnsavedChanges(in: controller, saveTitle: "Save", warning: "") { _ in
                asked += 1
                return answer
            }
        }
        controller.dirty = false
        XCTAssertTrue(confirm(.alertThirdButtonReturn))
        XCTAssertEqual(asked, 0)

        controller.dirty = true
        XCTAssertFalse(confirm(.alertThirdButtonReturn))
        XCTAssertTrue(controller.dirty)
        XCTAssertTrue(confirm(.alertSecondButtonReturn))
        XCTAssertFalse(controller.projects.contains { $0.id == "open" })
        XCTAssertTrue(confirm(.alertFirstButtonReturn))
        XCTAssertFalse(controller.dirty)
        XCTAssertTrue(controller.projects.contains { $0.id == "open" })
    }

    func testARecordingDoesNotStartOnAFullDisk() async {
        let capture = NativeScreenCaptureManager()
        var refusals: [String] = []
        capture.onRecordingStartFailed = { refusals.append($0) }
        capture.freeSpace = { _ in 120 * 1024 * 1024 }
        XCTAssertFalse(capture.canStartRecording(outputDirectory: root))
        await capture.startRecording(outputDirectory: root)
        XCTAssertFalse(capture.isRecording)
        XCTAssertEqual(refusals.count, 2)
        XCTAssertTrue(refusals.allSatisfy { $0.contains("120") && !$0.contains("{{") }, "\(refusals)")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path), [])

        capture.freeSpace = { _ in 5 * 1024 * 1024 * 1024 }
        XCTAssertTrue(capture.canStartRecording(outputDirectory: root))
        XCTAssertNotNil(NativeScreenCaptureManager.availableBytes(at: root))
    }

    func testCameraQualityIsKeptAndNeverEnlargesTheImage() async throws {
        let key = "openscreen-camera-quality"
        let saved = UserDefaults.standard.string(forKey: key)
        defer { UserDefaults.standard.set(saved, forKey: key) }
        WebcamCaptureManager().qualityPreset = .p1440
        let next = WebcamCaptureManager()
        next.restoreQuality()
        XCTAssertEqual(next.qualityPreset, .p1440)

        for (source, quality, expected) in [
            ((1280, 720), CameraQualityPreset.p2160, (1280, 720)),
            ((1920, 1080), .p2160, (1920, 1080)),
            ((3840, 2160), .p1080, (1920, 1080)),
            ((3840, 2160), .p1440, (2560, 1440)),
            ((1080, 1920), .p1080, (1080, 1920)),
            ((1600, 1200), .p1080, (1440, 1080)),
        ] {
            let max = quality.dimensions
            let size = WebcamFileWriter.outputSize(
                width: source.0, height: source.1, maxWidth: max.width, maxHeight: max.height
            )
            XCTAssertTrue(size == expected, "\(source) at \(quality): \(size)")
        }

        // What the file really contains.
        for (source, quality, expected) in [
            ((1280, 720), CameraQualityPreset.p2160, CGSize(width: 1280, height: 720)),
            ((2560, 1440), .p1080, CGSize(width: 1920, height: 1080)),
        ] {
            let url = root.appendingPathComponent("cam-\(source.0).mp4")
            let writer = WebcamFileWriter()
            try writer.start(outputURL: url, maxWidth: quality.dimensions.width, maxHeight: quality.dimensions.height)
            for frame in 0..<10 {
                writer.append(sampleBuffer: try cameraFrame(width: source.0, height: source.1, index: frame))
                try await Task.sleep(nanoseconds: 20_000_000)
            }
            let finished = await writer.finish(on: DispatchQueue(label: "cam"))
            let file = try XCTUnwrap(finished)
            let tracks = try await AVURLAsset(url: file).loadTracks(withMediaType: .video)
            let size = try await XCTUnwrap(tracks.first).load(.naturalSize)
            XCTAssertEqual(size, expected)
        }

        // A camera that never sent an image leaves no file.
        let silent = WebcamFileWriter()
        let url = root.appendingPathComponent("silent.mp4")
        try silent.start(outputURL: url, maxWidth: 1920, maxHeight: 1080)
        let nothing = await silent.finish(on: DispatchQueue(label: "cam"))
        XCTAssertNil(nothing)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    }

    private func cameraFrame(width: Int, height: Int, index: Int) throws -> CMSampleBuffer {
        var pixels: CVPixelBuffer?
        CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_32BGRA, [
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
        ] as CFDictionary, &pixels)
        let image = try XCTUnwrap(pixels)
        var format: CMVideoFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: image, formatDescriptionOut: &format)
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: 30),
            presentationTimeStamp: CMTime(value: CMTimeValue(index + 1), timescale: 30),
            decodeTimeStamp: .invalid
        )
        var sample: CMSampleBuffer?
        CMSampleBufferCreateReadyWithImageBuffer(
            allocator: nil, imageBuffer: image, formatDescription: try XCTUnwrap(format),
            sampleTiming: &timing, sampleBufferOut: &sample
        )
        return try XCTUnwrap(sample)
    }
}
