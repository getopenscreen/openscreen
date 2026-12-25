// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AxcutDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { defaultProjectTitle, importMediaWithProject } from "./importMedia";

const bridge = vi.hoisted(() => ({
	get: vi.fn(),
	create: vi.fn(),
	save: vi.fn(),
	addAsset: vi.fn(),
	delete: vi.fn(),
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: { aiEdition: bridge },
}));

vi.mock("@/lib/ai-edition/timeline/duration", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/ai-edition/timeline/duration")>()),
	probeVideoDuration: vi.fn(async () => null),
}));

const sampleDoc = vi.hoisted(
	(): AxcutDocument => ({
		schemaVersion: 9,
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
	}),
);

function documentWithAsset(path: string, label: string): AxcutDocument {
	return {
		...sampleDoc,
		assets: [
			{
				id: "asset_1",
				kind: "video",
				label,
				originalPath: path,
				cameraTrack: null,
			},
		],
		project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
	};
}

function stubPicker(result: {
	success: boolean;
	path?: string;
	name?: string;
	canceled?: boolean;
	message?: string;
}) {
	Object.assign(window, {
		electronAPI: { openVideoFilePicker: vi.fn(async () => result) },
	});
}

function loadExistingProject() {
	useProjectStore.setState({
		projectId: "proj_existing",
		document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_existing" } },
		revision: 1,
		status: "ready",
		error: null,
		sourceDurationSec: 0,
		currentTimeSec: 0,
		dirty: false,
		lastSavedAt: new Date(),
	});
}

