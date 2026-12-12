// @vitest-environment jsdom
// What one `loadedmetadata` event does once it reaches the front of the queue.
//
// The queue is why this is worth its own test: the shell puts this step on
// `useSequentialTimelineOps` alongside the user's own edits, so a step that never
// finishes holds that queue — and everything behind it. The pure decision
// (`documentAfterProbedDuration`) is covered next door; this covers what surrounds
// it — the guards, the bounded save, and what the auto-zoom pass is handed.
import { renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/contexts/ShortcutsContext", async () => {
	const { DEFAULT_SHORTCUTS } = await import("@/lib/shortcuts");
	return {
		useShortcuts: () => ({
			shortcuts: DEFAULT_SHORTCUTS,
			isMac: false,
			isConfigOpen: false,
			openConfig: vi.fn(),
			closeConfig: vi.fn(),
			setShortcuts: vi.fn(),
			persistShortcuts: () => Promise.resolve(true),
		}),
	};
});

vi.mock("@/contexts/I18nContext", () => ({
	useI18n: () => ({ locale: "en", setLocale: vi.fn() }),
	useScopedT: () => (key: string) => key,
}));

import { type AxcutDocument, createEmptyDocument } from "@/lib/ai-edition/schema";
import {
	DOCUMENT_SAVES_WAIT_TIMEOUT_MS,
	type DocumentWriteOptions,
	useProjectStore,
	waitForDocumentSaves,
} from "@/lib/ai-edition/store/projectStore";
import { useSequentialTimelineOps } from "@/lib/ai-edition/store/useSequentialTimelineOps";
import { nativeBridgeClient } from "@/native/client";
import { queueVoiceTreatmentWrite, runLoadedMetadataWrite } from "./NewEditorShell";

const PROJECT = "proj_a";

/** A fresh import: one video asset on the document, nothing on the timeline yet. */
function freshImport(): AxcutDocument {
	const doc = createEmptyDocument({ projectId: PROJECT, title: "A" });
	return {
		...doc,
		project: { ...doc.project, primaryAssetId: "asset_1" },
		assets: [
			{
				id: "asset_1",
				kind: "video",
				label: "screen.mp4",
				originalPath: "/tmp/screen.mp4",
				cameraTrack: null,
			},
		],
	};
}

/** Stands in for a save that answers, installing its result the way the real one does. */
function settlingSave() {
	return vi.fn(async (document: AxcutDocument, _opts?: DocumentWriteOptions) => {
		useProjectStore.setState({ document });
		return true;
	});
}

const TRIM: AxcutDocument["timeline"]["trimRanges"][number] = {
	id: "trim_1",
	assetId: "asset_1",
	startSec: 1,
	endSec: 5,
	reason: "",
	origin: "user",
};

/** The user's next timeline edit, queued the way the shell queues one. */
function trimEdit(enqueue: ReturnType<typeof useSequentialTimelineOps>["enqueue"]) {
	return enqueue(() => {
		const current = useProjectStore.getState().document!;
		return useProjectStore
			.getState()
			.saveDocument(
				{ ...current, timeline: { ...current.timeline, trimRanges: [TRIM] } },
				{ history: true },
			);
	});
}

