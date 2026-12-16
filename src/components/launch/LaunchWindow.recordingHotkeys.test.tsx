// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type { RecordingHotkeyAction } from "@/lib/shortcuts";
import { TooltipProvider } from "../ui/tooltip";
import { LaunchWindow } from "./LaunchWindow";

const recorderState = vi.hoisted(() => ({
	value: {
		webcamPreviewStream: null,
		recording: false,
		paused: false,
		saving: false,
		countdownActive: false,
		elapsedSeconds: 0,
		toggleRecording: vi.fn(),
		startRecordingWithCountdown: vi.fn(async () => undefined),
		togglePaused: vi.fn(),
		pauseRecording: vi.fn(async () => true),
		resumeRecording: vi.fn(async () => true),
		stopActiveRecording: vi.fn(async () => true),
		canPauseRecording: true,
		restartRecording: vi.fn(),
		cancelRecording: vi.fn(),
		microphoneEnabled: false,
		setMicrophoneEnabled: vi.fn(),
		microphoneDeviceId: undefined,
		setMicrophoneDeviceId: vi.fn(),
		microphoneDeviceName: undefined,
		setMicrophoneDeviceName: vi.fn(),
		webcamEnabled: false,
		setWebcamEnabled: vi.fn(async () => true),
		webcamDeviceId: undefined,
		setWebcamDeviceId: vi.fn(),
		webcamDeviceName: undefined,
		setWebcamDeviceName: vi.fn(),
		webcamQuality: "1080p" as const,
		setWebcamQuality: vi.fn(),
		systemAudioEnabled: false,
		setSystemAudioEnabled: vi.fn(),
		cursorCaptureMode: "editable-overlay" as const,
		setCursorCaptureMode: vi.fn(),
		presenterOverlay: null,
		softwareEncoderFallbackNoticeVisible: false,
		dismissSoftwareEncoderFallbackNotice: vi.fn(),
		recordingPrefsLoaded: true,
	},
}));

vi.mock("../../hooks/useScreenRecorder", () => ({
	useScreenRecorder: () => recorderState.value,
}));

vi.mock("../../hooks/useMicrophoneDevices", () => ({
	isPlaceholderMicrophoneLabel: () => false,
	useMicrophoneDevices: () => ({
		devices: [],
		selectedDeviceId: "default",
		setSelectedDeviceId: vi.fn(),
		isReady: true,
	}),
}));

vi.mock("../../hooks/useCameraDevices", () => ({
	useCameraDevices: () => ({
		devices: [],
		selectedDeviceId: "",
		setSelectedDeviceId: vi.fn(),
		isLoading: false,
		isReady: true,
		error: null,
	}),
}));

vi.mock("../../hooks/useAudioLevelMeter", () => ({
	useAudioLevelMeter: () => ({ level: 0 }),
}));

vi.mock("../../hooks/useCameraPreviewStream", () => ({
	useCameraPreviewStream: () => ({ stream: null, error: null }),
}));

vi.mock("../../hooks/useFloatingCameraPreview", () => ({
	useFloatingCameraPreview: () => ({
		supported: false,
		available: false,
		visible: false,
		toggle: vi.fn(),
	}),
}));

vi.mock("../../hooks/useUpdateBadge", () => ({
	useUpdateBadge: () => null,
}));

vi.mock("@/native", () => ({
	nativeBridgeClient: {
		system: {
			getPlatform: vi.fn(async () => "win32"),
		},
	},
}));

class StubResizeObserver {
	observe() {
		return undefined;
	}
	unobserve() {
		return undefined;
	}
	disconnect() {
		return undefined;
	}
}

let hotkeyListener: ((action: RecordingHotkeyAction) => void) | null = null;
let selectedSourceChangedListener:
	| ((source: { id: string; name: string; display_id: string } | null) => void)
	| null = null;
