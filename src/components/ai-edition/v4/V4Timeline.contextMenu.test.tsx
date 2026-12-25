// @vitest-environment jsdom
// Right-clicking the timeline opens a menu and nothing else: it must never start a drag or a scrub,
// and what the menu offers is about the thing under the pointer (a clip, a region).
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const VIEWPORT_PX = 900;
const TOTAL_SEC = 60;

// Every string renders as its bare key.
vi.mock("@/contexts/I18nContext", () => ({
	useScopedT: () => (key: string) => key,
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), info: vi.fn(), success: vi.fn() } }));
vi.mock("@/hooks/useAudioPeaks", () => ({ useAudioPeaks: () => null }));
vi.mock("@/utils/platformUtils", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/utils/platformUtils")>()),
	getPlatform: () => "linux",
	isMac: () => false,
}));

import { ShortcutsProvider } from "@/contexts/ShortcutsContext";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import type { useTimeline } from "@/lib/ai-edition/store/useTimeline";
import { V4Timeline } from "./V4Timeline";

beforeAll(() => {
	globalThis.ResizeObserver = class {
		observe() {
			/* noop */
		}
		unobserve() {
			/* noop */
		}
		disconnect() {
			/* noop */
		}
	} as unknown as typeof ResizeObserver;
	Object.defineProperty(HTMLElement.prototype, "clientWidth", {
		configurable: true,
		get: () => VIEWPORT_PX,
	});
	Object.defineProperty(HTMLElement.prototype, "getBoundingClientRect", {
		configurable: true,
		value: () => ({
			x: 0,
			y: 0,
			left: 0,
			top: 0,
			right: VIEWPORT_PX,
			bottom: 100,
			width: VIEWPORT_PX,
			height: 100,
			toJSON() {
				/* unused */
			},
		}),
	});
	vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
		() => ({ measureText: () => ({ width: 10 }) }) as unknown as CanvasRenderingContext2D,
	);
});

beforeEach(() => useProjectStore.setState({ currentTimeSec: 0 }));

function setBridge(bridge: Record<string, unknown> | undefined) {
	(window as unknown as { electronAPI?: unknown }).electronAPI = bridge;
}

afterEach(() => {
	cleanup();
	setBridge(undefined);
});

const CLIP = {
	id: "clip-1",
	assetId: "a1",
	timelineStartSec: 0,
	timelineEndSec: TOTAL_SEC,
	sourceStartSec: 0,
	sourceEndSec: TOTAL_SEC,
};

const ASSET = {
	id: "a1",
	label: "rec",
	durationSec: TOTAL_SEC,
	originalPath: "/rec/a1.mp4",
	cameraTrack: { sourcePath: "/rec/a1-webcam.webm", startMs: 0, offsetMs: 0, visible: true },
};

const AUDIO_ASSET = {
	id: "aud-asset-1",
	label: "bgm",
	durationSec: 20,
	originalPath: "/rec/bgm.mp3",
};

const AUDIO_TRACK = {
	id: "aud-1",
	assetId: "aud-asset-1",
	startMs: 5_000,
	sourceStartSec: 0,
	sourceEndSec: 15,
	gainDb: 0,
	muted: false,
	loop: false,
};

function renderTimeline(
	assets: Array<Record<string, unknown>> = [ASSET],
	zoomRegions: Array<Record<string, unknown>> = [],
	audioTracks: Array<Record<string, unknown>> = [],
) {
	const tl = {
		clips: [CLIP],
		transcripts: [],
		assets,
		annotationRegions: [{ id: "ann1", startMs: 10_000, endMs: 12_000 }],
		speedRegions: [],
		cameraFullscreenRegions: [],
		shaderEffectRanges: [],
		shaderEffects: [],
		layoutSegments: [],
		hasDoc: true,
		zoomRegions,
		trimRanges: [],
		hasEditRegions: true,
		selection: null,
		multiSelection: [],
		clipSelection: null,
		audioTracks,
		selectedAudioTrackId: null,
		selectAudioTrack: vi.fn(),
		updateAudioTrack: vi.fn(async () => undefined),
		removeAudioTrack: vi.fn(async () => undefined),
		clearSelection: vi.fn(),
		selectRegion: vi.fn(),
		selectClip: vi.fn(),
		duplicateClip: vi.fn(async () => undefined),
		removeClip: vi.fn(async () => undefined),
		removeRegion: vi.fn(async () => undefined),
		removeSingleRegion: vi.fn(async () => undefined),
		updateAnnotationSpan: vi.fn(async () => undefined),
	};
	const setCurrentTime = vi.fn();
	const onEditClip = vi.fn();
	render(
		<ShortcutsProvider>
			<V4Timeline
				variant="edit"
				tl={tl as unknown as ReturnType<typeof useTimeline>}
				setCurrentTime={setCurrentTime}
				seekEpochRef={{ current: 0 }}
				playing={false}
				onTogglePlay={vi.fn()}
				onEditClip={onEditClip}
				onAddVoiceover={vi.fn()}
			/>
		</ShortcutsProvider>,
	);
	const clipEl = document.querySelector<HTMLElement>("[data-clip-id]");
	const pillEl = document.querySelector<HTMLElement>('[data-region-id="ann1"]');
	if (!clipEl || !pillEl) throw new Error("timeline did not render a clip and a pill");
	return { tl, setCurrentTime, onEditClip, clipEl, pillEl };
}

