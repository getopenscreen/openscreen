import AppKit
import COpenScreenCore
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

final class EditorModalTests: XCTestCase {
    @MainActor
    func testExportUsesItsOwnerOrDismissesTheSheet() throws {
        _ = NSApplication.shared
        let config = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: config) }
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let services = AppServicesStore(configDir: config)
        let i18n = LocalizationManager(locale: "en")

        // A real sheet gives @Environment(\.dismiss) an observable parent.
        // Closing an embedded Export must notify its owner without dismissing this sheet.
        for (embedded, cancel) in [(true, false), (true, true), (false, false), (false, true)] {
            var closes = 0
            var presented = true
            let sheet = Binding(get: { presented }, set: { presented = $0 })
            let onClose: (() -> Void)? = embedded ? { closes += 1 } : nil
            let root = Color.clear.frame(width: 1040, height: 500)
                .sheet(isPresented: sheet) {
                    ExportSheetView(controller: controller, i18n: i18n, services: services, onClose: onClose)
                }
            let window = NSWindow(contentViewController: NSHostingController(rootView: root))
            window.alphaValue = 0
            window.isReleasedWhenClosed = false
            window.orderFront(nil)
            defer {
                if let panel = window.attachedSheet { window.endSheet(panel) }
                window.orderOut(nil)
            }
            let deadline = Date().addingTimeInterval(2)
            while window.attachedSheet == nil && Date() < deadline {
                RunLoop.main.run(until: Date().addingTimeInterval(0.01))
            }
            let panel = try XCTUnwrap(window.attachedSheet)
            panel.alphaValue = 0
            panel.contentView?.layoutSubtreeIfNeeded()
            panel.displayIfNeeded()
            let bounds = try XCTUnwrap(panel.contentView?.bounds)
            // The body has a 24 pt inset and a 28 pt close icon. Cancel is
            // anchored at the leading edge of the Option C v5 footer.
            let point = cancel ? NSPoint(x: bounds.minX + 60, y: 42)
                               : NSPoint(x: bounds.maxX - 38, y: bounds.maxY - 38)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try XCTUnwrap(NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: panel.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 1, pressure: 1
                ))
                panel.sendEvent(event)
            }
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
            let context = "embedded=\(embedded), cancel=\(cancel)"
            XCTAssertEqual(closes, embedded ? 1 : 0, context)
            XCTAssertEqual(presented, embedded, context)
        }
    }

    func testExportProgressSnapshotMonotonicPhasesAndETA() throws {
        var snap = ExportProgressSnapshot()
        XCTAssertEqual(snap.phase, .idle)
        XCTAssertFalse(snap.isBusy)
        XCTAssertEqual(snap.percentage, 0)

        snap.begin(totalFrames: 120)
        XCTAssertEqual(snap.phase, .preparing)
        XCTAssertTrue(snap.isBusy)
        XCTAssertEqual(snap.percentage, 0)
        XCTAssertNil(snap.etaSeconds)

        snap.advance(frame: 60, elapsedSec: 3.0)
        XCTAssertEqual(snap.phase, .rendering)
        XCTAssertEqual(snap.currentFrame, 60)
        XCTAssertEqual(snap.percentage, 50)
        XCTAssertEqual(try XCTUnwrap(snap.etaSeconds), 3.0, accuracy: 0.01)

        // Out-of-order callback must never regress progress backwards.
        snap.advance(frame: 40, elapsedSec: 2.0)
        XCTAssertEqual(snap.currentFrame, 60)
        XCTAssertEqual(snap.percentage, 50)

        // Final frame enters finalizing (`writing`) state capped at 99% until file commit.
        snap.advance(frame: 120, elapsedSec: 6.0)
        XCTAssertEqual(snap.phase, .writing)
        XCTAssertEqual(snap.percentage, 99)

        snap.finish(elapsedSec: 6.4)
        XCTAssertEqual(snap.phase, .done)
        XCTAssertFalse(snap.isBusy)
        XCTAssertEqual(snap.percentage, 100)
    }

    @MainActor
    func testExportRecapFormattingAndOneTimeStarPromptPolicy() throws {
        XCTAssertEqual(ExportRecapFormatter.formatHms(0), "00:00:00")
        XCTAssertEqual(ExportRecapFormatter.formatHms(12.4), "00:00:12")
        XCTAssertEqual(ExportRecapFormatter.formatHms(3661), "01:01:01")

        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 0, dismissed: false))
        XCTAssertTrue(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: false))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 2, dismissed: false))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: true))
        XCTAssertFalse(ExportStarPromptPolicy.shouldOffer(successfulExports: 1, dismissed: false, recording: true))
        XCTAssertEqual(ExportStarPromptPolicy.repoURL.absoluteString, "https://github.com/getopenscreen/openscreen")

        let suiteName = "openscreen-star-prompt-test-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let coord = NativeExportCoordinator(userDefaults: defaults)
        coord.recordSuccessfulExport()
        XCTAssertTrue(coord.showStarPrompt)
        coord.dismissStarPrompt()
        XCTAssertFalse(coord.showStarPrompt)
        // Subsequent exports never re-offer after dismissal.
        coord.recordSuccessfulExport()
        XCTAssertFalse(coord.showStarPrompt)
    }

    func testCustomAnnotationColorReadsEveryStoredForm() {
        XCTAssertEqual(BackgroundPaletteCatalog.opaqueHex(css: "#ABC"), "#aabbcc")
        XCTAssertEqual(BackgroundPaletteCatalog.opaqueHex(css: "rgba(10,13,18,0.76)"), "#0a0d12")
        XCTAssertNil(BackgroundPaletteCatalog.opaqueHex(css: "transparent"))
        XCTAssertNil(BackgroundPaletteCatalog.opaqueHex(css: "rgba(0,0,0,0)"))
    }

    @MainActor
    func testAnnotationsLiveOnTheFrameAndABlurOnTheFootage() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.addAnnotation(type: .text, at: 0.5)
        guard case let .annotation(id)? = controller.selection else { return XCTFail("nothing added") }
        func annotation() throws -> AxcutAnnotationRegionModel {
            try XCTUnwrap(controller.document.annotations.first { $0.id == id })
        }
        XCTAssertEqual(try annotation().space, "frame")

        controller.mutate { doc in
            let index = doc.annotations.firstIndex { $0.id == id }!
            doc.annotations[index].type = .blur
        }
        controller.reanchorAnnotation(id: id, at: 0.5)
        XCTAssertNil(try annotation().space)
        controller.undo()
        XCTAssertEqual(try annotation().space, "frame", "One undo step covers the type and the box")

        controller.mutateComposition { $0.aspectRatio = "16:9" }
        let wide = try annotation().size
        controller.mutateComposition { $0.aspectRatio = "1:1" }
        XCTAssertGreaterThan(try annotation().size.width, wide.width * 1.5, "It keeps its shape")
        controller.undo()
        XCTAssertEqual(try annotation().size, wide)
    }

    @MainActor
    func testTheSelectionFrameHugsTheLettersAndReachesTheCorner() throws {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        controller.addAnnotation(type: .text, at: 0.5)
        guard case let .annotation(id)? = controller.selection else { return XCTFail("nothing added") }
        let ann = try XCTUnwrap(controller.document.annotations.first { $0.id == id })
        let core = try XCTUnwrap(controller.currentCoreDocument)
        let dims = try core.computeExportDimensions(quality: "1080p")
        let aspect = Double(dims.width) / Double(dims.height)
        let drawn = try core.annotationDrawnRect(id: id, aspect: aspect)
        XCTAssertLessThan(drawn.width, ann.size.width)
        XCTAssertLessThan(drawn.height, ann.size.height)

        let start = OsAnnotationGeometry(
            x: ann.position.x, y: ann.position.y, width: ann.size.width, height: ann.size.height,
            font_size: ann.style.fontSize
        )
        let moved = try core.annotationDrag(
            id: id, start: start, handle: (0, 0), delta: (-500, -500), aspect: aspect
        )
        controller.updateAnnotationRegion(id: id, recordUndo: false) {
            $0.position = Point2DModel(x: moved.x, y: moved.y)
        }
        let corner = try XCTUnwrap(controller.currentCoreDocument).annotationDrawnRect(id: id, aspect: aspect)
        XCTAssertEqual(corner.x, 0, accuracy: 0.05)
        XCTAssertEqual(corner.y, 0, accuracy: 0.05)
        XCTAssertEqual(corner.width, drawn.width, accuracy: 0.05)
    }

    @MainActor
    func testExportRenderFingerprintInvalidatesOnEverySettingAndDocumentChange() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-fp-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let renderedFile = tmpDir.appendingPathComponent("render.mp4")
        try Data([0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70]).write(to: renderedFile)

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let baseFP = ExportRenderFingerprint.current(
            controller: controller,
            format: .mp4,
            quality: .p1080,
            fps: 60,
            gifSize: .medium,
            gifLoop: true,
            includeCredit: false
        )

        // Attach cache to controller (simulating closing & reopening Export & Share).
        controller.lastExportCache = CachedExportRender(
            fingerprint: baseFP,
            url: renderedFile,
            videoDurationSec: 24.0,
            wallDurationSec: 3.2,
            fileSizeBytes: 8
        )

        let reopenedCoordinator = NativeExportCoordinator()
        XCTAssertTrue(
            reopenedCoordinator.canReuseCachedExport(for: baseFP, controller: controller),
            "Matching fingerprint with existing file on disk must hit smart cache across modal reopens"
        )

        // Toggling Made with OpenScreen credit invalidates cache immediately.
        let withCreditFP = ExportRenderFingerprint.current(
            controller: controller,
            format: .mp4,
            quality: .p1080,
            fps: 60,
            gifSize: .medium,
            gifLoop: true,
            includeCredit: true
        )
        XCTAssertFalse(reopenedCoordinator.canReuseCachedExport(for: withCreditFP, controller: controller))

        // Changing format, quality, fps, gifSize, gifLoop, aspectRatio, or muteRecording invalidates cache.
        XCTAssertFalse(ExportRenderFingerprint.canReuse(
            current: ExportRenderFingerprint(
                docRevisionHash: baseFP.docRevisionHash, format: .gif, quality: .p1080,
                fps: 20, gifSize: .medium, gifLoop: true, aspectRatio: baseFP.aspectRatio,
                muteRecording: baseFP.muteRecording, includeCredit: false
            ),
            lastFingerprint: baseFP, lastURL: renderedFile
        ))
        XCTAssertFalse(ExportRenderFingerprint.canReuse(
            current: ExportRenderFingerprint(
                docRevisionHash: baseFP.docRevisionHash, format: .mp4, quality: .p720,
                fps: 60, gifSize: .medium, gifLoop: true, aspectRatio: baseFP.aspectRatio,
                muteRecording: baseFP.muteRecording, includeCredit: false
            ),
            lastFingerprint: baseFP, lastURL: renderedFile
        ))
        XCTAssertFalse(ExportRenderFingerprint.canReuse(
            current: ExportRenderFingerprint(
                docRevisionHash: baseFP.docRevisionHash, format: .mp4, quality: .p1080,
                fps: 30, gifSize: .medium, gifLoop: true, aspectRatio: baseFP.aspectRatio,
                muteRecording: baseFP.muteRecording, includeCredit: false
            ),
            lastFingerprint: baseFP, lastURL: renderedFile
        ))
        XCTAssertFalse(ExportRenderFingerprint.canReuse(
            current: ExportRenderFingerprint(
                docRevisionHash: baseFP.docRevisionHash, format: .mp4, quality: .p1080,
                fps: 60, gifSize: .medium, gifLoop: true, aspectRatio: "9:16",
                muteRecording: baseFP.muteRecording, includeCredit: false
            ),
            lastFingerprint: baseFP, lastURL: renderedFile
        ))
        XCTAssertFalse(ExportRenderFingerprint.canReuse(
            current: ExportRenderFingerprint(
                docRevisionHash: baseFP.docRevisionHash, format: .mp4, quality: .p1080,
                fps: 60, gifSize: .medium, gifLoop: true, aspectRatio: baseFP.aspectRatio,
                muteRecording: !baseFP.muteRecording, includeCredit: false
            ),
            lastFingerprint: baseFP, lastURL: renderedFile
        ))

        // Mutating the document invalidates docRevisionHash immediately.
        controller.mutate { doc in
            doc.project.title = "Edited Title"
        }
        let editedDocFP = ExportRenderFingerprint.current(
            controller: controller,
            format: .mp4,
            quality: .p1080,
            fps: 60,
            gifSize: .medium,
            gifLoop: true,
            includeCredit: false
        )
        XCTAssertNotEqual(editedDocFP.docRevisionHash, baseFP.docRevisionHash)
        XCTAssertFalse(reopenedCoordinator.canReuseCachedExport(for: editedDocFP, controller: controller))

        // Deleting the file on disk invalidates reuse even with an identical fingerprint.
        try FileManager.default.removeItem(at: renderedFile)
        XCTAssertFalse(ExportRenderFingerprint.canReuse(current: baseFP, lastFingerprint: baseFP, lastURL: renderedFile))
    }

    @MainActor
    func testSettingsSharingTabStatusImportAndRevokeWiring() async throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-share-settings-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let secretStore = InMemorySecretStore()
        let services = AppServicesStore(configDir: tmpDir, secretStore: secretStore, environment: [:])
        let vm = SettingsViewModel(secretStore: secretStore, services: services, environment: [:])

        XCTAssertTrue(SettingsTab.allCases.contains(.sharing))
        XCTAssertFalse(vm.shareStatus.googleConnected)
        XCTAssertFalse(vm.shareStatus.driveConnected)
        XCTAssertFalse(vm.shareStatus.youtubeConnected)

        // Import a local Google Desktop OAuth JSON file via Rust SSOT.
        let oauthFile = tmpDir.appendingPathComponent("client_secret_test.json")
        try #"{"installed":{"client_id":"mac-test-client.apps.googleusercontent.com","client_secret":"mac-sec"}}"#
            .write(to: oauthFile, atomically: true, encoding: .utf8)
        XCTAssertTrue(vm.importGoogleOAuthJSON(from: oauthFile))
        XCTAssertTrue(vm.shareStatus.oauthClientConfigured)

        // Seed isolated Google Drive tokens into secretStore and verify ShareStatusDTO reflects link.
        try secretStore.setSecret(account: OpenScreenShareVaultKeys.driveAccessToken, value: "tok-drive-acc")
        try secretStore.setSecret(account: OpenScreenShareVaultKeys.driveRefreshToken, value: "tok-drive-ref")
        try secretStore.setSecret(account: OpenScreenShareVaultKeys.driveExpiresAt, value: "9999999999")
        try secretStore.setSecret(
            account: OpenScreenShareVaultKeys.driveScopes,
            value: "https://www.googleapis.com/auth/drive.file"
        )
        vm.refreshShareStatus()
        XCTAssertTrue(vm.shareStatus.driveConnected)
        XCTAssertFalse(vm.shareStatus.youtubeConnected)
        XCTAssertTrue(vm.shareStatus.googleConnected)

        // Unlinking revokes and purges all 12 vault keys cleanly and updates UI state immediately.
        await vm.unlinkGoogleAccount(isFr: false)
        XCTAssertFalse(vm.shareStatus.googleConnected)
        XCTAssertFalse(vm.shareStatus.driveConnected)
        for key in OpenScreenShareVaultKeys.all {
            XCTAssertNil(try secretStore.getSecret(account: key), "Key \(key) must be purged after unlink")
        }

        // Verify NativeFileActions.copyFileObject writes NSURL file reference onto pasteboard.
        let sampleVideo = tmpDir.appendingPathComponent("clip.mp4")
        try Data([0x00, 0x00, 0x00, 0x18]).write(to: sampleVideo)
        let pb = NSPasteboard.withUniqueName()
        defer { pb.releaseGlobally() }
        XCTAssertTrue(NativeFileActions.copyFileObject(sampleVideo, pasteboard: pb, services: services))
        let readURLs = pb.readObjects(forClasses: [NSURL.self], options: nil) as? [URL]
        XCTAssertEqual(readURLs?.first?.standardizedFileURL.path, sampleVideo.standardizedFileURL.path)
        XCTAssertFalse(NativeFileActions.copyFileObject(tmpDir.appendingPathComponent("missing.mp4"), pasteboard: pb))
    }

    @MainActor
    func testSmartCacheCopySkipsRenderAndYouTubeDescriptionIncludesMarkers() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-share-cache-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let renderedFile = tmpDir.appendingPathComponent("cached.mp4")
        try Data(repeating: 0x2a, count: 1024).write(to: renderedFile)

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let services = AppServicesStore(configDir: tmpDir, secretStore: InMemorySecretStore(), environment: [:])
        let i18n = LocalizationManager(locale: "en")
        let coordinator = NativeExportCoordinator()

        // Markers produce YouTube chapters via Rust SSOT `shareYouTubeDescription()`.
        _ = controller.addTimelineMarker(assetId: "asset_screen_1", tMs: 12_000, label: "Demo Feature")
        let ytDesc = controller.shareYouTubeDescription()
        XCTAssertTrue(ytDesc.contains("0:00 Intro"), "Expected Intro chapter in: \(ytDesc)")
        XCTAssertTrue(ytDesc.contains("0:12 Demo Feature"), "Expected marker chapter in: \(ytDesc)")

        // Smart cache hit for `.copyClipboard` opens floating overlay immediately without re-rendering.
        let fp = ExportRenderFingerprint.current(
            controller: controller,
            format: .mp4,
            quality: .p1080,
            fps: 60,
            gifSize: .medium,
            gifLoop: true,
            includeCredit: false
        )
        controller.lastExportCache = CachedExportRender(
            fingerprint: fp,
            url: renderedFile,
            videoDurationSec: 24.0,
            wallDurationSec: 2.5,
            fileSizeBytes: 1024
        )
        coordinator.executeDestination(
            .copyClipboard,
            controller: controller,
            services: services,
            i18n: i18n,
            format: .mp4,
            quality: .p1080,
            fps: 60,
            gifLoop: true,
            gifSizePreset: .medium,
            includeCredit: false
        )
        XCTAssertFalse(coordinator.isExporting)
        XCTAssertTrue(coordinator.isOverlayPresented)
        XCTAssertEqual(coordinator.activeDestination, .copyClipboard)
        XCTAssertEqual(coordinator.exportedURL, renderedFile)

        // Dismissing the floating overlay returns cleanly to Export & Share with cache intact.
        coordinator.dismissOverlay()
        XCTAssertFalse(coordinator.isOverlayPresented)
        XCTAssertTrue(coordinator.canReuseCachedExport(for: fp, controller: controller))
    }

    @MainActor
    func testShareVaultDeltaSeparatesUnlinkAndJobOrdering() async throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-share-order-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = InMemorySecretStore()
        let services = AppServicesStore(configDir: tmpDir, secretStore: store, environment: [:])
        let key = "openscreen.share.google.drive.access_token"

        // Order 1: A drains first, then B completes -> B's credentials must persist.
        let jobA = services.beginShareJobSession()
        let jobB = services.beginShareJobSession()
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-A"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: jobA.unlinkGeneration,
            jobOrder: jobA.jobOrder,
            provider: .googleDrive
        )
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-B"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: jobB.unlinkGeneration,
            jobOrder: jobB.jobOrder,
            provider: .googleDrive
        )
        XCTAssertEqual(try store.getSecret(account: key), "tok-B")

        // Order 2: D finishes first, then older cancelled C drains later -> D's credentials stay intact.
        let jobC = services.beginShareJobSession()
        let jobD = services.beginShareJobSession()
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-D"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: jobD.unlinkGeneration,
            jobOrder: jobD.jobOrder,
            provider: .googleDrive
        )
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-C-stale"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: jobC.unlinkGeneration,
            jobOrder: jobC.jobOrder,
            provider: .googleDrive
        )
        XCTAssertEqual(try store.getSecret(account: key), "tok-D")

        // Cross-provider isolation: YouTube job completing first must NOT discard Drive job's tokens.
        let ytKey = "openscreen.share.google.youtube.access_token"
        let driveE = services.beginShareJobSession()
        let ytF = services.beginShareJobSession()
        services.applyShareVaultDelta(
            updatedVault: [ytKey: "tok-YT"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: ytF.unlinkGeneration,
            jobOrder: ytF.jobOrder,
            provider: .youtubeUnlisted
        )
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-Drive-E"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: driveE.unlinkGeneration,
            jobOrder: driveE.jobOrder,
            provider: .googleDrive
        )
        XCTAssertEqual(try store.getSecret(account: ytKey), "tok-YT")
        XCTAssertEqual(try store.getSecret(account: key), "tok-Drive-E")

        // Unlink invalidation: revoke bumps unlinkGeneration so any pre-unlink job cannot restore tokens.
        let jobBeforeUnlink = services.beginShareJobSession()
        _ = await services.revokeGoogleShare(from: store, isFr: false)
        XCTAssertNil(try store.getSecret(account: key))
        services.applyShareVaultDelta(
            updatedVault: [key: "tok-resurrected"],
            deletedVaultKeys: [],
            to: store,
            expectedUnlinkGeneration: jobBeforeUnlink.unlinkGeneration,
            jobOrder: jobBeforeUnlink.jobOrder,
            provider: .googleDrive
        )
        XCTAssertNil(try store.getSecret(account: key))
    }
}
