import { readFileSync } from "node:fs";
import path from "node:path";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { expect, it, vi } from "vitest";
import { resolveLiveX11CaptureSource } from "../recording/linuxCaptureBackend";

it("keeps the original X11 source when selection refreshes during the backend probe", async () => {
	// Evaluate the registered callback and its resolver without booting Electron.
	const source = readFileSync(new URL("./handlers.ts", import.meta.url), "utf8");
	const resolver = source.slice(
		source.indexOf("async function linuxX11Source("),
		source.indexOf('ipcMain.handle("open-source-selector"'),
	);
	const start = source.slice(
		source.lastIndexOf("ipcMain.handle(", source.indexOf('"start-native-linux-recording"')),
		source.indexOf('ipcMain.handle("pause-native-linux-recording"'),
	);
	let finishProbe!: (backend: string) => void;
	const probe = new Promise<string>((resolve) => {
		finishProbe = resolve;
	});
	const linuxCaptureBackend = vi.fn(() => probe);
	const first = { id: "screen:411:0", display_id: "7" };
	const second = { id: "screen:412:0", display_id: "9" };
	const selection = { selectedSource: first };
	const capture = vi.fn();
	const handle =
		vi.fn<
			(channel: string, callback: (_: unknown, request: unknown) => Promise<unknown>) => void
		>();
	runInNewContext(
		ts.transpileModule(resolver + start, {
			compilerOptions: { target: ts.ScriptTarget.ESNext },
		}).outputText,
		Object.assign(selection, {
			ipcMain: { handle },
			process: { platform: "linux", env: {} },
			linuxNativeCaptureSession: null,
			lastLinuxCaptureSession: null,
			linuxNativeCaptureRecordingId: null,
			linuxNativeCaptureCursorMode: "editable-overlay",
			linuxNativeCaptureSourceLabel: "",
			findLinuxCaptureHelperPath: () => "/helper",
			linuxCaptureBackend,
			resolveLiveX11CaptureSource,
			desktopCapturer: { getSources: async () => [first, second] },
			screen: {
				getAllDisplays: () => [
					{ id: 7, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
					{ id: 9, bounds: { x: 1920, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
				],
			},
			withDeadline: (sources: Promise<unknown>) => sources,
			GET_SOURCES_TIMEOUT_MS: 30000,
			path,
			RECORDINGS_DIR: "/recordings",
			RECORDING_FILE_PREFIX: "recording-",
			normalizeCursorCaptureMode: () => undefined,
			fs: { mkdir: vi.fn().mockResolvedValue(undefined) },
			takePreparedLinuxSession: () => null,
			portalCursorMode: () => "metadata",
			MAX_CURSOR_SAMPLES: 10,
			LinuxNativeCaptureSession: class {
				constructor(options: unknown) {
					capture(options);
				}
				start = vi.fn();
				waitUntilSourceSelected = vi.fn();
				arm = vi.fn();
				waitUntilCapturing = vi.fn();
			},
			cameraPreview: { setCaptureAllowed: vi.fn() },
			linuxSourceLabel: () => "Window",
			setAppRecording: vi.fn(),
		}),
	);
	const recording = handle.mock.calls[0][1](null, {
		recordingId: 1,
		video: { fps: 30 },
		audio: { system: { enabled: false }, microphone: { enabled: false } },
	});
	await vi.waitFor(() => expect(linuxCaptureBackend).toHaveBeenCalledOnce());
	selection.selectedSource = second;
	finishProbe("x11");
	await expect(recording).resolves.toMatchObject({ success: true });
	expect(capture).toHaveBeenCalledWith(
		expect.objectContaining({ source: expect.objectContaining({ kind: "display", x: 0 }) }),
	);
});
