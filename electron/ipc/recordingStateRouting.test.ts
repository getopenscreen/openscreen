// Every start and stop of a take reaches the MCP recorder.
//
// The native capture paths start and stop in the main process and used to call
// `onRecordingStateChange` themselves, so only the browser path's `set-recording-state`
// told the in-app MCP recorder a take had started. On Windows native capture, an MCP
// `startRecording` then waited out its 120 s on a take already running.
//
// The fix routes every path through `setAppRecording` in handlers.ts. The scan below is
// syntactic, like macSpaces.test.ts: registerIpcHandlers needs all of Electron to run.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const source = fs.readFileSync(
	path.join(path.dirname(fileURLToPath(import.meta.url)), "handlers.ts"),
	"utf8",
);

/** The text of the `ipcMain.handle` registered for `channel`, up to the next one. */
function handlerBody(channel: string): string {
	const start = source.indexOf(`"${channel}"`);
	expect(start, `no handler for ${channel}`).toBeGreaterThan(-1);
	const end = source.indexOf("ipcMain.handle(", start);
	return source.slice(start, end === -1 ? undefined : end);
}

const count = (pattern: RegExp) => source.match(pattern)?.length ?? 0;

describe("recording state routing", () => {
	it("changes the recording state in setAppRecording only", () => {
		expect(count(/onRecordingStateChange(\?\.)?\(/g)).toBe(1);
		expect(count(/mcpAppRecorder\.recordingChanged\(/g)).toBe(1);
		expect(count(/(?<!let )\bappRecording = /g)).toBe(1);
		const setter = source.slice(source.indexOf("const setAppRecording"));
		const body = setter.slice(0, setter.indexOf("};"));
		expect(body).toContain("appRecording = recording");
		expect(body).toContain("mcpAppRecorder.recordingChanged(recording, recordingId)");
		expect(body).toContain("onRecordingStateChange?.(recording, sourceName, preparing)");
	});

	it.each(["windows", "mac", "linux"])("a native %s start and stop notify it", (platform) => {
		expect(handlerBody(`start-native-${platform}-recording`)).toContain("setAppRecording(true");
		expect(handlerBody(`stop-native-${platform}-recording`)).toContain("setAppRecording(false");
	});

	it("keeps the previous macOS capture registered for a salvage retry", () => {
		const stop = handlerBody("stop-native-mac-recording");
		expect(stop).toContain("const retryable = salvage?.retryable === true");
		expect(stop).toContain("retrySalvage = retryable && !releaseAfterRetry");
		expect(stop).toContain("const released = retryable && releaseAfterRetry");
		const cleanup = stop.slice(stop.indexOf("} finally {"));
		const guard = cleanup.indexOf("if (!retrySalvage) {");
		expect(guard).toBeGreaterThan(cleanup.indexOf("nativeMacStopInFlight = false"));
		const reset = cleanup.slice(guard, cleanup.indexOf("}", guard));
		expect(reset).toContain("nativeMacCaptureProcess = null");
		expect(reset).toContain("nativeMacCaptureTargetPath = null");
		const start = handlerBody("start-native-mac-recording");
		expect(start).toMatch(/nativeMacStopInFlight,\s+stopNativeMacRecording,/);
		expect(start.indexOf("finishExitedNativeMacCaptureBeforeStart(")).toBeLessThan(
			start.indexOf("fs.lstat(outputPath)"),
		);
		expect(start).not.toContain("nativeRecordingWarning = null");
	});

	it("hands off the measured video duration from a completed or recovered macOS capture", () => {
		const stop = handlerBody("stop-native-mac-recording");
		expect(stop).toContain("await inspectNativeMacCapture(screenVideoPath)");
		expect(stop).toContain("durationMs = inspection.durationSec * 1000");
		expect(stop).toContain("durationMs = salvage.durationSec * 1000");
		const session = stop.slice(stop.indexOf("const session: RecordingSession"));
		expect(session.split("setCurrentRecordingSessionState(session)")[0]).toContain(
			"{ screenDurationMs: durationMs }",
		);
	});

	it("a take's outcome is accepted from the main window only, before anything else", () => {
		const body = handlerBody("recording-outcome");
		const guard = body.indexOf(
			"if (event.sender !== getMainWindow()?.webContents) return { success: false };",
		);
		expect(guard).toBeGreaterThan(-1);
		expect(guard).toBeLessThan(body.indexOf("recordingOutcomeSchema"));
		expect(guard).toBeLessThan(body.indexOf("recordingCompletion."));
	});

	it("the browser path notifies it", () => {
		expect(handlerBody("set-recording-state")).toContain("setAppRecording(recording");
	});

	it("defers camera preview disposal when an earlier before-quit listener holds the quit", () => {
		expect(source).toMatch(
			/app\.on\("before-quit",\s*\(event\)\s*=>\s*\{\s*if\s*\(!event\.defaultPrevented\)\s*cameraPreview\.dispose\(\);\s*\}\);/,
		);
	});
});
