import AppKit
import Foundation
import Metal
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

@MainActor
final class ResponsiveLayoutTests: XCTestCase {
    func testMicrophoneMeterDistinguishesDenialFromSilence() {
        XCTAssertEqual(HUDDeviceSettingsVisibility.micLevelKey(denied: true, level: 0.4), "hud.micBlocked")
        XCTAssertEqual(HUDDeviceSettingsVisibility.micLevelKey(denied: false, level: 0), "hud.noSignal")
        XCTAssertEqual(HUDDeviceSettingsVisibility.micLevelKey(denied: false, level: 0.4), "hud.inputLevel")
    }

    // MARK: - Helpers

    private func makeIsolatedServices() throws -> (URL, AppServicesStore) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("os3-responsive-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let services = AppServicesStore(configDir: dir, secretStore: InMemorySecretStore())
        return (dir, services)
    }

    /// Mounts a SwiftUI view inside an offscreen borderless `NSWindow` (`isReleasedWhenClosed = false`,
    /// ZERO `.close()` calls) and runs an AppKit + SwiftUI layout pass at `size`.
    @discardableResult
    private func runOffscreenLayoutPass<V: View>(
        _ view: V,
        size: CGSize
    ) -> (window: NSWindow, host: NSHostingView<V>, fittingSize: CGSize) {
        _ = NSApplication.shared
        let rect = NSRect(origin: .zero, size: size)
        let window = NSWindow(
            contentRect: rect,
            styleMask: .borderless,
            backing: .buffered,
            defer: false
        )
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        let host = NSHostingView(rootView: view)
        host.sizingOptions = []
        host.frame = rect
        window.contentView = host
        window.orderBack(nil)
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let fit = host.fittingSize
        return (window, host, fit)
    }

    // MARK: - 1. TopBar Responsive Geometry Across Widths & Locales (`960..1920`)

    func testTopBarResponsiveGeometryNeverCollidesAcrossWidthsAndLocales() {
        let widths: [CGFloat] = [960, 1024, 1280, 1440, 1920]
        for isFrench in [false, true] {
            let i18n = LocalizationManager(locale: isFrench ? "fr" : "en")
            let baseTabW = EditorTopBar.modeTabWidth(i18n)
            for width in widths {
                for showChat in [false, true] {
                    for hasUpdate in [false, true] {
                        let layout = EditorTopBarLayout.compute(
                            availableWidth: width,
                            baseTabWidth: baseTabW,
                            showChatButton: showChat,
                            hasUpdatePill: hasUpdate,
                            isFrench: isFrench,
                            leadingInset: 90,
                            trailingInset: 24
                        )
                        XCTAssertGreaterThanOrEqual(layout.tabWidth, 72, "tabWidth at \(width) FR=\(isFrench)")
                        XCTAssertGreaterThanOrEqual(layout.exportMinWidth, 86)
                        XCTAssertGreaterThanOrEqual(layout.maxTitleWidth, 44)
                        XCTAssertLessThanOrEqual(
                            layout.estimatedLeftEndX,
                            layout.estimatedCenterMinX,
                            "Left/Center collision at w=\(width) FR=\(isFrench) chat=\(showChat) upd=\(hasUpdate)"
                        )
                        XCTAssertLessThanOrEqual(
                            layout.estimatedCenterMaxX,
                            layout.estimatedRightStartX,
                            "Center/Right collision at w=\(width) FR=\(isFrench) chat=\(showChat) upd=\(hasUpdate)"
                        )
                        XCTAssertLessThan(layout.estimatedRightStartX, width)
                    }
                }
            }
        }

        // Preserve exact truly-centered geometry at 1440pt in French (contract tested by EditorTopBarTests).
        let fr = LocalizationManager(locale: "fr")
        let wide = EditorTopBarLayout.compute(
            availableWidth: 1440,
            baseTabWidth: EditorTopBar.modeTabWidth(fr),
            showChatButton: true,
            hasUpdatePill: false,
            isFrench: true,
            leadingInset: 90,
            trailingInset: 24
        )
        XCTAssertFalse(wide.useBalancedHStack)
        XCTAssertTrue(wide.showWordmarkText)
        XCTAssertTrue(wide.showPresetsLabel)
        XCTAssertEqual(wide.tabWidth, EditorTopBar.modeTabWidth(fr))
    }

    // MARK: - 2. Editor Split Clamping (`>= 360×200` Preview + `12pt` Bottom Inspector Margin)

    func testEditorSplitClampingGuaranteesPreviewBoundsAndBottomMargin() {
        let visibleHeightAt720p: CGFloat = 720 - 32 - 60
        XCTAssertLessThanOrEqual(EditorResponsiveLayout.minWindowSize.height, visibleHeightAt720p)
        let sizes: [CGSize] = [
            EditorResponsiveLayout.minWindowSize,
            CGSize(width: 960, height: 680),
            CGSize(width: 1024, height: 680),
            CGSize(width: 1024, height: 720),
            CGSize(width: 1280, height: 720),
            CGSize(width: 1440, height: 900),
            CGSize(width: 1920, height: 1080),
        ]

        for size in sizes {
            for chatOpen in [false, true] {
                for inspectorOpen in [false, true] {
                    for isTranscript in [false, true] {
                        let split = EditorResponsiveLayout.computeSplit(
                            shellSize: size,
                            requestedInspectorWidth: 640,
                            requestedTimelineHeight: 540,
                            chatOpen: chatOpen,
                            inspectorOpen: inspectorOpen,
                            isTranscript: isTranscript
                        )
                        XCTAssertGreaterThanOrEqual(
                            split.previewWidth,
                            EditorResponsiveLayout.minPreviewWidth,
                            "Preview width crushed at \(size) chat=\(chatOpen) insp=\(inspectorOpen) tr=\(isTranscript)"
                        )
                        XCTAssertGreaterThanOrEqual(
                            split.previewHeight,
                            EditorResponsiveLayout.minPreviewHeight,
                            "Preview height crushed at \(size)"
                        )
                        XCTAssertGreaterThanOrEqual(split.timelineHeight, 180)
                        // Preserve exact 12pt bottom breathing margin between Inspector/Rail and Timeline.
                        let bottomMargin = split.stageHeight - EditorResponsiveLayout.inspectorTopMargin - split.inspectorMaxHeight
                        XCTAssertGreaterThanOrEqual(bottomMargin, EditorResponsiveLayout.inspectorBottomMargin)

                        let railReserve = inspectorOpen
                            ? EditorResponsiveLayout.openRailReserve
                            : EditorResponsiveLayout.closedRailReserve
                        let usedW = split.chatWidth
                            + (chatOpen ? 1 : 0)
                            + split.previewWidth
                            + split.inspectorWidth
                            + railReserve
                        XCTAssertLessThanOrEqual(
                            usedW,
                            size.width + 1,
                            "Horizontal overflow at \(size) chat=\(chatOpen) insp=\(inspectorOpen)"
                        )
                    }
                }
            }
        }
    }

