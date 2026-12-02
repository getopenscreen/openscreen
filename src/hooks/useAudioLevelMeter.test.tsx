// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useAudioLevelMeter } from "./useAudioLevelMeter";

const FREQUENCY = new Uint8Array(128).fill(50);
let rafCallback: (() => void) | null = null;

beforeEach(() => {
	rafCallback = null;
	vi.stubGlobal("navigator", {
		mediaDevices: {
			getUserMedia: vi.fn().mockResolvedValue({
				getTracks: () => [{ stop: vi.fn() }],
			}),
		},
	});
	vi.stubGlobal(
		"AudioContext",
		class {
			state = "running";
			createAnalyser() {
				return {
					fftSize: 0,
					smoothingTimeConstant: 0,
					frequencyBinCount: FREQUENCY.length,
					getByteFrequencyData: (target: Uint8Array) => target.set(FREQUENCY),
					connect: vi.fn(),
				};
			}
			createMediaStreamSource() {
				return { connect: vi.fn() };
			}
			resume() {
				return Promise.resolve();
			}
			close() {
				return Promise.resolve();
			}
		},
	);
	vi.stubGlobal("requestAnimationFrame", (cb: () => void) => {
		rafCallback = cb;
		return 1;
	});
	vi.stubGlobal("cancelAnimationFrame", () => undefined);
});

afterEach(() => {
	vi.unstubAllGlobals();
});

const tick = async () => {
	await act(async () => {
		rafCallback?.();
	});
};

describe("useAudioLevelMeter reflects the recording trim (#1631)", () => {
	it("scales the bar with gainDb and clamps boosts at 100", async () => {
		const { result, rerender } = renderHook(
			({ gainDb }: { gainDb: number }) => useAudioLevelMeter({ enabled: true, gainDb }),
			{ initialProps: { gainDb: 0 } },
		);
		await waitFor(() => expect(rafCallback).not.toBeNull());
		await tick();
		const base = result.current.level;
		expect(base).toBeGreaterThan(0);

		rerender({ gainDb: 12 }); // 10^(12/20) = 4x
		await tick();
		expect(result.current.level).toBeCloseTo(Math.min(100, base * 4), 1);

		rerender({ gainDb: -24 }); // 10^(-24/20) ≈ 0.063x
		await tick();
		expect(result.current.level).toBeCloseTo(base * 10 ** (-24 / 20), 1);
	});

	it("does not reopen the stream when only the trim changes", async () => {
		const getUserMedia = vi.fn().mockResolvedValue({ getTracks: () => [{ stop: vi.fn() }] });
		vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });

		const { rerender } = renderHook(
			({ gainDb }: { gainDb: number }) => useAudioLevelMeter({ enabled: true, gainDb }),
			{ initialProps: { gainDb: 0 } },
		);
		await waitFor(() => expect(getUserMedia).toHaveBeenCalledTimes(1));

		rerender({ gainDb: 6 });
		await tick();
		expect(getUserMedia).toHaveBeenCalledTimes(1);
	});
});
