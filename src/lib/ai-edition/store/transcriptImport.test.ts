import { beforeEach, expect, it, vi } from "vitest";
import type { AxcutDocument } from "../schema";
import { useProjectStore } from "./projectStore";
import {
	runTranscriptImport,
	transcriptImportPending,
	waitForProjectTranscriptImports,
	waitForTranscriptImport,
	writeWhenDocumentQuiet,
} from "./transcriptImport";
import { clearHistory } from "./undoStack";

// The real save tracker, over a bridge whose saves each test settles by hand.
const disk = vi.hoisted(() => ({ pending: new Map<string, () => void>() }));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));
vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: {
			save: (document: { project: { id: string } }) =>
				new Promise((resolve) =>
					disk.pending.set(document.project.id, () => resolve({ success: true, document })),
				),
		},
	},
}));

function docOf(projectId: string): AxcutDocument {
	return {
		schemaVersion: 9,
		project: { id: projectId, title: "T", createdAt: "", updatedAt: "" },
		assets: [],
		transcript: null,
		transcripts: [],
		timeline: { clips: [], gaps: [], trimRanges: [], muteRanges: [], speedRanges: [] },
		annotations: [],
		zoomRanges: [],
		legacyEditor: null,
	} as unknown as AxcutDocument;
}

function open(projectId: string) {
	useProjectStore.setState({ projectId, document: docOf(projectId), status: "ready" });
}

/** Starts a real `saveDocument` of `projectId`, left in flight until `disk.pending` settles it. */
function startSave(projectId: string) {
	const saved = useProjectStore.getState().saveDocument(docOf(projectId), { history: false });
	return { saved, settle: () => disk.pending.get(projectId)?.() };
}

beforeEach(() => {
	disk.pending.clear();
	open("p");
});

it("holds the asset reservation until save settles, releasing failures too", async () => {
	let finish!: () => void;
	const work = runTranscriptImport(
		"p",
		"a",
		() =>
			new Promise<void>((resolve) => {
				finish = resolve;
			}),
	);
	expect(transcriptImportPending("p", "a")).toBe(true);
	expect(transcriptImportPending("other", "a")).toBe(false);
	let released = false;
	const wait = waitForTranscriptImport("p", "a").then(() => {
		released = true;
	});
	await Promise.resolve();
	expect(released).toBe(false);
	finish();
	await work;
	await wait;
	expect(released).toBe(true);
	expect(transcriptImportPending("p", "a")).toBe(false);
	await expect(
		runTranscriptImport("p", "a", async () => {
			throw new Error("save");
		}),
	).rejects.toThrow("save");
	expect(transcriptImportPending("p", "a")).toBe(false);
});

it.each([
	false,
	true,
])("cancels a project wait without releasing the import reservation (already aborted: %s)", async (alreadyAborted) => {
	let finish!: () => void;
	const work = runTranscriptImport(
		"cancel_project",
		"asset",
		() =>
			new Promise<void>((resolve) => {
				finish = resolve;
			}),
	);
	const controller = new AbortController();
	if (alreadyAborted) controller.abort();
	let waiterSettled = false;
	const wait = waitForProjectTranscriptImports("cancel_project", controller.signal).then(() => {
		waiterSettled = true;
	});
	controller.abort();
	try {
		await vi.waitFor(() => expect(waiterSettled).toBe(true), { timeout: 100 });
		expect(transcriptImportPending("cancel_project", "asset")).toBe(true);
	} finally {
		finish();
		await work;
		await wait;
	}
	expect(transcriptImportPending("cancel_project", "asset")).toBe(false);
});

it("starts a background write once its own project's save settles, while another's is still out", async () => {
	const other = startSave("other");
	const own = startSave("p");
	const write = vi.fn(async () => "written");
	const held = writeWhenDocumentQuiet("p", write);
	await Promise.resolve();
	expect(write).not.toHaveBeenCalled();
	own.settle();
	await own.saved;
	// `other` is still in flight: the write must not wait for it.
	await expect(held).resolves.toBe("written");
	other.settle();
	await other.saved;
});

it("keeps waiting past the save deadline instead of dropping the write", async () => {
	vi.useFakeTimers();
	try {
		const own = startSave("p");
		const write = vi.fn(async () => "written");
		const held = writeWhenDocumentQuiet("p", write);
		await vi.advanceTimersByTimeAsync(25_000);
		expect(write).not.toHaveBeenCalled();
		own.settle();
		await own.saved;
		await expect(held).resolves.toBe("written");
	} finally {
		vi.useRealTimers();
	}
});

it("drops a waiting write when its project is closed", async () => {
	const own = startSave("p");
	const write = vi.fn(async () => "written");
	const held = writeWhenDocumentQuiet("p", write);
	// Closing a project moves the write epoch, so P's late save does not reinstall P.
	clearHistory();
	open("q");
	own.settle();
	await own.saved;
	await expect(held).resolves.toBeUndefined();
	expect(write).not.toHaveBeenCalled();
	expect(useProjectStore.getState().document?.project.id).toBe("q");
});

it("releases an aborted write waiting on a save without counting the save as done", async () => {
	const own = startSave("p");
	const controller = new AbortController();
	const write = vi.fn(async () => "written");
	const held = writeWhenDocumentQuiet("p", write, controller.signal);
	controller.abort();
	await expect(held).resolves.toBeUndefined();
	expect(write).not.toHaveBeenCalled();
	const next = vi.fn(async () => "next");
	const behind = writeWhenDocumentQuiet("p", next);
	await Promise.resolve();
	expect(next).not.toHaveBeenCalled();
	own.settle();
	await own.saved;
	await expect(behind).resolves.toBe("next");
});

it("holds a background write behind an import and drops it once aborted", async () => {
	let finish!: () => void;
	const imported = runTranscriptImport("p", "a", () => new Promise<void>((r) => (finish = r)));
	const write = vi.fn(async () => "written");
	const controller = new AbortController();
	const aborted = writeWhenDocumentQuiet("p", write, controller.signal);
	const held = writeWhenDocumentQuiet("p", write);
	controller.abort();
	await expect(aborted).resolves.toBeUndefined();
	expect(write).not.toHaveBeenCalled();
	finish();
	await imported;
	await expect(held).resolves.toBe("written");
});
