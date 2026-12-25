import { describe, expect, it, vi } from "vitest";
import {
	createRecordingHotkeyDeliverer,
	type RecordingHotkeyRouteContext,
	type RecordingHotkeyWindowLike,
	routeRecordingHotkey,
} from "./recordingHotkeys";

const baseHudContext: RecordingHotkeyRouteContext = {
	isRecording: false,
	recordingStartPending: false,
	hasMainWindow: true,
	mainWindowIsEditor: false,
	editorHasUnsavedChanges: false,
	windowsUpdatePending: false,
};

describe("routeRecordingHotkey", () => {
	it("routes start to the HUD when idle", () => {
		expect(routeRecordingHotkey("start", baseHudContext)).toEqual({
			kind: "send-to-hud",
			action: "start",
		});
	});

	it("ignores start when already recording, starting, or waiting on an update", () => {
		expect(routeRecordingHotkey("start", { ...baseHudContext, isRecording: true })).toEqual({
			kind: "ignore",
		});
		expect(
			routeRecordingHotkey("start", { ...baseHudContext, recordingStartPending: true }),
		).toEqual({ kind: "ignore" });
		expect(
			routeRecordingHotkey("start", { ...baseHudContext, windowsUpdatePending: true }),
		).toEqual({ kind: "ignore" });
	});

	it("creates the HUD when start fires with no main window", () => {
		expect(routeRecordingHotkey("start", { ...baseHudContext, hasMainWindow: false })).toEqual({
			kind: "create-hud-and-start",
		});
	});

	it("switches straight to the HUD when start fires over a clean editor", () => {
		expect(
			routeRecordingHotkey("start", {
				...baseHudContext,
				mainWindowIsEditor: true,
				editorHasUnsavedChanges: false,
			}),
		).toEqual({ kind: "switch-editor-to-hud-and-start" });
	});

	it("prompts the editor when start fires with unsaved changes", () => {
		expect(
			routeRecordingHotkey("start", {
				...baseHudContext,
				mainWindowIsEditor: true,
				editorHasUnsavedChanges: true,
			}),
		).toEqual({ kind: "prompt-editor-start" });
	});

	it("routes pause, resume, and stop only to the HUD window", () => {
		for (const action of ["pause", "resume", "stop"] as const) {
			expect(routeRecordingHotkey(action, { ...baseHudContext, isRecording: true })).toEqual({
				kind: "send-to-hud",
				action,
			});
			expect(routeRecordingHotkey(action, { ...baseHudContext, mainWindowIsEditor: true })).toEqual(
				{ kind: "ignore" },
			);
			expect(routeRecordingHotkey(action, { ...baseHudContext, hasMainWindow: false })).toEqual({
				kind: "ignore",
			});
		}
	});
});

function createFakeHotkeyWindow(id: number) {
	let destroyed = false;
	const send = vi.fn();
	const destroyedListeners: Array<() => void> = [];
	const navListeners: Array<(details: { isSameDocument: boolean; isMainFrame: boolean }) => void> =
		[];

	const win: RecordingHotkeyWindowLike = {
		isDestroyed: () => destroyed,
		webContents: {
			id,
			isDestroyed: () => destroyed,
			send,
			once: (_event, listener) => {
				destroyedListeners.push(listener);
			},
			on: (_event, listener) => {
				navListeners.push(listener);
			},
		},
	};

	return {
		win,
		send,
		navigate: (isMainFrame: boolean, isSameDocument: boolean) => {
			for (const listener of navListeners) {
				listener({ isMainFrame, isSameDocument });
			}
		},
		destroy: () => {
			destroyed = true;
			for (const listener of destroyedListeners.splice(0)) {
				listener();
			}
		},
	};
}

describe("createRecordingHotkeyDeliverer", () => {
	it("buffers dispatches until the renderer signals recording-hotkey-ready", () => {
		const deliverer = createRecordingHotkeyDeliverer();
		const fake = createFakeHotkeyWindow(10);

		deliverer.send(fake.win, "start");
		expect(fake.send).not.toHaveBeenCalled();

		deliverer.markReady(fake.win.webContents);
		expect(fake.send).toHaveBeenCalledTimes(1);
		expect(fake.send).toHaveBeenCalledWith("recording-hotkey-action", "start");

		// Subsequent dispatches deliver immediately once ready.
		deliverer.send(fake.win, "pause");
		expect(fake.send).toHaveBeenCalledTimes(2);
		expect(fake.send).toHaveBeenLastCalledWith("recording-hotkey-action", "pause");
	});

	it("resets readiness on main-frame reload but ignores in-place navigation", () => {
		const deliverer = createRecordingHotkeyDeliverer();
		const fake = createFakeHotkeyWindow(11);

		deliverer.markReady(fake.win.webContents);
		fake.navigate(true, true); // hash / in-place
		deliverer.send(fake.win, "start");
		expect(fake.send).toHaveBeenCalledTimes(1);

		// Real main-frame reload clears readiness until the new page mounts.
		fake.navigate(true, false);
		deliverer.send(fake.win, "stop");
		expect(fake.send).toHaveBeenCalledTimes(1);

		deliverer.markReady(fake.win.webContents);
		expect(fake.send).toHaveBeenCalledTimes(2);
		expect(fake.send).toHaveBeenLastCalledWith("recording-hotkey-action", "stop");
	});

	it("drops queued actions when the window is destroyed before becoming ready", () => {
		const deliverer = createRecordingHotkeyDeliverer();
		const fake = createFakeHotkeyWindow(12);

		deliverer.send(fake.win, "start");
		fake.destroy();
		deliverer.markReady(fake.win.webContents);
		expect(fake.send).not.toHaveBeenCalled();
	});

	it("keeps a queued Start when idle Pause or Resume arrives before readiness, and cancels on Stop", () => {
		const deliverer = createRecordingHotkeyDeliverer();
		const fakePause = createFakeHotkeyWindow(13);

		deliverer.send(fakePause.win, "start");
		deliverer.send(fakePause.win, "pause");
		deliverer.send(fakePause.win, "resume");
		deliverer.markReady(fakePause.win.webContents);

		expect(fakePause.send).toHaveBeenCalledTimes(1);
		expect(fakePause.send).toHaveBeenCalledWith("recording-hotkey-action", "start");

		const fakeStop = createFakeHotkeyWindow(14);
		deliverer.send(fakeStop.win, "start");
		deliverer.send(fakeStop.win, "stop");
		deliverer.markReady(fakeStop.win.webContents);

		expect(fakeStop.send).not.toHaveBeenCalled();
	});
});