describe("importMediaWithProject", () => {
	beforeEach(() => {
		useProjectStore.getState().clear();
		for (const mock of Object.values(bridge)) mock.mockReset();
		bridge.create.mockResolvedValue({ success: true, document: sampleDoc });
		bridge.delete.mockResolvedValue({ success: true });
	});

	it("creates nothing when the picker is canceled", async () => {
		stubPicker({ success: false, canceled: true });

		await expect(importMediaWithProject()).resolves.toEqual({ status: "canceled" });

		expect(bridge.create).not.toHaveBeenCalled();
		expect(bridge.addAsset).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBeNull();
	});

	it("reports a picker failure without creating a project", async () => {
		stubPicker({ success: false, message: "Could not read the image" });

		await expect(importMediaWithProject()).resolves.toEqual({
			status: "picker-failed",
			message: "Could not read the image",
		});

		expect(bridge.create).not.toHaveBeenCalled();
		expect(bridge.addAsset).not.toHaveBeenCalled();
	});

	it("creates a project with the shared default title, then adds the picked file", async () => {
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockResolvedValue({
			success: true,
			document: documentWithAsset("/tmp/recording.mp4", "recording.mp4"),
		});

		await expect(importMediaWithProject()).resolves.toEqual({
			status: "imported",
			label: "recording.mp4",
			projectId: "proj_test",
			createdProject: true,
		});

		expect(bridge.create).toHaveBeenCalledTimes(1);
		expect(bridge.create).toHaveBeenCalledWith(defaultProjectTitle());
		expect(bridge.addAsset).toHaveBeenCalledWith(
			"proj_test",
			"/tmp/recording.mp4",
			"recording.mp4",
		);
		expect(useProjectStore.getState().projectId).toBe("proj_test");
	});

	it("uses the picker's name for an image turned into a still", async () => {
		stubPicker({
			success: true,
			path: "/rec/stills/logo_1a2b3c4d_5000.still.mp4",
			name: "logo.png",
		});
		bridge.addAsset.mockResolvedValue({
			success: true,
			document: documentWithAsset("/rec/stills/logo_1a2b3c4d_5000.still.mp4", "logo.png"),
		});

		const outcome = await importMediaWithProject();

		expect(outcome).toMatchObject({ status: "imported", label: "logo.png" });
		expect(bridge.addAsset).toHaveBeenCalledWith(
			"proj_test",
			"/rec/stills/logo_1a2b3c4d_5000.still.mp4",
			"logo.png",
		);
	});

	it("adds to the open project without creating another one", async () => {
		loadExistingProject();
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockResolvedValue({
			success: true,
			document: documentWithAsset("/tmp/recording.mp4", "recording.mp4"),
		});

		await expect(importMediaWithProject()).resolves.toEqual({
			status: "imported",
			label: "recording.mp4",
			projectId: "proj_existing",
			createdProject: false,
		});

		expect(bridge.create).not.toHaveBeenCalled();
		expect(bridge.addAsset).toHaveBeenCalledWith(
			"proj_existing",
			"/tmp/recording.mp4",
			"recording.mp4",
		);
	});

	it("reports a superseded import without failing or deleting the project", async () => {
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockImplementation(async () => {
			useProjectStore.setState({
				projectId: "proj_other",
				document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_other" } },
			});
			return {
				success: true,
				document: documentWithAsset("/tmp/recording.mp4", "recording.mp4"),
			};
		});

		await expect(importMediaWithProject()).resolves.toEqual({ status: "superseded" });

		expect(bridge.delete).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBe("proj_other");
	});

	it("serializes a second import behind cleanup of the first auto-created project", async () => {
		Object.assign(window, {
			electronAPI: {
				openVideoFilePicker: vi
					.fn()
					.mockResolvedValueOnce({ success: true, path: "/tmp/first.mp4" })
					.mockResolvedValueOnce({ success: true, path: "/tmp/second.mp4" }),
			},
		});
		bridge.create
			.mockResolvedValueOnce({ success: true, document: sampleDoc })
			.mockResolvedValueOnce({
				success: true,
				document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_second" } },
			});
		bridge.addAsset
			.mockRejectedValueOnce(new Error("Could not read the first file"))
			.mockResolvedValueOnce({
				success: true,
				document: {
					...documentWithAsset("/tmp/second.mp4", "second.mp4"),
					project: { ...sampleDoc.project, id: "proj_second", primaryAssetId: "asset_1" },
				},
			});

		const first = importMediaWithProject();
		const second = importMediaWithProject();

		await expect(first).resolves.toMatchObject({
			status: "failed",
			createdProject: true,
			cleanedUp: true,
		});
		await expect(second).resolves.toEqual({
			status: "imported",
			label: "second.mp4",
			projectId: "proj_second",
			createdProject: true,
		});
		expect(bridge.delete).toHaveBeenCalledTimes(1);
		expect(bridge.delete).toHaveBeenCalledWith("proj_test", "keep");
		expect(useProjectStore.getState().projectId).toBe("proj_second");
	});

	it("does not add a queued selection to a project opened after the picker resolved", async () => {
		loadExistingProject();
		Object.assign(window, {
			electronAPI: {
				openVideoFilePicker: vi
					.fn()
					.mockResolvedValueOnce({ success: true, path: "/tmp/first.mp4" })
					.mockResolvedValueOnce({ success: true, path: "/tmp/second.mp4" }),
			},
		});
		let resolveFirst!: (value: { success: boolean; document: AxcutDocument }) => void;
		bridge.addAsset.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveFirst = resolve;
				}),
		);
		bridge.addAsset.mockResolvedValueOnce({
			success: true,
			document: documentWithAsset("/tmp/second.mp4", "second.mp4"),
		});

		const first = importMediaWithProject();
		await vi.waitFor(() => expect(bridge.addAsset).toHaveBeenCalledTimes(1));
		const second = importMediaWithProject();
		await vi.waitFor(() =>
			expect(window.electronAPI?.openVideoFilePicker).toHaveBeenCalledTimes(2),
		);
		useProjectStore.setState({
			projectId: "proj_other",
			document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_other" } },
		});
		resolveFirst({
			success: true,
			document: documentWithAsset("/tmp/first.mp4", "first.mp4"),
		});

		await expect(first).resolves.toEqual({ status: "superseded" });
		await expect(second).resolves.toEqual({ status: "superseded" });
		expect(bridge.addAsset).toHaveBeenCalledTimes(1);
		expect(useProjectStore.getState().projectId).toBe("proj_other");
	});

	it("does not add a queued no-project selection to a project opened while it waited", async () => {
		Object.assign(window, {
			electronAPI: {
				openVideoFilePicker: vi
					.fn()
					.mockResolvedValueOnce({ success: true, path: "/tmp/first.mp4" })
					.mockResolvedValueOnce({ success: true, path: "/tmp/second.mp4" }),
			},
		});
		let resolveCreate!: (value: { success: boolean; document: AxcutDocument }) => void;
		bridge.create.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveCreate = resolve;
				}),
		);
		let resolveFirstAdd!: (value: { success: boolean; document: AxcutDocument }) => void;
		bridge.addAsset.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveFirstAdd = resolve;
				}),
		);

		const first = importMediaWithProject();
		await vi.waitFor(() => expect(bridge.create).toHaveBeenCalledTimes(1));
		const second = importMediaWithProject();
		await vi.waitFor(() =>
			expect(window.electronAPI?.openVideoFilePicker).toHaveBeenCalledTimes(2),
		);
		resolveCreate({ success: true, document: sampleDoc });
		await vi.waitFor(() => expect(bridge.addAsset).toHaveBeenCalledTimes(1));
		useProjectStore.setState({
			projectId: "proj_other",
			document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_other" } },
		});
		resolveFirstAdd({
			success: true,
			document: documentWithAsset("/tmp/first.mp4", "first.mp4"),
		});

		await expect(first).resolves.toEqual({ status: "superseded" });
		await expect(second).resolves.toEqual({ status: "superseded" });
		expect(bridge.addAsset).toHaveBeenCalledTimes(1);
		expect(useProjectStore.getState().projectId).toBe("proj_other");
	});

	it("preserves a queued no-project selection when the preceding import creates the project", async () => {
		Object.assign(window, {
			electronAPI: {
				openVideoFilePicker: vi
					.fn()
					.mockResolvedValueOnce({ success: true, path: "/tmp/first.mp4" })
					.mockResolvedValueOnce({ success: true, path: "/tmp/second.mp4" }),
			},
		});
		let resolveCreate!: (value: { success: boolean; document: AxcutDocument }) => void;
		bridge.create.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveCreate = resolve;
				}),
		);
		bridge.addAsset
			.mockResolvedValueOnce({
				success: true,
				document: documentWithAsset("/tmp/first.mp4", "first.mp4"),
			})
			.mockResolvedValueOnce({
				success: true,
				document: documentWithAsset("/tmp/second.mp4", "second.mp4"),
			});

		const first = importMediaWithProject();
		await vi.waitFor(() => expect(bridge.create).toHaveBeenCalledTimes(1));
		const second = importMediaWithProject();
		await vi.waitFor(() =>
			expect(window.electronAPI?.openVideoFilePicker).toHaveBeenCalledTimes(2),
		);
		resolveCreate({ success: true, document: sampleDoc });

		await expect(first).resolves.toEqual({
			status: "imported",
			label: "first.mp4",
			projectId: "proj_test",
			createdProject: true,
		});
		await expect(second).resolves.toEqual({
			status: "imported",
			label: "second.mp4",
			projectId: "proj_test",
			createdProject: false,
		});
		expect(bridge.create).toHaveBeenCalledTimes(1);
		expect(bridge.addAsset).toHaveBeenCalledTimes(2);
		expect(bridge.addAsset).toHaveBeenNthCalledWith(
			2,
			"proj_test",
			"/tmp/second.mp4",
			"second.mp4",
		);
	});

	it("does not treat a previously import-created project as the destination after navigation", async () => {
		stubPicker({ success: true, path: "/tmp/first.mp4" });
		bridge.addAsset.mockResolvedValueOnce({
			success: true,
			document: documentWithAsset("/tmp/first.mp4", "first.mp4"),
		});
		await expect(importMediaWithProject()).resolves.toMatchObject({
			status: "imported",
			projectId: "proj_test",
		});

		bridge.get.mockResolvedValueOnce({
			success: true,
			document: { ...sampleDoc, project: { ...sampleDoc.project, id: "proj_b" } },
		});
		await useProjectStore.getState().loadProject("proj_b");

		Object.assign(window, {
			electronAPI: {
				openVideoFilePicker: vi
					.fn()
					.mockResolvedValueOnce({ success: true, path: "/tmp/slow.mp4" })
					.mockResolvedValueOnce({ success: true, path: "/tmp/queued.mp4" }),
			},
		});
		let resolveSlow!: (value: { success: boolean; document: AxcutDocument }) => void;
		bridge.addAsset.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveSlow = resolve;
				}),
		);
		const slow = importMediaWithProject();
		await vi.waitFor(() => expect(bridge.addAsset).toHaveBeenCalledTimes(2));

		useProjectStore.getState().clear();
		const queued = importMediaWithProject();
		await vi.waitFor(() =>
			expect(window.electronAPI?.openVideoFilePicker).toHaveBeenCalledTimes(2),
		);

		bridge.get.mockResolvedValueOnce({ success: true, document: sampleDoc });
		await useProjectStore.getState().loadProject("proj_test");
		resolveSlow({
			success: true,
			document: {
				...documentWithAsset("/tmp/slow.mp4", "slow.mp4"),
				project: { ...sampleDoc.project, id: "proj_b", primaryAssetId: "asset_1" },
			},
		});

		await expect(slow).resolves.toEqual({ status: "superseded" });
		await expect(queued).resolves.toEqual({ status: "superseded" });
		expect(bridge.addAsset).toHaveBeenCalledTimes(2);
		expect(useProjectStore.getState().projectId).toBe("proj_test");
	});

	it("does not delete a project that gained an asset while cleanup was pending", async () => {
		stubPicker({ success: true, path: "/tmp/first.mp4" });
		let rejectFirst!: (error: Error) => void;
		bridge.addAsset.mockImplementationOnce(
			() =>
				new Promise((_, reject) => {
					rejectFirst = reject;
				}),
		);
		bridge.addAsset.mockResolvedValueOnce({
			success: true,
			document: documentWithAsset("/tmp/second.mp4", "second.mp4"),
		});

		const first = importMediaWithProject();
		await vi.waitFor(() => expect(bridge.addAsset).toHaveBeenCalledTimes(1));
		const second = useProjectStore.getState().addAsset("/tmp/second.mp4", "second.mp4");
		rejectFirst(new Error("first failed"));

		await expect(first).resolves.toMatchObject({ status: "failed", cleanedUp: false });
		await expect(second).resolves.toMatchObject({ label: "second.mp4" });
		expect(bridge.delete).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBe("proj_test");
	});

	it("deletes the auto-created empty project when adding the asset fails", async () => {
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockRejectedValue(new Error("Could not read the file"));

		await expect(importMediaWithProject()).resolves.toEqual({
			status: "failed",
			error: expect.any(Error),
			createdProject: true,
			cleanedUp: true,
		});

		expect(bridge.delete).toHaveBeenCalledWith("proj_test", "keep");
		expect(useProjectStore.getState().projectId).toBeNull();
	});

	it("keeps the auto-created project when it already holds an asset", async () => {
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockImplementation(async () => {
			const state = useProjectStore.getState();
			useProjectStore.setState({
				document: {
					...(state.document ?? sampleDoc),
					assets: [
						{
							id: "asset_1",
							kind: "video",
							label: "recording.mp4",
							originalPath: "/tmp/recording.mp4",
							cameraTrack: null,
						},
					],
				},
			});
			throw new Error("Could not probe the file");
		});

		const outcome = await importMediaWithProject();

		expect(outcome).toMatchObject({ status: "failed", createdProject: true, cleanedUp: false });
		expect(bridge.delete).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBe("proj_test");
	});

	it("keeps the auto-created project when deleting it fails", async () => {
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockRejectedValue(new Error("Could not read the file"));
		bridge.delete.mockResolvedValue({ success: false, error: "disk busy" });

		const outcome = await importMediaWithProject();

		expect(outcome).toMatchObject({ status: "failed", createdProject: true, cleanedUp: false });
		expect(useProjectStore.getState().projectId).toBe("proj_test");
	});

	it("never deletes an existing project when adding the asset fails", async () => {
		loadExistingProject();
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockRejectedValue(new Error("Could not read the file"));

		const outcome = await importMediaWithProject();

		expect(outcome).toMatchObject({ status: "failed", createdProject: false, cleanedUp: false });
		expect(bridge.delete).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBe("proj_existing");
	});
});