    // MARK: - 3. Timeline Toolbar Responsive Layout & Live Resize Scrub Math

    func testTimelineToolbarCollapsesHintsAndNeverOverlapsAtCompactWidths() {
        let widths: [CGFloat] = [960, 1024, 1100, 1280, 1440, 1920]
        for width in widths {
            for rec in [false, true] {
                for notice in [false, true] {
                    for hasEdits in [false, true] {
                        for isFrench in [false, true] {
                            let layout = TimelineToolbarLayout.compute(
                                viewportWidth: width,
                                isRecordingVoiceover: rec,
                                hasAutoEnhanceNotice: notice,
                                hasEditRegions: hasEdits,
                                isFrench: isFrench
                            )
                            if width < 1260 {
                                XCTAssertFalse(layout.showShortcutHints, "Shortcut hints must hide below 1260pt")
                            } else {
                                XCTAssertTrue(layout.showShortcutHints)
                            }
                            if width < 1240 {
                                XCTAssertFalse(layout.showAutoEnhanceNotice, "Auto-enhance notice must hide on compact widths")
                            }
                            XCTAssertLessThanOrEqual(
                                layout.estimatedLeftEndX,
                                layout.estimatedCenterMinX,
                                "Left tools overlapped center transport at w=\(width) rec=\(rec) fr=\(isFrench)"
                            )
                            XCTAssertLessThanOrEqual(
                                layout.estimatedCenterMaxX,
                                layout.estimatedRightStartX,
                                "Center transport overlapped right zoom controls at w=\(width) rec=\(rec) fr=\(isFrench)"
                            )
                        }
                    }
                }
            }
        }

        // Verify live timeline scrub math stays exact across live window width resizes while zoomed.
        var vp = TimelineViewportMath()
        vp.setZoom(3.0, anchorViewportFrac: 0.5)
        let duration = 24.0
        let targetSec = 10.5
        for width in [CGFloat(960), CGFloat(1440), CGFloat(1024), CGFloat(1920)] {
            let insetLeft: CGFloat = 24
            let usableW = width - 48
            let pps = (Double(usableW) / duration) * vp.zoomMultiplier
            let scrollPx = CGFloat(vp.scrollOffsetFrac * duration * pps)
            let localX = CGFloat(targetSec * pps) - scrollPx
            let roundTripped = V4TimelineView.scrubTimeSec(
                viewportX: insetLeft + localX,
                trackInsetLeft: insetLeft,
                scrollOffsetPx: scrollPx,
                pixelsPerSecond: pps,
                timelineDuration: duration
            )
            XCTAssertEqual(roundTripped, targetSec, accuracy: 0.001, "Scrub timestamp drifted at width=\(width)")
        }
    }

    // MARK: - 4. All Modals Responsive Bounds Never Clip at Compact Resolutions

    func testAllModalsClampCleanlyInsideHostResolutions() {
        let hostSizes: [CGSize] = [
            EditorResponsiveLayout.minWindowSize,
            CGSize(width: 960, height: 680),
            CGSize(width: 1024, height: 680),
            CGSize(width: 1024, height: 720),
            CGSize(width: 1280, height: 720),
            CGSize(width: 1440, height: 900),
            CGSize(width: 1920, height: 1080),
        ]
        let modals: [(name: String, w: CGFloat, h: CGFloat?)] = [
            ("Export", 960, nil),
            ("AvatarStudio", 1020, 700),
            ("Settings", 760, 640),
            ("Shortcuts", 470, 680),
            ("ManageRecordings", 820, 560),
            ("EditClip", 760, nil),
            ("OpenProject", 700, 500),
            ("NewProject", 540, 348),
        ]

        for host in hostSizes {
            for modal in modals {
                let bounds = EditorResponsiveLayout.modalBounds(
                    idealWidth: modal.w,
                    idealHeight: modal.h,
                    hostSize: host
                )
                XCTAssertLessThanOrEqual(
                    bounds.width,
                    host.width - 48,
                    "\(modal.name) width overflows \(host)"
                )
                if let h = bounds.height {
                    XCTAssertLessThanOrEqual(h, host.height - 48, "\(modal.name) height overflows \(host)")
                }
                if let maxH = bounds.maxHeight {
                    XCTAssertLessThanOrEqual(maxH, host.height - 48, "\(modal.name) maxHeight overflows \(host)")
                }
            }
        }
    }

    // MARK: - 5. Live Offscreen Layout Pass Across Editor Modes & Modals (`960×600`..`1920×1080`)