describe("V4Timeline right-click", () => {
	it("a right-button press on a region starts no drag; the left button does", () => {
		const { tl, pillEl } = renderTimeline();

		fireEvent.pointerDown(pillEl, { button: 2, clientX: 100, clientY: 10 });
		fireEvent.pointerMove(window, { clientX: 300, clientY: 10 });
		fireEvent.pointerUp(window, { clientX: 300, clientY: 10 });
		expect(tl.selectRegion).not.toHaveBeenCalled();
		expect(tl.updateAnnotationSpan).not.toHaveBeenCalled();

		// The control: the same press with the primary button does take hold of the pill.
		fireEvent.pointerDown(pillEl, { button: 0, clientX: 100, clientY: 10 });
		expect(tl.selectRegion).toHaveBeenCalled();
		fireEvent.pointerUp(window, { clientX: 100, clientY: 10 });
	});

	it("a right-button press on a clip selects and moves nothing", () => {
		const { tl, clipEl } = renderTimeline();
		fireEvent.pointerDown(clipEl, { button: 2, clientX: 100, clientY: 10 });
		fireEvent.pointerMove(window, { clientX: 400, clientY: 10 });
		fireEvent.pointerUp(window, { clientX: 400, clientY: 10 });
		expect(tl.selectClip).not.toHaveBeenCalled();
		expect(tl.updateAnnotationSpan).not.toHaveBeenCalled();
	});

	it("opens a clip menu that edits, duplicates, shows the files and deletes", () => {
		const revealInFolder = vi.fn().mockResolvedValue({ success: true });
		setBridge({ revealInFolder });
		const { tl, onEditClip, clipEl } = renderTimeline();
		fireEvent.contextMenu(clipEl);

		expect(tl.selectClip).toHaveBeenCalledWith("clip-1");
		fireEvent.click(screen.getByRole("menuitem", { name: "toolbar.editInOutPoints" }));
		expect(onEditClip).toHaveBeenCalledWith(CLIP);

		fireEvent.contextMenu(clipEl);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.duplicateClip" }));
		expect(tl.duplicateClip).toHaveBeenCalledWith("clip-1");

		fireEvent.contextMenu(clipEl);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/a1.mp4");

		fireEvent.contextMenu(clipEl);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showWebcamInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/a1-webcam.webm");

		fireEvent.contextMenu(clipEl);
		const deleteClipItem = screen.getByRole("menuitem", { name: "toolbar.deleteClip" });
		expect(deleteClipItem).not.toHaveAttribute("aria-keyshortcuts");
		expect(deleteClipItem.querySelector("kbd")).toBeNull();
		fireEvent.click(deleteClipItem);
		expect(tl.removeClip).toHaveBeenCalledWith("clip-1");
	});

	it("offers no file entries for a clip whose asset has no file or webcam", () => {
		setBridge({ revealInFolder: vi.fn() });
		const { clipEl } = renderTimeline([{ id: "a1", label: "rec", durationSec: TOTAL_SEC }]);
		fireEvent.contextMenu(clipEl);

		expect(screen.queryByRole("menuitem", { name: "contextMenu.showInFolder" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: "contextMenu.showWebcamInFolder" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: "contextMenu.copyFilePath" })).toBeNull();
		expect(screen.getByRole("menuitem", { name: "contextMenu.duplicateClip" })).toBeInTheDocument();
	});

	it("opens a region menu that jumps to its start and deletes it", () => {
		const { tl, setCurrentTime, pillEl } = renderTimeline();
		fireEvent.contextMenu(pillEl);

		expect(tl.selectRegion).toHaveBeenCalledWith("annotation", "ann1", { additive: false });
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.jumpToStart" }));
		expect(setCurrentTime).toHaveBeenCalledWith(10);

		fireEvent.contextMenu(pillEl);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.delete" }));
		expect(tl.removeSingleRegion).toHaveBeenCalledWith("annotation", "ann1");
	});

	it("jumps to and deletes only the pointed region inside a merged zoom pill", () => {
		const { tl, setCurrentTime } = renderTimeline(
			[ASSET],
			[
				{ id: "z1", startMs: 0, endMs: 10_000, clipId: "clip-1", depth: 2 },
				{ id: "z2", startMs: 10_000, endMs: 20_000, clipId: "clip-1", depth: 2 },
			],
		);
		const zoomPill = document.querySelector<HTMLElement>('[data-region-id="z1"]');
		if (!zoomPill) throw new Error("timeline did not render the merged zoom pill");

		// clientX 225 / 900px * 60s = 15s, which sits inside z2 (10..20s).
		fireEvent.contextMenu(zoomPill, { clientX: 225, clientY: 10 });
		expect(tl.selectRegion).toHaveBeenCalledWith("zoom", "z2", { additive: false });
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.jumpToStart" }));
		expect(setCurrentTime).toHaveBeenCalledWith(10);

		fireEvent.contextMenu(zoomPill, { clientX: 225, clientY: 10 });
		const deleteRegionItem = screen.getByRole("menuitem", { name: "contextMenu.delete" });
		expect(deleteRegionItem).toHaveAttribute("aria-keyshortcuts", "Control+D");
		fireEvent.click(deleteRegionItem);
		expect(tl.removeSingleRegion).toHaveBeenCalledWith("zoom", "z2");
		expect(tl.removeRegion).not.toHaveBeenCalled();
	});

	it("opens an audio track menu that jumps, mutes, reveals, omits raw copy, and deletes", () => {
		const revealInFolder = vi.fn().mockResolvedValue({ success: true });
		const saveRawCopy = vi.fn();
		setBridge({ revealInFolder, saveRawCopy, copyToClipboard: vi.fn() });
		const { tl, setCurrentTime } = renderTimeline([ASSET, AUDIO_ASSET], [], [AUDIO_TRACK]);
		const audioPill = document.querySelector<HTMLElement>('[title^="bgm"]');
		if (!audioPill) throw new Error("timeline did not render the audio pill");

		fireEvent.contextMenu(audioPill);
		expect(tl.selectAudioTrack).toHaveBeenCalledWith("aud-1");
		expect(screen.queryByRole("menuitem", { name: "contextMenu.saveRawCopy" })).toBeNull();
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.jumpToStart" }));
		expect(setCurrentTime).toHaveBeenCalledWith(5);

		fireEvent.contextMenu(audioPill);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.mute" }));
		expect(tl.updateAudioTrack).toHaveBeenCalledWith("aud-1", { muted: true });

		fireEvent.contextMenu(audioPill);
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/bgm.mp3");

		fireEvent.contextMenu(audioPill);
		const deleteAudioItem = screen.getByRole("menuitem", { name: "contextMenu.delete" });
		expect(deleteAudioItem).toHaveAttribute("aria-keyshortcuts", "Control+D");
		fireEvent.click(deleteAudioItem);
		expect(tl.removeAudioTrack).toHaveBeenCalledWith("aud-1");
	});

	it("keeps a split audio track menu open and targets its group id when fragment id differs", () => {
		setBridge({ revealInFolder: vi.fn(), copyToClipboard: vi.fn() });
		const { tl } = renderTimeline(
			[ASSET, AUDIO_ASSET],
			[],
			[{ ...AUDIO_TRACK, id: "aud-frag-2", trackId: "aud-group-1" }],
		);
		const audioPill = document.querySelector<HTMLElement>('[title^="bgm"]');
		if (!audioPill) throw new Error("timeline did not render the split audio pill");

		fireEvent.contextMenu(audioPill);
		expect(tl.selectAudioTrack).toHaveBeenCalledWith("aud-group-1");
		const muteItem = screen.getByRole("menuitem", { name: "contextMenu.mute" });
		fireEvent.click(muteItem);
		expect(tl.updateAudioTrack).toHaveBeenCalledWith("aud-group-1", { muted: true });
	});
});
