// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEmptyDocument, documentSchema } from "../schema";
import { saveWithDeadline, useProjectStore, waitForDocumentSaves } from "./projectStore";
import { redo, undo } from "./undo";
import { clearHistory, past, pushHistory } from "./undoStack";

const bridgeMocks = vi.hoisted(() => ({
	get: vi.fn(),
	create: vi.fn(),
	save: vi.fn(),
	delete: vi.fn(),
	addAsset: vi.fn(),
	removeAsset: vi.fn(),
	listProjects: vi.fn(),
}));

const toastMocks = vi.hoisted(() => ({
	error: vi.fn(),
}));

// Stub only the audio duration probe (issue #350): mounting a real <audio> in
// jsdom never fires loadedmetadata, so an unmocked probe would block on its
// timeout. Everything else in the module (probeVideoDimensions) stays real so
// the video-import tests above are untouched.
const durationMocks = vi.hoisted(() => ({
	probeAudioDuration: vi.fn(),
	probeVideoDuration: vi.fn(),
}));

vi.mock("../timeline/duration", async (importOriginal) => ({
	...(await importOriginal<typeof import("../timeline/duration")>()),
	probeAudioDuration: durationMocks.probeAudioDuration,
	probeVideoDuration: durationMocks.probeVideoDuration,
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: {
			get: bridgeMocks.get,
			create: bridgeMocks.create,
			save: bridgeMocks.save,
			delete: bridgeMocks.delete,
			addAsset: bridgeMocks.addAsset,
			removeAsset: bridgeMocks.removeAsset,
			listProjects: bridgeMocks.listProjects,
		},
	},
}));

vi.mock("sonner", () => ({
	toast: { error: toastMocks.error },
}));

const sampleDoc = {
	// ponytail: the bridge contract after the migration hoist is v6 — every
	// load site (DocumentService, browserShim) runs `migrateRawDocumentToCurrent`
	// before returning, and the renderer's `parseDocument` is a pure v6
	// validator. Test fixtures model the post-hoist contract.
	// `as const` and not a bare 7: the document type pins this field to the
	// LITERAL 7, and an unannotated object literal widens it to `number` — so
	// every `document: sampleDoc` below fails to type-check for a fixture that
	// is, in fact, exactly right.
	schemaVersion: 9 as const,
	project: {
		id: "proj_test",
		title: "Test",
		createdAt: "2026-06-25T10:00:00.000Z",
		updatedAt: "2026-06-25T10:00:00.000Z",
	},
	assets: [],
	transcript: null,
	transcripts: [],
	timeline: {
		clips: [],
		gaps: [],
		trimRanges: [],
		muteRanges: [],
		speedRanges: [],
		captionRanges: [],
	},
	annotations: [],
	zoomRanges: [],
	audioTracks: [],
	legacyEditor: null,
};

function simpleImportSource() {
	const base = createEmptyDocument({ projectId: "proj_source", title: "Source" });
	return documentSchema.parse({
		...base,
		assets: [
			{ id: "asset_source", kind: "video", label: "synthetic", originalPath: "/tmp/synthetic.mp4" },
		],
		timeline: {
			...base.timeline,
			clips: [
				{
					id: "clip_source",
					assetId: "asset_source",
					sourceStartSec: 0,
					sourceEndSec: 2,
					timelineStartSec: 0,
					timelineEndSec: 2,
					origin: "user",
					wordRefs: [],
				},
			],
		},
	});
}

