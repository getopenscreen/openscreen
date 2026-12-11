// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CursorTelemetryPoint } from "@/components/video-editor/types";
import {
	documentAfterProbedDuration,
	insertAssetClip,
	PLACEHOLDER_DURATION_SEC,
	replaceTimeline as replaceTimelineOp,
} from "@/lib/ai-edition/document/timeline";
import { type AxcutDocument, createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { undo } from "@/lib/ai-edition/store/undo";
import { clearHistory, past } from "@/lib/ai-edition/store/undoStack";
import { probeVideoDuration } from "@/lib/ai-edition/timeline/duration";
import { normalizeRecordingSession } from "@/lib/recordingSession";
import { runLoadedMetadataWrite } from "./NewEditorShell";
import {
	applyPendingFreshRecordingAutoZooms,
	consumeFreshRecordingAutoZoomPending,
	importPendingRecording,
	isSeedingNativeRecording,
	markFreshRecordingAutoZoomPending,
	maybeSaveFreshRecordingAutoZooms,
} from "./recordingImport";

// The first describe stubs the store actions, so the bridge is never reached
// there. The second one runs the REAL store against these, which is the only way
// to see what the import leaves on the undo stack.
const bridge = vi.hoisted(() => ({
	create: vi.fn(),
	load: vi.fn(),
	addAsset: vi.fn(),
	save: vi.fn(),
	getTelemetry: vi.fn(async () => []),
}));
vi.mock("./LeftPanel", () => ({
	ChatStripPanel: () => null,
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: bridge,
		cursor: { getTelemetry: bridge.getTelemetry },
	},
}));

vi.mock("@/lib/ai-edition/timeline/duration", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/ai-edition/timeline/duration")>()),
	probeVideoDuration: vi.fn(async () => null),
}));

// Typed to the store's own action signatures rather than cast through `any`:
// tsconfig.test.json typechecks this file in CI, so a stub that drifts from the
// contract it stands in for should fail there instead of passing silently.
// `createProject` returns a document because the real one does — the import path
// discards it, but a stub that lies about the shape is a stub that stops catching
// the day something starts reading it.
const createProject = vi.fn(
	async (title: string): Promise<AxcutDocument> =>
		createEmptyDocument({ projectId: "proj_stub", title }),
);
const addAsset = vi.fn(async (): Promise<null> => null);
const replaceTimeline = vi.fn(async () => undefined);

// Read before anything stubs them: the first describe replaces these actions on the
// live store, and `clear()` resets the DATA, not the actions.
const realActions = {
	createProject: useProjectStore.getState().createProject,
	addAsset: useProjectStore.getState().addAsset,
	replaceTimeline: useProjectStore.getState().replaceTimeline,
	saveDocument: useProjectStore.getState().saveDocument,
};

/** Stands in for the main-process recording slot: one value, set and read. */
function stubElectronApi(
	screenVideoPath: string | null,
	cursorCaptureMode: "editable-overlay" | "system" = "editable-overlay",
	warning?: string,
	options: {
		screenDurationMs?: number;
		/** The project the take was started from, handed back beside the session. */
		targetProjectId?: string;
	} = {},
) {
	const { screenDurationMs, targetProjectId } = options;
	let session = normalizeRecordingSession({
		screenVideoPath,
		createdAt: 0,
		cursorCaptureMode,
		screenDurationMs,
	});
	const api = {
		getCurrentRecordingSession: vi.fn(async () =>
			session
				? {
						success: true,
						session,
						...(warning ? { warning } : {}),
						...(targetProjectId ? { targetProjectId } : {}),
					}
				: { success: false },
		),
		setCurrentRecordingSession: vi.fn(async (next: typeof session) => {
			session = next;
			return { success: true };
		}),
	};
	// biome-ignore lint/suspicious/noExplicitAny: test-only stub of the contextBridge surface
	(window as any).electronAPI = api;
	return api;
}

type PrefsBridge = { getRecordingPrefs?: () => Promise<unknown> };

/** Points the prefs bridge at one getter, leaving the rest of the stub alone.
 *  `undefined` stands for a surface that does not expose the method at all. */
function stubRecordingPrefsBridge(getRecordingPrefs: PrefsBridge["getRecordingPrefs"]) {
	const host = window as unknown as { electronAPI?: PrefsBridge };
	host.electronAPI = { ...(host.electronAPI ?? {}), getRecordingPrefs };
}

function stubRecordingPrefs(prefs: Record<string, unknown>) {
	stubRecordingPrefsBridge(vi.fn(async () => prefs));
}

describe("importPendingRecording", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		consumeFreshRecordingAutoZoomPending();
		useProjectStore.setState({
			// The import only creates a project when none is open, so a project id left
			// behind by an earlier test would silently skip the create it asserts on.
			projectId: null,
			document: null,
			createProject,
			addAsset,
			replaceTimeline,
		});
	});

	it("does nothing when no recording is waiting", async () => {
		stubElectronApi(null);
		await expect(importPendingRecording()).resolves.toBe(false);
		expect(createProject).not.toHaveBeenCalled();
	});

	// The HUD that stopped a take which ended on its own closes as the editor opens,
	// so the editor has to be the one that says the recording was cut short.
	it("hands over why the take ended early once the import succeeded", async () => {
		stubElectronApi(
			"/recordings/recording-1.mp4",
			"editable-overlay",
			"Recording ended early (stream stopped). The part recorded until then was saved.",
		);
		const onWarning = vi.fn();

		await expect(importPendingRecording(onWarning)).resolves.toBe(true);

		expect(onWarning).toHaveBeenCalledTimes(1);
		expect(onWarning).toHaveBeenCalledWith(
			"Recording ended early (stream stopped). The part recorded until then was saved.",
		);
	});

	it("says nothing about a take that was stopped normally", async () => {
		stubElectronApi("/recordings/recording-1.mp4");
		const onWarning = vi.fn();

		await importPendingRecording(onWarning);

		expect(onWarning).not.toHaveBeenCalled();
	});

	it("imports the recording into a new project and consumes the hand-off", async () => {
		const api = stubElectronApi("C:\\recordings\\recording-1.mp4");

		await expect(importPendingRecording()).resolves.toBe(true);

		expect(createProject).toHaveBeenCalledTimes(1);
		expect(addAsset).toHaveBeenCalledWith("C:\\recordings\\recording-1.mp4", "recording-1.mp4");
		expect(api.setCurrentRecordingSession).toHaveBeenCalledWith(null);
	});

	// The regression: the editor window is destroyed and recreated on every open,
	// so a session left in the slot was imported again — a second project on the
	// same recording, at default settings, with the user's saved ones stranded in
	// the first one.
	it("imports one recording once, however often the editor mounts", async () => {
		stubElectronApi("C:\\recordings\\recording-1.mp4");

		await importPendingRecording();
		await expect(importPendingRecording()).resolves.toBe(false);

		expect(createProject).toHaveBeenCalledTimes(1);
		expect(addAsset).toHaveBeenCalledTimes(1);
	});
});

