import { describe, expect, it, vi } from "vitest";
import {
	type AxcutAsset,
	type AxcutDocument,
	assetSchema,
	createEmptyDocument,
} from "@/lib/ai-edition/schema";
import {
	findAssetByPath,
	groupItemsByDate,
	type MediaWorkspaceItem,
	normalizePathKey,
	withAssetLabel,
} from "./mediaWorkspaceTypes";
import { createRecordingIngestCoordinator, type ProjectStoreSnapshot } from "./recordingIngest";

function makeDoc(projectId: string, assets: AxcutAsset[] = []): AxcutDocument {
	return {
		...createEmptyDocument({ projectId, title: `Project ${projectId}` }),
		assets,
	};
}

describe("createRecordingIngestCoordinator", () => {
	it("returns no_project when no project is open", async () => {
		const coordinator = createRecordingIngestCoordinator();
		const addAsset = vi.fn();
		const onAddToTimeline = vi.fn();

		const result = await coordinator.addPathToTimeline("/rec/demo.mp4", {
			getProjectState: () => ({ projectId: null, document: null }),
			addAsset,
			onAddToTimeline,
		});

		expect(result).toEqual({ status: "no_project" });
		expect(addAsset).not.toHaveBeenCalled();
		expect(onAddToTimeline).not.toHaveBeenCalled();
	});

	it("reuses existing asset ID when the recording path is already imported", async () => {
		const existing = assetSchema.parse({
			id: "asset-existing",
			label: "Existing Take",
			originalPath: "/rec/demo.mp4",
		});
		const state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1", [existing]),
		};
		const addAsset = vi.fn();
		const onAddToTimeline = vi.fn(async () => undefined);
		const coordinator = createRecordingIngestCoordinator();

		const first = await coordinator.addPathToTimeline("/rec/demo.mp4", {
			getProjectState: () => state,
			addAsset,
			onAddToTimeline,
		});
		const second = await coordinator.addPathToTimeline("/rec/demo.mp4", {
			getProjectState: () => state,
			addAsset,
			onAddToTimeline,
		});

		expect(first).toEqual({ status: "added", asset: existing, imported: false });
		expect(second).toEqual({ status: "added", asset: existing, imported: false });
		expect(addAsset).not.toHaveBeenCalled();
		expect(onAddToTimeline).toHaveBeenCalledTimes(2);
		expect(onAddToTimeline).toHaveBeenNthCalledWith(1, "asset-existing");
		expect(onAddToTimeline).toHaveBeenNthCalledWith(2, "asset-existing");
	});

	it("deduplicates rapid concurrent timeline adds for the same unimported path", async () => {
		let state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		let resolveImport!: (asset: AxcutAsset) => void;
		const addAsset = vi.fn(
			() =>
				new Promise<AxcutAsset>((resolve) => {
					resolveImport = resolve;
				}),
		);
		const onAddToTimeline = vi.fn(async () => undefined);
		const coordinator = createRecordingIngestCoordinator();

		const deps = {
			getProjectState: () => state,
			addAsset,
			onAddToTimeline,
		};

		const pA = coordinator.addPathToTimeline("/rec/take1.mp4", deps);
		const pB = coordinator.addPathToTimeline("/rec/take1.mp4", deps);

		await vi.waitFor(() => expect(addAsset).toHaveBeenCalledTimes(1));

		const created = assetSchema.parse({
			id: "asset-new",
			label: "take1.mp4",
			originalPath: "/rec/take1.mp4",
		});
		state = { projectId: "p1", document: makeDoc("p1", [created]) };
		resolveImport(created);

		const [rA, rB] = await Promise.all([pA, pB]);
		expect(rA).toEqual({ status: "added", asset: created, imported: true });
		expect(rB).toEqual({ status: "aborted" });
		expect(onAddToTimeline).toHaveBeenCalledTimes(1);
		expect(onAddToTimeline).toHaveBeenCalledWith("asset-new");
	});

	it("aborts without writing to timeline when the active project changes during import", async () => {
		let state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		let resolveImport!: (asset: AxcutAsset) => void;
		const addAsset = vi.fn(
			() =>
				new Promise<AxcutAsset>((resolve) => {
					resolveImport = resolve;
				}),
		);
		const onAddToTimeline = vi.fn(async () => undefined);
		const coordinator = createRecordingIngestCoordinator();

		const pending = coordinator.addPathToTimeline("/rec/take2.mp4", {
			getProjectState: () => state,
			addAsset,
			onAddToTimeline,
		});

		await vi.waitFor(() => expect(addAsset).toHaveBeenCalledTimes(1));

		// User switches to project p2 while import for p1 is still in flight.
		state = { projectId: "p2", document: makeDoc("p2") };
		resolveImport(
			assetSchema.parse({
				id: "asset-p1",
				label: "take2.mp4",
				originalPath: "/rec/take2.mp4",
			}),
		);

		const result = await pending;
		expect(result).toEqual({ status: "aborted" });
		expect(onAddToTimeline).not.toHaveBeenCalled();
	});

	it("imports without adding to timeline when ensureImported is called", async () => {
		let state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		const created = assetSchema.parse({
			id: "asset-only",
			label: "solo.webm",
			originalPath: "/rec/solo.webm",
		});
		const addAsset = vi.fn(async () => {
			state = { projectId: "p1", document: makeDoc("p1", [created]) };
			return created;
		});
		const coordinator = createRecordingIngestCoordinator();

		const result = await coordinator.ensureImported("/rec/solo.webm", {
			getProjectState: () => state,
			addAsset,
		});

		expect(result).toEqual({ status: "ready", asset: created, imported: true });
		expect(addAsset).toHaveBeenCalledTimes(1);
	});

	it("propagates import errors and leaves no dangling pending lock", async () => {
		const state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		const addAsset = vi.fn(async () => {
			throw new Error("ENOENT: file moved");
		});
		const onAddToTimeline = vi.fn(async () => undefined);
		const coordinator = createRecordingIngestCoordinator();

		await expect(
			coordinator.addPathToTimeline("/rec/missing.mp4", {
				getProjectState: () => state,
				addAsset,
				onAddToTimeline,
			}),
		).rejects.toThrow("ENOENT");

		expect(onAddToTimeline).not.toHaveBeenCalled();
		expect(coordinator.isPendingPath("p1", "/rec/missing.mp4")).toBe(false);
	});

	it("serializes imports of two different recordings for the same project", async () => {
		let state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		const order: string[] = [];
		let releaseFirst!: () => void;
		const addAsset = vi.fn(async (filePath: string) => {
			order.push(`start:${filePath}`);
			if (filePath.endsWith("a.mp4")) {
				await new Promise<void>((resolve) => {
					releaseFirst = resolve;
				});
			}
			const created = assetSchema.parse({
				id: `asset-${order.length}`,
				label: filePath,
				originalPath: filePath,
			});
			state = {
				projectId: "p1",
				document: makeDoc("p1", [...(state.document?.assets ?? []), created]),
			};
			order.push(`end:${filePath}`);
			return created;
		});
		const coordinator = createRecordingIngestCoordinator();
		const deps = { getProjectState: () => state, addAsset };

		const pA = coordinator.ensureImported("/rec/a.mp4", deps);
		const pB = coordinator.ensureImported("/rec/b.mp4", deps);
		await vi.waitFor(() => expect(order).toEqual(["start:/rec/a.mp4"]));
		releaseFirst();
		await Promise.all([pA, pB]);

		expect(order).toEqual([
			"start:/rec/a.mp4",
			"end:/rec/a.mp4",
			"start:/rec/b.mp4",
			"end:/rec/b.mp4",
		]);
	});

	it("returns aborted when timeline insertion returns false instead of falsely reporting added", async () => {
		const existing = assetSchema.parse({
			id: "asset-existing",
			label: "Take",
			originalPath: "/rec/demo.mp4",
		});
		const state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1", [existing]),
		};
		const coordinator = createRecordingIngestCoordinator();

		const result = await coordinator.addPathToTimeline("/rec/demo.mp4", {
			getProjectState: () => state,
			addAsset: vi.fn(),
			onAddToTimeline: vi.fn(async () => false),
		});

		expect(result).toEqual({ status: "aborted" });
	});

	it("deduplicates symlink path and canonical path as the same recording", async () => {
		let state: ProjectStoreSnapshot = {
			projectId: "p1",
			document: makeDoc("p1"),
		};
		let resolveImport!: (asset: AxcutAsset) => void;
		const addAsset = vi.fn(
			() =>
				new Promise<AxcutAsset>((resolve) => {
					resolveImport = resolve;
				}),
		);
		const onAddToTimeline = vi.fn(async () => true);
		const coordinator = createRecordingIngestCoordinator();
		const deps = { getProjectState: () => state, addAsset, onAddToTimeline };

		const fromCard = coordinator.addPathToTimeline("/links/take.mp4", deps, {
			normalizedPath: "/real/take.mp4",
		});
		const fromDrop = coordinator.addPathToTimeline("/links/take.mp4", deps);
		await vi.waitFor(() => expect(addAsset).toHaveBeenCalledTimes(1));

		const created = assetSchema.parse({
			id: "asset-sym",
			label: "take.mp4",
			originalPath: "/links/take.mp4",
		});
		state = { projectId: "p1", document: makeDoc("p1", [created]) };
		resolveImport(created);

		const [r1, r2] = await Promise.all([fromCard, fromDrop]);
		expect(r1).toEqual({ status: "added", asset: created, imported: true });
		expect(r2).toEqual({ status: "aborted" });
		expect(onAddToTimeline).toHaveBeenCalledTimes(1);
	});
});