    func testOffscreenLayoutPassAcrossModesAndModalsAtTargetResolutions() throws {
        let (configDir, services) = try makeIsolatedServices()
        defer { try? FileManager.default.removeItem(at: configDir) }

        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let i18n = LocalizationManager(locale: "en")
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let firstClipId = try XCTUnwrap(controller.document.timeline.clips.first?.id)

        let targetSizes: [CGSize] = [
            EditorResponsiveLayout.minWindowSize,
            CGSize(width: 1024, height: 680),
            CGSize(width: 1280, height: 720),
            CGSize(width: 1440, height: 900),
            CGSize(width: 1920, height: 1080),
        ]

        // 1) EditorShellView across Edit, Media, and Record modes
        for mode in [EditorMode.edit, .media, .rec] {
            controller.mode = mode
            for size in targetSizes {
                let shell = EditorShellView(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    capture: capture,
                    webcam: webcam
                )
                // The AppKit host can fit while SwiftUI lays out a taller shell
                // and clips the top bar on the first frame.
                var measuredSize = CGSize.zero
                let measuredShell = shell.background(GeometryReader { proxy in
                    Color.clear.onAppear { measuredSize = proxy.size }
                })
                let (win, host, _) = runOffscreenLayoutPass(measuredShell, size: size)
                defer {
                    win.contentView = nil
                    win.orderOut(nil)
                }
                XCTAssertEqual(host.bounds.width, size.width, accuracy: 1.0)
                XCTAssertEqual(host.bounds.height, size.height, accuracy: 1.0)
                XCTAssertEqual(measuredSize.height, size.height, accuracy: 1.0, "Mode \(mode), size \(size)")
            }
        }

        // 2) Standalone TopBar, Timeline, and Inspector at compact 1024×680 and 1280×720
        controller.mode = .edit
        for size in [CGSize(width: 1024, height: 680), CGSize(width: 1280, height: 720)] {
            let (tbWin, tbHost, _) = runOffscreenLayoutPass(
                EditorTopBar(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    onOpenExport: {},
                    onOpenSettings: {},
                    onOpenPermissions: {},
                    onImportVideo: {}
                ),
                size: CGSize(width: size.width, height: 58)
            )
            defer {
                tbWin.contentView = nil
                tbWin.orderOut(nil)
            }
            XCTAssertEqual(tbHost.bounds.width, size.width, accuracy: 1.0)

            let (tlWin, tlHost, _) = runOffscreenLayoutPass(
                V4TimelineView(controller: controller, i18n: i18n, services: services),
                size: CGSize(width: size.width, height: 312)
            )
            defer {
                tlWin.contentView = nil
                tlWin.orderOut(nil)
            }
            XCTAssertEqual(tlHost.bounds.width, size.width, accuracy: 1.0)

            let (inspWin, inspHost, _) = runOffscreenLayoutPass(
                FloatingInspectorView(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    panelWidth: 316,
                    maxAvailableHeight: 308
                ),
                size: CGSize(width: 420, height: 308)
            )
            defer {
                inspWin.contentView = nil
                inspWin.orderOut(nil)
            }
            XCTAssertGreaterThan(inspHost.bounds.height, 0)
        }

        // 3) Major Modals rendered with compact hostSize 1024×680 & 1280×720 — assert zero clipping!
        for hostSize in [CGSize(width: 1024, height: 680), CGSize(width: 1280, height: 720)] {
            let maxW = hostSize.width - 48
            let maxH = hostSize.height - 48

            let (expWin, _, expFit) = runOffscreenLayoutPass(
                ExportSheetView(controller: controller, i18n: i18n, services: services, hostSize: hostSize),
                size: hostSize
            )
            defer {
                expWin.contentView = nil
                expWin.orderOut(nil)
            }
            XCTAssertLessThanOrEqual(expFit.width, maxW + 1)
            XCTAssertLessThanOrEqual(expFit.height, maxH + 1)

            let (setWin, _, setFit) = runOffscreenLayoutPass(
                SettingsView(
                    i18n: i18n,
                    services: services,
                    secretStore: InMemorySecretStore(),
                    initialTab: .voiceLipSync,
                    controller: controller,
                    hostSize: hostSize
                ),
                size: hostSize
            )
            defer {
                setWin.contentView = nil
                setWin.orderOut(nil)
            }
            XCTAssertLessThanOrEqual(setFit.width, maxW + 1)
            XCTAssertLessThanOrEqual(setFit.height, maxH + 1)

            let (clipWin, _, clipFit) = runOffscreenLayoutPass(
                EditClipModalView(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    clipId: firstClipId,
                    hostSize: hostSize
                ),
                size: hostSize
            )
            defer {
                clipWin.contentView = nil
                clipWin.orderOut(nil)
            }
            XCTAssertLessThanOrEqual(clipFit.width, maxW + 1)
            XCTAssertLessThanOrEqual(clipFit.height, maxH + 1)

            let (avWin, _, avFit) = runOffscreenLayoutPass(
                AvatarScriptStudioSheet(
                    controller: controller,
                    i18n: i18n,
                    services: services,
                    secretStore: InMemorySecretStore(),
                    hostSize: hostSize
                ),
                size: hostSize
            )
            defer {
                avWin.contentView = nil
                avWin.orderOut(nil)
            }
            XCTAssertLessThanOrEqual(avFit.width, maxW + 1)
            XCTAssertLessThanOrEqual(avFit.height, maxH + 1)
        }
    }

    // MARK: - 6. Layout Lane Zero-Gap Shared-Boundary Resize & Pinned Outer Edges

