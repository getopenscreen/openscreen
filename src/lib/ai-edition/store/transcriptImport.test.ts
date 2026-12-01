import { expect, it, vi } from "vitest";
import {
	runTranscriptImport,
	transcriptImportPending,
	waitForProjectTranscriptImports,
	waitForTranscriptImport,
	writeWhenDocumentQuiet,
} from "./transcriptImport";

const saves = vi.hoisted(() => ({ inFlight: new Set<string>(), idle: [] as Array<() => void> }));
vi.mock("./projectStore", () => ({
	documentSavesPending: (projectId: string) => saves.inFlight.has(projectId),
	waitForDocumentSaves: () => new Promise((resolve) => saves.idle.push(() => resolve("idle"))),
}));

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

it("holds a background write while a save of its own project is in flight, not another's", async () => {
	saves.inFlight.add("other");
	const write = vi.fn(async () => "written");
	await expect(writeWhenDocumentQuiet("p", write)).resolves.toBe("written");
	saves.inFlight.add("p");
	const held = writeWhenDocumentQuiet("p", write);
	await Promise.resolve();
	expect(write).toHaveBeenCalledTimes(1);
	saves.inFlight.delete("p");
	for (const settle of saves.idle.splice(0)) settle();
	await expect(held).resolves.toBe("written");
	expect(write).toHaveBeenCalledTimes(2);
	saves.inFlight.clear();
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
