// @vitest-environment jsdom

import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import type { CommitVoiceTreatment, VoiceTreatmentProgress } from "@/lib/ai-edition/voiceTreatment";
import { useVoiceTreatment } from "./useVoiceTreatment";

vi.mock("@/contexts/I18nContext", () => ({ useScopedT: () => (key: string) => key }));
vi.mock("@/lib/ai-edition/store/projectStore", () => ({
	useProjectStore: { getState: () => ({ projectId: "project" }) },
}));

const source: AxcutAsset = {
	id: "asset",
	kind: "video",
	label: "Recording",
	originalPath: "/source.mp4",
	cameraTrack: null,
};
const run = vi.fn();
const cancel = vi.fn();
const release = vi.fn();
const commit = vi.fn<CommitVoiceTreatment>();
const subscribe = vi.fn<(update: (progress: VoiceTreatmentProgress) => void) => () => void>();

beforeEach(() => {
	run.mockReset();
	cancel.mockReset();
	release.mockReset().mockResolvedValue(undefined);
	subscribe.mockReset().mockReturnValue(() => undefined);
	commit.mockReset().mockResolvedValue(true);
	vi.stubGlobal("electronAPI", {
		availableVoiceTreatments: async () => ["fast", "quality", "enhance"],
		runVoiceTreatment: run,
		onVoiceTreatmentProgress: subscribe,
		cancelVoiceTreatment: cancel,
		releaseVoiceTreatment: release,
		discardVoicePreview: vi.fn().mockResolvedValue(undefined),
	});
});
afterEach(() => vi.unstubAllGlobals());

