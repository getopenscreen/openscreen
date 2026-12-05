// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/contexts/I18nContext", () => ({
	useScopedT: () => (key: string) => key,
}));

vi.mock("sonner", () => ({
	toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() },
}));

import { toast } from "sonner";
import { useScreenRecorder } from "./useScreenRecorder";

type ElectronAPI = Window["electronAPI"];

const SOURCE = { id: "screen:0:0", name: "Screen 1", display_id: "1", thumbnail: "" };

let api: Record<string, ReturnType<typeof vi.fn>>;
let emitPresenterOverlay:
	| ((event: { recordingId: number; active: boolean; cameraInterrupted: boolean }) => void)
	| undefined;
let unsubscribePresenterOverlay: ReturnType<typeof vi.fn>;
let emitSystemAudioUnavailable: (() => void) | undefined;
let openAccessibilitySettings: ReturnType<typeof vi.fn>;

function stubElectronAPI(systemAudioEnabled = false) {
	emitSystemAudioUnavailable = undefined;
	emitPresenterOverlay = undefined;
	unsubscribePresenterOverlay = vi.fn();
	openAccessibilitySettings = vi.fn(async () => undefined);
	api = {
		getRecordingPrefs: vi.fn(async () => ({
			micEnabled: true,
			micDeviceId: "chromium-device-id",
			micDeviceName: "USB Microphone",
			camEnabled: false,
			camDeviceId: null,
			systemAudioEnabled,
			cursorCaptureMode: "system",
		})),
		getPlatform: vi.fn(() => "darwin"),
		// ScreenCaptureKit captures the microphone from macOS 15.
		getSystemVersion: vi.fn(() => "15.5"),
		getSelectedSource: vi.fn(async () => SOURCE),
		isNativeMacCaptureAvailable: vi.fn(async () => ({ success: true, available: true })),
		startNativeMacRecording: vi.fn(async () => ({
			success: true,
			recordingId: 7,
			microphoneDefaulted: true,
		})),
		onNativeMacPresenterOverlayChanged: vi.fn(
			(callback: NonNullable<typeof emitPresenterOverlay>) => {
				emitPresenterOverlay = callback;
				return unsubscribePresenterOverlay;
			},
		),
		onNativeMacSystemAudioUnavailable: vi.fn((callback: () => void) => {
			emitSystemAudioUnavailable = callback;
			return vi.fn();
		}),
		stopNativeMacRecording: vi.fn(async () => ({ success: true, discarded: true })),
		showCountdownOverlay: vi.fn(async () => true),
		setCountdownOverlayValue: vi.fn(async () => true),
		hideCountdownOverlay: vi.fn(async () => true),
	};
	window.electronAPI = api as unknown as ElectronAPI;
	Object.defineProperty(window.electronAPI, "permissions", {
		value: { openSettings: openAccessibilitySettings },
	});
}

async function settle(ms = 0) {
	await act(async () => {
		await vi.advanceTimersByTimeAsync(ms);
	});
}

beforeEach(() => {
	vi.useFakeTimers();
	stubElectronAPI();
	vi.mocked(toast.error).mockClear();
	vi.mocked(toast.warning).mockClear();
});

afterEach(() => {
	vi.useRealTimers();
	vi.restoreAllMocks();
});

