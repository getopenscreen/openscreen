// The in-app recorder against stand-ins for the app: the HUD's signals are called by
// hand, and the editor is a document behind a revision.

import path from "node:path";
import { describe, expect, it, vi } from "vitest";
import {
	type AxcutDocument,
	createEmptyDocument,
	documentSchema,
} from "../../src/lib/ai-edition/schema";
import {
	type AppRecorderDeps,
	createAppRecorder,
	pickTakePrefs,
	type TakePrefs,
	takePrefs,
} from "./app-recorder";
import { NO_WEBCAM_PICTURE } from "./media-tools";
import type { McpApplyResult } from "./openscreen-mcp-server";

const VIDEO = path.resolve("recordings", "take.webm");
const FAST = { startMs: 200, saveMs: 200, openMs: 400, pollMs: 5, settleMs: 20 };
const REQUEST = {
	displayIndex: 0,
	windowTitle: "My App",
	mic: false,
	micDevice: null,
	systemAudio: false,
	camera: false,
	cameraDevice: null,
	cursorMode: "editable-overlay" as const,
};

/** The editor's project for the take: `clipEndSec` 60 is the placeholder it starts with. */
function takeDocument(clipEndSec: number, zooms = 0): AxcutDocument {
	const base = createEmptyDocument({ title: "Recording 1", projectId: "proj_take" });
	return documentSchema.parse({
		...base,
		project: { ...base.project, primaryAssetId: "asset_1" },
		assets: [{ id: "asset_1", kind: "video", label: "take", originalPath: VIDEO, durationSec: 12 }],
		timeline: {
			...base.timeline,
			clips: [
				{
					id: "clip_1",
					assetId: "asset_1",
					sourceStartSec: 0,
					sourceEndSec: clipEndSec,
					timelineStartSec: 0,
					timelineEndSec: clipEndSec,
					wordRefs: [],
					origin: "user",
					reason: "",
				},
			],
		},
		zoomRanges: Array.from({ length: zooms }, (_, i) => ({
			id: `zoom_${i}`,
			startMs: 3_000 + i * 4_000,
			endMs: 5_000 + i * 4_000,
			clipId: "clip_1",
			sourceStartSec: 3 + i * 4,
			sourceEndSec: 5 + i * 4,
			depth: 3,
			focus: { cx: 0.5, cy: 0.5 },
			focusMode: "manual",
			source: "manual",
		})),
	});
}

function setup(overrides: Partial<AppRecorderDeps> = {}) {
	const calls: string[] = [];
	const editor = {
		document: null as AxcutDocument | null,
		revision: 0,
		applied: [] as AxcutDocument[],
	};
	const recorder = createAppRecorder({
		isRecording: () => false,
		editorHasUnsavedChanges: () => false,
		prepare: async (request) => {
			calls.push(`prepare ${request.windowTitle}`);
			return () => calls.push("restore");
		},
		startTake: () => calls.push("startTake"),
		stopTake: () => calls.push("stopTake"),
		host: {
			snapshot: async () =>
				editor.document ? { document: editor.document, revision: editor.revision } : null,
			apply: async (document, revision): Promise<McpApplyResult> => {
				if (revision !== editor.revision) return "conflict";
				editor.applied.push(document);
				editor.document = document;
				editor.revision++;
				return "applied";
			},
		},
		timing: FAST,
		...overrides,
	});
	return { recorder, calls, editor };
}

/** A take started as the app would: the HUD reports it recording once it was handed over. */
async function started(
	recorder: ReturnType<typeof setup>["recorder"],
	calls: string[],
	request = REQUEST,
) {
	const handedOver = calls.filter((call) => call === "startTake").length;
	const starting = recorder.start(request);
	while (calls.filter((call) => call === "startTake").length === handedOver) {
		await new Promise((resolve) => setTimeout(resolve, 1));
	}
	recorder.recordingChanged(true);
	return starting;
}