let sourceSelectorClosedListener: (() => void) | null = null;
let selectedSource: { id: string; name: string; display_id: string } | null = null;
let getSelectedSourceMock: ReturnType<typeof vi.fn>;
let showHotkeyNotificationMock: ReturnType<typeof vi.fn>;
let openSourceSelectorMock: ReturnType<typeof vi.fn>;
let openShortcutsWindowMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
	hotkeyListener = null;
	selectedSourceChangedListener = null;
	sourceSelectorClosedListener = null;
	selectedSource = { id: "screen:0", name: "Display 1", display_id: "0" };
	getSelectedSourceMock = vi.fn(async () => selectedSource);
	showHotkeyNotificationMock = vi.fn(async () => undefined);
	openSourceSelectorMock = vi.fn(async () => ({ opened: true }));
	openShortcutsWindowMock = vi.fn(async () => undefined);

	recorderState.value.recording = false;
	recorderState.value.paused = false;
	recorderState.value.saving = false;
	recorderState.value.countdownActive = false;
	recorderState.value.recordingPrefsLoaded = true;
	recorderState.value.startRecordingWithCountdown = vi.fn(async () => undefined);
	recorderState.value.pauseRecording = vi.fn(async () => true);
	recorderState.value.resumeRecording = vi.fn(async () => true);
	recorderState.value.stopActiveRecording = vi.fn(async () => true);

	globalThis.ResizeObserver = StubResizeObserver as unknown as typeof ResizeObserver;

	Object.defineProperty(window, "electronAPI", {
		configurable: true,
		writable: true,
		value: {
			getPlatform: () => "win32",
			getSystemVersion: () => "10.0.22631",
			getSelectedSource: getSelectedSourceMock,
			onSelectedSourceChanged: (
				cb: (source: { id: string; name: string; display_id: string } | null) => void,
			) => {
				selectedSourceChangedListener = cb;
				return () => {
					selectedSourceChangedListener = null;
				};
			},
			onSourceSelectorClosed: (cb: () => void) => {
				sourceSelectorClosedListener = cb;
				return () => {
					sourceSelectorClosedListener = null;
				};
			},
			onAutoStartRecording: () => () => undefined,
			onRecordingHotkeyAction: (cb: (action: RecordingHotkeyAction) => void) => {
				hotkeyListener = cb;
				return () => {
					hotkeyListener = null;
				};
			},
			showHotkeyNotification: showHotkeyNotificationMock,
			openSourceSelector: openSourceSelectorMock,
			openShortcutsWindow: openShortcutsWindowMock,
			usesSystemSourcePicker: vi.fn(async () => false),
			getLastPickedSource: vi.fn(async () => null),
			isNativeWindowsCaptureAvailable: vi.fn(async () => ({ success: true, available: true })),
			getAppInfo: vi.fn(async () => ({ version: "2.5.0", canCheckForUpdates: false })),
			setHudOverlayIgnoreMouseEvents: vi.fn(),
			setHudOverlaySize: vi.fn(),
			setHudOverlayContent: vi.fn(),
			onHudOverlayCursor: () => () => undefined,
			setLocale: vi.fn(),
		},
	});
});

afterEach(() => {
	cleanup();
});

function renderLaunchWindow() {
	return render(
		<I18nProvider>
			<TooltipProvider>
				<LaunchWindow />
			</TooltipProvider>
		</I18nProvider>,
	);
}