    func testLayoutLaneSharedBoundaryResizeKeepsZeroGapAndPinsOuterEdges() throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        let totalMs = max(24_000.0, (doc.timeline.clips.map(\.timelineEndSec).max() ?? 24.0) * 1000.0)
        if !doc.timeline.clips.isEmpty {
            doc.timeline.clips[0].timelineStartSec = 0
            doc.timeline.clips[0].timelineEndSec = totalMs / 1000.0
        }
        doc.layoutRegions = [
            LayoutRegionModel(id: "lay_1", startMs: 0, endMs: 10_000, clipId: nil, preset: .pictureInPicture),
            LayoutRegionModel(id: "lay_2", startMs: 10_000, endMs: totalMs, clipId: nil, preset: .dualFrame),
        ]
        let controller = AppDocumentController(document: doc)

        // Move shared interior boundary via second segment's leading edge -> 0ms gap!
        controller.moveLayoutBoundary(regionId: "lay_2", leadingEdge: true, newTimeMs: 14_000)
        let afterRight = try XCTUnwrap(controller.document.layoutRegions)
        XCTAssertEqual(afterRight[0].endMs, 14_000, accuracy: 0.001)
        XCTAssertEqual(afterRight[1].startMs, 14_000, accuracy: 0.001)
        XCTAssertEqual(afterRight[1].startMs - afterRight[0].endMs, 0.0, accuracy: 0.001)

        // Move shared interior boundary via first segment's trailing edge -> 0ms gap!
        controller.moveLayoutBoundary(regionId: "lay_1", leadingEdge: false, newTimeMs: 6_000)
        let afterLeft = try XCTUnwrap(controller.document.layoutRegions)
        XCTAssertEqual(afterLeft[0].endMs, 6_000, accuracy: 0.001)
        XCTAssertEqual(afterLeft[1].startMs, 6_000, accuracy: 0.001)

        // Outer leading & trailing edges remain pinned (zero outer gap opened).
        controller.moveLayoutBoundary(regionId: "lay_1", leadingEdge: true, newTimeMs: 2_500)
        controller.moveLayoutBoundary(regionId: "lay_2", leadingEdge: false, newTimeMs: totalMs - 2_500)
        let afterOuter = try XCTUnwrap(controller.document.layoutRegions)
        XCTAssertEqual(afterOuter[0].startMs, 0.0, accuracy: 0.001)
        XCTAssertEqual(afterOuter[1].endMs, totalMs, accuracy: 0.001)