describe("an MCP take in the app", () => {
	it("restores settings and permits retry when the handoff rejects a take", async () => {
		const startTake = vi.fn().mockImplementationOnce(() => {
			throw new Error("A Windows update is pending");
		});
		const { recorder, calls } = setup({ startTake });
		await expect(recorder.start(REQUEST)).rejects.toThrow("Windows update is pending");
		expect(calls).toEqual(["prepare My App", "restore"]);
		const retry = recorder.start(REQUEST);
		await vi.waitFor(() => expect(startTake).toHaveBeenCalledTimes(2));
		recorder.recordingChanged(true);
		expect((await retry).startedAt).toBeGreaterThan(0);
	});

	it("goes through the recording bar, and hands back the project the editor opened", async () => {
		const { recorder, calls, editor } = setup();
		const starting = recorder.start(REQUEST);
		await new Promise((resolve) => setTimeout(resolve, 5));
		expect(calls).toEqual(["prepare My App", "startTake"]);
		recorder.recordingChanged(true);
		const take = await starting;
		expect(take.startedAt).toBeGreaterThan(0);

		const stopping = take.stop("Demo");
		expect(calls.at(-1)).toBe("stopTake");
		recorder.recordingChanged(false);
		// The take is captured: the user's settings are back before it saves.
		expect(calls.at(-1)).toBe("restore");
		recorder.takeSaved(VIDEO);
		// The editor lays it out in steps: first the placeholder clip, then the measured one.
		editor.document = takeDocument(60);
		await new Promise((resolve) => setTimeout(resolve, 40));
		editor.document = takeDocument(12, 2);
		editor.revision = 3;

		expect(await stopping).toEqual({
			projectId: "proj_take",
			videoPath: VIDEO,
			durationSec: 12,
			autoZooms: 2,
		});
		// The title, through the editor like any change to the open project.
		expect(editor.applied.map((document) => document.project.title)).toEqual(["Demo"]);
		expect(calls.filter((call) => call === "restore")).toHaveLength(1);
	});

	it("returns a take the user stopped by hand, without pressing Stop again", async () => {
		const { recorder, calls, editor } = setup();
		const take = await started(recorder, calls);
		recorder.recordingChanged(false);
		recorder.takeSaved(VIDEO);
		editor.document = takeDocument(12);
		const recorded = await take.stop(undefined);
		expect(recorded.projectId).toBe("proj_take");
		expect(calls).not.toContain("stopTake");
		expect(editor.applied).toEqual([]);
	});

	it("reports the saved cursor mode and warns when the app falls back", async () => {
		const { recorder, editor } = setup();
		const starting = recorder.start({ ...REQUEST, cursorMode: "editable-overlay" });
		await new Promise((resolve) => setTimeout(resolve, 5));
		recorder.recordingChanged(true, 7);
		const take = await starting;
		recorder.recordingChanged(false, 7);
		expect(recorder.takeSaved("/other.mp4", "editable-overlay", 8)).toBeUndefined();
		expect(recorder.takeSaved(VIDEO, "system", 7)).toContain('recorded with "system"');
		editor.document = takeDocument(12);
		expect(await take.stop(undefined)).toMatchObject({
			cursorCaptureMode: "system",
			warnings: ['Requested cursor mode "editable-overlay", but recorded with "system" instead.'],
		});
	});

	it("releases only the client take whose app lifecycle finished", async () => {
		const { recorder, calls } = setup();
		const starting = recorder.start(REQUEST);
		await new Promise((resolve) => setTimeout(resolve, 5));
		recorder.recordingChanged(true, 7);
		await starting;
		recorder.recordingFinished(6);
		await expect(recorder.start(REQUEST)).rejects.toThrow("already recording");
		recorder.recordingChanged(false, 7);
		recorder.recordingFinished(7);
		expect(calls.filter((call) => call === "restore")).toHaveLength(1);
		await expect(started(recorder, calls)).resolves.toBeDefined();
	});

	it("refuses a take while one records, or while the editor holds unsaved changes", async () => {
		const busy = setup({ isRecording: () => true });
		await expect(busy.recorder.start(REQUEST)).rejects.toThrow("already recording");
		const unsaved = setup({ editorHasUnsavedChanges: () => true });
		await expect(unsaved.recorder.start(REQUEST)).rejects.toThrow("not saved");
		expect([...busy.calls, ...unsaved.calls]).toEqual([]);
	});

	it("gives up on a take that never starts, puts the settings back, and leaves a late one to the user", async () => {
		const { recorder, calls } = setup();
		await expect(recorder.start(REQUEST)).rejects.toThrow("had not started");
		expect(calls).toEqual(["prepare My App", "startTake", "restore"]);
		// The user's own take, started from the bar afterwards: nothing here claims it.
		recorder.recordingChanged(true);
		recorder.recordingChanged(false);
		expect(calls).toHaveLength(3);
		// And the next client take may start.
		await expect(started(recorder, calls)).resolves.toMatchObject({
			startedAt: expect.any(Number),
		});
	});

	it("says where the take is when the editor never opens it", async () => {
		const { recorder, calls } = setup();
		const take = await started(recorder, calls);
		recorder.recordingChanged(false);
		recorder.takeSaved(VIDEO);
		await expect(take.stop(undefined)).rejects.toThrow(`saved to ${VIDEO}`);
	});

	it("says so when the webcam asked for recorded no picture", async () => {
		const { recorder, calls, editor } = setup();
		const take = await started(recorder, calls, { ...REQUEST, camera: true });
		recorder.recordingChanged(false);
		recorder.takeSaved(VIDEO);
		editor.document = takeDocument(12);
		expect((await take.stop(undefined)).warnings).toEqual([NO_WEBCAM_PICTURE]);
	});

	it("fails a take the bar never hands over", async () => {
		const { recorder, calls } = setup();
		const take = await started(recorder, calls);
		await expect(take.stop(undefined)).rejects.toThrow("The recording failed");
		// Released: the next take may start.
		await expect(started(recorder, calls)).resolves.toBeDefined();
	});
});

