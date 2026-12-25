// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/contexts/I18nContext", () => {
	const translate = (key: string) => key;
	return { useScopedT: () => translate };
});

vi.mock("sonner", () => ({
	toast: { error: vi.fn(), success: vi.fn(), info: vi.fn(), warning: vi.fn() },
}));

vi.mock("@/lib/requestCameraAccess", () => ({
	requestCameraAccess: vi.fn(async () => ({ success: true, granted: true, status: "granted" })),
}));

import { useScreenRecorder } from "./useScreenRecorder";

type ElectronAPI = Window["electronAPI"];

const SOURCE = { id: "screen:0:0", name: "Display 1", display_id: "0", thumbnail: null };

let api: Record<string, ReturnType<typeof vi.fn>>;

beforeEach(() => {
	api = {
		getRecordingPrefs: vi.fn(async () => ({
			micEnabled: false,
			micDeviceId: null,
			micDeviceName: null,
			camEnabled: false,
			camDeviceId: null,
			camDeviceName: null,
			camQuality: "1080p",
			systemAudioEnabled: false,
			cursorCaptureMode: "system",
			hideDesktopIcons: false,
			autoZoomEnabled: true,
		})),
		setRecordingPrefs: vi.fn(async () => undefined),
		onRecordingPrefsChanged: vi.fn(() => () => undefined),
		getPlatform: vi.fn(() => "win32"),
		getSelectedSource: vi.fn(async () => SOURCE),
		setRecordingState: vi.fn(async () => ({ success: true })),
		checkRecordingStorage: vi.fn(async () => ({ success: true })),
		isNativeWindowsCaptureAvailable: vi.fn(async () => ({ success: true, available: true })),
		startNativeWindowsRecording: vi.fn(async () => ({ success: true, recordingId: 42 })),
		pauseNativeWindowsRecording: vi.fn(async () => ({ success: true })),
		resumeNativeWindowsRecording: vi.fn(async () => ({ success: true })),
		stopNativeWindowsRecording: vi.fn(async () => ({ success: true, path: "/tmp/out.mp4" })),
		setCurrentVideoPath: vi.fn(async () => ({ success: true })),
		switchToEditor: vi.fn(async () => undefined),
		showCountdownOverlay: vi.fn(async () => true),
		setCountdownOverlayValue: vi.fn(async () => undefined),
		hideCountdownOverlay: vi.fn(async () => undefined),
	};
	window.electronAPI = api as unknown as ElectronAPI;
});

afterEach(() => {
	cleanup();
});

describe("useScreenRecorder explicit hotkey controls", () => {
	it("enforces distinct pause, resume, and stop transitions without toggling back", async () => {
		const { result } = renderHook(() => useScreenRecorder());

		// Idle: pause, resume, stop are all strict no-ops
		let pausedIdle = true;
		await act(async () => {
			pausedIdle = await result.current.pauseRecording();
		});
		expect(pausedIdle).toBe(false);

		let resumedIdle = true;
		await act(async () => {
			resumedIdle = await result.current.resumeRecording();
		});
		expect(resumedIdle).toBe(false);

		let stoppedIdle = true;
		await act(async () => {
			stoppedIdle = await result.current.stopActiveRecording();
		});
		expect(stoppedIdle).toBe(false);

		// Start native Windows recording
		await act(async () => {
			const outcome = await result.current.startRecordingImmediately();
			expect(outcome).toEqual({ kind: "started" });
		});
		expect(result.current.recording).toBe(true);
		expect(result.current.paused).toBe(false);

		// Resume while already running is a no-op
		let resumedWhileRunning = true;
		await act(async () => {
			resumedWhileRunning = await result.current.resumeRecording();
		});
		expect(resumedWhileRunning).toBe(false);
		expect(api.resumeNativeWindowsRecording).not.toHaveBeenCalled();

		// Pause succeeds once
		let didPause = false;
		await act(async () => {
			didPause = await result.current.pauseRecording();
		});
		expect(didPause).toBe(true);
		expect(api.pauseNativeWindowsRecording).toHaveBeenCalledTimes(1);
		expect(result.current.paused).toBe(true);

		// Second pause while already paused is a no-op (does NOT resume)
		let pausedTwice = true;
		await act(async () => {
			pausedTwice = await result.current.pauseRecording();
		});
		expect(pausedTwice).toBe(false);
		expect(api.pauseNativeWindowsRecording).toHaveBeenCalledTimes(1);
		expect(api.resumeNativeWindowsRecording).not.toHaveBeenCalled();

		// Resume succeeds once
		let didResume = false;
		await act(async () => {
			didResume = await result.current.resumeRecording();
		});
		expect(didResume).toBe(true);
		expect(api.resumeNativeWindowsRecording).toHaveBeenCalledTimes(1);
		expect(result.current.paused).toBe(false);

		// Stop stops the recording and invokes onStopped before switching to editor
		const callOrder: string[] = [];
		api.switchToEditor = vi.fn(async () => {
			callOrder.push("switchToEditor");
		});
		let didStop = false;
		await act(async () => {
			didStop = await result.current.stopActiveRecording(() => {
				callOrder.push("onStopped");
			});
		});
		expect(didStop).toBe(true);
		expect(api.stopNativeWindowsRecording).toHaveBeenCalledWith(false);
		expect(callOrder).toEqual(["onStopped", "switchToEditor"]);
	});

	it("returns false and omits onStopped when stopping a native Windows recording fails", async () => {
		api.stopNativeWindowsRecording = vi.fn(async () => ({
			success: false,
			error: "Encoder stalled",
		}));
		const { result } = renderHook(() => useScreenRecorder());

		await act(async () => {
			const outcome = await result.current.startRecordingImmediately();
			expect(outcome).toEqual({ kind: "started" });
		});

		const onStopped = vi.fn();
		let didStop = true;
		await act(async () => {
			didStop = await result.current.stopActiveRecording(onStopped);
		});
		expect(didStop).toBe(false);
		expect(onStopped).not.toHaveBeenCalled();
		expect(api.switchToEditor).not.toHaveBeenCalled();
	});

	it("cancels and discards a pending native Windows start when stopActiveRecording runs mid-startup", async () => {
		let resolveNativeStart!: (value: { success: boolean; recordingId: number }) => void;
		api.startNativeWindowsRecording = vi.fn(
			() =>
				new Promise((resolve) => {
					resolveNativeStart = resolve;
				}),
		);

		const { result } = renderHook(() => useScreenRecorder());

		let startPromise!: Promise<{ kind: string }>;
		act(() => {
			startPromise = result.current.startRecordingImmediately();
		});

		// Wait until startNativeWindowsRecording has been invoked and is awaiting completion.
		await waitFor(() => {
			expect(api.startNativeWindowsRecording).toHaveBeenCalledTimes(1);
		});
		expect(result.current.recording).toBe(false);

		// Stop arrives before startNativeWindowsRecording resolves.
		let didStop = false;
		await act(async () => {
			didStop = await result.current.stopActiveRecording();
		});
		expect(didStop).toBe(true);

		await act(async () => {
			resolveNativeStart({ success: true, recordingId: 99 });
			const outcome = await startPromise;
			expect(outcome).toEqual({ kind: "cancelled" });
		});

		expect(api.stopNativeWindowsRecording).toHaveBeenCalledWith(true);
		expect(result.current.recording).toBe(false);
	});
});