// A take started from the editor's Rec tab belongs to the project that was open, not
// to a new one. The editor window is destroyed for the take, so the project id travels
// through the main process and comes back BESIDE the session — never inside it, since
// `.session.json` manifests are read back as live sessions much later.
describe("recording a take into the open project", () => {
	const OPEN_PROJECT_ID = "project_open";
	const NEW_PROJECT_ID = "project_new";
	const SCREEN_PATH = "/recordings/take-2.mp4";

	function videoAsset(id: string, path: string): AxcutDocument["assets"][number] {
		return {
			id,
			kind: "video",
			label: id,
			originalPath: path,
			cameraTrack: null,
		};
	}

	function projectDocument(
		projectId: string,
		title: string,
		assets: AxcutDocument["assets"] = [],
	): AxcutDocument {
		const document = createEmptyDocument({ projectId, title });
		return {
			...document,
			assets,
			project: {
				...document.project,
				primaryAssetId: assets[0]?.id ?? document.project.primaryAssetId,
			},
		};
	}

	/** The first take, already on the open project's timeline. */
	function openProjectDocument(): AxcutDocument {
		const asset = videoAsset("asset_1", "/recordings/take-1.mp4");
		return insertAssetClip(projectDocument(OPEN_PROJECT_ID, "Open project", [asset]), 0, {
			id: "clip_1",
			assetId: asset.id,
			sourceStartSec: 0,
			sourceEndSec: 30,
			origin: "user",
			reason: "Take 1",
		});
	}

	const loadProject = vi.fn(async (projectId: string) => {
		useProjectStore.setState({
			projectId,
			document: openProjectDocument(),
			status: "ready",
			error: null,
		});
	});
	const createProject = vi.fn(async (title: string) => {
		const document = projectDocument(NEW_PROJECT_ID, title);
		useProjectStore.setState({
			projectId: NEW_PROJECT_ID,
			document,
			status: "ready",
			error: null,
		});
		return document;
	});
	// Mirrors the real `addAsset`: the asset lands on the document, with no
	// `durationSec` (the import never measures the file).
	const addAsset = vi.fn(async (_path: string, label?: string) => {
		const asset = videoAsset("asset_2", SCREEN_PATH);
		const current = useProjectStore.getState().document;
		if (!current) return null;
		useProjectStore.setState({
			document: {
				...current,
				assets: [...current.assets, { ...asset, label: label ?? asset.label }],
			},
		});
		return asset;
	});
	const saveDocument = vi.fn(async (next: AxcutDocument) => {
		useProjectStore.setState({ document: next });
		return true;
	});

	beforeEach(() => {
		vi.clearAllMocks();
		consumeFreshRecordingAutoZoomPending();
		useProjectStore.getState().clear();
		useProjectStore.setState({
			projectId: null,
			document: null,
			currentTimeSec: 0,
			loadProject,
			createProject,
			addAsset,
			replaceTimeline,
			saveDocument,
		});
	});

	it("appends the take after the last clip, and puts the playhead on it", async () => {
		// What `useTimeline.appendTakeClip` does: insert at the end, then the probe.
		const appendTakeClip = vi.fn(async (assetId: string, reason: string) => {
			const current = useProjectStore.getState().document;
			if (!current) return null;
			const next = insertAssetClip(current, current.timeline.clips.length, {
				id: "clip_2",
				assetId,
				sourceStartSec: 0,
				sourceEndSec: 12,
				origin: "user",
				reason,
			});
			useProjectStore.setState({ document: next });
			return "clip_2";
		});
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await expect(importPendingRecording(undefined, { appendTakeClip, onImported })).resolves.toBe(
			true,
		);

		expect(loadProject).toHaveBeenCalledWith(OPEN_PROJECT_ID);
		expect(createProject).not.toHaveBeenCalled();
		expect(addAsset).toHaveBeenCalledWith(SCREEN_PATH, expect.stringMatching(/^Take 2 — /));
		expect(appendTakeClip).toHaveBeenCalledWith("asset_2", "Take 2");
		expect(useProjectStore.getState().currentTimeSec).toBe(30);
		expect(onImported).toHaveBeenCalledWith({
			projectTitle: "Open project",
			takeNumber: 2,
			appended: true,
			projectCreated: false,
		});
	});

	it("skips browser probing and passes native durationSec when screenDurationMs is set", async () => {
		const appendTakeClip = vi.fn(
			async (assetId: string, reason: string, opts?: { durationSec?: number }) => {
				const current = useProjectStore.getState().document;
				if (!current) return null;
				const next = insertAssetClip(current, current.timeline.clips.length, {
					id: "clip_2",
					assetId,
					sourceStartSec: 0,
					sourceEndSec: opts?.durationSec ?? PLACEHOLDER_DURATION_SEC,
					origin: "user",
					reason,
				});
				useProjectStore.setState({ document: next });
				return "clip_2";
			},
		);
		stubElectronApi(SCREEN_PATH, "system", undefined, {
			screenDurationMs: 14_500,
			targetProjectId: OPEN_PROJECT_ID,
		});

		await expect(importPendingRecording(undefined, { appendTakeClip })).resolves.toBe(true);

		expect(probeVideoDuration).not.toHaveBeenCalled();
		expect(addAsset).toHaveBeenCalledWith(SCREEN_PATH, expect.stringMatching(/^Take 2 — /), {
			skipDurationProbe: true,
		});
		expect(appendTakeClip).toHaveBeenCalledWith("asset_2", "Take 2", { durationSec: 14.5 });
		expect(isSeedingNativeRecording(useProjectStore.getState().document, "asset_2")).toBe(false);
	});

	it("keeps the open project's primary asset, so the earlier take still owns the stage", async () => {
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, { appendTakeClip: vi.fn(async () => "clip_2") });

		expect(useProjectStore.getState().document?.project.primaryAssetId).toBe("asset_1");
	});

	// The project can be deleted while the take is being recorded. `loadProject` reports
	// that by setting `status` and RETURNING, so the fallback has to ask the store, not
	// a `try/catch`. Losing the take would be worse than the annotation: keep it, in a
	// project of its own.
	it("builds a new project when the target is gone, and says so", async () => {
		loadProject.mockImplementationOnce(async () => {
			useProjectStore.setState({
				projectId: null,
				document: null,
				status: "error",
				error: "Project not found",
			});
		});
		const appendTakeClip = vi.fn(async () => "clip_2");
		const onWarning = vi.fn();
		const onTargetUnavailable = vi.fn();
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await expect(
			importPendingRecording(onWarning, {
				appendTakeClip,
				onTargetUnavailable,
				onImported,
			}),
		).resolves.toBe(true);

		expect(onTargetUnavailable).toHaveBeenCalledTimes(1);
		expect(onWarning).not.toHaveBeenCalled();
		expect(createProject).toHaveBeenCalledTimes(1);
		expect(appendTakeClip).not.toHaveBeenCalled();
		expect(addAsset).toHaveBeenCalledWith(SCREEN_PATH, "take-2.mp4");
		expect(onImported).toHaveBeenCalledWith({
			projectTitle: expect.any(String),
			takeNumber: 1,
			appended: false,
			projectCreated: true,
		});
	});

	// The warning says the take was saved to a new project. Said before that project
	// exists, it would claim a save that a failed `createProject` never made; the
	// import's own catch reports the failure instead.
	it("does not say the take was saved when the fallback project cannot be created", async () => {
		loadProject.mockImplementationOnce(async () => {
			useProjectStore.setState({
				projectId: null,
				document: null,
				status: "error",
				error: "Project not found",
			});
		});
		createProject.mockImplementationOnce(async () => {
			throw new Error("Disk is full");
		});
		const onTargetUnavailable = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await expect(
			importPendingRecording(vi.fn(), {
				appendTakeClip: vi.fn(),
				onTargetUnavailable,
			}),
		).rejects.toThrow("Disk is full");

		expect(onTargetUnavailable).not.toHaveBeenCalled();
	});

	// A host that keeps the editor alive can hold a different project when the target
	// fails to open. `loadProject` leaves that project in place, so the fallback has to
	// replace it rather than appending the take into a project it was not recorded for.
	it("does not append to the open project when the target is gone", async () => {
		const otherAsset = videoAsset("asset_other", "/recordings/other.mp4");
		useProjectStore.setState({
			projectId: "project_other",
			document: insertAssetClip(
				projectDocument("project_other", "Other project", [otherAsset]),
				0,
				{
					id: "clip_other",
					assetId: otherAsset.id,
					sourceStartSec: 0,
					sourceEndSec: 30,
					origin: "user",
					reason: "Other",
				},
			),
			status: "ready",
			error: null,
		});
		loadProject.mockImplementationOnce(async () => {
			useProjectStore.setState({ status: "error", error: "Project not found" });
		});
		const appendTakeClip = vi.fn(async () => "clip_2");
		const onTargetUnavailable = vi.fn();
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, {
			appendTakeClip,
			onTargetUnavailable,
			onImported,
		});

		expect(onTargetUnavailable).toHaveBeenCalledTimes(1);
		expect(createProject).toHaveBeenCalledTimes(1);
		expect(appendTakeClip).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBe(NEW_PROJECT_ID);
		expect(useProjectStore.getState().document?.assets).toHaveLength(1);
		expect(onImported).toHaveBeenCalledWith({
			projectTitle: expect.any(String),
			takeNumber: 1,
			appended: false,
			projectCreated: true,
		});
	});

	it("creates a project when no target was armed", async () => {
		const appendTakeClip = vi.fn(async () => "clip_2");
		stubElectronApi(SCREEN_PATH, "system");

		await importPendingRecording(undefined, { appendTakeClip });

		expect(loadProject).not.toHaveBeenCalled();
		expect(createProject).toHaveBeenCalledTimes(1);
		expect(appendTakeClip).not.toHaveBeenCalled();
	});

	// `appendTakeClip` places the clip and saves; a failed save returns null, and the
	// take must still be on the project as an asset rather than lost.
	it("keeps the take as an asset when the append reports no clip", async () => {
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, {
			appendTakeClip: vi.fn(async () => null),
			onImported,
		});

		expect(addAsset).toHaveBeenCalledWith(SCREEN_PATH, expect.stringMatching(/^Take 2 — /));
		expect(useProjectStore.getState().document?.assets).toHaveLength(2);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(1);
		expect(useProjectStore.getState().currentTimeSec).toBe(0);
		expect(onImported).toHaveBeenCalledWith(expect.objectContaining({ appended: false }));
	});

	// No `appendTakeClip` at all: there is no correct length to place the clip at (see
	// the deps doc), so the take stays in the media panel and the log says why.
	it("places no clip and warns when no append was supplied", async () => {
		const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, { onImported });

		expect(warn).toHaveBeenCalledWith(
			"[recording] take added without a clip: no appendTakeClip supplied",
		);
		expect(useProjectStore.getState().document?.timeline.clips).toHaveLength(1);
		expect(onImported).toHaveBeenCalledWith(expect.objectContaining({ appended: false }));
		warn.mockRestore();
	});

	it("appends into a target project that has no clips yet", async () => {
		loadProject.mockImplementationOnce(async (projectId: string) => {
			useProjectStore.setState({
				projectId,
				document: projectDocument(OPEN_PROJECT_ID, "Open project", [
					videoAsset("asset_1", "/recordings/take-1.mp4"),
				]),
				status: "ready",
				error: null,
			});
		});
		const appendTakeClip = vi.fn(async () => {
			const current = useProjectStore.getState().document;
			if (!current) return null;
			useProjectStore.setState({
				document: insertAssetClip(current, 0, {
					id: "clip_1",
					assetId: "asset_2",
					sourceStartSec: 0,
					sourceEndSec: 60,
					origin: "user",
					reason: "Take 2",
				}),
			});
			return "clip_1";
		});
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, { appendTakeClip, onImported });

		expect(appendTakeClip).toHaveBeenCalledWith("asset_2", "Take 2");
		expect(onImported).toHaveBeenCalledWith(
			expect.objectContaining({ takeNumber: 2, appended: true }),
		);
	});

	// Opening a project is not a take: whatever the editor armed before it is spent.
	it("consumes the target once the take is on the project", async () => {
		const api = stubElectronApi(SCREEN_PATH, "system", undefined, {
			targetProjectId: OPEN_PROJECT_ID,
		});

		await importPendingRecording(undefined, { appendTakeClip: vi.fn(async () => "clip_2") });

		expect(api.setCurrentRecordingSession).toHaveBeenCalledWith(null);
	});

	// The editor picks between "Take 2 added to …" and "added to a new project" from these
	// two flags. A project the user opened that holds no takes and whose append failed is
	// neither a new project nor an append — which `takeNumber === 1` could not tell apart.
	it("reports no created project when the append fails in an existing empty project", async () => {
		loadProject.mockImplementationOnce(async (projectId: string) => {
			useProjectStore.setState({
				projectId,
				document: projectDocument(projectId, "Empty project"),
				status: "ready",
				error: null,
			});
		});
		const onImported = vi.fn();
		stubElectronApi(SCREEN_PATH, "system", undefined, { targetProjectId: OPEN_PROJECT_ID });

		await importPendingRecording(undefined, {
			appendTakeClip: async () => null,
			onImported,
		});

		expect(createProject).not.toHaveBeenCalled();
		expect(onImported).toHaveBeenCalledWith({
			projectTitle: "Empty project",
			takeNumber: 1,
			appended: false,
			projectCreated: false,
		});
	});
});

