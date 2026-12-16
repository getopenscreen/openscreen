import { describe, expect, it } from "vitest";
import { type RecordingHotkeyRouteContext, routeRecordingHotkey } from "./recordingHotkeys";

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
