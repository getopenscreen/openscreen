// @vitest-environment jsdom

import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import type { CommitVoiceTreatment } from "@/lib/ai-edition/voiceTreatment";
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

beforeEach(() => {
	run.mockReset();
	cancel.mockReset();
	commit.mockReset().mockResolvedValue(true);
	vi.stubGlobal("electronAPI", {
		availableVoiceTreatments: async () => ["fast", "quality", "enhance"],
		runVoiceTreatment: run,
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
		expect(result.current.confirmation).toBe("apply");
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.cancel());
		expect(result.current.confirmation).toBeNull();
		expect(run).not.toHaveBeenCalled();
		act(() => result.current.toggle(true));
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

	it("applies a new mode directly and previews the applied mode without replacing it", async () => {
		run.mockResolvedValueOnce({ success: true, path: "/fast.mp4" }).mockResolvedValueOnce({
			success: true,
			path: "/fast.wav",
			originalPreviewPath: "/original.wav",
		});
		const { result, rerender } = renderHook(({ asset }) => useVoiceTreatment(asset, commit), {
			initialProps: { asset: treated },
		});
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("fast"));
		await waitFor(() =>
			expect(commit).toHaveBeenCalledWith("project", treated, {
				mode: "fast",
				path: "/fast.mp4",
			}),
		);
		expect(run).toHaveBeenNthCalledWith(
			1,
			expect.objectContaining({ sourcePath: "/source.mp4", mode: "fast", preview: false }),
		);
		const fast: AxcutAsset = { ...source, voiceTreatment: { mode: "fast", path: "/fast.mp4" } };
		rerender({ asset: fast });
		await waitFor(() => expect(result.current.working).toBeNull());
		act(() => result.current.request("preview"));
		await waitFor(() => expect(result.current.preview?.treated).toBe("/fast.wav"));
		expect(run).toHaveBeenNthCalledWith(
			2,
			expect.objectContaining({ sourcePath: "/source.mp4", mode: "fast", preview: true }),
		);
		expect(commit).toHaveBeenCalledTimes(1);
		act(() => result.current.toggle(false));
		await waitFor(() => expect(commit).toHaveBeenLastCalledWith("project", fast));
		expect(result.current.preview).toBeNull();
		expect(run).toHaveBeenCalledTimes(2);
	});

	it("keeps the applied mode when changing treatment fails", async () => {
		run.mockRejectedValue(new Error("Failed to process"));
		const { result } = renderHook(() => useVoiceTreatment(treated, commit));
		await waitFor(() => expect(result.current.modes).not.toBeNull());
		act(() => result.current.selectMode("enhance"));
		await waitFor(() => expect(result.current.error).toBe("voiceTreatment.failed"));
		expect(result.current.mode).toBe("quality");
		expect(commit).not.toHaveBeenCalled();
	});
});
