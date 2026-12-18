import AppKit
import XCTest
import OpenScreenCoreBridge
@testable import OpenScreenAppKit

final class ClipPreviewTests: XCTestCase {
    func testMovingTheTurnedBoxUpdatesSourceCoordinates() {
        let crop = AxcutClipCropRegionModel(x: 0.1, y: 0.2, width: 0.5, height: 0.3)
        let display = crop.oriented(true)
        XCTAssertEqual(display.x, 0.4, accuracy: 1e-9)
        XCTAssertEqual(display.y, 0.5, accuracy: 1e-9)
        let size = CGSize(width: 640, height: 360)
        let moved = display.moved(by: CGSize(width: 6.4, height: 3.6), in: size).oriented(true)
        XCTAssertEqual(moved.x, 0.09, accuracy: 1e-9)
        XCTAssertEqual(moved.y, 0.19, accuracy: 1e-9)
        let edge = display.moved(by: size, in: size).oriented(true)
        XCTAssertEqual(edge.x, 0)
        XCTAssertEqual(edge.y, 0)
        let square = AxcutClipCropRegionModel.fullFrame.fitted(to: 1, source: size)
        XCTAssertEqual(square.x, 0.21875)
        XCTAssertEqual(square.width, 0.5625)
        XCTAssertEqual(square.height, 1)
    }

    @MainActor
    func testCropAndRotationStayAlignedInPlaybackPauseAndUndo() throws {
        var document = AppDocumentController.makeSampleDemoDocument()
        document.zoomRanges = []
        let controller = AppDocumentController(document: document)
        let clip = try XCTUnwrap(document.timeline.clips.first)
        let crop = AxcutClipCropRegionModel(x: 0.5, y: 0.25, width: 0.5, height: 0.5)
        controller.updateClipEdit(clipId: clip.id, sourceStartSec: 0, sourceEndSec: 10,
                                  cropRegion: crop, rotation: 180)
        let projected = try XCTUnwrap(controller.previewClip)
        XCTAssertEqual(projected.cropRegion, crop)
        let metal = MetalSceneParamsBuilder.build(from: controller)
        let still = MetalSceneParamsBuilder.screen(from: controller)
        XCTAssertEqual(metal.screenUV, SIMD4(1, 0.75, 0.5, 0.25))
        XCTAssertEqual(metal.screenUV, still.screenUV)
        let transform = PausedScreenTransform(uv: still.screenUV, size: CGSize(width: 640, height: 360))
        XCTAssertEqual(transform.scale, CGSize(width: -2, height: -2))
        XCTAssertEqual(transform.offset, CGSize(width: 320, height: 0))
        XCTAssertEqual(metal.screenPoint(SIMD2(0.875, 0.625)), SIMD2(0.25, 0.25))
        XCTAssertNil(metal.screenPoint(SIMD2(0.125, 0.5)))
        var zoom = metal
        zoom.zoomScale = 2
        zoom.focusCenter = SIMD2(0, 0)
        XCTAssertEqual(zoom.screenUV, SIMD4(1, 0.75, 0.75, 0.5))
        controller.undo()
        XCTAssertEqual(MetalSceneParamsBuilder.build(from: controller).screenUV, SIMD4(0, 0, 1, 1))
    }

    @MainActor
    func testUncroppedMediaKeepsItsOwnAspect() throws {
        var document = AppDocumentController.makeSampleDemoDocument()
        document.assets[0].video = AxcutAssetVideoModel(codec: "h264", width: 640, height: 480, fps: 24)
        let controller = AppDocumentController(document: document)
        let clip = try XCTUnwrap(controller.previewClip)
        XCTAssertNil(clip.cropRegion)
        let layout = PreviewStageLayout(size: CGSize(width: 960, height: 540),
                                        composition: controller.composition, clip: clip)
        XCTAssertEqual(layout.screen.width / layout.screen.height, 4.0 / 3.0, accuracy: 1e-6)
    }

    @MainActor
    func testHalfWidthCropPreservesAspectAndCameraLocation() throws {
        var document = AppDocumentController.makeSampleDemoDocument()
        document.timeline.clips[0].cropRegion = AxcutClipCropRegionModel(x: 0.5, y: 0, width: 0.5, height: 1)
        let controller = AppDocumentController(document: document)
        let clip = try XCTUnwrap(controller.previewClip)
        let size = CGSize(width: 960, height: 540)
        let full = PreviewStageLayout(size: size, composition: controller.composition)
        let crop = PreviewStageLayout(size: size, composition: controller.composition, clip: clip)
        XCTAssertEqual(crop.screen.width, full.screen.width / 2, accuracy: 0.01)
        XCTAssertEqual(crop.screen.height, full.screen.height, accuracy: 0.01)
        XCTAssertEqual(crop.screen.midX, full.screen.midX, accuracy: 0.01)
        XCTAssertEqual(crop.camera, full.camera)
        let x = CGFloat(crop.normalizedCamera.x) * crop.screen.width + crop.screenOrigin.x
        XCTAssertEqual(x, full.camera.minX, accuracy: 0.01)
    }
}