describe("mediaWorkspaceTypes helpers", () => {
	it("groups items into Today, Yesterday, and calendar dates", () => {
		const now = new Date(2026, 11, 8, 18, 0, 0);
		const base: Omit<MediaWorkspaceItem, "key" | "recordedAtMs"> = {
			path: "/rec/a.mp4",
			pathKey: "/rec/a.mp4",
			fileName: "a.mp4",
			displayName: "A",
			readableTitle: "a.mp4",
			customLabel: null,
			mtimeMs: null,
			sizeBytes: 100,
			durationSec: 10,
			asset: null,
			inTimeline: false,
			timelineIndices: [],
			isStill: false,
			hasCameraCompanion: false,
		};
		const groups = groupItemsByDate(
			[
				{ ...base, key: "1", recordedAtMs: new Date(2026, 11, 8, 10, 0).getTime() },
				{ ...base, key: "2", recordedAtMs: new Date(2026, 11, 7, 15, 0).getTime() },
				{ ...base, key: "3", recordedAtMs: new Date(2026, 10, 30, 9, 0).getTime() },
			],
			{ today: "Today", yesterday: "Yesterday", undated: "Project media" },
			now,
		);

		expect(
			groups.map((g) => ({ title: g.title, subtitle: g.subtitle, count: g.items.length })),
		).toEqual([
			{ title: "Today", subtitle: "2026-12-08", count: 1 },
			{ title: "Yesterday", subtitle: "2026-12-07", count: 1 },
			{ title: "2026-11-30", subtitle: "", count: 1 },
		]);
	});

	it("updates asset label cleanly and ignores empty or unchanged values", () => {
		const asset = assetSchema.parse({
			id: "a1",
			label: "Original",
			originalPath: "/rec/a.mp4",
		});
		const doc = makeDoc("p1", [asset]);

		expect(withAssetLabel(doc, "a1", "   ")).toBeNull();
		expect(withAssetLabel(doc, "a1", "Original")).toBeNull();
		const updated = withAssetLabel(doc, "a1", "  Renamed Clip  ");
		expect(updated?.assets[0].label).toBe("Renamed Clip");
		expect(updated?.assets[0].originalPath).toBe("/rec/a.mp4");
	});

	it("normalizes Windows paths while keeping distinct POSIX backslash filenames distinct", () => {
		expect(normalizePathKey("C:\\Users\\Demo\\Take.MP4")).toBe("c:/users/demo/take.mp4");
		expect(normalizePathKey("/rec/Scene\\A.mp4")).not.toBe(normalizePathKey("/rec/scene\\a.mp4"));
		const asset = assetSchema.parse({
			id: "a1",
			label: "Take",
			originalPath: "C:\\Users\\Demo\\Take.MP4",
		});
		const doc = makeDoc("p1", [asset]);
		expect(findAssetByPath(doc, "c:/users/demo/take.mp4")?.id).toBe("a1");
	});
});
