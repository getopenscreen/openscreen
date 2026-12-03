// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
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

vi.mock("./recorderHandle", () => ({
	createRecorderHandle: vi.fn(() => ({
		recorder: { state: "inactive", stop: vi.fn(), addEventListener: vi.fn() },
		recordedBlobPromise: Promise.resolve(new Blob()),
		isStreaming: () => false,
		discard: vi.fn(async () => undefined),
	})),
}));

import { useScreenRecorder } from "./useScreenRecorder";

type ElectronAPI = Window["electronAPI"];
type RecordingPrefs = Awaited<ReturnType<ElectronAPI["getRecordingPrefs"]>>;

const SOURCE = { id: "screen:0:0", name: "Screen 1", display_id: "1", thumbnail: "" };

function prefsWithGains(micGainDb: number, systemAudioGainDb: number): RecordingPrefs {
	return {
		micEnabled: false,
		micDeviceId: null,
		micDeviceName: null,
		camEnabled: false,
		camDeviceId: null,
		camDeviceName: null,
		camQuality: "1080p",
		systemAudioEnabled: false,
		micGainDb,
		systemAudioGainDb,
		cursorCaptureMode: "editable-overlay",
		hideDesktopIcons: false,
		autoZoomEnabled: true,
	};
}

let onChange: ((next: RecordingPrefs) => void) | undefined;
let releaseCountdown!: () => void;
let api: Record<string, ReturnType<typeof vi.fn>>;

beforeEach(() => {
	vi.useFakeTimers();
	let countdownGate!: Promise<boolean>;
	releaseCountdown = () => undefined;
	api = {
		getRecordingPrefs: vi.fn(async () => prefsWithGains(0, 0)),
		onRecordingPrefsChanged: vi.fn((callback: (next: RecordingPrefs) => void) => {
			onChange = callback;
			return () => {
				onChange = undefined;
			};
		}),
		getPlatform: vi.fn(() => "darwin"),
		getSelectedSource: vi.fn(async () => SOURCE),
		setRecordingState: vi.fn(async () => ({ success: true })),
		isNativeMacCaptureAvailable: vi.fn(async () => ({ success: true, available: false })),
		startNativeMacRecording: vi.fn(async () => ({ success: false, error: "no capture" })),
		stopNativeMacRecording: vi.fn(async () => ({ success: true, discarded: true })),
		showCountdownOverlay: vi.fn(() => {
			countdownGate = new Promise<boolean>((resolve) => {
				releaseCountdown = () => resolve(true);
			});
			return countdownGate;
		}),
		setCountdownOverlayValue: vi.fn(async () => true),
		hideCountdownOverlay: vi.fn(async () => true),
	};
	window.electronAPI = api as unknown as ElectronAPI;
	const track = { stop: vi.fn(), onended: null, getSettings: () => ({ width: 1280, height: 720 }) };
	const stream = { getTracks: () => [track], getVideoTracks: () => [track] };
	Object.defineProperty(navigator, "mediaDevices", {
		configurable: true,
		value: {
			enumerateDevices: vi.fn(async () => []),
			getUserMedia: vi.fn(async () => stream),
			addEventListener: vi.fn(),
			removeEventListener: vi.fn(),
		},
	});
	vi.stubGlobal("MediaRecorder", { isTypeSupported: () => true });
});

afterEach(() => {
	cleanup();
	vi.useRealTimers();
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
	onChange = undefined;
});

