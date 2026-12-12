import fs from "node:fs";
import path from "node:path";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import {
	compactCursorTelemetryPauseRanges,
	finalizeSampledCursorTelemetry,
} from "../native-bridge/cursor/recording/cursorPauseRanges";
import { decideX11PointerFallback } from "../native-bridge/cursor/recording/x11PointerFallback";

const source = fs.readFileSync(new URL("./handlers.ts", import.meta.url), "utf8");

function execute(code: string, context: object) {
	runInNewContext(
		ts.transpileModule(code, {
			compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
		}).outputText,
		context,
	);
}

describe("native Linux fallback timing", () => {
	// Runs the real startCursorRecording / gate / stopCursorRecording source under fake timers.
	function gateFixture(helper: { samples?: number; mode?: string; paused?: boolean } = {}) {
		const start = source.indexOf("async function startCursorRecording(");
		const end = source.indexOf("\nasync function writePendingCursorTelemetry", start);
		expect(start).toBeGreaterThan(-1);
		expect(end).toBeGreaterThan(start);
		const sampler = { start: vi.fn(async () => undefined), stop: vi.fn(async () => null) };
		const create = vi.fn((_options: { startTimeMs?: number }) => sampler);
		const session = {
			cursorStartTimeMs: 1000,
			helperCursorSampleCount: helper.samples ?? 0,
			cursorMode: helper.mode ?? "metadata",
			isPaused: helper.paused ?? false,
		};
		const context = {
			linuxNativeCaptureSession: session as typeof session | null,
			isX11PointerFallbackEnabled: () => true,
			decideX11PointerFallback,
			X11_POINTER_FALLBACK_GRACE_MS: 1000,
			X11_POINTER_FALLBACK_SAMPLE_INTERVAL_MS: 100,
			x11PointerFallbackTimer: null,
			cursorRecordingSession: null as unknown,
			pendingCursorRecordingData: null,
			createX11PointerRecordingSession: create,
			getX11CaptureBounds: () => null,
			MAX_CURSOR_SAMPLES: 100,
			CURSOR_SAMPLE_INTERVAL_MS: 33,
			setTimeout,
			clearTimeout,
			console: { info: vi.fn(), error: vi.fn() },
			startCursorRecording: undefined as unknown as (id: number) => Promise<void>,
			stopCursorRecording: undefined as unknown as () => Promise<void>,
		};
		execute(source.slice(start, end), context);
		return { context, session, create, sampler };
	}

	it("does not sample while the take starts, only after the grace period", async () => {
		vi.useFakeTimers();
		try {
			const { context, create } = gateFixture();
			await context.startCursorRecording(100);
			expect(create).not.toHaveBeenCalled();
			await vi.advanceTimersByTimeAsync(1000);
			// The helper's capture-started epoch, not picker or delayed sampler time.
			expect(create.mock.calls[0][0]).toMatchObject({ startTimeMs: 1000, sampleIntervalMs: 100 });
		} finally {
			vi.useRealTimers();
		}
	});

	it("never starts when the helper already records the cursor", async () => {
		vi.useFakeTimers();
		try {
			const { context, create } = gateFixture({ samples: 30 });
			await context.startCursorRecording(100);
			await vi.advanceTimersByTimeAsync(5000);
			expect(create).not.toHaveBeenCalled();
		} finally {
			vi.useRealTimers();
		}
	});

	it("never samples over an embedded cursor", async () => {
		vi.useFakeTimers();
		try {
			const { context, create } = gateFixture({ mode: "embedded" });
			await context.startCursorRecording(100);
			await vi.advanceTimersByTimeAsync(5000);
			expect(create).not.toHaveBeenCalled();
		} finally {
			vi.useRealTimers();
		}
	});

	it("waits out a pause, then checks again after the take resumes", async () => {
		vi.useFakeTimers();
		try {
			const { context, session, create } = gateFixture({ paused: true });
			await context.startCursorRecording(100);
			await vi.advanceTimersByTimeAsync(3000);
			expect(create).not.toHaveBeenCalled();
			session.isPaused = false;
			await vi.advanceTimersByTimeAsync(1000);
			expect(create).toHaveBeenCalledOnce();
		} finally {
			vi.useRealTimers();
		}
	});

	it("cancels the check when the take stops or is replaced first", async () => {
		vi.useFakeTimers();
		try {
			const stopped = gateFixture();
			await stopped.context.startCursorRecording(100);
			await stopped.context.stopCursorRecording();
			await vi.advanceTimersByTimeAsync(5000);
			expect(stopped.create).not.toHaveBeenCalled();

			const replaced = gateFixture();
			await replaced.context.startCursorRecording(100);
			replaced.context.linuxNativeCaptureSession = { ...replaced.session };
			await vi.advanceTimersByTimeAsync(5000);
			expect(replaced.create).not.toHaveBeenCalled();
		} finally {
			vi.useRealTimers();
		}
	});
	function fixture(mode = "editable-overlay", helperHasSamples = false) {
		const start = source.indexOf('ipcMain.handle("stop-native-linux-recording"');
		const end = source.indexOf("\n\t});", start) + 7;
		const handle = vi.fn();
		let finish!: () => void;
		const done = new Promise<void>((resolve) => {
			finish = resolve;
		});
		const cursor = {
			version: 2 as const,
			provider: "none" as const,
			assets: [],
			samples: (helperHasSamples ? [42] : []).map((timeMs) => ({ timeMs, cx: 0.5, cy: 0.5 })),
		};
		const result = {
			path: "/take.mp4",
			durationMs: 500,
			interrupted: false,
			cursor,
			cursorPauseRanges: [{ startMs: 200, endMs: 400 }],
		};
		const session = {
			stop: vi.fn(async () => {
				await done;
				return result;
			}),
			discard: vi.fn(),
		};
		const context = {
			ipcMain: { handle },
			linuxNativeCaptureSession: session,
			linuxNativeCaptureRecordingId: 7,
			linuxNativeCaptureCursorMode: mode,
			pendingCursorRecordingData: null as unknown,
			stopCursorRecording: vi.fn(async () => {
				context.pendingCursorRecordingData = {
					...cursor,
					samples: [100, 200, 300, 400, 500, 700, 701, 1500].map((timeMs) => ({
						timeMs,
						cx: 0.5,
						cy: 0.5,
					})),
				};
			}),
			fs: {
				writeFile: vi.fn(async (_path: string, _body: string) => undefined),
				rm: vi.fn(async () => undefined),
			},
			compactCursorTelemetryPauseRanges,
			finalizeSampledCursorTelemetry,
			path,
			RECORDINGS_DIR: "/recordings",
			RECORDING_FILE_PREFIX: "recording-",
			RECORDING_SESSION_SUFFIX: ".json",
			setCurrentRecordingSessionState: vi.fn(),
			currentProjectPath: null,
			nativeRecordingWarning: null,
			mainT: () => "interrupted",
			formatDuration: () => "0:00",
			registerRecordingMediaLinks: vi.fn(),
			console: { info: vi.fn(), error: vi.fn() },
			linuxNativeCaptureSourceLabel: null,
			linuxSourceLabel: () => "screen",
			setAppRecording: vi.fn(),
		};
		execute(source.slice(start, end), context);
		return {
			context,
			session,
			finish,
			result,
			stop: handle.mock.calls[0][1] as (e: unknown, discard?: boolean) => Promise<unknown>,
		};
	}
	it("stops the sampler before helper teardown completes and bounds compacted samples to video", async () => {
		const { context, finish, stop } = fixture();
		const pending = stop({});
		const stoppedBeforeHelper = context.stopCursorRecording.mock.calls.length;
		finish();
		await pending;
		const call = context.fs.writeFile.mock.calls.find(([p]) => p.endsWith(".cursor.json"));
		expect(call).toBeDefined();
		expect(JSON.parse(call![1]).samples.map((s: { timeMs: number }) => s.timeMs)).toEqual([
			100, 300, 500,
		]);
		expect(stoppedBeforeHelper).toBe(1);
	});
	it("bounds interrupted takes and closes a pause still active at stop", async () => {
		const { context, finish, stop, result } = fixture();
		result.interrupted = true;
		result.cursorPauseRanges = [{ startMs: 200, endMs: 1500 }];
		result.durationMs = 200;
		const pending = stop({});
		finish();
		await pending;
		const call = context.fs.writeFile.mock.calls.find(([p]) => p.endsWith(".cursor.json"));
		expect(JSON.parse(call![1]).samples.map((s: { timeMs: number }) => s.timeMs)).toEqual([100]);
	});
	it.each([
		{ requested: "system", negotiated: "embedded", starts: false },
		{ requested: "editable-overlay", negotiated: "metadata", starts: true },
		// No EMBEDDED on this portal: the pixels carry no cursor, so the take needs a track.
		{ requested: "system", negotiated: "metadata", starts: true },
	])("gates the sampler on the effective mode ($requested over $negotiated)", async ({
		requested,
		negotiated,
		starts,
	}) => {
		const nativeStart = source.indexOf('ipcMain.handle(\n\t\t"start-native-linux-recording"');
		expect(nativeStart).toBeGreaterThan(-1);
		const modeStart = source.indexOf("linuxNativeCaptureCursorMode =", nativeStart);
		const modeEnd = source.indexOf(";", modeStart) + 1;
		const start = source.indexOf(
			'if (linuxNativeCaptureCursorMode === "editable-overlay")',
			modeEnd,
		);
		expect(modeStart).toBeGreaterThan(-1);
		expect(start).toBeGreaterThan(modeEnd);
		const end = source.indexOf("\n\t\t\t\treturn { success: true, recordingId", start);
		expect(end).toBeGreaterThan(start);
		const startCursorRecording = vi.fn();
		const context = {
			cursorCaptureMode: requested,
			session: { cursorMode: negotiated },
			linuxNativeCaptureCursorMode: null,
			startCursorRecording,
			recordingId: 7,
		};
		const code = `(async () => {${source.slice(modeStart, modeEnd)}${source.slice(start, end)}})()`;
		await runInNewContext(
			ts.transpileModule(code, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText,
			context,
		);
		expect(startCursorRecording).toHaveBeenCalledTimes(starts ? 1 : 0);
	});

	it("prefers helper telemetry without re-compacting it", async () => {
		const { context, finish, stop } = fixture("editable-overlay", true);
		const pending = stop({});
		finish();
		await pending;
		const call = context.fs.writeFile.mock.calls.find(([p]) => p.endsWith(".cursor.json"));
		expect(JSON.parse(call![1]).samples.map((s: { timeMs: number }) => s.timeMs)).toEqual([42]);
	});
	it("system cursor publishes no editable sidecar", async () => {
		const { context, finish, stop } = fixture("system");
		const pending = stop({});
		finish();
		await pending;
		expect(context.fs.writeFile.mock.calls.some(([p]) => p.endsWith(".cursor.json"))).toBe(false);
	});
	it("discard publishes no sidecar and does not stop the helper for storage", async () => {
		const { context, session, stop } = fixture();
		await stop({}, true);
		expect(session.discard).toHaveBeenCalledOnce();
		expect(session.stop).not.toHaveBeenCalled();
		expect(context.fs.writeFile).not.toHaveBeenCalled();
	});
});
