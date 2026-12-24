// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useScreenRecorder } from "./useScreenRecorder";

vi.mock("@/contexts/I18nContext", () => {
	const translate = (key: string) => key;
	return { useScopedT: () => translate };
});
vi.mock("sonner", () => ({ toast: { error: vi.fn(), warning: vi.fn(), info: vi.fn() } }));
vi.mock("./useCameraDevices", () => ({
	useCameraDevices: () => ({
		selectedDeviceId: null,
		selectedDevice: null,
		isReady: true,
	}),
}));

type Prefs = Awaited<ReturnType<Window["electronAPI"]["getRecordingPrefs"]>>;
const basePrefs: Prefs = {
	micEnabled: false,
	micDeviceId: null,
	micDeviceName: null,
	camEnabled: false,
	camDeviceId: null,
	camDeviceName: null,
	camQuality: "1080p",
	systemAudioEnabled: false,
	cursorCaptureMode: "editable-overlay",
	hideDesktopIcons: false,
	autoZoomEnabled: true,
};

afterEach(() => {
	cleanup();
	window.history.replaceState({}, "", "/");
	vi.restoreAllMocks();
});

function setupWindowsRecorder() {
	window.history.replaceState({}, "", "/?windowType=hud-overlay");
	let onStopFromTray: (() => void) | undefined;
	let resolveStart:
		| ((result: { success: boolean; recordingId?: number; error?: string }) => void)
		| undefined;

	const startNativeWindowsRecording = vi.fn(
		() =>
			new Promise<{ success: boolean; recordingId?: number; error?: string }>((resolve) => {
				resolveStart = resolve;
			}),
	);
	const stopNativeWindowsRecording = vi.fn().mockResolvedValue({
		success: true,
		path: "C:/recordings/take.mp4",
	});
	const setCurrentVideoPath = vi.fn().mockResolvedValue({ success: true });
	const switchToEditor = vi.fn().mockResolvedValue(undefined);

	window.electronAPI = {
		getPlatform: () => "win32",
		getRecordingPrefs: async () => basePrefs,
		onRecordingPrefsChanged: () => () => undefined,
		onStopRecordingFromTray: (callback: () => void) => {
			onStopFromTray = callback;
			return () => {
				if (onStopFromTray === callback) onStopFromTray = undefined;
			};
		},
		checkRecordingStorage: vi.fn().mockResolvedValue({ success: true }),
		getSelectedSource: vi.fn().mockResolvedValue({
			id: "screen:0:0",
			name: "Display 1",
			display_id: "0",
		}),
		isNativeWindowsCaptureAvailable: vi.fn().mockResolvedValue({ success: true, available: true }),
		startNativeWindowsRecording,
		stopNativeWindowsRecording,
		setCurrentVideoPath,
		switchToEditor,
		setRecordingState: vi.fn().mockResolvedValue({ success: true }),
		hideCountdownOverlay: vi.fn().mockResolvedValue(undefined),
	} as unknown as Window["electronAPI"];

	const view = renderHook(() => useScreenRecorder());
	return {
		view,
		startNativeWindowsRecording,
		stopNativeWindowsRecording,
		switchToEditor,
		fireStopFromTray: () => onStopFromTray?.(),
		resolveStart: (result: { success: boolean; recordingId?: number; error?: string }) => {
			const fn = resolveStart;
			resolveStart = undefined;
			fn?.(result);
		},
	};
}

describe("useScreenRecorder stop requests across Windows startup (#1785)", () => {
	it("queues a tray/quit stop received during Windows startup and consumes it once the handle exists", async () => {
		const {
			view,
			startNativeWindowsRecording,
			stopNativeWindowsRecording,
			switchToEditor,
			fireStopFromTray,
			resolveStart,
		} = setupWindowsRecorder();

		await waitFor(() => expect(view.result.current.recordingPrefsLoaded).toBe(true));

		let startPromise: Promise<unknown> | undefined;
		act(() => {
			startPromise = view.result.current.startRecordingImmediately();
		});

		await waitFor(() => expect(startNativeWindowsRecording).toHaveBeenCalledOnce());
		expect(stopNativeWindowsRecording).not.toHaveBeenCalled();

		// Stop arrives before startNativeWindowsRecording resolves (nativeWindowsRecording.current is null).
		act(() => {
			fireStopFromTray();
		});
		expect(stopNativeWindowsRecording).not.toHaveBeenCalled();

		// Startup resolves and creates the recording handle; the queued stop runs immediately.
		await act(async () => {
			resolveStart({ success: true, recordingId: 12345 });
			await startPromise;
		});

		await waitFor(() => expect(stopNativeWindowsRecording).toHaveBeenCalledWith(false));
		expect(stopNativeWindowsRecording).toHaveBeenCalledOnce();
		await waitFor(() => expect(switchToEditor).toHaveBeenCalledOnce());
	});

	it("stops an already-started Windows take immediately when stop arrives", async () => {
		const {
			view,
			startNativeWindowsRecording,
			stopNativeWindowsRecording,
			fireStopFromTray,
			resolveStart,
		} = setupWindowsRecorder();

		await waitFor(() => expect(view.result.current.recordingPrefsLoaded).toBe(true));

		let startPromise: Promise<unknown> | undefined;
		act(() => {
			startPromise = view.result.current.startRecordingImmediately();
		});
		await waitFor(() => expect(startNativeWindowsRecording).toHaveBeenCalledOnce());

		await act(async () => {
			resolveStart({ success: true, recordingId: 23456 });
			await startPromise;
		});

		expect(stopNativeWindowsRecording).not.toHaveBeenCalled();
		expect(view.result.current.recording).toBe(true);

		act(() => {
			fireStopFromTray();
		});

		await waitFor(() => expect(stopNativeWindowsRecording).toHaveBeenCalledWith(false));
		expect(stopNativeWindowsRecording).toHaveBeenCalledOnce();
	});

	it("clears a queued stop if startup fails so the next take is not stopped prematurely", async () => {
		const {
			view,
			startNativeWindowsRecording,
			stopNativeWindowsRecording,
			fireStopFromTray,
			resolveStart,
		} = setupWindowsRecorder();

		await waitFor(() => expect(view.result.current.recordingPrefsLoaded).toBe(true));

		let firstStart: Promise<unknown> | undefined;
		act(() => {
			firstStart = view.result.current.startRecordingImmediately();
		});
		await waitFor(() => expect(startNativeWindowsRecording).toHaveBeenCalledOnce());

		act(() => {
			fireStopFromTray();
		});

		await act(async () => {
			resolveStart({ success: false, error: "helper failed" });
			await firstStart;
		});
		expect(stopNativeWindowsRecording).not.toHaveBeenCalled();

		// A subsequent recording must stay running.
		let secondStart: Promise<unknown> | undefined;
		act(() => {
			secondStart = view.result.current.startRecordingImmediately();
		});
		await waitFor(() => expect(startNativeWindowsRecording).toHaveBeenCalledTimes(2));
		await act(async () => {
			resolveStart({ success: true, recordingId: 34567 });
			await secondStart;
		});

		expect(view.result.current.recording).toBe(true);
		expect(stopNativeWindowsRecording).not.toHaveBeenCalled();
	});
});
