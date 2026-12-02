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
const commit = vi.fn<CommitVoiceTreatment>();
const subscribe = vi.fn<(update: (progress: VoiceTreatmentProgress) => void) => () => void>();

beforeEach(() => {
	run.mockReset();
	cancel.mockReset();
	subscribe.mockReset().mockReturnValue(() => undefined);
	commit.mockReset().mockResolvedValue(true);
	vi.stubGlobal("electronAPI", {
		availableVoiceTreatments: async () => ["fast", "quality", "enhance"],
		runVoiceTreatment: run,
		onVoiceTreatmentProgress: subscribe,
		cancelVoiceTreatment: cancel,
		discardVoicePreview: vi.fn().mockResolvedValue(undefined),
	});
});
afterEach(() => vi.unstubAllGlobals());

describe("inline voice treatment", () => {
	it("asks about voice-only video on first use, and starts Quality after confirmation", async () => {
		run.mockResolvedValue({ success: true, path: "/treated.mp4" });
		const { result } = renderHook(() => useVoiceTreatment(source, commit));
		await waitFor(() => expect(result.current.mode).toBe("quality"));
		act(() => result.current.toggle(true));
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.request("apply"));
		expect(result.current.confirmation).toBe("apply");
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.cancel());
		expect(result.current.confirmation).toBeNull();
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.request("apply"));
		act(() => result.current.confirm());
		await waitFor(() =>
			expect(commit).toHaveBeenCalledWith("project", source, {
				mode: "quality",
				path: "/treated.mp4",
			}),
		);
		expect(run).toHaveBeenCalledWith(
			expect.objectContaining({ sourcePath: "/source.mp4", preview: false }),
		);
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
		expect(run).not.toHaveBeenCalled();
		expect(result.current.appliedMode).toBe("quality");
		act(() => result.current.request("preview"));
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
		act(() => {
			void result.current.restore(true);
		});
		await waitFor(() => expect(commit).toHaveBeenLastCalledWith("project", fast, undefined, true));
		expect(result.current.preview).toBeNull();
	});

	it("keeps the applied mode when changing treatment fails", async () => {
		run.mockRejectedValue(new Error("Failed to process"));
		const { result } = renderHook(() => useVoiceTreatment(treated, commit));
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("enhance"));
		act(() => result.current.request("apply"));
		await waitFor(() => expect(result.current.error).toBe("voiceTreatment.failed"));
		expect(result.current.appliedMode).toBe("quality");
		expect(result.current.mode).toBe("enhance");
		expect(commit).not.toHaveBeenCalled();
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
		act(() => result.current.request("apply"));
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
});