describe("the recording bar's settings for a client's take", () => {
	const USER_CAMERA = { camDeviceId: "cam-streamcam", camDeviceName: "Logitech StreamCam" };
	const listed = {
		displays: [],
		windows: [],
		microphones: [{ label: "USB Mic", deviceId: "mic-1" }],
		microphoneLabelsUnavailable: false,
		cameras: [{ label: "Logitech BRIO", deviceId: "cam-1" }],
		cameraLabelsUnavailable: false,
	};

	it("records the camera and the cursor mode asked for, a named device by its id and name", () => {
		expect(
			takePrefs(
				{ ...REQUEST, mic: true, camera: true, cameraDevice: "brio", cursorMode: "system" },
				listed,
				USER_CAMERA,
			),
		).toEqual({
			micEnabled: true,
			micDeviceId: null,
			micDeviceName: null,
			camEnabled: true,
			camDeviceId: "cam-1",
			camDeviceName: "Logitech BRIO",
			systemAudioEnabled: false,
			cursorCaptureMode: "system",
		});
	});

	it("records the user's own camera when none is named, not the first one listed", () => {
		expect(takePrefs({ ...REQUEST, camera: true }, listed, USER_CAMERA)).toMatchObject({
			camEnabled: true,
			camDeviceId: "cam-streamcam",
			camDeviceName: "Logitech StreamCam",
		});
	});

	it("turns off what the request leaves out, the user's camera included", () => {
		expect(takePrefs(REQUEST, null, USER_CAMERA)).toMatchObject({
			micEnabled: false,
			camEnabled: false,
		});
	});

	it("refuses a device no listed name contains", () => {
		expect(() =>
			takePrefs({ ...REQUEST, camera: true, cameraDevice: "Facetime" }, listed, USER_CAMERA),
		).toThrow(`No camera's name contains "Facetime"`);
		expect(() =>
			takePrefs({ ...REQUEST, mic: true, micDevice: "Yeti" }, null, USER_CAMERA),
		).toThrow("No microphone's name");
	});

	it("puts back exactly the settings a take changes", () => {
		const user: TakePrefs & { hideDesktopIcons: boolean } = {
			...takePrefs({ ...REQUEST, camera: true }, null, USER_CAMERA),
			hideDesktopIcons: true,
		};
		expect(pickTakePrefs(user)).toEqual(takePrefs({ ...REQUEST, camera: true }, null, USER_CAMERA));
	});
});
