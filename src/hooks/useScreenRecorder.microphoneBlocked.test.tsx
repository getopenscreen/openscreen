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

const openMicrophoneSettings = vi.fn(async () => ({ success: true }));

beforeEach(() => {
	vi.useFakeTimers();
	window.electronAPI = {
		openMicrophoneSettings,
		getRecordingPrefs: vi.fn(async () => null),
		getPlatform: vi.fn(() => "win32"),
		getSelectedSource: vi.fn(async () => SOURCE),
		isNativeWindowsCaptureAvailable: vi.fn(async () => ({ success: true, available: true })),
		startNativeWindowsRecording: vi.fn(async () => ({
			success: false,
			error:
				"ERROR: IAudioClient::Initialize(loopback) failed (hr=0x80070005)\nERROR: Failed to initialize WASAPI microphone capture",
		})),
		showCountdownOverlay: vi.fn(async () => true),
		setCountdownOverlayValue: vi.fn(async () => true),
		hideCountdownOverlay: vi.fn(async () => true),
		setRecordingState: vi.fn(),
	} as unknown as ElectronAPI;
});

afterEach(() => {
	vi.useRealTimers();
	vi.restoreAllMocks();
});

describe("useScreenRecorder with the microphone blocked by Windows", () => {
	it("says so and offers the settings page instead of the helper's output", async () => {
		const view = renderHook(() => useScreenRecorder());
		await act(async () => {
			view.result.current.toggleRecording();
		});
		await act(async () => {
			await vi.advanceTimersByTimeAsync(3_500);
		});

		expect(view.result.current.recording).toBe(false);
		expect(toast.error).toHaveBeenCalledWith(
			"recording.microphoneBlocked",
			expect.objectContaining({
				action: expect.objectContaining({ label: "recording.openMicrophoneSettings" }),
			}),
		);
		const options = vi.mocked(toast.error).mock.calls[0][1] as unknown as {
			action: { onClick: () => void };
		};
		await act(async () => options.action.onClick());
		expect(openMicrophoneSettings).toHaveBeenCalledTimes(1);
		expect(toast.error).not.toHaveBeenCalledWith("recording.microphoneSettingsFailed");

		for (const failure of [
			async () => ({ success: false }),
			async () => Promise.reject(new Error("IPC channel closed")),
		]) {
			vi.mocked(toast.error).mockClear();
			openMicrophoneSettings.mockImplementationOnce(failure);
			await act(async () => options.action.onClick());
			expect(toast.error).toHaveBeenCalledWith("recording.microphoneSettingsFailed");
		}
	});
});