// The whole hand-off, against the real store: stop the recording, land in the
// editor, press Ctrl+Z.
//
// The user has made no edit at this point -- the editor built this project for
// them, unattended, on mount. The seed below used to record itself as an undo
// step because `projectStore.replaceTimeline` hardcoded `{ history: true }` inside
// itself, where the option was invisible to its caller. So a brand-new project
// opened with `past.length === 1`, the first Ctrl+Z restored the state before the
// seed -- an empty timeline -- and `NewEditorShell`'s post-undo persist wrote that
// empty timeline to disk.
describe("what the recording import leaves on the undo stack", () => {
	const PROJECT_ID = "project_imported";
	const SCREEN_PATH = "/recordings/recording-1.webm";

	/** The document the main process actually returns from `addAsset`: an asset with
	 *  no `durationSec` (it stats the file, it does not probe it). */
	function withAsset(): AxcutDocument {
		const doc = createEmptyDocument({ projectId: PROJECT_ID, title: "Recording" });
		return {
			...doc,
			assets: [
				{
					id: "asset_1",
					kind: "video",
					label: "recording-1.webm",
					originalPath: SCREEN_PATH,
					cameraTrack: null,
				},
			],
			project: { ...doc.project, primaryAssetId: "asset_1" },
		};
	}

	beforeEach(() => {
		vi.clearAllMocks();
		consumeFreshRecordingAutoZoomPending();
		useProjectStore.getState().clear();
		useProjectStore.setState(realActions);
		clearHistory();
		bridge.create.mockImplementation(async () => ({
			success: true,
			document: createEmptyDocument({ projectId: PROJECT_ID, title: "Recording" }),
		}));
		bridge.addAsset.mockImplementation(async () => ({ success: true, document: withAsset() }));
		bridge.save.mockImplementation(async (document: unknown) => ({ success: true, document }));
		stubElectronApi(SCREEN_PATH);
	});

	it("acknowledges the exact HUD take only after its measured duration is saved", async () => {
		const reportRecordingOutcome = vi.fn(async () => ({ success: true }));
		Object.assign(window.electronAPI, { reportRecordingOutcome });
		await importPendingRecording();
		expect(reportRecordingOutcome).not.toHaveBeenCalled();
		const loaded = useProjectStore.getState().document as AxcutDocument;
		const measured = replaceTimelineOp(
			{ ...loaded, assets: loaded.assets.map((a) => ({ ...a, durationSec: 12 })) },
			[{ startSec: 0, endSec: 12 }],
			"Measured",
		);
		let release: () => void = () => undefined;
		bridge.save.mockImplementationOnce(async (document: unknown) => {
			await new Promise<void>((resolve) => {
				release = resolve;
			});
			return { success: true, document };
		});
		const saving = useProjectStore.getState().saveDocument(measured, { history: false });
		const ready = maybeSaveFreshRecordingAutoZooms(measured, { enabled: false });
		await Promise.resolve();
		expect(reportRecordingOutcome).not.toHaveBeenCalled();
		release();
		await saving;
		await ready;
		expect(reportRecordingOutcome).toHaveBeenCalledExactlyOnceWith({
			recordingId: 0,
			status: "ready",
			projectId: PROJECT_ID,
		});
		await maybeSaveFreshRecordingAutoZooms(measured);
		expect(reportRecordingOutcome).toHaveBeenCalledTimes(1);
	});

	it("reports an import failure against the originating take", async () => {
		const reportRecordingOutcome = vi.fn(async () => ({ success: true }));
		Object.assign(window.electronAPI, { reportRecordingOutcome });
		bridge.create.mockRejectedValueOnce(new Error("disk full"));
		await expect(importPendingRecording()).rejects.toThrow("disk full");
		expect(reportRecordingOutcome).toHaveBeenCalledExactlyOnceWith({
			recordingId: 0,
			status: "failed",
			message: expect.stringContaining("disk full"),
		});
	});

	it("leaves it empty: the user has not edited anything yet", async () => {
		await importPendingRecording();

		expect(past).toHaveLength(0);
		expect(undo()).toBe(false);
	});

	it.each([
		8.226667, 125.25,
	])("seeds a %s-second native take without browser metadata", async (seconds) => {
		stubElectronApi(SCREEN_PATH, "system", undefined, { screenDurationMs: seconds * 1000 });
		await vi.mocked(probeVideoDuration).withImplementation(
			() =>
				new Promise<number | null>(() => {
					// Simulate a browser probe that never settles.
				}),
			async () => {
				await importPendingRecording();
			},
		);

		expect(probeVideoDuration).not.toHaveBeenCalled();
		const imported = useProjectStore.getState().document;
		expect(imported?.assets[0].durationSec).toBeCloseTo(seconds, 6);
		expect(imported?.timeline.clips).toMatchObject([
			{ assetId: "asset_1", sourceEndSec: seconds, timelineEndSec: seconds },
		]);
		expect(past).toHaveLength(0);
	});

	it.each([
		{ metadata: Infinity, expected: 125.25 },
		{ metadata: 124.5, expected: 124.5 },
	])("seeds $expected seconds when metadata reports $metadata during cleanup", async ({
		metadata,
		expected,
	}) => {
		const api = stubElectronApi(SCREEN_PATH, "system", undefined, { screenDurationMs: 125_250 });
		api.setCurrentRecordingSession.mockImplementationOnce(async () => {
			await runLoadedMetadataWrite(metadata, "asset_1", PROJECT_ID);
			return { success: true };
		});

		await importPendingRecording();

		const imported = useProjectStore.getState().document;
		expect(imported?.assets[0].durationSec).toBe(expected);
		expect(imported?.timeline.clips).toMatchObject([
			{ assetId: "asset_1", sourceEndSec: expected, timelineEndSec: expected },
		]);
		expect(undo()).toBe(false);
	});

	it("seeds an unknown take immediately and corrects it when metadata arrives", async () => {
		await importPendingRecording();

		expect(probeVideoDuration).toHaveBeenCalledTimes(1);
		const loaded = useProjectStore.getState().document as AxcutDocument;
		expect(loaded.assets[0].durationSec).toBeUndefined();
		expect(loaded.timeline.clips).toMatchObject([
			{ assetId: "asset_1", sourceEndSec: PLACEHOLDER_DURATION_SEC },
		]);
		const clipId = loaded.timeline.clips[0].id;
		const probed = documentAfterProbedDuration(loaded, "asset_1", 42, PROJECT_ID);
		if (!probed) throw new Error("Metadata did not update the recording");
		await useProjectStore.getState().saveDocument(probed, { history: false });

		expect(undo()).toBe(false);
		expect(useProjectStore.getState().document?.timeline.clips).toMatchObject([
			{ id: clipId, sourceEndSec: 42, timelineEndSec: 42 },
		]);
	});

	it("reports failure when early unknown metadata is followed by a failed seed save", async () => {
		const api = stubElectronApi(SCREEN_PATH, "system", undefined, { screenDurationMs: 125_250 });
		const reportRecordingOutcome = vi.fn(async () => ({ success: true }));
		Object.assign(window.electronAPI, { reportRecordingOutcome });
		api.setCurrentRecordingSession.mockImplementationOnce(async () => {
			await runLoadedMetadataWrite(Infinity, "asset_1", PROJECT_ID);
			bridge.save.mockRejectedValueOnce(new Error("disk full"));
			return { success: true };
		});

		await expect(importPendingRecording()).rejects.toThrow("Failed to save the recording timeline");
		expect(reportRecordingOutcome).toHaveBeenCalledExactlyOnceWith({
			recordingId: 0,
			status: "failed",
			message: expect.stringContaining("Failed to save the recording timeline"),
		});
		expect(undo()).toBe(false);
	});
});