describe("useScreenRecorder native macOS start warnings", () => {
	it("warns but keeps recording when the selected microphone defaults", async () => {
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(api.startNativeMacRecording).toHaveBeenCalledWith(
			expect.objectContaining({
				audio: {
					system: { enabled: false },
					microphone: expect.objectContaining({
						enabled: true,
						deviceId: "chromium-device-id",
						deviceName: "USB Microphone",
					}),
				},
			}),
		);
		expect(view.result.current.recording).toBe(true);
		expect(toast.error).toHaveBeenCalledWith("recording.microphoneDefaulted");
	});

	it("does not start a take the disk has no room for", async () => {
		api.checkRecordingStorage = vi.fn(async () => ({ success: false, error: "only 12 MB free" }));
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(api.checkRecordingStorage).toHaveBeenCalledOnce();
		expect(api.startNativeMacRecording).not.toHaveBeenCalled();
		expect(view.result.current.recording).toBe(false);
		expect(toast.error).toHaveBeenCalledWith("only 12 MB free");
	});

	it("says so when the helper records without the microphone", async () => {
		api.startNativeMacRecording.mockResolvedValue({
			success: true,
			recordingId: 7,
			microphoneUnavailable: true,
		});
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(view.result.current.recording).toBe(true);
		expect(toast.error).toHaveBeenCalledWith("recording.microphoneUnavailable");
	});

	// The helper's own check (#995): macOS lists no audio input, so it records without one.
	it("says so when the helper finds no audio input", async () => {
		api.startNativeMacRecording.mockResolvedValue({
			success: true,
			recordingId: 7,
			microphoneNotFound: true,
		});
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(view.result.current.recording).toBe(true);
		expect(toast.error).toHaveBeenCalledWith("rec.noMicrophoneFound");
	});

	it("warns about unavailable system audio while keeping the screen recording active", async () => {
		stubElectronAPI(true);
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		expect(view.result.current.recording).toBe(true);

		await act(async () => {
			emitSystemAudioUnavailable?.();
		});

		expect(toast.warning).toHaveBeenCalledWith("recording.systemAudioUnavailable");
		expect(view.result.current.recording).toBe(true);
	});

	// A Mac with no audio input recorded the first take with the microphone "on", and the
	// take after a Restart never started (#995). A stored "on" must not reach the helper.
	it("never asks the helper for a microphone the OS does not list, on Restart either", async () => {
		api.setRecordingPrefs = vi.fn(async () => undefined);
		Object.defineProperty(navigator, "mediaDevices", {
			configurable: true,
			value: { enumerateDevices: vi.fn(async () => []) },
		});
		try {
			const view = renderHook(() => useScreenRecorder());
			await settle();

			await act(async () => {
				view.result.current.toggleRecording();
			});
			await settle(3_500);
			expect(view.result.current.recording).toBe(true);

			await act(async () => {
				await view.result.current.restartRecording();
			});
			await settle();

			expect(api.startNativeMacRecording).toHaveBeenCalledTimes(2);
			for (const [request] of api.startNativeMacRecording.mock.calls) {
				expect(request.audio.microphone.enabled).toBe(false);
			}
			expect(api.setRecordingPrefs).toHaveBeenCalledWith({ micEnabled: false });
			expect(toast.error).toHaveBeenCalledWith("rec.noMicrophoneFound");
			expect(toast.error).not.toHaveBeenCalledWith("recording.restartFailed");
		} finally {
			Reflect.deleteProperty(navigator, "mediaDevices");
		}
	});

	it("says the previous take was discarded when the take after a Restart never starts", async () => {
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		expect(view.result.current.recording).toBe(true);

		api.startNativeMacRecording.mockResolvedValue({
			success: false,
			error: "Timed out waiting for native macOS capture to start",
		});

		await act(async () => {
			await view.result.current.restartRecording();
		});
		await settle();

		expect(api.stopNativeMacRecording).toHaveBeenCalledWith(true);
		expect(api.startNativeMacRecording).toHaveBeenCalledTimes(2);
		expect(toast.error).toHaveBeenCalledWith("recording.restartFailed");
	});

	// macOS 13 and 14 have no `captureMicrophone`, and without getUserMedia (jsdom here) the
	// renderer cannot stand in for it: a saved "mic on" would record a take without it (#700).
	it.each([
		false,
		true,
	])("does not apply a saved microphone on macOS 14 when either AAC or getUserMedia is missing (getUserMedia available: %s)", async (hasGetUserMedia) => {
		api.getSystemVersion.mockReturnValue("14.6.1");
		const getUserMedia = vi.fn();
		vi.stubGlobal("navigator", {
			...navigator,
			mediaDevices: hasGetUserMedia ? { getUserMedia } : undefined,
		});
		vi.stubGlobal("MediaRecorder", { isTypeSupported: () => !hasGetUserMedia });
		const view = renderHook(() => useScreenRecorder());
		await settle();
		expect(view.result.current.microphoneEnabled).toBe(false);

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(api.startNativeMacRecording).toHaveBeenCalledWith(
			expect.objectContaining({
				audio: expect.objectContaining({
					microphone: expect.objectContaining({ enabled: false }),
				}),
			}),
		);
		expect(getUserMedia).not.toHaveBeenCalled();
	});

	// Before macOS 15 the renderer records the microphone and the main process adds it to the
	// take (#1653): the helper is never asked for one it cannot record.
	it("records the microphone in the renderer on macOS 14 and hands it over at stop", async () => {
		api.getSystemVersion.mockReturnValue("14.6.1");
		const track = { stop: vi.fn() };
		const micStream = { getTracks: () => [track] } as unknown as MediaStream;
		const getUserMedia = vi.fn(async () => micStream);
		vi.stubGlobal("navigator", {
			...navigator,
			mediaDevices: {
				getUserMedia,
				enumerateDevices: vi.fn(async () => [{ kind: "audioinput" }]),
			},
		});
		const recorders: Array<{ options: MediaRecorderOptions }> = [];
		class FakeMediaRecorder {
			static isTypeSupported = (type: string) => type === "audio/mp4;codecs=mp4a.40.2";
			state: RecordingState = "inactive";
			ondataavailable: ((event: { data: Blob }) => void) | null = null;
			onstop: (() => void) | null = null;
			onerror: (() => void) | null = null;
			constructor(
				readonly stream: MediaStream,
				readonly options: MediaRecorderOptions,
			) {
				recorders.push(this);
			}
			start() {
				this.state = "recording";
			}
			stop() {
				this.state = "inactive";
				this.ondataavailable?.({ data: new Blob(["mic"]) });
				this.onstop?.();
			}
		}
		vi.stubGlobal("MediaRecorder", FakeMediaRecorder);
		api.stopNativeMacRecording.mockResolvedValue({ success: true, path: "/rec/recording-7.mp4" });
		api.attachNativeMacMicrophoneRecording = vi.fn(async () => ({ success: true }));
		api.setCurrentVideoPath = vi.fn(async () => undefined);
		api.switchToEditor = vi.fn(async () => undefined);
		api.reportRecordingOutcome = vi.fn(async () => ({ success: true }));

		const view = renderHook(() => useScreenRecorder());
		await settle();
		expect(view.result.current.microphoneEnabled).toBe(true);

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(getUserMedia).toHaveBeenCalledWith(
			expect.objectContaining({
				audio: expect.objectContaining({ deviceId: { exact: "chromium-device-id" } }),
			}),
		);
		expect(recorders[0]?.options.mimeType).toBe("audio/mp4;codecs=mp4a.40.2");
		expect(api.startNativeMacRecording).toHaveBeenCalledWith(
			expect.objectContaining({
				audio: expect.objectContaining({
					microphone: expect.objectContaining({ enabled: false }),
				}),
			}),
		);

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle();

		expect(track.stop).toHaveBeenCalled();
		expect(api.attachNativeMacMicrophoneRecording).toHaveBeenCalledWith(
			expect.objectContaining({
				screenVideoPath: "/rec/recording-7.mp4",
				microphone: expect.objectContaining({ fileName: expect.stringMatching(/\.m4a$/) }),
				offsetMs: expect.any(Number),
			}),
		);
		expect(toast.error).not.toHaveBeenCalledWith("recording.microphoneNotSaved");
		vi.unstubAllGlobals();
	});

	it("continues recording with limited cursor effects when Accessibility is pending", async () => {
		api.getRecordingPrefs.mockResolvedValue({
			micEnabled: false,
			micDeviceId: null,
			micDeviceName: null,
			camEnabled: false,
			camDeviceId: null,
			camDeviceName: null,
			systemAudioEnabled: false,
			cursorCaptureMode: "editable-overlay",
			hideDesktopIcons: false,
			autoZoomEnabled: true,
		});
		api.requestNativeMacCursorAccess = vi.fn(async () => ({
			success: true,
			granted: false,
			status: "not-determined",
			accessibilityTrusted: false,
		}));
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(api.requestNativeMacCursorAccess).toHaveBeenCalledOnce();
		expect(api.startNativeMacRecording).toHaveBeenCalledOnce();
		expect(view.result.current.recording).toBe(true);
		expect(toast.warning).toHaveBeenCalledWith(
			"recording.cursorAccessibilityUnavailable",
			expect.objectContaining({
				action: expect.objectContaining({ label: "permissions.actions.openSettings" }),
			}),
		);
		const warningOptions = vi.mocked(toast.warning).mock.calls.at(-1)?.[1] as
			| { action?: { onClick?: () => void } }
			| undefined;

		await act(async () => {
			warningOptions?.action?.onClick?.();
		});

		expect(openAccessibilitySettings).toHaveBeenCalledWith("accessibility");
	});

	it("shows the Accessibility warning once across repeated recording attempts", async () => {
		api.getRecordingPrefs.mockResolvedValue({
			micEnabled: false,
			micDeviceId: null,
			micDeviceName: null,
			camEnabled: false,
			camDeviceId: null,
			camDeviceName: null,
			systemAudioEnabled: false,
			cursorCaptureMode: "editable-overlay",
			hideDesktopIcons: false,
			autoZoomEnabled: true,
		});
		api.requestNativeMacCursorAccess = vi.fn(async () => ({
			success: true,
			granted: false,
			status: "not-determined",
			accessibilityTrusted: false,
		}));
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(1);
		expect(api.requestNativeMacCursorAccess).toHaveBeenCalledOnce();
		expect(api.startNativeMacRecording).not.toHaveBeenCalled();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(api.requestNativeMacCursorAccess).toHaveBeenCalledTimes(2);
		expect(api.startNativeMacRecording).toHaveBeenCalledOnce();
		expect(toast.warning).toHaveBeenCalledOnce();
		expect(view.result.current.recording).toBe(true);
	});

	// The file starts at the helper's first frame, however late the start reply lands (#901).
	it("counts the HUD timer from the helper's first frame, not from the start reply", async () => {
		api.startNativeMacRecording.mockImplementation(async () => ({
			success: true,
			recordingId: 9,
			startedAtMs: Date.now() - 20_000,
		}));
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);

		expect(view.result.current.recording).toBe(true);
		expect(view.result.current.elapsedSeconds).toBe(20);
	});

	it("does not warn after the recording start is cancelled", async () => {
		api.reportRecordingOutcome = vi.fn(async () => ({ success: true }));
		let resolveStart:
			| ((result: Awaited<ReturnType<ElectronAPI["startNativeMacRecording"]>>) => void)
			| null = null;
		api.startNativeMacRecording.mockImplementation(
			() =>
				new Promise((resolve) => {
					resolveStart = resolve;
				}),
		);
		const view = renderHook(() => useScreenRecorder());
		await settle();

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		expect(api.startNativeMacRecording).toHaveBeenCalledOnce();

		view.unmount();
		await act(async () => {
			resolveStart?.({ success: true, recordingId: 8, microphoneDefaulted: true });
			await Promise.resolve();
		});

		expect(api.stopNativeMacRecording).toHaveBeenCalledWith(true);
		// The main process counted the take as started: waitForRecording must not keep waiting on it.
		expect(api.reportRecordingOutcome).toHaveBeenCalledWith(
			expect.objectContaining({ recordingId: 8, status: "cancelled" }),
		);
		expect(toast.error).not.toHaveBeenCalled();
	});
});