describe("queueVoiceTreatmentWrite", () => {
	const treatment = { mode: "fast" as const, path: "/tmp/treated.mp4" };
	let previous: ReturnType<typeof useProjectStore.getState>;

	beforeEach(() => {
		previous = useProjectStore.getState();
		vi.useFakeTimers();
	});

	afterEach(() => {
		vi.useRealTimers();
		vi.restoreAllMocks();
		useProjectStore.setState(previous);
	});

	it("abandons a save that never answers instead of holding the edits behind it", async () => {
		const document = freshImport();
		let answerTreatment!: () => void;
		// The real store write, with only the bridge underneath it held back.
		const bridgeSave = vi
			.spyOn(nativeBridgeClient.aiEdition, "save")
			.mockImplementationOnce(async (next) => {
				await new Promise<void>((resolve) => {
					answerTreatment = resolve;
				});
				return { success: true, document: next };
			})
			.mockImplementation(async (next) => ({ success: true, document: next }));
		const saveDocument = vi.fn(useProjectStore.getState().saveDocument);
		useProjectStore.setState({ document, projectId: PROJECT, dirty: false, saveDocument });
		const { result } = renderHook(() =>
			useSequentialTimelineOps({ fallbackDocument: null, saveDocument }),
		);
		const { enqueue } = result.current;

		const write = queueVoiceTreatmentWrite(enqueue, PROJECT, document.assets[0], treatment);
		await Promise.resolve();
		expect(saveDocument).toHaveBeenCalledWith(
			expect.objectContaining({
				assets: [expect.objectContaining({ voiceTreatment: treatment })],
			}),
			{ history: true, protectLiveEdits: true, signal: expect.any(AbortSignal) },
		);
		const signal = saveDocument.mock.calls[0][1].signal;
		const edit = trimEdit(enqueue);

		await vi.advanceTimersByTimeAsync(DOCUMENT_SAVES_WAIT_TIMEOUT_MS);
		await expect(write).resolves.toBe("uncertain");
		expect(signal?.aborted).toBe(true);
		// The queue moved on: the edit behind the stuck write ran on the document it had.
		await expect(edit).resolves.toBe(true);
		expect(bridgeSave).toHaveBeenCalledTimes(2);
		// Nor does anything else that waits for the store to settle wait on it.
		const settledWait = waitForDocumentSaves(1);
		await vi.advanceTimersByTimeAsync(1);
		await expect(settledWait).resolves.toBe("idle");

		// The late answer puts nothing back over that edit, and leaves it marked unsaved,
		// since disk now holds the treatment.
		answerTreatment();
		await expect(saveDocument.mock.results[0].value).resolves.toBe(false);
		const state = useProjectStore.getState();
		expect(state.document).toMatchObject({ timeline: { trimRanges: [TRIM] } });
		expect(state.document?.assets[0].voiceTreatment).toBeUndefined();
		expect(state.dirty).toBe(true);
	});

	it("answers saved once the store holds the treatment, even past the wait for its turn", async () => {
		const document = freshImport();
		const saveDocument = settlingSave();
		useProjectStore.setState({ document, projectId: PROJECT, saveDocument });
		const { result } = renderHook(() =>
			useSequentialTimelineOps({ fallbackDocument: null, saveDocument }),
		);
		const { enqueue } = result.current;
		let releaseEarlierEdit!: () => void;
		void enqueue(
			() =>
				new Promise<void>((resolve) => {
					releaseEarlierEdit = resolve;
				}),
		);
		let finishSave!: () => void;
		saveDocument.mockImplementationOnce(async (next) => {
			await new Promise<void>((resolve) => {
				finishSave = resolve;
			});
			useProjectStore.setState({ document: next });
			return true;
		});

		const write = queueVoiceTreatmentWrite(enqueue, PROJECT, document.assets[0], treatment);
		let answer: boolean | "uncertain" | undefined;
		void write.then((value) => {
			answer = value;
		});
		await vi.advanceTimersByTimeAsync(DOCUMENT_SAVES_WAIT_TIMEOUT_MS / 2);
		releaseEarlierEdit();
		await vi.advanceTimersByTimeAsync(DOCUMENT_SAVES_WAIT_TIMEOUT_MS / 2 + 1);
		// Started before the wait ran out: the write's own deadline answers, not the wait's.
		expect(answer).toBeUndefined();
		finishSave();
		await expect(write).resolves.toBe(true);
		expect(saveDocument.mock.calls[0][1]?.signal?.aborted).toBe(false);
		expect(useProjectStore.getState().document?.assets[0].voiceTreatment).toEqual(treatment);
	});

	it("drops a write that waited past its deadline before it could start", async () => {
		const document = freshImport();
		const saveDocument = settlingSave();
		useProjectStore.setState({ document, projectId: PROJECT, saveDocument });
		const { result } = renderHook(() =>
			useSequentialTimelineOps({ fallbackDocument: null, saveDocument }),
		);
		const { enqueue } = result.current;
		let releaseEarlierEdit!: () => void;
		void enqueue(
			() =>
				new Promise<void>((resolve) => {
					releaseEarlierEdit = resolve;
				}),
		);

		const write = queueVoiceTreatmentWrite(enqueue, PROJECT, document.assets[0], treatment);
		await vi.advanceTimersByTimeAsync(DOCUMENT_SAVES_WAIT_TIMEOUT_MS);
		await expect(write).resolves.toBe(false);
		releaseEarlierEdit();
		await enqueue(() => undefined);
		// The panel already discarded the derivative, so nothing may point the asset at it.
		expect(saveDocument).not.toHaveBeenCalled();
	});
});