describe("useProjectStore", () => {
	beforeEach(() => {
		useProjectStore.getState().clear();
		for (const mock of Object.values(bridgeMocks)) {
			mock.mockReset();
		}
		toastMocks.error.mockReset();
		durationMocks.probeAudioDuration.mockReset();
		durationMocks.probeVideoDuration.mockReset();
		durationMocks.probeVideoDuration.mockResolvedValue(null);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI = { findRecordingCamera: vi.fn() };
	});

	afterEach(() => {
		vi.clearAllMocks();
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		delete (window as any).electronAPI;
	});

	it("createProject stores the returned document and bumps revision", async () => {
		bridgeMocks.create.mockResolvedValue({ success: true, document: sampleDoc });

		const doc = await useProjectStore.getState().createProject("Test");

		expect(doc.project.id).toBe("proj_test");
		const state = useProjectStore.getState();
		expect(state.projectId).toBe("proj_test");
		expect(state.document?.project.title).toBe("Test");
		expect(state.revision).toBe(1);
		expect(state.status).toBe("ready");
	});

	it("imports into a new project, preserves both originals, and undoes in one step", async () => {
		const destination = documentSchema.parse(sampleDoc);
		const sourceBase = createEmptyDocument({ projectId: "proj_source", title: "Source" });
		const source = documentSchema.parse({
			...sourceBase,
			assets: [
				{
					id: "asset_source",
					kind: "video",
					label: "synthetic",
					originalPath: "/tmp/synthetic.mp4",
				},
			],
			timeline: {
				...sourceBase.timeline,
				clips: [
					{
						id: "clip_source",
						assetId: "asset_source",
						sourceStartSec: 0,
						sourceEndSec: 2,
						timelineStartSec: 0,
						timelineEndSec: 2,
						origin: "user",
						wordRefs: [],
					},
				],
			},
		});
		const destinationBefore = structuredClone(destination);
		const sourceBefore = structuredClone(source);
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		bridgeMocks.save.mockImplementation(async (document: unknown) => ({ success: true, document }));
		bridgeMocks.delete.mockResolvedValue({ success: true });

		const merged = await useProjectStore.getState().importProject(source);

		expect(merged.project.id).not.toBe(destination.project.id);
		expect(merged.project.title).toBe("Test + Source");
		expect(merged.timeline.clips).toHaveLength(1);
		expect(bridgeMocks.save).toHaveBeenCalledOnce();
		expect(bridgeMocks.save.mock.calls[0][0].project.id).toBe(merged.project.id);
		expect(destination).toEqual(destinationBefore);
		expect(source).toEqual(sourceBefore);
		expect(past).toHaveLength(1);
		expect(undo()).toBe(true);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(0);
		expect(useProjectStore.getState().projectId).toBe(merged.project.id);
		expect(redo()).toBe(true);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(1);
	});

	it("removes a failed new project without switching or adding history", async () => {
		const destination = documentSchema.parse(sampleDoc);
		const sourceBase = createEmptyDocument({ projectId: "proj_source", title: "Source" });
		const source = documentSchema.parse({
			...sourceBase,
			assets: [
				{
					id: "asset_source",
					kind: "video",
					label: "synthetic",
					originalPath: "/tmp/synthetic.mp4",
				},
			],
			timeline: {
				...sourceBase.timeline,
				clips: [
					{
						id: "clip_source",
						assetId: "asset_source",
						sourceStartSec: 0,
						sourceEndSec: 2,
						timelineStartSec: 0,
						timelineEndSec: 2,
						origin: "user",
						wordRefs: [],
					},
				],
			},
		});
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		bridgeMocks.save.mockResolvedValue({ success: false, error: "disk full" });
		bridgeMocks.delete.mockResolvedValue({ success: true });

		await expect(useProjectStore.getState().importProject(source)).rejects.toThrow("disk full");
		expect(bridgeMocks.delete).toHaveBeenCalledWith(expect.stringMatching(/^proj_/), "keep");
		expect(useProjectStore.getState().projectId).toBe(destination.project.id);
		expect(useProjectStore.getState().document).toBe(destination);
		expect(past).toHaveLength(0);
	});

	it("keeps the merged primary asset when the destination has no media", async () => {
		const destination = documentSchema.parse(sampleDoc);
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		bridgeMocks.save.mockImplementation(async (document: unknown) => ({ success: true, document }));
		const merged = await useProjectStore.getState().importProject(simpleImportSource());
		expect(merged.project.primaryAssetId).toBe(merged.assets[0].id);
		expect(merged.project.primaryAssetId).not.toBeUndefined();
	});

	it("imports the destination after an in-flight save finishes", async () => {
		const destination = documentSchema.parse(sampleDoc);
		const renamed = documentSchema.parse({
			...destination,
			project: { ...destination.project, title: "Saved before import" },
		});
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		let finishSave: (result: unknown) => void = () => undefined;
		bridgeMocks.save
			.mockImplementationOnce(
				() =>
					new Promise((resolve) => {
						finishSave = resolve;
					}),
			)
			.mockImplementation(async (document: unknown) => ({ success: true, document }));

		const savePending = useProjectStore.getState().saveDocument(renamed, { history: true });
		const importPending = useProjectStore.getState().importProject(simpleImportSource());
		expect(bridgeMocks.save).toHaveBeenCalledOnce();
		finishSave({ success: true, document: renamed });
		expect(await savePending).toBe(true);

		const merged = await importPending;
		expect(merged.project.title).toBe("Saved before import + Source");
		expect(merged.timeline.clips).toHaveLength(1);
		expect(bridgeMocks.save).toHaveBeenCalledTimes(2);
		expect(undo()).toBe(true);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(0);
	});

	it("lets a later project load win over a pending import", async () => {
		const destination = documentSchema.parse(sampleDoc);
		const selected = documentSchema.parse({
			...destination,
			project: { ...destination.project, id: "proj_selected", title: "Selected" },
		});
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		let finishSave: (result: unknown) => void = () => undefined;
		let finishLoad: (result: unknown) => void = () => undefined;
		bridgeMocks.save.mockReturnValue(
			new Promise((resolve) => {
				finishSave = resolve;
			}),
		);
		bridgeMocks.get.mockReturnValue(
			new Promise((resolve) => {
				finishLoad = resolve;
			}),
		);
		bridgeMocks.delete.mockResolvedValue({ success: true });

		const importPending = useProjectStore.getState().importProject(simpleImportSource());
		await vi.waitFor(() => expect(bridgeMocks.save).toHaveBeenCalledOnce());
		const loadPending = useProjectStore.getState().loadProject("proj_selected");
		finishSave({ success: true, document: bridgeMocks.save.mock.calls[0][0] });
		await expect(importPending).rejects.toThrow("changed during import");
		expect(bridgeMocks.delete).toHaveBeenCalledWith(expect.stringMatching(/^proj_/), "keep");
		finishLoad({ success: true, document: selected });
		await loadPending;
		expect(useProjectStore.getState().projectId).toBe("proj_selected");
		expect(useProjectStore.getState().document?.project.title).toBe("Selected");
		expect(past).toHaveLength(0);
	});

	it("keeps an edit started while the merged project is saving", async () => {
		const destination = documentSchema.parse(sampleDoc);
		useProjectStore.setState({
			projectId: destination.project.id,
			document: destination,
			status: "ready",
		});
		const renamed = documentSchema.parse({
			...destination,
			project: { ...destination.project, title: "Renamed while importing" },
		});
		const finish: Array<(result: unknown) => void> = [];
		bridgeMocks.save.mockImplementation(() => new Promise((resolve) => finish.push(resolve)));
		bridgeMocks.delete.mockResolvedValue({ success: true });

		const importPending = useProjectStore.getState().importProject(simpleImportSource());
		await vi.waitFor(() => expect(finish).toHaveLength(1));
		const editPending = useProjectStore.getState().saveDocument(renamed, { history: true });
		expect(finish).toHaveLength(2);
		finish[0]({ success: true, document: bridgeMocks.save.mock.calls[0][0] });
		await expect(importPending).rejects.toThrow("changed during import");
		expect(bridgeMocks.delete).toHaveBeenCalledWith(expect.stringMatching(/^proj_/), "keep");
		finish[1]({ success: true, document: renamed });
		expect(await editPending).toBe(true);
		expect(useProjectStore.getState().document?.project.title).toBe("Renamed while importing");
		expect(past).toHaveLength(1);
	});

	it("loadProject handles a failed bridge response by setting error status", async () => {
		bridgeMocks.get.mockResolvedValue({ success: false, error: "not found" });

		await useProjectStore.getState().loadProject("proj_x");

		const state = useProjectStore.getState();
		expect(state.status).toBe("error");
		expect(state.error).toBe("not found");
	});

	it("addAsset replaces the document and bumps revision", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		const updatedDoc = {
			...sampleDoc,
			assets: [
				{
					id: "asset_1",
					kind: "video",
					label: "screen.webm",
					originalPath: "/tmp/screen.webm",
				},
			],
			project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "asset_1", document: updatedDoc });

		const asset = await useProjectStore.getState().addAsset("/tmp/screen.webm");

		expect(asset?.id).toBe("asset_1");
		expect(useProjectStore.getState().revision).toBe(2);
		expect(useProjectStore.getState().document?.assets).toHaveLength(1);
	});

	it("addAsset stamps the probed duration at import, without a history entry (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		durationMocks.probeVideoDuration.mockResolvedValue(15);
		const videoDoc = {
			...sampleDoc,
			assets: [{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" }],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "clip_b", document: videoDoc });
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });
		clearHistory();

		const asset = await useProjectStore.getState().addAsset("/tmp/clipB.mp4");

		expect(asset?.durationSec).toBe(15);
		expect(useProjectStore.getState().document?.assets[0]?.durationSec).toBe(15);
		expect(bridgeMocks.save).toHaveBeenCalledTimes(1);
		expect(past).toHaveLength(0);
	});

	it("addAsset keeps an edit saved while the import duration probe runs (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		let resolveProbe: (v: number) => void = () => {};
		durationMocks.probeVideoDuration.mockReturnValue(
			new Promise<number>((r) => {
				resolveProbe = r;
			}),
		);
		const videoDoc = {
			...sampleDoc,
			assets: [{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" }],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "clip_b", document: videoDoc });
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });

		const pending = useProjectStore.getState().addAsset("/tmp/clipB.mp4");
		await vi.waitFor(() => expect(durationMocks.probeVideoDuration).toHaveBeenCalled());
		// Built from the store, as the editor does: the asset is already there.
		const before = useProjectStore.getState().document as typeof sampleDoc;
		expect(before.assets).toMatchObject([{ id: "clip_b" }]);
		await useProjectStore
			.getState()
			.saveDocument(
				{ ...before, project: { ...before.project, title: "Renamed" } },
				{ history: true },
			);
		resolveProbe(15);
		await pending;

		const doc = useProjectStore.getState().document;
		expect(doc?.project.title).toBe("Renamed");
		expect(doc?.assets[0]?.durationSec).toBe(15);
		expect(bridgeMocks.save.mock.lastCall?.[0]).toMatchObject({
			project: { title: "Renamed" },
			assets: [{ id: "clip_b", durationSec: 15 }],
		});
	});

	it("addAsset keeps the store's dirty flag when the probe adopts an unsaved document (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
			dirty: true,
		});
		durationMocks.probeVideoDuration.mockResolvedValue(null);
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "clip_b",
			document: {
				...sampleDoc,
				assets: [
					{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" },
				],
			},
		});
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });

		await useProjectStore.getState().addAsset("/tmp/clipB.mp4");

		expect(bridgeMocks.save).not.toHaveBeenCalled();
		expect(useProjectStore.getState().dirty).toBe(true);
	});

	it("addAsset keeps a live edit made while the duration save is pending (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		durationMocks.probeVideoDuration.mockResolvedValue(15);
		const videoDoc = {
			...sampleDoc,
			assets: [{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" }],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "clip_b", document: videoDoc });
		let resolveSave: () => void = () => {};
		bridgeMocks.save.mockImplementation(
			(document: unknown) =>
				new Promise((r) => {
					resolveSave = () => r({ success: true, document });
				}),
		);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });

		const pending = useProjectStore.getState().addAsset("/tmp/clipB.mp4");
		await vi.waitFor(() => expect(bridgeMocks.save).toHaveBeenCalled());
		const live = useProjectStore.getState().document as typeof sampleDoc;
		const edited = { ...live, project: { ...live.project, title: "Live edit" } };
		useProjectStore.getState().setDocument(edited, { history: false });
		resolveSave();
		await pending;

		// The exact live object: a live gesture's commit checks it by identity to record its
		// undo step, so a stamped copy would lose that step.
		const state = useProjectStore.getState();
		expect(state.document).toBe(edited);
		expect(state.dirty).toBe(true);
	});

	it("addAsset keeps the asset and an ordinary save made while the duration save is pending (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		durationMocks.probeVideoDuration.mockResolvedValue(15);
		const videoDoc = {
			...sampleDoc,
			assets: [{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" }],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "clip_b", document: videoDoc });
		// Saves resolve in the order they were issued, like the one IPC channel.
		const queue: Array<() => void> = [];
		bridgeMocks.save.mockImplementation(
			(document: unknown) =>
				new Promise((r) => {
					queue.push(() => r({ success: true, document }));
				}),
		);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });

		const pending = useProjectStore.getState().addAsset("/tmp/clipB.mp4");
		await vi.waitFor(() => expect(queue).toHaveLength(1));
		const before = useProjectStore.getState().document as typeof sampleDoc;
		const rename = useProjectStore
			.getState()
			.saveDocument(
				{ ...before, project: { ...before.project, title: "Renamed" } },
				{ history: true },
			);
		for (const resolve of queue.splice(0)) resolve();
		await pending;
		for (const resolve of queue.splice(0)) resolve();
		await rename;

		const doc = useProjectStore.getState().document;
		expect(doc?.project.title).toBe("Renamed");
		expect(doc?.assets).toMatchObject([{ id: "clip_b" }]);
		expect(bridgeMocks.save.mock.lastCall?.[0]).toMatchObject({
			project: { title: "Renamed" },
			assets: [{ id: "clip_b" }],
		});
	});

	it("addAsset does not write back an asset whose removal is in flight (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		let resolveProbe: (v: number) => void = () => {};
		durationMocks.probeVideoDuration.mockReturnValue(
			new Promise<number>((r) => {
				resolveProbe = r;
			}),
		);
		const videoDoc = {
			...sampleDoc,
			assets: [{ id: "clip_b", kind: "video", label: "clipB.mp4", originalPath: "/tmp/clipB.mp4" }],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "clip_b", document: videoDoc });
		let resolveRemoval: () => void = () => {};
		bridgeMocks.removeAsset.mockReturnValue(
			new Promise((r) => {
				resolveRemoval = () => r({ document: sampleDoc });
			}),
		);
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({ success: false });

		const pending = useProjectStore.getState().addAsset("/tmp/clipB.mp4");
		await vi.waitFor(() => expect(durationMocks.probeVideoDuration).toHaveBeenCalled());
		const removal = useProjectStore.getState().removeAsset("clip_b");
		resolveProbe(15);
		await pending;
		resolveRemoval();
		await removal;

		expect(bridgeMocks.save).not.toHaveBeenCalled();
		expect(useProjectStore.getState().document?.assets).toHaveLength(0);
	});

	it("addAsset does not bring back a camera-linked asset deleted during the probe (#1663)", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		let resolveProbe: (v: number) => void = () => {};
		durationMocks.probeVideoDuration.mockReturnValue(
			new Promise<number>((r) => {
				resolveProbe = r;
			}),
		);
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "asset_1",
			document: {
				...sampleDoc,
				assets: [
					{ id: "asset_1", kind: "video", label: "screen.mp4", originalPath: "/tmp/screen.mp4" },
				],
			},
		});
		bridgeMocks.save.mockImplementation(async (document) => ({ success: true, document }));
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({
			success: true,
			webcamVideoPath: "/tmp/screen-webcam.webm",
			offsetMs: 0,
		});

		const pending = useProjectStore.getState().addAsset("/tmp/screen.mp4");
		// The real camera dimension probe runs first and times out in jsdom (5 s).
		await vi.waitFor(() => expect(durationMocks.probeVideoDuration).toHaveBeenCalled(), {
			timeout: 8000,
		});
		expect(useProjectStore.getState().document?.assets).toHaveLength(1);
		await useProjectStore.getState().saveDocument(sampleDoc, { history: true });
		resolveProbe(15);
		const asset = await pending;

		expect(asset?.id).toBe("asset_1");
		expect(useProjectStore.getState().document?.assets).toHaveLength(0);
		expect(bridgeMocks.save.mock.lastCall?.[0]).toMatchObject({ assets: [] });
	}, 15000);

	it("addAsset resolves an independent camera for every asset added, not just the first", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		bridgeMocks.save.mockImplementation(async (document) => ({ success: true, document }));
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockImplementation(async (path: string) => {
			if (path === "/tmp/screen1.webm") {
				return { success: true, webcamVideoPath: "/tmp/screen1-webcam.webm", offsetMs: 0 };
			}
			if (path === "/tmp/screen2.webm") {
				return { success: true, webcamVideoPath: "/tmp/screen2-webcam.webm", offsetMs: 0 };
			}
			return { success: false, error: "No camera attached to this recording" };
		});

		bridgeMocks.addAsset.mockResolvedValueOnce({
			assetId: "asset_1",
			document: {
				...sampleDoc,
				assets: [
					{
						id: "asset_1",
						kind: "video",
						label: "screen1.webm",
						originalPath: "/tmp/screen1.webm",
					},
				],
				project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
			},
		});
		await useProjectStore.getState().addAsset("/tmp/screen1.webm");

		bridgeMocks.addAsset.mockResolvedValueOnce({
			assetId: "asset_2",
			document: {
				...useProjectStore.getState().document,
				assets: [
					...useProjectStore.getState().document!.assets,
					{
						id: "asset_2",
						kind: "video",
						label: "screen2.webm",
						originalPath: "/tmp/screen2.webm",
					},
				],
			},
		});
		await useProjectStore.getState().addAsset("/tmp/screen2.webm");

		const assets = useProjectStore.getState().document?.assets ?? [];
		expect(assets).toHaveLength(2);
		expect(assets.find((a) => a.id === "asset_1")?.cameraTrack?.sourcePath).toBe(
			"/tmp/screen1-webcam.webm",
		);
		expect(assets.find((a) => a.id === "asset_2")?.cameraTrack?.sourcePath).toBe(
			"/tmp/screen2-webcam.webm",
		);
	});

	it("addAsset links the camera when the recorder measured a sub-millisecond offset", async () => {
		// The native capture paths derive this from `performance.now()` (100 µs
		// resolution), so the offset is almost never a whole number — while
		// `cameraTrackSchema.offsetMs` is an int. Unrounded, the document failed
		// validation, the catch below treated it as a lookup failure, and a
		// recording that HAD a camera silently lost it.
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		bridgeMocks.save.mockImplementation(async (document) => ({ success: true, document }));
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({
			success: true,
			webcamVideoPath: "/tmp/screen-webcam.webm",
			offsetMs: -192.80000000447035,
		});
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "asset_1",
			document: {
				...sampleDoc,
				assets: [
					{ id: "asset_1", kind: "video", label: "screen.mp4", originalPath: "/tmp/screen.mp4" },
				],
				project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
			},
		});

		await useProjectStore.getState().addAsset("/tmp/screen.mp4");
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(toastMocks.error).not.toHaveBeenCalled();
		const camera = useProjectStore.getState().document?.assets[0]?.cameraTrack;
		expect(camera?.sourcePath).toBe("/tmp/screen-webcam.webm");
		expect(camera?.offsetMs).toBe(-193);
	});

	it("addAsset stays silent (no toast) when a plain imported video has no camera", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockResolvedValue({
			success: false,
			error: "No camera attached to this recording",
		});
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "asset_1",
			document: {
				...sampleDoc,
				assets: [
					{ id: "asset_1", kind: "video", label: "video.mp4", originalPath: "/tmp/video.mp4" },
				],
				project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
			},
		});

		await useProjectStore.getState().addAsset("/tmp/video.mp4");
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(toastMocks.error).not.toHaveBeenCalled();
		expect(bridgeMocks.save).not.toHaveBeenCalled();
		expect(useProjectStore.getState().document?.assets[0]?.cameraTrack).toBeNull();
	});

	it("addAsset toasts when the camera lookup itself throws", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
		(window as any).electronAPI.findRecordingCamera.mockRejectedValue(new Error("bridge exploded"));
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "asset_1",
			document: {
				...sampleDoc,
				assets: [
					{ id: "asset_1", kind: "video", label: "video.mp4", originalPath: "/tmp/video.mp4" },
				],
				project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
			},
		});

		await useProjectStore.getState().addAsset("/tmp/video.mp4");
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(toastMocks.error).toHaveBeenCalledTimes(1);
		expect(toastMocks.error.mock.calls[0][0]).toContain("video.mp4");
	});

	// Issue #350 — external audio import.
	it("addAudioAsset passes kind 'audio', skips the camera lookup, and returns the asset", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		durationMocks.probeAudioDuration.mockResolvedValue(null);
		const audioDoc = {
			...sampleDoc,
			assets: [
				{ id: "audio_asset", kind: "audio", label: "voiceover.mp3", originalPath: "/tmp/vo.mp3" },
			],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "audio_asset", document: audioDoc });

		const asset = await useProjectStore.getState().addAudioAsset("/tmp/vo.mp3");

		expect(asset?.id).toBe("audio_asset");
		expect(asset?.kind).toBe("audio");
		// The bridge must be told this is an audio import (4th arg).
		expect(bridgeMocks.addAsset).toHaveBeenCalledWith(
			"proj_test",
			"/tmp/vo.mp3",
			undefined,
			"audio",
		);
		// Audio has no camera sidecar — the lookup that addAsset does must not run.
		expect(vi.mocked(window.electronAPI.findRecordingCamera)).not.toHaveBeenCalled();
		// Probe returned null, so nothing to stamp: no extra save.
		expect(bridgeMocks.save).not.toHaveBeenCalled();
	});

	it("addAudioAsset stamps the probed duration onto the asset", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
		});
		durationMocks.probeAudioDuration.mockResolvedValue(8.25);
		const audioDoc = {
			...sampleDoc,
			assets: [
				{ id: "audio_asset", kind: "audio", label: "bgm.wav", originalPath: "/tmp/bgm.wav" },
			],
		};
		bridgeMocks.addAsset.mockResolvedValue({ assetId: "audio_asset", document: audioDoc });
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);

		const asset = await useProjectStore.getState().addAudioAsset("/tmp/bgm.wav");

		expect(asset?.durationSec).toBe(8.25);
		expect(bridgeMocks.save).toHaveBeenCalledTimes(1);
		expect(useProjectStore.getState().document?.assets[0]?.durationSec).toBe(8.25);
	});

	// Placement + selection for imported audio tracks (issue #350).
	const audioAsset = {
		id: "audio_1",
		kind: "audio" as const,
		label: "voiceover.mp3",
		originalPath: "/tmp/vo.mp3",
		durationSec: 12,
		cameraTrack: null,
	};

	it("addAudioTrack places a track at the playhead for an audio asset and selects it", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: { ...sampleDoc, assets: [audioAsset] },
			revision: 1,
			status: "ready",
			error: null,
			currentTimeSec: 5,
		});
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);

		const id = await useProjectStore.getState().addAudioTrack("audio_1");

		const tracks = useProjectStore.getState().document?.audioTracks ?? [];
		expect(tracks).toHaveLength(1);
		// Head at the playhead (5s), in raw ruler ms.
		expect(tracks[0]).toMatchObject({ assetId: "audio_1", startMs: 5000, durationSec: 12 });
		expect(id).toBe(tracks[0]?.id);
		// Placing a track selects it so the inspector opens on its controls.
		expect(useProjectStore.getState().selectedAudioTrackId).toBe(id);
	});

	it("addAudioTrack refuses a non-audio (or unknown) asset and selects nothing", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc, // its only asset, if any, is not audio
			revision: 1,
			status: "ready",
			error: null,
		});
		expect(await useProjectStore.getState().addAudioTrack("nope")).toBeNull();
		expect(useProjectStore.getState().selectedAudioTrackId).toBeNull();
	});

	it("importAudioAsset adds the asset then places and selects a track in one action", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 1,
			status: "ready",
			error: null,
			currentTimeSec: 0,
		});
		durationMocks.probeAudioDuration.mockResolvedValue(12);
		bridgeMocks.addAsset.mockResolvedValue({
			assetId: "audio_1",
			document: { ...sampleDoc, assets: [audioAsset] },
		});
		bridgeMocks.save.mockImplementation((document: unknown) =>
			Promise.resolve({ success: true, document }),
		);

		const asset = await useProjectStore.getState().importAudioAsset("/tmp/vo.mp3");

		expect(asset?.id).toBe("audio_1");
		const tracks = useProjectStore.getState().document?.audioTracks ?? [];
		expect(tracks).toHaveLength(1);
		expect(tracks[0]?.assetId).toBe("audio_1");
		expect(useProjectStore.getState().selectedAudioTrackId).toBe(tracks[0]?.id);
	});

	it("clear() resets the audio-track selection", () => {
		useProjectStore.setState({ selectedAudioTrackId: "audio_x" });
		useProjectStore.getState().clear();
		expect(useProjectStore.getState().selectedAudioTrackId).toBeNull();
	});

	// The save boundary. Every write in the app funnels through `saveDocument`, and
	// almost every caller `void`s it from a click handler, so what this function does
	// with a failure IS what the user sees.
	describe("saveDocument reports a failed write instead of rejecting", () => {
		it("resolves false, tells the user, and leaves the document alone", async () => {
			useProjectStore.setState({
				projectId: "proj_test",
				document: sampleDoc,
				revision: 3,
				status: "ready",
				dirty: true,
			});
			bridgeMocks.save.mockResolvedValue({ success: false, error: "EACCES" });

			const edited = { ...sampleDoc, project: { ...sampleDoc.project, title: "Edited" } };
			await expect(
				useProjectStore.getState().saveDocument(edited, { history: true }),
			).resolves.toBe(false);

			expect(toastMocks.error).toHaveBeenCalledWith("Failed to save project", {
				description: "EACCES",
			});
			const state = useProjectStore.getState();
			expect(state.document?.project.title).toBe("Test");
			expect(state.revision).toBe(3);
			// Still dirty: `dirty` is the only input to the beforeunload guard and to
			// `setHasUnsavedChanges`, so a failed write is the last moment to claim clean.
			expect(state.dirty).toBe(true);
		});

		it("never rejects, so a detached caller cannot leak an unhandled rejection", async () => {
			useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
			bridgeMocks.save.mockRejectedValue(new Error("bridge is gone"));

			await expect(
				useProjectStore.getState().saveDocument(sampleDoc, { history: true }),
			).resolves.toBe(false);
			expect(toastMocks.error).toHaveBeenCalledWith("Failed to save project", {
				description: "bridge is gone",
			});
		});

		it("resolves true and commits on success", async () => {
			const saved = { ...sampleDoc, project: { ...sampleDoc.project, title: "Saved" } };
			useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
			bridgeMocks.save.mockResolvedValue({ success: true, document: saved });

			await expect(useProjectStore.getState().saveDocument(saved, { history: true })).resolves.toBe(
				true,
			);

			expect(toastMocks.error).not.toHaveBeenCalled();
			const state = useProjectStore.getState();
			expect(state.document?.project.title).toBe("Saved");
			expect(state.dirty).toBe(false);
		});
	});

	it("removeAsset requires a loaded project", async () => {
		await expect(useProjectStore.getState().removeAsset("asset_x")).rejects.toThrow(
			"No project loaded",
		);
	});

	it("clear resets the store", async () => {
		useProjectStore.setState({
			projectId: "proj_test",
			document: sampleDoc,
			revision: 5,
			status: "ready",
			error: null,
		});
		useProjectStore.getState().clear();
		expect(useProjectStore.getState()).toMatchObject({
			projectId: null,
			document: null,
			revision: 0,
			status: "idle",
			error: null,
		});
	});

	it("clear drops the undo history with the project", () => {
		// Explicit rather than leaning on the `beforeEach`, which reaches this same code.
		clearHistory();
		useProjectStore.setState({ projectId: "proj_test", document: sampleDoc });
		pushHistory({ projectId: "proj_test", doc: sampleDoc });
		expect(past).toHaveLength(1);

		useProjectStore.getState().clear();

		// Hygiene rather than a restore hazard -- `undo` refuses a snapshot whose
		// projectId does not match, and there is no projectId left to match. What the
		// stack was actually holding is up to fifty cloned documents, kept alive until
		// the next project load.
		expect(past).toHaveLength(0);
	});

	it("keeps a newer live edit dirty when a protected save succeeds", async () => {
		const older = { ...sampleDoc, project: { ...sampleDoc.project, title: "Older" } };
		const live = { ...sampleDoc, project: { ...sampleDoc.project, title: "New live edit" } };
		useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
		let release: (() => void) | undefined;
		bridgeMocks.save.mockReturnValue(
			new Promise((resolve) => {
				release = () => resolve({ success: true, document: older });
			}),
		);
		const pending = useProjectStore
			.getState()
			.saveDocument(older, { history: true, protectLiveEdits: true });
		useProjectStore.getState().setDocument(live, { history: false });
		release?.();
		await expect(pending).resolves.toBe(false);
		expect(useProjectStore.getState().document).toBe(live);
		expect(useProjectStore.getState().dirty).toBe(true);
	});

	it("accepts ordered overlapping saves when no newer live edit supersedes them", async () => {
		const first = { ...sampleDoc, project: { ...sampleDoc.project, title: "First" } };
		const second = { ...sampleDoc, project: { ...sampleDoc.project, title: "Second" } };
		useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
		let releaseFirst: (() => void) | undefined;
		let releaseSecond: (() => void) | undefined;
		bridgeMocks.save
			.mockReturnValueOnce(
				new Promise((resolve) => {
					releaseFirst = () => resolve({ success: true, document: first });
				}),
			)
			.mockReturnValueOnce(
				new Promise((resolve) => {
					releaseSecond = () => resolve({ success: true, document: second });
				}),
			);
		const firstSave = useProjectStore.getState().saveDocument(first, { history: false });
		const secondSave = useProjectStore.getState().saveDocument(second, { history: false });
		releaseFirst?.();
		await expect(firstSave).resolves.toBe(true);
		releaseSecond?.();
		await expect(secondSave).resolves.toBe(true);
		expect(useProjectStore.getState().document?.project.title).toBe("Second");
		expect(useProjectStore.getState().dirty).toBe(false);
	});

	it("clear supersedes a save that was already in flight", async () => {
		// `clear()`'s one production caller deletes the open project. A background save
		// issued a moment earlier -- a transcript, a duration probe -- used to resolve
		// after it and reinstall the deleted project's document over the empty state,
		// with `dirty: false` and a fresh `lastSavedAt` claiming it was on disk.
		const renamed = { ...sampleDoc, project: { ...sampleDoc.project, title: "Renamed" } };
		clearHistory();
		useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
		let release: (() => void) | undefined;
		bridgeMocks.save.mockReturnValue(
			new Promise((resolve) => {
				release = () => resolve({ success: true, document: renamed });
			}),
		);

		const inFlight = useProjectStore.getState().saveDocument(renamed, { history: true });
		useProjectStore.getState().clear();
		release?.();

		await expect(inFlight).resolves.toBe(false);
		expect(useProjectStore.getState().document).toBeNull();
		expect(useProjectStore.getState().dirty).toBe(false);
		// And nothing recorded either: the write that would have pushed the pre-rename
		// document is the one being dropped.
		expect(past).toHaveLength(0);
	});
	describe("addAsset drops work the user has already moved on from", () => {
		// `addAsset` awaits the native add, a camera lookup, a dimension probe and a save,
		// and then writes the store unconditionally. Anything the user does in those gaps
		// -- deleting the open project, switching to another one -- used to lose to the
		// write that landed last.
		function pendingAdd() {
			let release!: (value: { document: typeof sampleDoc }) => void;
			bridgeMocks.addAsset.mockReturnValue(
				new Promise((resolve) => {
					release = resolve;
				}),
			);
			return { release };
		}

		beforeEach(() => {
			// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the legacy contextBridge surface
			(window as any).electronAPI = {
				findRecordingCamera: vi.fn().mockResolvedValue({ success: false }),
			};
		});

		it("does not reinstall a deleted project's document", async () => {
			bridgeMocks.create.mockResolvedValue({ success: true, document: sampleDoc });
			await useProjectStore.getState().createProject("Test");

			const { release } = pendingAdd();
			const pending = useProjectStore.getState().addAsset("C:/clip.mp4");

			// The user deletes the project while the add is still in flight.
			useProjectStore.getState().clear();
			release({ document: sampleDoc });

			await expect(pending).resolves.toBeNull();
			expect(useProjectStore.getState().document).toBeNull();
			expect(useProjectStore.getState().projectId).toBeNull();
		});

		it("does not drop one project's asset into the project the user switched to", async () => {
			bridgeMocks.create.mockResolvedValue({ success: true, document: sampleDoc });
			await useProjectStore.getState().createProject("Test");

			const { release } = pendingAdd();
			const pending = useProjectStore.getState().addAsset("C:/clip.mp4");

			const other = {
				...sampleDoc,
				project: { ...sampleDoc.project, id: "proj_other", title: "Other" },
			};
			bridgeMocks.get.mockResolvedValue({ success: true, document: other });
			await useProjectStore.getState().loadProject("proj_other");

			release({ document: sampleDoc });

			await expect(pending).resolves.toBeNull();
			// Still the project the user chose, not the one the add was building on.
			expect(useProjectStore.getState().projectId).toBe("proj_other");
			expect(useProjectStore.getState().document?.project.id).toBe("proj_other");
		});
	});

	// The other half of the deadline. `waitForDocumentSaves` is for a caller queued
	// BEHIND a save; this is for the one that started it, whose own `await` is what
	// a chain or a queue gets sequenced on. Plain promises rather than the store, so
	// nothing here leaves the in-flight counter raised.
	describe("saveWithDeadline", () => {
		it("passes the save's own answer through", async () => {
			await expect(saveWithDeadline(Promise.resolve(true), 5_000)).resolves.toBe(true);
			await expect(saveWithDeadline(Promise.resolve(false), 5_000)).resolves.toBe(false);
		});

		it("gives up on a save that never settles", async () => {
			await expect(saveWithDeadline(new Promise(() => undefined), 10)).resolves.toBe("timeout");
		});

		it("clears the deadline once the save answers", async () => {
			vi.useFakeTimers();
			try {
				await expect(saveWithDeadline(Promise.resolve(true), 10_000)).resolves.toBe(true);
				expect(vi.getTimerCount()).toBe(0);
			} finally {
				vi.useRealTimers();
			}
		});
	});

	// `saveDocument` releases waiters from a `finally`, so a save that REJECTS is
	// already covered. A bridge call that never settles at all runs no `finally`:
	// without a deadline the in-flight counter stays above zero and every waiter
	// parks for the life of the renderer, wedging the fresh-recording auto-zoom
	// chain behind it. The stuck case is deliberately last in this file — its save
	// never resolves, so it leaves the counter raised for anything after it.
	describe("waitForDocumentSaves", () => {
		it("resolves idle immediately when nothing is in flight", async () => {
			await expect(waitForDocumentSaves(5_000)).resolves.toBe("idle");
		});

		it("resolves idle once an in-flight save settles", async () => {
			useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
			let release!: () => void;
			bridgeMocks.save.mockReturnValue(
				new Promise((resolve) => {
					release = () => resolve({ success: true, document: sampleDoc });
				}),
			);
			const inFlight = useProjectStore.getState().saveDocument(sampleDoc, { history: false });
			const wait = waitForDocumentSaves(5_000);
			release();
			await inFlight;
			await expect(wait).resolves.toBe("idle");
		});

		it("gives up with a timeout when a save never settles", async () => {
			useProjectStore.setState({ projectId: "proj_test", document: sampleDoc, dirty: true });
			bridgeMocks.save.mockReturnValue(new Promise(() => undefined));
			void useProjectStore.getState().saveDocument(sampleDoc, { history: false });

			await expect(waitForDocumentSaves(10)).resolves.toBe("timeout");
			// A timed-out waiter takes itself out of the queue, so the next caller gets
			// its own deadline rather than inheriting a stale resolver.
			await expect(waitForDocumentSaves(10)).resolves.toBe("timeout");
		});
	});
});