// A click at `atMs`, in a take whose pointer moves on for 5.5 s more: the click is not its last.
function clickAt(atMs: number, cx: number, cy: number): CursorTelemetryPoint[] {
	return [
		{ timeMs: atMs - 300, cx, cy },
		{ timeMs: atMs, cx, cy, interactionType: "click" },
		{ timeMs: atMs + 300, cx, cy, interactionType: "mouseup" },
		{ timeMs: atMs + 5500, cx: 0.5, cy: 0.5 },
	];
}

const RECORDING_PATH = "C:\\recordings\\rec.mp4";

function documentWithClip(durationSec = 10): AxcutDocument {
	const doc = createEmptyDocument({ projectId: "p_autozoom", title: "Recording" });
	return {
		...doc,
		assets: [
			{
				id: "asset_1",
				kind: "video",
				label: "rec.mp4",
				originalPath: RECORDING_PATH,
				cameraTrack: null,
				durationSec,
			},
		],
		project: { ...doc.project, primaryAssetId: "asset_1" },
		timeline: {
			...doc.timeline,
			clips: [
				{
					id: "clip_1",
					assetId: "asset_1",
					sourceStartSec: 0,
					sourceEndSec: durationSec,
					timelineStartSec: 0,
					timelineEndSec: durationSec,
					wordRefs: [],
					origin: "system",
					reason: "",
				},
			],
		},
	};
}