describe("countdown startup lock and gain preference snapshots", () => {
	it("keeps the captured gains on screen while the countdown holds the lock, then applies later snapshots", async () => {
		const view = renderHook(() => useScreenRecorder());
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});
		expect(view.result.current.startingCountdown).toBe(false);

		// Start a countdown and hold its overlay show pending so the lock stays held.
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});
		expect(view.result.current.startingCountdown).toBe(true);

		// Another window saves new gain levels mid-countdown. The take already
		// captured 0/0, so the sliders must not move to -12/-6.
		act(() => {
			onChange?.(prefsWithGains(-12, -6));
		});
		expect(view.result.current.micGainDb).toBe(0);
		expect(view.result.current.systemAudioGainDb).toBe(0);

		// Release the countdown. The stashed -12/-6 must be replayed on lock release
		// even though no new snapshot arrived — otherwise a cancelled take leaves the
		// next recording on the stale captured gains.
		await act(async () => {
			releaseCountdown();
			await vi.advanceTimersByTimeAsync(3_500);
		});
		expect(view.result.current.startingCountdown).toBe(false);
		expect(view.result.current.micGainDb).toBe(-12);
		expect(view.result.current.systemAudioGainDb).toBe(-6);

		// A snapshot arriving after release still applies normally.
		act(() => {
			onChange?.(prefsWithGains(6, 3));
		});
		expect(view.result.current.micGainDb).toBe(6);
		expect(view.result.current.systemAudioGainDb).toBe(3);
	});

	it("replays the newest stashed pair when several snapshots arrive during the lock", async () => {
		const view = renderHook(() => useScreenRecorder());
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});
		expect(view.result.current.startingCountdown).toBe(true);

		// Multiple saves mid-countdown: only the newest pair may be replayed.
		act(() => {
			onChange?.(prefsWithGains(-12, -6));
		});
		act(() => {
			onChange?.(prefsWithGains(9, 4));
		});
		expect(view.result.current.micGainDb).toBe(0);
		expect(view.result.current.systemAudioGainDb).toBe(0);

		await act(async () => {
			releaseCountdown();
			await vi.advanceTimersByTimeAsync(3_500);
		});
		expect(view.result.current.micGainDb).toBe(9);
		expect(view.result.current.systemAudioGainDb).toBe(4);
	});

	it("applies the stashed pair as soon as the countdown is cancelled, before its tick ends", async () => {
		const view = renderHook(() => useScreenRecorder());
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await act(async () => {
			releaseCountdown();
			await vi.advanceTimersByTimeAsync(0);
		});

		act(() => {
			onChange?.(prefsWithGains(-12, -6));
		});
		expect(view.result.current.micGainDb).toBe(0);

		// Cancel mid-tick: a press right after must not start on the stale 0/0.
		act(() => {
			view.result.current.toggleRecording();
		});
		expect(view.result.current.startingCountdown).toBe(false);
		expect(view.result.current.micGainDb).toBe(-12);
		expect(view.result.current.systemAudioGainDb).toBe(-6);
	});

	it("rejects a second press while the owner is still hiding the countdown", async () => {
		let releaseHide!: () => void;
		const hideGate = new Promise<boolean>((resolve) => {
			releaseHide = () => resolve(true);
		});
		api.hideCountdownOverlay = vi.fn(() => hideGate);

		const view = renderHook(() => useScreenRecorder());
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});

		await act(async () => {
			view.result.current.toggleRecording();
		});
		await act(async () => {
			await vi.advanceTimersByTimeAsync(0);
		});
		expect(view.result.current.startingCountdown).toBe(true);

		// Run the three ticks, then hold hideCountdownOverlay pending. At this point
		// countdownActive and countdownStarting are both clear, but the gain owner
		// still is not — exactly the window CodeRabbit flagged.
		await act(async () => {
			releaseCountdown();
			await vi.advanceTimersByTimeAsync(3_000);
		});
		expect(api.hideCountdownOverlay).toHaveBeenCalledTimes(1);
		expect(view.result.current.startingCountdown).toBe(true);

		act(() => {
			onChange?.(prefsWithGains(-12, -6));
		});
		expect(view.result.current.micGainDb).toBe(0);

		// A second press must not start run B and replace A's owner.
		await act(async () => {
			view.result.current.toggleRecording();
		});
		expect(api.showCountdownOverlay).toHaveBeenCalledTimes(1);
		expect(view.result.current.startingCountdown).toBe(true);

		// A releases normally: its pending pair must still be replayed.
		await act(async () => {
			releaseHide();
			await vi.advanceTimersByTimeAsync(0);
		});
		expect(view.result.current.startingCountdown).toBe(false);
		expect(view.result.current.micGainDb).toBe(-12);
		expect(view.result.current.systemAudioGainDb).toBe(-6);
	});
});
