import { readFileSync } from "node:fs";
import path from "node:path";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { expect, it, vi } from "vitest";
import { resolveLiveX11CaptureSource } from "../recording/linuxCaptureBackend";

it.each([
	{ overlap: false, failed: false },
	{ overlap: true, failed: false },
	{ overlap: true, failed: true },
])("keeps the X11 source and startup reservation ($overlap overlap, $failed failure)", async ({
	overlap,
	failed,
}) => {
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
	const cancel = source.slice(
		source.indexOf('ipcMain.handle("cancel-native-linux-prepare"'),
		source.lastIndexOf("ipcMain.handle(", source.indexOf('"start-native-linux-recording"')),
	);
	const stopChannel = source.indexOf('"stop-native-linux-recording"');
	const stop = source.slice(
		source.lastIndexOf("ipcMain.handle(", stopChannel),
		source.indexOf("ipcMain.handle(", stopChannel),
	);
	let finishProbe!: (backend: string) => void;
	const probe = new Promise<string>((resolve) => {
		finishProbe = resolve;
	});
	const linuxCaptureBackend = vi.fn(() => probe);
	const first = { id: "screen:411:0", display_id: "7" };
	const second = { id: "screen:412:0", display_id: "9" };
	let finishListing!: (sources: (typeof first)[]) => void;
	const getSources = vi
		.fn(async () => [first, second])
		.mockImplementationOnce(
			() =>
				new Promise<(typeof first)[]>((resolve) => {
					finishListing = resolve;
				}),
		);
	const selection = { selectedSource: first };
	const capture = vi.fn();
	let finishDiscard!: () => void;
	const discard = vi.fn(
		() =>
			new Promise<void>((resolve) => {
				finishDiscard = resolve;
			}),
	);
	const discardPreparedLinuxCapture = vi.fn();
	const handle =
		vi.fn<
			(
				channel: string,
				callback: (_: unknown, request: unknown, recordingId?: number) => Promise<unknown>,
			) => void
		>();
	runInNewContext(
		ts.transpileModule(resolver + start + stop + cancel, {
			compilerOptions: { target: ts.ScriptTarget.ESNext },
		}).outputText,
		Object.assign(selection, {
			ipcMain: { handle },
			process: { platform: "linux", env: {} },
			linuxNativeCaptureSession: null,
			linuxNativeCaptureStarting: false,
			preparingLinuxCaptureToken: null,
			lastLinuxCaptureSession: null,
			linuxNativeCaptureRecordingId: null,
			linuxNativeCaptureCursorMode: "editable-overlay",
			linuxNativeCaptureSourceLabel: "",
			findLinuxCaptureHelperPath: () => "/helper",
			linuxCaptureBackend,
			resolveLiveX11CaptureSource,
			desktopCapturer: { getSources },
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
			resetLinuxCaptureBackendProbe: vi.fn(),
			removeEmptyCaptureOutput: vi.fn(),
			isPortalCancelled: () => false,
			discardPreparedLinuxCapture,
			portalCursorMode: () => "metadata",
			MAX_CURSOR_SAMPLES: 10,
			LinuxNativeCaptureSession: class {
				constructor(options: unknown) {
					capture(options);
				}
				start = vi.fn();
				waitUntilSourceSelected = vi.fn();
				arm = vi.fn();
				waitUntilCapturing = vi.fn(async () => {
					if (failed) throw new Error("capture failed");
				});
				discard = discard;
			},
			cameraPreview: { setCaptureAllowed: vi.fn() },
			linuxSourceLabel: () => "Window",
			setAppRecording: vi.fn(),
		}),
	);
	const startRecording = handle.mock.calls[0][1];
	const request = {
		recordingId: 1,
		video: { fps: 30 },
		audio: { system: { enabled: false }, microphone: { enabled: false } },
	};
	const recording = startRecording(null, request);
	await vi.waitFor(() => expect(linuxCaptureBackend).toHaveBeenCalledOnce());
	selection.selectedSource = second;
	finishProbe("x11");
	await vi.waitFor(() => expect(getSources).toHaveBeenCalledOnce());
	if (overlap) {
		await expect(startRecording(null, { ...request, recordingId: 2 })).resolves.toMatchObject({
			success: false,
			error: "Native Linux capture is already running.",
		});
		const cancelPrepare = handle.mock.calls[2][1];
		await expect(cancelPrepare(null, undefined)).resolves.toMatchObject({ success: true });
		expect(discardPreparedLinuxCapture).not.toHaveBeenCalled();
		expect(capture).not.toHaveBeenCalled();
	}
	finishListing([first, second]);
	if (failed) {
		await vi.waitFor(() => expect(discard).toHaveBeenCalledOnce());
		await expect(startRecording(null, { ...request, recordingId: 2 })).resolves.toMatchObject({
			success: false,
			error: "Native Linux capture is already running.",
		});
		finishDiscard();
		await expect(recording).resolves.toMatchObject({ success: false });
		expect(selection).toMatchObject({ linuxNativeCaptureStarting: false });
		return;
	}
	await expect(recording).resolves.toMatchObject({ success: true });
	const stopRecording = handle.mock.calls[1][1];
	await expect(stopRecording(null, true, 2)).resolves.toMatchObject({
		success: false,
	});
	expect(selection).toMatchObject({ linuxNativeCaptureRecordingId: 1 });
	expect(capture).toHaveBeenCalledOnce();
	expect(capture).toHaveBeenCalledWith(
		expect.objectContaining({ source: expect.objectContaining({ kind: "display", x: 0 }) }),
	);
});