describe("LaunchWindow global recording hotkeys", () => {
	it("starts recording on 'start' hotkey and shows on-screen confirmation once recording starts", async () => {
		const { rerender } = renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("start");
		});

		await waitFor(() => {
			expect(recorderState.value.startRecordingWithCountdown).toHaveBeenCalledTimes(1);
		});
		expect(showHotkeyNotificationMock).not.toHaveBeenCalled();

		// Recording transitions false -> true
		recorderState.value.recording = true;
		rerender(
			<I18nProvider>
				<TooltipProvider>
					<LaunchWindow />
				</TooltipProvider>
			</I18nProvider>,
		);

		await waitFor(() => {
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("started");
		});
	});

	it("ignores 'start' hotkey when already recording instead of stopping", async () => {
		recorderState.value.recording = true;
		renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("start");
		});

		expect(recorderState.value.startRecordingWithCountdown).not.toHaveBeenCalled();
		expect(recorderState.value.stopActiveRecording).not.toHaveBeenCalled();
		expect(showHotkeyNotificationMock).not.toHaveBeenCalled();
	});

	it("opens source selector and shows prompt notification when 'start' fires without a selected source", async () => {
		selectedSource = null;
		renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("start");
		});

		await waitFor(() => {
			expect(openSourceSelectorMock).toHaveBeenCalledTimes(1);
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("selectSource");
		});
		expect(recorderState.value.startRecordingWithCountdown).not.toHaveBeenCalled();
	});

	it("dispatches pause, resume, and stop hotkeys and shows notifications only when state changes", async () => {
		recorderState.value.recording = true;
		renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("pause");
		});
		await waitFor(() => {
			expect(recorderState.value.pauseRecording).toHaveBeenCalledTimes(1);
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("paused");
		});

		// Pressing pause again when already paused (pauseRecording returns false) shows nothing
		recorderState.value.pauseRecording.mockResolvedValueOnce(false);
		showHotkeyNotificationMock.mockClear();
		act(() => {
			hotkeyListener?.("pause");
		});
		await waitFor(() => expect(recorderState.value.pauseRecording).toHaveBeenCalledTimes(2));
		expect(showHotkeyNotificationMock).not.toHaveBeenCalled();

		act(() => {
			hotkeyListener?.("resume");
		});
		await waitFor(() => {
			expect(recorderState.value.resumeRecording).toHaveBeenCalledTimes(1);
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("resumed");
		});

		act(() => {
			hotkeyListener?.("stop");
		});
		await waitFor(() => {
			expect(recorderState.value.stopActiveRecording).toHaveBeenCalledTimes(1);
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("stopped");
		});
	});

	it("opens the standalone Keyboard Shortcuts window from HUD device settings", async () => {
		renderLaunchWindow();

		const settingsBtn = await screen.findByLabelText("Device settings");
		fireEvent.click(settingsBtn);

		const shortcutsBtn = await screen.findByTestId("hud-open-shortcuts");
		fireEvent.click(shortcutsBtn);

		expect(openShortcutsWindowMock).toHaveBeenCalledTimes(1);
	});

	it("still shows 'started' notification after selecting a source and closing the selector", async () => {
		selectedSource = null;
		const { rerender } = renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("start");
		});
		await waitFor(() => expect(openSourceSelectorMock).toHaveBeenCalledTimes(1));
		showHotkeyNotificationMock.mockClear();

		// Selecting a source emits selected-source-changed followed immediately by source-selector-closed
		// before the countdown/recording reaches recording === true.
		act(() => {
			selectedSourceChangedListener?.({ id: "screen:0", name: "Display 1", display_id: "0" });
			sourceSelectorClosedListener?.();
		});
		await waitFor(() => {
			expect(recorderState.value.startRecordingWithCountdown).toHaveBeenCalledTimes(1);
		});

		recorderState.value.recording = true;
		rerender(
			<I18nProvider>
				<TooltipProvider>
					<LaunchWindow />
				</TooltipProvider>
			</I18nProvider>,
		);

		await waitFor(() => {
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("started");
		});
	});

	it("cancels an in-flight async hotkey start if 'stop' arrives while awaiting getSelectedSource", async () => {
		let resolveSource!: (value: { id: string; name: string; display_id: string } | null) => void;
		getSelectedSourceMock.mockImplementationOnce(async () => selectedSource); // initial mount read
		getSelectedSourceMock.mockImplementationOnce(
			() =>
				new Promise((resolve) => {
					resolveSource = resolve;
				}),
		);
		recorderState.value.stopActiveRecording = vi.fn(async () => false);

		renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("start");
		});
		act(() => {
			hotkeyListener?.("stop");
		});

		await waitFor(() => {
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("stopped");
		});

		// Now the stale getSelectedSource resolves — it must NOT start recording.
		await act(async () => {
			resolveSource({ id: "screen:0", name: "Display 1", display_id: "0" });
			await Promise.resolve();
			await Promise.resolve();
		});

		expect(recorderState.value.startRecordingWithCountdown).not.toHaveBeenCalled();
		expect(openSourceSelectorMock).not.toHaveBeenCalled();
	});

	it("invalidates a manual Record button device-readiness wait when global Stop cancels it", async () => {
		recorderState.value.recordingPrefsLoaded = false;
		recorderState.value.toggleRecording = vi.fn();
		recorderState.value.stopActiveRecording = vi.fn(async () => false);

		const { rerender } = renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());
		// Wait for initial selected source read so Record clicks go straight into startWhenDevicesReady.
		await waitFor(() => expect(getSelectedSourceMock).toHaveBeenCalled());

		const recordBtn = await screen.findByTestId("launch-record-button");
		fireEvent.click(recordBtn);

		// Global Stop arrives while the manual Record click is still waiting on recordingPrefsLoaded.
		act(() => {
			hotkeyListener?.("stop");
		});
		await waitFor(() => {
			expect(showHotkeyNotificationMock).toHaveBeenCalledWith("stopped");
		});

		// Now device prefs finish loading — the cancelled manual start must NOT start recording.
		recorderState.value.recordingPrefsLoaded = true;
		rerender(
			<I18nProvider>
				<TooltipProvider>
					<LaunchWindow />
				</TooltipProvider>
			</I18nProvider>,
		);
		await new Promise((resolve) => setTimeout(resolve, 60));

		expect(recorderState.value.toggleRecording).not.toHaveBeenCalled();
	});

	it("replaces a stale hotkey Start readiness wait when the user clicks Record", async () => {
		recorderState.value.recordingPrefsLoaded = false;
		recorderState.value.toggleRecording = vi.fn();

		const { rerender } = renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());
		await waitFor(() => expect(getSelectedSourceMock).toHaveBeenCalled());

		// Hotkey Start enters readiness polling while prefs are not ready yet.
		act(() => {
			hotkeyListener?.("start");
		});
		await waitFor(() => expect(getSelectedSourceMock).toHaveBeenCalledTimes(2));

		// User clicks Record, invalidating the hotkey generation and creating replacement work.
		const recordBtn = await screen.findByTestId("launch-record-button");
		fireEvent.click(recordBtn);

		// Preferences finish loading — replacement Record click MUST start recording.
		recorderState.value.recordingPrefsLoaded = true;
		rerender(
			<I18nProvider>
				<TooltipProvider>
					<LaunchWindow />
				</TooltipProvider>
			</I18nProvider>,
		);

		await waitFor(() => {
			expect(recorderState.value.toggleRecording).toHaveBeenCalledTimes(1);
		});
		expect(recorderState.value.startRecordingWithCountdown).not.toHaveBeenCalled();
	});

	it("does not show 'stopped' notification when stopping an active recording fails", async () => {
		recorderState.value.recording = true;
		recorderState.value.stopActiveRecording = vi.fn(async () => false);

		renderLaunchWindow();
		await waitFor(() => expect(hotkeyListener).not.toBeNull());

		act(() => {
			hotkeyListener?.("stop");
		});

		await waitFor(() => {
			expect(recorderState.value.stopActiveRecording).toHaveBeenCalledTimes(1);
		});
		expect(showHotkeyNotificationMock).not.toHaveBeenCalled();
	});
});