describe("Presenter Overlay event lifetime", () => {
	it("ignores other takes and never stops a recording because of an effect", async () => {
		const view = renderHook(() => useScreenRecorder());
		await settle();
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		await act(async () => {
			emitPresenterOverlay?.({ recordingId: 8, active: true, cameraInterrupted: true });
		});
		expect(view.result.current.presenterOverlay).toBeNull();
		await act(async () => {
			emitPresenterOverlay?.({ recordingId: 7, active: true, cameraInterrupted: false });
		});
		expect(view.result.current.presenterOverlay).toEqual({
			active: true,
			cameraInterrupted: false,
		});
		expect(view.result.current.recording).toBe(true);
		expect(api.stopNativeMacRecording).not.toHaveBeenCalled();
		view.unmount();
		expect(unsubscribePresenterOverlay).toHaveBeenCalledOnce();
	});
	it("preserves transitions arriving before the start response instead of overwriting them", async () => {
		let finishStart:
			| ((value: {
					success: boolean;
					recordingId: number;
					presenterOverlay: { active: boolean; cameraInterrupted: boolean };
			  }) => void)
			| undefined;
		api.startNativeMacRecording.mockImplementation(
			() =>
				new Promise((resolve) => {
					finishStart = resolve;
				}),
		);
		const view = renderHook(() => useScreenRecorder());
		await settle();
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		const request = api.startNativeMacRecording.mock.calls[0][0];
		expect(request.webcam.enabled).toBe(false);
		await act(async () => {
			emitPresenterOverlay?.({
				recordingId: request.recordingId,
				active: true,
				cameraInterrupted: false,
			});
			finishStart?.({
				success: true,
				recordingId: request.recordingId,
				presenterOverlay: { active: false, cameraInterrupted: false },
			});
		});
		expect(view.result.current.presenterOverlay).toEqual({
			active: true,
			cameraInterrupted: false,
		});
		expect(view.result.current.recording).toBe(true);
	});
	it("clears the previous take's warning on restart", async () => {
		api.startNativeMacRecording.mockImplementation(async (request) => ({
			success: true,
			recordingId: request.recordingId,
			presenterOverlay: { active: false, cameraInterrupted: false },
		}));
		const view = renderHook(() => useScreenRecorder());
		await settle();
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		const firstId = api.startNativeMacRecording.mock.calls[0][0].recordingId;
		await act(async () => {
			emitPresenterOverlay?.({ recordingId: firstId, active: false, cameraInterrupted: true });
		});
		expect(view.result.current.presenterOverlay?.cameraInterrupted).toBe(true);
		await act(async () => {
			await view.result.current.restartRecording();
		});
		await settle();
		expect(api.startNativeMacRecording).toHaveBeenCalledTimes(2);
		expect(view.result.current.presenterOverlay).toEqual({
			active: false,
			cameraInterrupted: false,
		});
		await act(async () => {
			emitPresenterOverlay?.({ recordingId: firstId, active: true, cameraInterrupted: true });
		});
		expect(view.result.current.presenterOverlay).toEqual({
			active: false,
			cameraInterrupted: false,
		});
	});

	it("accepts the start snapshot when no live event reached the renderer", async () => {
		api.startNativeMacRecording.mockResolvedValue({
			success: true,
			recordingId: 7,
			presenterOverlay: { active: true, cameraInterrupted: true },
		});
		const view = renderHook(() => useScreenRecorder());
		await settle();
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await settle(3_500);
		expect(view.result.current.presenterOverlay).toEqual({ active: true, cameraInterrupted: true });
	});
});