describe("inline voice treatment", () => {
	it("asks about voice-only video on first use, and starts Quality after confirmation", async () => {
		run.mockResolvedValue({ success: true, path: "/treated.mp4", originalPreviewPath: "/dry.wav" });
		const { result } = renderHook(() => useVoiceTreatment(source, commit));
		await waitFor(() => expect(result.current.mode).toBe("quality"));
		act(() => result.current.toggle(true));
		expect(run).not.toHaveBeenCalled();
		expect(result.current.confirmation).toBe("preview");
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.cancel());
		expect(result.current.confirmation).toBeNull();
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.selectMode("quality"));
		act(() => result.current.confirm());
		await waitFor(() => expect(result.current.preview?.treated).toBe("/treated.mp4"));
		expect(run).toHaveBeenCalledWith(
			expect.objectContaining({ sourcePath: "/source.mp4", mode: "quality", preview: true }),
		);
		expect(commit).not.toHaveBeenCalled();
	});

	const treated: AxcutAsset = {
		...source,
		voiceTreatment: { mode: "quality", path: "/old.mp4" },
	};

	it("previews a pending mode and applies it only when requested", async () => {
		run
			.mockResolvedValueOnce({
				success: true,
				path: "/fast.wav",
				originalPreviewPath: "/original.wav",
			})
			.mockResolvedValueOnce({ success: true, path: "/fast.mp4" });
		const { result, rerender } = renderHook(({ asset }) => useVoiceTreatment(asset, commit), {
			initialProps: { asset: treated },
		});
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("fast"));
		expect(result.current.appliedMode).toBe("quality");
		await waitFor(() => expect(result.current.preview?.treated).toBe("/fast.wav"));
		expect(run).toHaveBeenNthCalledWith(
			1,
			expect.objectContaining({ sourcePath: "/source.mp4", mode: "fast", preview: true }),
		);
		expect(commit).not.toHaveBeenCalled();
		act(() => result.current.request("apply"));
		await waitFor(() =>
			expect(commit).toHaveBeenCalledWith("project", treated, { mode: "fast", path: "/fast.mp4" }),
		);
		const fast: AxcutAsset = { ...source, voiceTreatment: { mode: "fast", path: "/fast.mp4" } };
		rerender({ asset: fast });
		await waitFor(() => expect(result.current.working).toBeNull());
		act(() => result.current.request("apply"));
		expect(run).toHaveBeenCalledTimes(2);
		expect(result.current.preview?.treated).toBe("/fast.wav");
		act(() => {
			void result.current.restore(true);
		});
		await waitFor(() => expect(commit).toHaveBeenLastCalledWith("project", fast, undefined, true));
		expect(result.current.preview).toBeNull();
	});

	it("reuses previews by mode until the timeline changes", async () => {
		run.mockImplementation(async ({ mode }) => ({
			success: true,
			path: "/" + mode + ".wav",
			originalPreviewPath: "/original.wav",
		}));
		const { result, rerender } = renderHook(
			({ timelineKey }) => useVoiceTreatment(treated, commit, timelineKey),
			{ initialProps: { timelineKey: "first cut" } },
		);
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("quality"));
		await waitFor(() => expect(result.current.preview?.treated).toBe("/quality.wav"));
		act(() => result.current.selectMode("enhance"));
		await waitFor(() => expect(result.current.preview?.treated).toBe("/enhance.wav"));
		act(() => result.current.selectMode("quality"));
		expect(result.current.preview?.treated).toBe("/quality.wav");
		act(() => result.current.selectMode("enhance"));
		expect(result.current.preview?.treated).toBe("/enhance.wav");
		expect(run).toHaveBeenCalledTimes(2);

		rerender({ timelineKey: "new cut" });
		expect(result.current.preview).toBeNull();
		expect(window.electronAPI.discardVoicePreview).toHaveBeenCalledWith(
			run.mock.calls[0][0].previewScope,
		);
		act(() => result.current.selectMode("enhance"));
		await waitFor(() => expect(result.current.preview?.treated).toBe("/enhance.wav"));
		expect(run).toHaveBeenCalledTimes(3);
		expect(run.mock.calls[2][0].previewScope).not.toBe(run.mock.calls[0][0].previewScope);
	});

	it("keeps the applied mode when changing treatment fails", async () => {
		run.mockRejectedValue(new Error("Failed to process"));
		const { result } = renderHook(() => useVoiceTreatment(treated, commit));
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("enhance"));
		await waitFor(() => expect(result.current.error).toBe("voiceTreatment.failed"));
		expect(result.current.appliedMode).toBe("quality");
		expect(result.current.mode).toBe("enhance");
		expect(commit).not.toHaveBeenCalled();
	});

	it("keeps an Apply running when the source panel unmounts and releases a rejected result", async () => {
		let finish!: (result: { success: true; path: string }) => void;
		run
			.mockResolvedValueOnce({
				success: true,
				path: "/preview.wav",
				originalPreviewPath: "/original.wav",
			})
			.mockReturnValueOnce(
				new Promise((resolve) => {
					finish = resolve;
				}),
			);
		commit.mockResolvedValue(false);
		const { result, unmount } = renderHook(() => useVoiceTreatment(treated, commit));
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("fast"));
		await waitFor(() => expect(result.current.preview).not.toBeNull());
		act(() => result.current.request("apply"));
		const id = run.mock.calls[1][0].id;
		unmount();
		expect(cancel).not.toHaveBeenCalledWith(id);
		await act(async () => finish({ success: true, path: "/candidate.mp4" }));
		await waitFor(() => expect(release).toHaveBeenCalledWith(id, false));
		expect(commit).toHaveBeenCalledWith("project", treated, {
			mode: "fast",
			path: "/candidate.mp4",
		});
	});

	it("leaves known system-audio recordings untouched", async () => {
		const { result } = renderHook(() =>
			useVoiceTreatment({ ...source, hasSystemAudio: true }, commit),
		);
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.toggle(true));
		act(() => result.current.request("apply"));
		expect(result.current.includesSystemAudio).toBe(true);
		expect(result.current.confirmation).toBeNull();
		expect(run).not.toHaveBeenCalled();
	});

	it("keeps the first Apply cancellable after reopening an untreated source", async () => {
		const narration: AxcutAsset = { ...source, kind: "audio", originalPath: "/narration.wav" };
		let finish!: (result: { success: false; cancelled: true }) => void;
		run.mockReturnValue(
			new Promise((resolve) => {
				finish = resolve;
			}),
		);
		const panel = renderHook(() => useVoiceTreatment(narration, commit));
		await waitFor(() => expect(panel.result.current.modes).not.toBeNull());
		act(() => panel.result.current.request("apply", "enhance"));
		const { id } = run.mock.calls[0][0];
		panel.unmount();

		const reopened = renderHook(() => useVoiceTreatment(narration, commit));
		expect(reopened.result.current.enabled).toBe(true);
		expect(reopened.result.current.working).toBe("apply");
		expect(reopened.result.current.mode).toBe("enhance");
		act(() => reopened.result.current.cancel());
		expect(cancel).toHaveBeenCalledWith(id);
		await act(async () => finish({ success: false, cancelled: true }));
		expect(reopened.result.current.working).toBeNull();
		expect(reopened.result.current.enabled).toBe(false);
	});

	it("tracks progress only for the current job and clears it after cancelling", async () => {
		let finish!: (value: { success: false; cancelled: true }) => void;
		run.mockReturnValue(
			new Promise((resolve) => {
				finish = resolve;
			}),
		);
		const { result } = renderHook(() => useVoiceTreatment(treated, commit));
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("fast"));
		const { id } = run.mock.calls[0][0];
		const update = subscribe.mock.calls[0][0];
		act(() => update({ id: "other", phase: "processing", fraction: 0.9 }));
		expect(result.current.progress?.phase).toBe("preparing");
		act(() => update({ id, phase: "processing", fraction: 0.4 }));
		expect(result.current.progress?.fraction).toBe(0.4);
		act(() => result.current.cancel());
		expect(cancel).toHaveBeenCalledWith(id);
		await act(async () => finish({ success: false, cancelled: true }));
		expect(result.current.progress).toBeNull();
		expect(result.current.appliedMode).toBe("quality");
		expect(commit).not.toHaveBeenCalled();
	});

	it("requires explicit cloud upload consent before running elevenlabs-isolation", async () => {
		vi.stubGlobal("electronAPI", {
			availableVoiceTreatments: async () => ["fast", "quality", "enhance", "elevenlabs-isolation"],
			runVoiceTreatment: run,
			onVoiceTreatmentProgress: subscribe,
			cancelVoiceTreatment: cancel,
			releaseVoiceTreatment: release,
			discardVoicePreview: vi.fn().mockResolvedValue(undefined),
		});
		const narration: AxcutAsset = {
			...source,
			kind: "audio",
			originalPath: "/narration.wav",
			voiceTreatment: { mode: "quality", path: "/old.wav" },
		};
		run.mockResolvedValue({
			success: true,
			path: "/isolated.wav",
			originalPreviewPath: "/dry.wav",
		});
		const { result } = renderHook(() => useVoiceTreatment(narration, commit));
		await waitFor(() => expect(result.current.modes).toContain("elevenlabs-isolation"));

		act(() => result.current.selectMode("elevenlabs-isolation"));
		expect(run).not.toHaveBeenCalled();
		expect(result.current.confirmation).toBe("preview");
		expect(result.current.confirmationKind).toBe("cloud");

		act(() => result.current.cancel());
		expect(result.current.confirmation).toBeNull();
		expect(run).not.toHaveBeenCalled();

		act(() => result.current.selectMode("elevenlabs-isolation"));
		expect(result.current.confirmationKind).toBe("cloud");
		act(() => result.current.confirm());
		await waitFor(() => expect(result.current.preview?.treated).toBe("/isolated.wav"));
		expect(run).toHaveBeenCalledWith(
			expect.objectContaining({
				sourcePath: "/narration.wav",
				mode: "elevenlabs-isolation",
				preview: true,
			}),
		);
	});
});