describe("fresh-recording auto-zoom", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		consumeFreshRecordingAutoZoomPending();
		// Each test starts from the default answer; the ones about the preference set
		// their own. Without this a stubbed "off" leaks into whatever runs next.
		stubRecordingPrefs({ autoZoomEnabled: true });
		useProjectStore.setState({
			projectId: null,
			document: null,
			createProject,
			addAsset,
			replaceTimeline,
		});
	});

	it("marks a successful import as waiting when the document is not ready yet", async () => {
		stubElectronApi("C:\\recordings\\recording-1.mp4");
		await importPendingRecording();
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("does not mark when nothing is waiting", async () => {
		stubElectronApi(null);
		await importPendingRecording();
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	// A system-cursor take writes no `.cursor.json`, so there is never a click to
	// find. Marking it pending anyway armed the hand-off for a take that can never
	// spend it.
	it("does not mark a system-cursor take as waiting", async () => {
		stubElectronApi("C:\\recordings\\recording-1.mp4", "system");
		await importPendingRecording();
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	it("still marks an editable-cursor take from the same import path", async () => {
		stubElectronApi("C:\\recordings\\recording-1.mp4", "editable-overlay");
		await importPendingRecording();
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("applies click zooms once, after duration is known", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const next = await applyPendingFreshRecordingAutoZooms(documentWithClip(), {
			getTelemetry: async () => clickAt(4000, 0.4, 0.6),
			createId: (prefix) => `${prefix}_test`,
		});
		expect(next.zoomRanges).toHaveLength(1);
		expect(next.zoomRanges[0]).toMatchObject({
			startMs: 3500,
			endMs: 5500,
			focusMode: "auto",
		});
		expect(await applyPendingFreshRecordingAutoZooms(next)).toBe(next);
	});

	it("applies click zooms by default without requiring an enabled flag", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const document = documentWithClip();
		const next = await applyPendingFreshRecordingAutoZooms(document, {
			getTelemetry: async () => clickAt(4000, 0.5, 0.5),
			createId: (prefix) => `${prefix}_test`,
		});
		expect(next.zoomRanges).toHaveLength(1);
	});

	// getopenscreen/openscreen#723 — the recording preference is the whole point of the
	// toggle: a take imported with it off must arrive undecorated, and the hand-off must
	// be spent rather than left armed for the next document loaded in this window.
	it("skips the take when the recording preference is off", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		stubRecordingPrefs({ autoZoomEnabled: false });
		const document = documentWithClip();
		const next = await applyPendingFreshRecordingAutoZooms(document, {
			getTelemetry: async () => clickAt(4000, 0.5, 0.5),
		});
		expect(next.zoomRanges).toEqual([]);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	// The invoke is accepted and never answered — the shape `catch` cannot see. Left
	// unbounded this held `freshRecordingAutoZoomSaveChain`, and therefore the metadata
	// write queue awaiting it, for the life of the renderer.
	it("gives up on a prefs read that never settles and applies zooms anyway", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		// Never resolves, never rejects — the invoke the main process simply does not answer.
		stubRecordingPrefsBridge(() => new Promise(() => undefined));
		const next = await applyPendingFreshRecordingAutoZooms(documentWithClip(), {
			prefsTimeoutMs: 10,
			getTelemetry: async () => clickAt(4000, 0.5, 0.5),
			createId: (prefix) => `${prefix}_test`,
		});
		expect(next.zoomRanges).toHaveLength(1);
	});

	// A bridge that is missing or throwing says nothing about what the user chose, and
	// the answer every installation had before the preference existed is "on".
	it("treats an unreadable prefs bridge as on", async () => {
		const broken: Array<PrefsBridge["getRecordingPrefs"]> = [
			undefined,
			() => Promise.reject(new Error("no bridge")),
		];
		for (const getRecordingPrefs of broken) {
			consumeFreshRecordingAutoZoomPending();
			markFreshRecordingAutoZoomPending(RECORDING_PATH);
			stubRecordingPrefsBridge(getRecordingPrefs);
			const next = await applyPendingFreshRecordingAutoZooms(documentWithClip(), {
				getTelemetry: async () => clickAt(4000, 0.5, 0.5),
				createId: (prefix) => `${prefix}_test`,
			});
			expect(next.zoomRanges).toHaveLength(1);
		}
	});

	// The prefs read yields, and the user can open another project before it answers.
	// That project is not the take's: nothing is written to it and the hand-off survives.
	it("leaves a project opened during the prefs read alone, and keeps the hand-off", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const opened = documentWithClip();
		const other = { ...opened, project: { ...opened.project, id: "p_other" } };
		stubRecordingPrefsBridge(async () => {
			useProjectStore.setState({ document: other });
			return { autoZoomEnabled: true };
		});
		const next = await applyPendingFreshRecordingAutoZooms(documentWithClip(), {
			getTelemetry: async () => clickAt(4000, 0.5, 0.5),
			createId: (prefix) => `${prefix}_test`,
		});
		expect(next).toBe(other);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	// The stop handler awaits `writePendingCursorTelemetry` before it publishes the
	// session, so the sidecar is on disk by the time a take can be imported. An empty
	// read is therefore the take's real answer, not a mid-flush one, and leaving the
	// hand-off armed would let it fire on the next document loaded in this window.
	it("consumes the hand-off when the sidecar holds no click", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const document = documentWithClip();
		const first = await applyPendingFreshRecordingAutoZooms(document, {
			enabled: true,
			getTelemetry: async () => [],
		});
		expect(first).toBe(document);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	it("keeps the pending flag when clips are not on the document yet", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const document = createEmptyDocument({ projectId: "p_empty", title: "Recording" });
		const next = await applyPendingFreshRecordingAutoZooms(document, {
			enabled: true,
			getTelemetry: async () => clickAt(4000, 0.5, 0.5),
		});
		expect(next).toBe(document);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("consumes the hand-off when the pointer only moves, never clicks", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const document = documentWithClip();
		const moving = Array.from({ length: 8 }, (_, i) => ({
			timeMs: 1000 + i * 80,
			cx: 0.2 + i * 0.08,
			cy: 0.3,
		}));
		const first = await applyPendingFreshRecordingAutoZooms(document, {
			enabled: true,
			getTelemetry: async () => moving,
		});
		expect(first).toBe(document);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	// The one read that is not an answer: an error says nothing about whether the take
	// has a click, so the hand-off survives it.
	it("keeps pending when telemetry read throws", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const document = documentWithClip();
		const next = await applyPendingFreshRecordingAutoZooms(document, {
			enabled: true,
			getTelemetry: async () => {
				throw new Error("sidecar missing");
			},
		});
		expect(next).toBe(document);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("does not decorate a different project's asset after a leftover pending flag", async () => {
		markFreshRecordingAutoZoomPending("C:\\recordings\\fresh.mp4");
		const other = documentWithClip();
		const next = await applyPendingFreshRecordingAutoZooms(other, {
			enabled: true,
			getTelemetry: async () => clickAt(4000, 0.4, 0.6),
		});
		expect(next).toBe(other);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("does not decorate a later imported clip while the fresh take is still pending", async () => {
		const fresh = documentWithClip();
		const laterPath = "C:\\recordings\\later.mp4";
		const withLater: AxcutDocument = {
			...fresh,
			assets: [
				...fresh.assets,
				{
					id: "asset_later",
					kind: "video",
					label: "later.mp4",
					originalPath: laterPath,
					cameraTrack: null,
					durationSec: 10,
				},
			],
			timeline: {
				...fresh.timeline,
				clips: [
					...fresh.timeline.clips,
					{
						id: "clip_later",
						assetId: "asset_later",
						sourceStartSec: 0,
						sourceEndSec: 10,
						timelineStartSec: 10,
						timelineEndSec: 20,
						wordRefs: [],
						origin: "system",
						reason: "",
					},
				],
			},
		};
		markFreshRecordingAutoZoomPending(fresh.assets[0].originalPath);
		const next = await applyPendingFreshRecordingAutoZooms(withLater, {
			enabled: true,
			getTelemetry: async (videoPath) => (videoPath === laterPath ? clickAt(14000, 0.4, 0.6) : []),
			createId: (prefix) => `${prefix}_later`,
		});
		// The point of the test: the later clip's click is not read at all, so the fresh
		// take is never decorated with another asset's telemetry. Its own sidecar was
		// empty, which is a real answer, so the hand-off is spent either way.
		expect(next).toBe(withLater);
		expect(next.zoomRanges).toEqual([]);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	it("waits for a probed asset duration before generating zooms", async () => {
		markFreshRecordingAutoZoomPending(RECORDING_PATH);
		const placeholder = documentWithClip(60);
		placeholder.assets[0].durationSec = undefined;
		const first = await applyPendingFreshRecordingAutoZooms(placeholder, {
			enabled: true,
			getTelemetry: async () => clickAt(4000, 0.4, 0.6),
		});
		expect(first).toBe(placeholder);
		expect(first.zoomRanges).toEqual([]);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});

	it("appends to the store document after telemetry, not the caller's snapshot", async () => {
		const stale = documentWithClip(90);
		const trimmed = {
			...stale,
			timeline: {
				...stale.timeline,
				clips: [
					{
						...stale.timeline.clips[0],
						sourceEndSec: 80,
						timelineEndSec: 80,
					},
				],
			},
		};
		let release!: () => void;
		const gate = new Promise<void>((resolve) => {
			release = resolve;
		});
		markFreshRecordingAutoZoomPending(stale.assets[0].originalPath);
		useProjectStore.setState({ document: stale });
		const pending = applyPendingFreshRecordingAutoZooms(stale, {
			enabled: true,
			getTelemetry: async () => {
				await gate;
				return clickAt(4000, 0.4, 0.6);
			},
			createId: (prefix) => `${prefix}_live`,
		});
		useProjectStore.setState({ document: trimmed });
		release();
		const next = await pending;
		expect(next.timeline.clips[0].sourceEndSec).toBe(80);
		expect(next.zoomRanges).toHaveLength(1);
	});

	it("does not re-apply after a successful save once the user removes the zooms", async () => {
		const document = documentWithClip();
		const saveDocument = vi.fn(async (next: AxcutDocument) => {
			useProjectStore.setState({ document: next });
			return true;
		});
		useProjectStore.setState({
			document,
			saveDocument,
		});
		markFreshRecordingAutoZoomPending(document.assets[0].originalPath);
		await expect(
			maybeSaveFreshRecordingAutoZooms(document, {
				enabled: true,
				getTelemetry: async () => clickAt(4000, 0.4, 0.6),
				createId: (prefix) => `${prefix}_once`,
			}),
		).resolves.toBe(true);
		expect(useProjectStore.getState().document?.zoomRanges).toHaveLength(1);

		const cleared = {
			...useProjectStore.getState().document,
			zoomRanges: [],
		} as AxcutDocument;
		useProjectStore.setState({ document: cleared });
		await expect(
			maybeSaveFreshRecordingAutoZooms(cleared, {
				enabled: true,
				getTelemetry: async () => clickAt(4000, 0.4, 0.6),
			}),
		).resolves.toBe(false);
		expect(useProjectStore.getState().document?.zoomRanges).toEqual([]);
	});

	it("does not overwrite an in-flight user save with stale zooms", async () => {
		const stale = documentWithClip(90);
		const trimmed = {
			...stale,
			timeline: {
				...stale.timeline,
				clips: [
					{
						...stale.timeline.clips[0],
						sourceEndSec: 80,
						timelineEndSec: 80,
					},
				],
			},
		};
		let releaseUserSave!: () => void;
		const userSaveGate = new Promise<void>((resolve) => {
			releaseUserSave = resolve;
		});
		let releaseTelemetry!: () => void;
		const telemetryGate = new Promise<void>((resolve) => {
			releaseTelemetry = resolve;
		});
		let saveCalls = 0;
		bridge.save.mockImplementation(async (document: unknown) => {
			saveCalls += 1;
			if (saveCalls === 1) await userSaveGate;
			return { success: true, document };
		});
		useProjectStore.setState({
			document: stale,
			saveDocument: realActions.saveDocument,
		});
		markFreshRecordingAutoZoomPending(stale.assets[0].originalPath);
		const userSave = useProjectStore.getState().saveDocument(trimmed, { history: true });
		const autoZoom = maybeSaveFreshRecordingAutoZooms(stale, {
			enabled: true,
			getTelemetry: async () => {
				await telemetryGate;
				return clickAt(4000, 0.4, 0.6);
			},
			createId: (prefix) => `${prefix}_race`,
		});
		releaseTelemetry();
		releaseUserSave();
		await expect(userSave).resolves.toBe(true);
		await expect(autoZoom).resolves.toBe(true);
		const stored = useProjectStore.getState().document;
		expect(stored?.timeline.clips[0].sourceEndSec).toBe(80);
		expect(stored?.zoomRanges).toHaveLength(1);
	});

	// Contention is never a rebase: writing the snapshot this attempt built from would
	// take the user's trim with it. The attempt is dropped whole and repeated once, from
	// scratch, after `waitForDocumentSaves` has seen that writer finish -- so the zooms
	// land ON the trim rather than over it.
	it("re-collects from scratch when a user save lands mid-attempt", async () => {
		const stale = documentWithClip(90);
		const trimmed = {
			...stale,
			timeline: {
				...stale.timeline,
				clips: [{ ...stale.timeline.clips[0], sourceEndSec: 80, timelineEndSec: 80 }],
			},
		};
		bridge.save.mockImplementation(async (document: unknown) => ({ success: true, document }));
		useProjectStore.setState({ document: stale, saveDocument: realActions.saveDocument });
		markFreshRecordingAutoZoomPending(stale.assets[0].originalPath);
		let userSaveLanded = false;

		const result = await maybeSaveFreshRecordingAutoZooms(stale, {
			enabled: true,
			// Runs between the two `waitForDocumentSaves` calls, which is exactly the
			// window a rebase would have gone through. The save fires ONCE: if it
			// fired again on a second suggestion pass, a rebasing implementation
			// would bail on the newer write instead of on the contention itself, and
			// this test would pass against the behaviour it exists to rule out.
			getTelemetry: async () => {
				if (!userSaveLanded) {
					userSaveLanded = true;
					await useProjectStore.getState().saveDocument(trimmed, { history: true });
				}
				return clickAt(4000, 0.4, 0.6);
			},
			createId: (prefix) => `${prefix}_contended`,
		});

		expect(result).toBe(true);
		const stored = useProjectStore.getState().document;
		// The user's trim survived, and the zooms sit on top of it.
		expect(stored?.timeline.clips[0].sourceEndSec).toBe(80);
		expect(stored?.zoomRanges).toHaveLength(1);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});

	it("keeps pending when a later user save wipes zooms before they settle", async () => {
		const stale = documentWithClip(90);
		const trimmed = {
			...stale,
			timeline: {
				...stale.timeline,
				clips: [
					{
						...stale.timeline.clips[0],
						sourceEndSec: 80,
						timelineEndSec: 80,
					},
				],
			},
		};
		let releaseAutoZoomIpc!: () => void;
		const autoZoomIpcGate = new Promise<void>((resolve) => {
			releaseAutoZoomIpc = resolve;
		});
		let releaseUserIpc!: () => void;
		const userIpcGate = new Promise<void>((resolve) => {
			releaseUserIpc = resolve;
		});
		let autoZoomStarted!: () => void;
		const autoZoomStartedGate = new Promise<void>((resolve) => {
			autoZoomStarted = resolve;
		});
		let userStarted!: () => void;
		const userStartedGate = new Promise<void>((resolve) => {
			userStarted = resolve;
		});
		let saveCalls = 0;
		bridge.save.mockImplementation(async (document: unknown) => {
			saveCalls += 1;
			if (saveCalls === 1) {
				autoZoomStarted();
				await autoZoomIpcGate;
			} else {
				userStarted();
				await userIpcGate;
			}
			return { success: true, document };
		});
		useProjectStore.setState({
			document: stale,
			saveDocument: realActions.saveDocument,
		});
		markFreshRecordingAutoZoomPending(stale.assets[0].originalPath);
		const autoZoom = maybeSaveFreshRecordingAutoZooms(stale, {
			enabled: true,
			getTelemetry: async () => clickAt(4000, 0.4, 0.6),
			createId: (prefix) => `${prefix}_after`,
		});
		await autoZoomStartedGate;
		const userSave = useProjectStore.getState().saveDocument(trimmed, { history: true });
		await userStartedGate;
		releaseAutoZoomIpc();
		releaseUserIpc();
		await expect(userSave).resolves.toBe(true);
		await expect(autoZoom).resolves.toBe(true);
		const wiped = useProjectStore.getState().document;
		expect(wiped?.timeline.clips[0].sourceEndSec).toBe(80);
		expect(wiped?.zoomRanges).toEqual([]);

		await expect(
			maybeSaveFreshRecordingAutoZooms(wiped as AxcutDocument, {
				enabled: true,
				getTelemetry: async () => clickAt(4000, 0.4, 0.6),
				createId: (prefix) => `${prefix}_rebase`,
			}),
		).resolves.toBe(true);
		const recovered = useProjectStore.getState().document;
		expect(recovered?.timeline.clips[0].sourceEndSec).toBe(80);
		expect(recovered?.zoomRanges).toHaveLength(1);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(false);
	});
	// Waiting on somebody else's write is only half of it: this path's OWN write
	// can hang too. `saveDocument` never rejects, so a main process that stops
	// answering leaves the await pending forever — inside the shared chain, which
	// then takes every retry down with it.
	//
	// LAST in this file on purpose: the abandoned save is never released, so it
	// leaves the in-flight counter raised for anything that runs after it.
	it("gives up on a write that never answers, and leaves the chain usable", async () => {
		const doc = documentWithClip(90);
		bridge.save.mockReturnValue(new Promise(() => undefined));
		useProjectStore.setState({ document: doc, saveDocument: realActions.saveDocument });
		markFreshRecordingAutoZoomPending(doc.assets[0].originalPath);

		await expect(
			maybeSaveFreshRecordingAutoZooms(doc, {
				enabled: true,
				getTelemetry: async () => clickAt(4000, 0.4, 0.6),
				createId: (prefix) => `${prefix}_stuck`,
				saveTimeoutMs: 10,
				waitTimeoutMs: 10,
			}),
		).resolves.toBe(false);
		// Nothing was written, and the attempt is still owed.
		expect(useProjectStore.getState().document?.zoomRanges).toEqual([]);

		// The chain let go: a later attempt runs instead of queueing behind a promise
		// that is never coming back. (The abandoned save still holds the in-flight
		// counter, so this one waits out its own deadline rather than resolving idle
		// — which is the point: degraded, not wedged.)
		bridge.save.mockImplementation(async (document: unknown) => ({ success: true, document }));
		await expect(
			maybeSaveFreshRecordingAutoZooms(doc, {
				enabled: true,
				getTelemetry: async () => clickAt(4000, 0.4, 0.6),
				createId: (prefix) => `${prefix}_after`,
				saveTimeoutMs: 1_000,
				waitTimeoutMs: 10,
			}),
		).resolves.toBe(false);
		expect(consumeFreshRecordingAutoZoomPending()).toBe(true);
	});
});