describe("runLoadedMetadataWrite", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		useProjectStore.setState({ document: freshImport() });
	});

	it("folds the probed length in and hands auto-zoom the saved document", async () => {
		const saveDocument = settlingSave();
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		expect(saveDocument).toHaveBeenCalledTimes(1);
		const saved = saveDocument.mock.calls[0][0];
		expect(saved.timeline.clips).toHaveLength(1);
		expect(saved.assets[0].durationSec).toBe(12.5);
		// Not the pre-save snapshot: auto-zoom appends to whatever is on the store now.
		expect(autoZoom).toHaveBeenCalledWith(useProjectStore.getState().document);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(1);
	});

	// THE reason the save is bounded. `saveDocument` awaits the bridge with no
	// deadline of its own and never rejects, so a main process that stops answering
	// leaves this step pending for the life of the renderer — and every edit queued
	// behind it waits with it, this take's auto-zoom included. Without the deadline
	// this test does not fail with a wrong value, it never finishes.
	it("gives up on a save that never answers instead of holding the queue", async () => {
		const saveDocument = vi.fn(() => new Promise<boolean>(() => undefined));
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom, saveTimeoutMs: 20 });

		expect(saveDocument).toHaveBeenCalledTimes(1);
		// The step let go and carried on, with the document the store actually holds
		// — the stuck write never installed one.
		expect(autoZoom).toHaveBeenCalledTimes(1);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(0);
	});

	// The switch that happens DURING the save, which the guard at the top cannot
	// see. Auto-zoom would not write zooms into the new project — the pending-path
	// guard refuses it — but the passes before that check clear the pending flag on
	// whatever document they are handed, so the take that was actually imported
	// would lose its auto-zoom without a trace.
	it("stops when the project changes while the save is in flight", async () => {
		// Carrying assets on purpose: an assetless document is turned away a line
		// later for a different reason, and this test would then pass without the
		// ownership check it exists to cover.
		const other = { ...freshImport(), project: { ...freshImport().project, id: "proj_b" } };
		const saveDocument = vi.fn(async () => {
			useProjectStore.setState({ document: other });
			return true;
		});
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		expect(saveDocument).toHaveBeenCalledTimes(1);
		expect(autoZoom).not.toHaveBeenCalled();
	});

	// Same for the project being closed outright: there is nothing left for this
	// event to belong to, and the pre-switch snapshot is not a stand-in for it.
	it("stops when the project is closed while the save is in flight", async () => {
		const saveDocument = vi.fn(async () => {
			useProjectStore.setState({ document: null });
			return true;
		});
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		expect(autoZoom).not.toHaveBeenCalled();
	});

	// The event is bound to the project that owned the video when it fired, and the
	// queue puts real time between the two.
	it("writes nothing when the project changed before it ran", async () => {
		const saveDocument = settlingSave();
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", "proj_switched_away_from", { autoZoom });

		expect(saveDocument).not.toHaveBeenCalled();
		expect(autoZoom).not.toHaveBeenCalled();
	});

	it("writes nothing without a document, or without assets", async () => {
		const saveDocument = settlingSave();
		const autoZoom = vi.fn(async () => undefined);

		useProjectStore.setState({ document: null, saveDocument });
		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		const empty = createEmptyDocument({ projectId: PROJECT, title: "A" });
		useProjectStore.setState({ document: empty, saveDocument });
		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		expect(saveDocument).not.toHaveBeenCalled();
		expect(autoZoom).not.toHaveBeenCalled();
	});

	// Nothing to fold in is not a reason to skip auto-zoom: a second event for a
	// document that already has its length still has to let the suggestion pass run.
	it("still runs auto-zoom when the document needs no write", async () => {
		const saveDocument = settlingSave();
		useProjectStore.setState({ saveDocument });
		const autoZoom = vi.fn(async () => undefined);

		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });
		saveDocument.mockClear();
		await runLoadedMetadataWrite(12.5, "asset_1", PROJECT, { autoZoom });

		expect(saveDocument).not.toHaveBeenCalled();
		expect(autoZoom).toHaveBeenCalledTimes(2);
	});
});