        // Verify live coupled visual drag preview slides both adjacent pills in lockstep with 0 gap.
        let coupledDrag = TimelinePillDragState(
            target: .layout("lay_2"),
            mode: .resizeLeading,
            originalStartSec: 6.0,
            originalEndSec: totalMs / 1000.0,
            deltaSec: 2.5,
            didDrag: true,
            minStartSec: 0.25,
            maxEndSec: totalMs / 1000.0,
            coupledTarget: .layout("lay_1"),
            coupledEdgeIsTrailing: true
        )
        let span1 = TimelinePillDragState.resolvedSpan(
            drag: coupledDrag,
            target: .layout("lay_1"),
            startSec: 0.0,
            endSec: 6.0,
            timelineDuration: totalMs / 1000.0
        )
        let span2 = TimelinePillDragState.resolvedSpan(
            drag: coupledDrag,
            target: .layout("lay_2"),
            startSec: 6.0,
            endSec: totalMs / 1000.0,
            timelineDuration: totalMs / 1000.0
        )
        XCTAssertEqual(span1.endSec, 8.5, accuracy: 0.001)
        XCTAssertEqual(span2.startSec, 8.5, accuracy: 0.001)
    }

    // MARK: - 7. Audio Track Left/Right Edge Trim (`startMs`, `endMs`, `offsetMs`, Non-Loop Clamp)

    func testAudioTrackEdgeTrimAdjustsOffsetAndClampsNonLoopDuration() throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        if !doc.timeline.clips.isEmpty {
            doc.timeline.clips[0].timelineStartSec = 0
            doc.timeline.clips[0].timelineEndSec = 24.0
        }
        let track = AxcutAudioTrackModel(
            id: "aud_1",
            trackId: "music",
            startMs: 2_000,
            endMs: 10_000,
            assetId: "asset_music_1",
            kind: .music,
            durationSec: 10.0,
            offsetMs: 1_000,
            gainDb: 0.0,
            loopEnabled: false,
            fadeInMs: 0,
            fadeOutMs: 0,
            muted: false,
            label: "theme.mp3",
            origin: .user,
            clipId: nil,
            sourceStartSec: nil,
            sourceEndSec: nil,
            endOverflowMs: nil
        )
        doc.audioTracks = [track]
        let controller = AppDocumentController(document: doc)

        // Left-edge inward trim advances `startMs` AND shifts `offsetMs` by the exact same delta.
        controller.trimAudioTrack(id: "aud_1", newStartMs: 3_500, newEndMs: 10_000, leadingEdge: true)
        var current = try XCTUnwrap(controller.document.audioTracks.first)
        XCTAssertEqual(current.startMs, 3_500, accuracy: 0.5)
        XCTAssertEqual(current.endMs, 10_000, accuracy: 0.5)
        XCTAssertEqual(current.offsetMs, 2_500)

        // Left-edge outward trim stops when `offsetMs` reaches 0 (non-loop).
        controller.trimAudioTrack(id: "aud_1", newStartMs: 0, newEndMs: 10_000, leadingEdge: true)
        current = try XCTUnwrap(controller.document.audioTracks.first)
        XCTAssertEqual(current.startMs, 1_000, accuracy: 0.5)
        XCTAssertEqual(current.offsetMs, 0)

        // Right-edge trim clamps to remaining source duration when `loopEnabled == false`.
        controller.trimAudioTrack(id: "aud_1", newStartMs: 1_000, newEndMs: 20_000, leadingEdge: false)
        current = try XCTUnwrap(controller.document.audioTracks.first)
        XCTAssertEqual(current.endMs, 11_000, accuracy: 0.5)

        // Enabling loop unlocks extending beyond source duration up to timeline end.
        controller.updateAudioTrack(id: "aud_1") { $0.loopEnabled = true }
        controller.trimAudioTrack(id: "aud_1", newStartMs: 1_000, newEndMs: 18_000, leadingEdge: false)
        current = try XCTUnwrap(controller.document.audioTracks.first)
        XCTAssertEqual(current.endMs, 18_000, accuracy: 0.5)

        // Body move preserves duration and `offsetMs`.
        controller.moveAudioTrack(id: "aud_1", newStartMs: 4_000)
        current = try XCTUnwrap(controller.document.audioTracks.first)
        XCTAssertEqual(current.startMs, 4_000, accuracy: 0.5)
        XCTAssertEqual(current.endMs, 21_000, accuracy: 0.5)
        XCTAssertEqual(current.offsetMs, 0)
    }

    // MARK: - 8. Live Inspector Readout Refresh While Dragging Timeline Pills

    func testLiveInspectorReadoutTracksLiveTimelinePillDrag() {
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let sel = TimelineSelection.zoom(id: "zoom_live_test")
        controller.selection = sel

        // Fallback before drag
        let initial = controller.liveSpan(for: sel, fallbackStartSec: 1.0, fallbackEndSec: 4.0)
        XCTAssertEqual(initial.startSec, 1.0, accuracy: 0.001)
        XCTAssertEqual(initial.endSec, 4.0, accuracy: 0.001)
        XCTAssertEqual(
            FloatingInspectorView.formattedSelectionReadout(startSec: initial.startSec, endSec: initial.endSec),
            "1.00s – 4.00s · 3.00s"
        )

        // Live drag preview updates Inspector readout immediately without mutating document undo stack
        controller.livePillPreview = LiveTimelineSpanPreview(selection: sel, startSec: 2.25, endSec: 6.75)
        let live = controller.liveSpan(for: sel, fallbackStartSec: 1.0, fallbackEndSec: 4.0)
        XCTAssertEqual(live.startSec, 2.25, accuracy: 0.001)
        XCTAssertEqual(live.endSec, 6.75, accuracy: 0.001)
        XCTAssertEqual(
            FloatingInspectorView.formattedSelectionReadout(startSec: live.startSec, endSec: live.endSec),
            "2.25s – 6.75s · 4.50s"
        )

        // Clearing drag preview returns cleanly to committed document span
        controller.livePillPreview = nil
        let restored = controller.liveSpan(for: sel, fallbackStartSec: 1.0, fallbackEndSec: 4.0)
        XCTAssertEqual(restored.startSec, 1.0, accuracy: 0.001)
        XCTAssertEqual(restored.endSec, 4.0, accuracy: 0.001)
    }

    // MARK: - 9. Export Escape Behavior (Blocked While Exporting, Dismisses After Export Complete)

    func testExportEscapeGuardedDuringExportAndDismissesAfterComplete() throws {
        let coordinator = NativeExportCoordinator()
        defer { coordinator.isExporting = false }
        XCTAssertFalse(NativeExportCoordinator.isAnyExportActive)

        coordinator.isExporting = true
        XCTAssertTrue(NativeExportCoordinator.isAnyExportActive)

        // Simulate Export Complete
        coordinator.exportedURL = URL(fileURLWithPath: "/tmp/openscreen-export-test.mp4")
        coordinator.isExporting = false
        XCTAssertFalse(NativeExportCoordinator.isAnyExportActive)

        let action = EditorKeyboardRouter.routeEscape(
            isCapturingShortcut: false,
            activeModal: .export,
            openMenu: .none,
            hasSelection: false
        )
        XCTAssertEqual(action, .closeModal)
    }

    // MARK: - 10. HUD No-Camera Visibility, 720p Vertical Fit, Right-Corner Expansion & Inactive Cursors

    func testHUDNoCamera720pVerticalFitDynamicExpansionAndInactiveCursors() throws {
        // 1) Camera quality & preview hidden when no camera is connected (`MAC-A6`)
        XCTAssertFalse(HUDDeviceSettingsVisibility.shouldShowCameraControls(cameraCount: 0))
        XCTAssertTrue(HUDDeviceSettingsVisibility.shouldShowCameraControls(cameraCount: 1))

        // 2) Compact vertical HUD fits cleanly inside a 720pt display (`visibleFrame.height ~ 640-690pt`)
        let compactMetrics = HUDPanelGeometry.verticalMetrics(forVisibleHeight: 650)
        XCTAssertTrue(compactMetrics.isCompact)
        let worstCaseVerticalHeight = HUDPanelGeometry.estimatedVerticalHeight(
            metrics: compactMetrics,
            hasCameraEye: true,
            isRecording: true,
            hasUpdateBadge: true
        )
        XCTAssertLessThanOrEqual(
            worstCaseVerticalHeight,
            620,
            "Compact 720p vertical HUD must fit inside 720pt screen work area without clipping bottom icons"
        )
        XCTAssertLessThanOrEqual(HUDPanelGeometry.verticalPanelSize.width, 64)

        // 3) Padded bar size guarantees trailing glass border safety margin (`#625`)
        let paddedHoriz = HUDPanelGeometry.paddedBarSize(CGSize(width: 704.2, height: 52.0), isVertical: false)
        XCTAssertGreaterThanOrEqual(paddedHoriz.width, 707.0)
        XCTAssertEqual(paddedHoriz.height, 52.0)

        // 4) Live offscreen FloatingHUDPanel: acceptsMouseMovedEvents + expands when Camera Eye appears (`#625` & `#626`)
        let (configDir, services) = try makeIsolatedServices()
        defer { try? FileManager.default.removeItem(at: configDir) }
        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")

        capture.captureWebcam = false
        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        let panel = try XCTUnwrap(hud.panel)
        XCTAssertTrue(panel.acceptsMouseMovedEvents, "FloatingHUDPanel must accept mouseMoved events while inactive")
        XCTAssertTrue(panel.allowsToolTipsWhenApplicationIsInactive)
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        hud.syncPanelSizeToFittingContent()
        let widthWithoutEye = panel.frame.width

        // Turning Camera ON adds the Eye button -> panel MUST expand so right corner never clips!
        capture.captureWebcam = true
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        hud.syncPanelSizeToFittingContent()
        XCTAssertGreaterThan(
            panel.frame.width,
            widthWithoutEye + 20,
            "Enabling Camera Eye must expand FloatingHUDPanel width to prevent right-edge glass clipping"
        )
    }

    // MARK: - 11. Live Microphone Equalizer RMS/Peak Normalization (`#624`)

    func testMicrophoneEqualizerNormalizationRespondsAcrossSignalLevels() {
        let silence = Array(repeating: Float(0.0), count: 512)
        let quiet = (0..<512).map { Float(sin(Double($0) * 0.1)) * 0.015 }   // ~ -36 dBFS
        let normal = (0..<512).map { Float(sin(Double($0) * 0.1)) * 0.15 }   // ~ -16 dBFS
        let loud = (0..<512).map { Float(sin(Double($0) * 0.1)) * 0.65 }     // ~ -4 dBFS

        let lvlSilence = WebcamCaptureManager.normalizedMeterLevel(fromFloatSamples: silence)
        let lvlQuiet = WebcamCaptureManager.normalizedMeterLevel(fromFloatSamples: quiet)
        let lvlNormal = WebcamCaptureManager.normalizedMeterLevel(fromFloatSamples: normal)
        let lvlLoud = WebcamCaptureManager.normalizedMeterLevel(fromFloatSamples: loud)

        XCTAssertEqual(lvlSilence, 0.0, accuracy: 0.001)
        XCTAssertGreaterThan(lvlQuiet, 0.20)
        XCTAssertGreaterThan(lvlNormal, lvlQuiet)
        XCTAssertGreaterThan(lvlLoud, 0.90)
        XCTAssertLessThanOrEqual(lvlLoud, 1.0)
    }

    // MARK: - 12. Transcript Contextual Toolbar Outside-Click Dismissal

    func testTranscriptOutsideClickDismissesFloatingToolbar() throws {
        _ = NSApplication.shared
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let editor = controller.narration
        editor.reload(controller)
        let palette = ResolvedThemePalette.loadFromRust(darkMode: true)

        let container = NSView(frame: NSRect(x: 0, y: 0, width: 960, height: 680))
        let scrollView = NSTextView.scrollableTextView()
        scrollView.frame = NSRect(x: 520, y: 260, width: 400, height: 340)
        let textView = NarrationTextView(frame: scrollView.contentView.bounds)
        textView.model = editor
        textView.localeCode = "en"
        textView.isRichText = false
        textView.delegate = textView
        scrollView.documentView = textView
        editor.editor = textView
        container.addSubview(scrollView)

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 960, height: 680),
            styleMask: .borderless,
            backing: .buffered,
            defer: false
        )
        window.alphaValue = 0
        window.isReleasedWhenClosed = false
        window.contentView = container
        window.orderBack(nil)
        defer {
            textView.dismissToolbar()
            editor.operation = nil
            window.makeFirstResponder(nil)
            window.contentView = nil
            window.orderOut(nil)
        }

        window.makeFirstResponder(textView)
        textView.render(editor.sheet, palette: palette, force: true)

        let sheet = try XCTUnwrap(editor.sheet)
        let spoken = try XCTUnwrap(sheet.pieces.first { !$0.silence && !$0.erased })
        textView.setSelectedRange(NarrationIndices(sheet.text).range(spoken))
        let insertKey = try XCTUnwrap(
            NSEvent.keyEvent(
                with: .keyDown,
                location: .zero,
                modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber,
                context: nil,
                characters: "",
                charactersIgnoringModifiers: "",
                isARepeat: false,
                keyCode: 114
            )
        )
        textView.keyDown(with: insertKey)
        XCTAssertTrue(textView.isToolbarVisible)

        // Clicking inside the transcript scrollView does NOT trigger outside-click dismissal.
        let insidePoint = scrollView.convert(NSPoint(x: 40, y: 40), to: nil)
        XCTAssertFalse(textView.dismissToolbarIfOutsideWindowPoint(insidePoint))
        XCTAssertTrue(textView.isToolbarVisible)

        // Clicking outside (Preview canvas area on the left side of the window) dismisses the toolbar!
        let previewOutsidePoint = NSPoint(x: 180, y: 420)
        XCTAssertTrue(textView.dismissToolbarIfOutsideWindowPoint(previewOutsidePoint))
        XCTAssertFalse(textView.isToolbarVisible)
    }

    // MARK: - 13. MAC-L2: HUD Dynamic Camera Eye Expansion & Shrink-Back Without Clipping

    func testMACL2HUDExpandsForCameraEyeAndShrinksBackWithoutRightEdgeClip() throws {
        let sigOff = HUDPanelGeometry.contentSignature(
            isVertical: false,
            compactVertical: false,
            captureWebcam: false,
            isRecording: false,
            isSaving: false,
            sourceTitle: "Screen",
            updateVersion: nil,
            localeCode: "EN"
        )
        let sigOn = HUDPanelGeometry.contentSignature(
            isVertical: false,
            compactVertical: false,
            captureWebcam: true,
            isRecording: false,
            isSaving: false,
            sourceTitle: "Screen",
            updateVersion: nil,
            localeCode: "EN"
        )
        XCTAssertNotEqual(sigOff, sigOn, "Camera Eye toggle must change HUD layout signature")

        let (configDir, services) = try makeIsolatedServices()
        defer { try? FileManager.default.removeItem(at: configDir) }
        let hud = FloatingHUDController()
        let capture = NativeScreenCaptureManager()
        let webcam = WebcamCaptureManager()
        let i18n = LocalizationManager(locale: "en")

        capture.captureWebcam = false
        hud.show(capture: capture, webcam: webcam, i18n: i18n, services: services)
        hud.panel?.isReleasedWhenClosed = false
        hud.panel?.alphaValue = 0
        defer { hud.hide() }

        let panel = try XCTUnwrap(hud.panel)
        RunLoop.main.run(until: Date().addingTimeInterval(0.06))
        hud.syncPanelSizeToFittingContent()
        let widthWithoutEye = panel.frame.width

        // Toggle Camera ON while idle (inserts 34pt Eye button) + trigger concurrent Combine sync
        capture.captureWebcam = true
        hud.schedulePanelSizeSync()
        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        hud.syncPanelSizeToFittingContent()
        let widthWithEye = panel.frame.width
        XCTAssertGreaterThan(
            widthWithEye,
            widthWithoutEye + 25,
            "Enabling Camera Eye while idle must widen FloatingHUDPanel & glass host by >= 25pt"
        )

        // Toggle Camera OFF -> panel must shrink cleanly back to idle width without getting stuck wide
        capture.captureWebcam = false
        hud.schedulePanelSizeSync()
        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        hud.syncPanelSizeToFittingContent()
        XCTAssertLessThan(
            panel.frame.width,
            widthWithEye - 20,
            "Disabling Camera Eye must shrink FloatingHUDPanel cleanly back toward idle width"
        )
        XCTAssertEqual(panel.frame.width, widthWithoutEye, accuracy: 4.0)
    }

    // MARK: - 14. MAC-L3: Dual Frame / Vertical / PiP / CamOnly Strict Stage Bounds & Atomic Viewport

    func testMACL3DualFrameAndAllLayoutsStayStrictlyInsideStageAcrossClipTransitions() throws {
        var doc = AppDocumentController.makeSampleDemoDocument()
        let baseAsset = try XCTUnwrap(doc.assets.first)

        // Asset C (no webcam) + Asset D (4K webcam + 640x360 screen clip) inside the SAME Dual Frame region
        var assetNoCam = baseAsset
        assetNoCam.id = "asset_nocam"
        assetNoCam.cameraTrack = nil
        assetNoCam.video = AxcutAssetVideoModel(codec: "h264", width: 1920, height: 1080, fps: 30)

        var assetWithCam = baseAsset
        assetWithCam.id = "asset_withcam"
        assetWithCam.video = AxcutAssetVideoModel(codec: "h264", width: 640, height: 360, fps: 30)
        assetWithCam.cameraTrack = AxcutCameraTrackModel(
            sourcePath: "/tmp/qa-webcam-clipd.mp4",
            startMs: 0,
            offsetMs: 0,
            visible: true
        )

        doc.assets = [assetNoCam, assetWithCam]
        doc.timeline.clips = [
            AxcutClipModel(
                id: "clip_c",
                assetId: assetNoCam.id,
                sourceStartSec: 0,
                sourceEndSec: 10,
                timelineStartSec: 0,
                timelineEndSec: 10,
                wordRefs: [],
                origin: .user,
                reason: "qa-nocam",
                cropRegion: nil,
                rotation: nil,
                insertedSpeech: nil
            ),
            AxcutClipModel(
                id: "clip_d",
                assetId: assetWithCam.id,
                sourceStartSec: 0,
                sourceEndSec: 10,
                timelineStartSec: 10,
                timelineEndSec: 20,
                wordRefs: [],
                origin: .user,
                reason: "qa-withcam",
                cropRegion: nil,
                rotation: nil,
                insertedSpeech: nil
            ),
        ]
        doc.layoutRegions = [
            LayoutRegionModel(id: "lay_dual", startMs: 0, endMs: 20_000, clipId: nil, preset: .dualFrame),
        ]

        let controller = AppDocumentController(document: doc)
        let stageSizes = [CGSize(width: 760, height: 420), CGSize(width: 1280, height: 720)]

        for stageSize in stageSizes {
            // 1) Seek onto Clip C (Dual Frame, no cam -> full-width screen, no webcam)
            controller.seek(to: 5.0)
            var compC = controller.composition
            compC.layoutPreset = controller.activeLayoutPreset(at: controller.timelineSec)
            let layoutC = PreviewStageLayout(
                size: stageSize,
                composition: compC,
                clip: controller.previewClip,
                hasCamera: controller.previewClip?.camera != nil
            )
            let vpC = layoutC.screen
            let stageC = layoutC.canvasRect
            XCTAssertFalse(layoutC.cameraVisible)
            XCTAssertGreaterThanOrEqual(vpC.minX, stageC.minX - 0.5)
            XCTAssertLessThanOrEqual(vpC.maxX, stageC.maxX + 0.5)

            // 2) Seek directly onto Clip D (Dual Frame, WITH cam) -> viewport MUST shrink atomically
            //    with webcamRectNorm so the webcam tile NEVER overflows past the right edge of stageCanvasRect!
            controller.seek(to: 15.0)
            var compD = controller.composition
            compD.layoutPreset = controller.activeLayoutPreset(at: controller.timelineSec)
            let layoutD = PreviewStageLayout(
                size: stageSize,
                composition: compD,
                clip: controller.previewClip,
                hasCamera: controller.previewClip?.camera != nil
            )
            let vpD = layoutD.screen
            let stageD = layoutD.canvasRect
            let camNormD = layoutD.normalizedCamera
            XCTAssertLessThan(
                vpD.width,
                vpC.width - 20,
                "Dual Frame screen viewport must narrow atomically when transitioning from no-cam Clip C to cam Clip D"
            )
            XCTAssertGreaterThan(camNormD.z, 0.1)

            let camMinX = vpD.minX + CGFloat(camNormD.x) * vpD.width
            let camMaxX = camMinX + CGFloat(camNormD.z) * vpD.width
            let camMinY = vpD.minY + CGFloat(camNormD.y) * vpD.height
            let camMaxY = camMinY + CGFloat(camNormD.w) * vpD.height
            XCTAssertGreaterThanOrEqual(camMinX, stageD.minX - 0.5, "Dual Frame webcam left edge must stay inside stage")
            XCTAssertLessThanOrEqual(camMaxX, stageD.maxX + 0.5, "Dual Frame webcam right edge must NEVER overflow stage")
            XCTAssertGreaterThanOrEqual(camMinY, stageD.minY - 0.5, "Dual Frame webcam top edge must stay inside stage")
            XCTAssertLessThanOrEqual(camMaxY, stageD.maxY + 0.5, "Dual Frame webcam bottom edge must stay inside stage")
        }

        // 3) Verify EVERY layout preset across wide/narrow/square/portrait ratios stays inside canvasRect
        let clip = try XCTUnwrap(controller.previewClip)
        let presets: [LayoutPresetModel] = [.dualFrame, .verticalStack, .pictureInPicture, .cameraOnly, .noWebcam]
        let ratios = ["16:9", "4:3", "1:1", "9:16", "21:9", "auto"]
        for preset in presets {
            for ratio in ratios {
                var comp = controller.composition
                comp.layoutPreset = preset
                comp.aspectRatio = ratio
                let layout = PreviewStageLayout(
                    size: CGSize(width: 800, height: 480),
                    composition: comp,
                    clip: clip,
                    hasCamera: true
                )
                let stage = layout.canvasRect
                XCTAssertGreaterThanOrEqual(layout.screen.minX, stage.minX - 0.5)
                XCTAssertLessThanOrEqual(layout.screen.maxX, stage.maxX + 0.5)
                XCTAssertGreaterThanOrEqual(layout.screen.minY, stage.minY - 0.5)
                XCTAssertLessThanOrEqual(layout.screen.maxY, stage.maxY + 0.5)
                if layout.cameraVisible {
                    let cam = layout.cameraInHost
                    XCTAssertGreaterThanOrEqual(cam.minX, stage.minX - 0.5, "preset=\(preset) ratio=\(ratio)")
                    XCTAssertLessThanOrEqual(cam.maxX, stage.maxX + 0.5, "preset=\(preset) ratio=\(ratio)")
                    XCTAssertGreaterThanOrEqual(cam.minY, stage.minY - 0.5, "preset=\(preset) ratio=\(ratio)")
                    XCTAssertLessThanOrEqual(cam.maxY, stage.maxY + 0.5, "preset=\(preset) ratio=\(ratio)")
                }
            }
        }

        // 4) Verify updated MSL shader (with stageCanvasNorm & stageClipAlpha) compiles cleanly on Metal GPU
        if let device = MTLCreateSystemDefaultDevice() {
            XCTAssertNotNil(
                MetalZeroCopyPipelines(device: device),
                "Updated MetalZeroCopyPipelines MSL shader with stage rounded-rect clip must compile cleanly"
            )
        }
    }

    // MARK: - 15. MAC-L5: ExportSheet & EditClipModal Shrink-Wrap Intrinsic Height On Tall Windows

    func testMACL5ExportAndEditClipModalsShrinkWrapNaturalHeightOnTallWindows() throws {
        let (configDir, services) = try makeIsolatedServices()
        defer { try? FileManager.default.removeItem(at: configDir) }
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument())
        let i18n = LocalizationManager(locale: "en")
        let tallHostSize = CGSize(width: 1438, height: 898)

        // Mount ExportSheet inside a 1438x898 host and measure its natural card height via intrinsicContentSize
        let exportView = ExportSheetView(
            controller: controller,
            i18n: i18n,
            services: services,
            hostSize: tallHostSize
        )
        let exportHost = NSHostingView(rootView: exportView)
        exportHost.sizingOptions = [.intrinsicContentSize]
        exportHost.layoutSubtreeIfNeeded()
        let exportSize = exportHost.fittingSize
        XCTAssertLessThanOrEqual(exportSize.width, 961)
        XCTAssertGreaterThan(exportSize.height, 260)
        XCTAssertLessThan(
            exportSize.height,
            520,
            "ExportSheet must shrink-wrap its natural ~390pt card height at 1438x898 instead of stretching to 850pt"
        )

        // Compact 960x680 window must remain 100% unclipped inside bounds.maxHeight (632pt)
        let compactSize = CGSize(width: 960, height: 680)
        let (expWin, _, expCompactFit) = runOffscreenLayoutPass(
            ExportSheetView(controller: controller, i18n: i18n, services: services, hostSize: compactSize),
            size: compactSize
        )
        defer {
            expWin.contentView = nil
            expWin.orderOut(nil)
        }
        XCTAssertLessThanOrEqual(expCompactFit.width, compactSize.width - 48 + 1)
        XCTAssertLessThanOrEqual(expCompactFit.height, compactSize.height - 48 + 1)

        // EditClipModalView must also cap cleanly without over-stretching on tall windows
        let firstClipId = try XCTUnwrap(controller.document.timeline.clips.first?.id)
        let editHost = NSHostingView(
            rootView: EditClipModalView(
                controller: controller,
                i18n: i18n,
                services: services,
                clipId: firstClipId,
                hostSize: tallHostSize
            )
        )
        editHost.sizingOptions = [.intrinsicContentSize]
        editHost.layoutSubtreeIfNeeded()
        XCTAssertLessThan(
            editHost.fittingSize.height,
            800,
            "EditClipModalView must shrink-wrap naturally at 1438x898 instead of stretching to 850pt"
        )
    }
}
