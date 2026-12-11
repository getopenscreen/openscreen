import XCTest
@testable import OpenScreenCoreBridge

final class BridgeContractTests: XCTestCase {
    func testVersionAndViewportComputation() throws {
        XCTAssertFalse(OpenScreenEngine.coreVersion.isEmpty)
        let vp = try OpenScreenEngine.computeViewport(
            containerWidth: 1280,
            containerHeight: 720,
            sceneWidth: 1920,
            sceneHeight: 1080,
            paddingPx: 0
        )
        XCTAssertEqual(vp.width, 1280, accuracy: 0.1)
        XCTAssertEqual(vp.height, 720, accuracy: 0.1)
    }
}
