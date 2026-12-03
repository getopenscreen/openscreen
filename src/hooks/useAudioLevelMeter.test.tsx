// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useAudioLevelMeter } from "./useAudioLevelMeter";

const FREQUENCY = new Uint8Array(128).fill(50);
let rafCallback: (() => void) | null = null;
let gainNodes: Array<{
	gain: { value: number };
	connect: ReturnType<typeof vi.fn>;
	disconnect: ReturnType<typeof vi.fn>;
}> = [];
let sources: Array<{ connect: ReturnType<typeof vi.fn> }> = [];

beforeEach(() => {
	rafCallback = null;
	gainNodes = [];
	sources = [];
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
					// Stand in for the analyser reading a gain-adjusted signal: the
					// hook must put the trim before this call, not multiply its bytes.
					getByteFrequencyData: (target: Uint8Array) => {
						const gain = gainNodes.at(-1)?.gain.value ?? 1;
						for (let i = 0; i < target.length; i++) {
							target[i] = Math.min(255, Math.round(FREQUENCY[i] * gain));
						}
					},
					connect: vi.fn(),
				};
			}
			createGain() {
				const node = {
					gain: { value: 1 },
					connect: vi.fn(),
					disconnect: vi.fn(),
				};
				gainNodes.push(node);
				return node;
			}
			createMediaStreamSource() {
				const source = { connect: vi.fn() };
				sources.push(source);
				return source;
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
	it("applies the trim through a GainNode before analysis and clamps boosts at 100", async () => {
		const { result, rerender } = renderHook(
			({ gainDb }: { gainDb: number }) => useAudioLevelMeter({ enabled: true, gainDb }),
			{ initialProps: { gainDb: 0 } },
		);
		await waitFor(() => expect(rafCallback).not.toBeNull());
		await tick();
		const base = result.current.level;
		expect(base).toBeGreaterThan(0);
		expect(gainNodes).toHaveLength(1);
		// Source -> gain -> analyser, never source -> analyser with a scaled byte.
		expect(sources[0].connect).toHaveBeenCalledWith(gainNodes[0]);
		expect(gainNodes[0].connect).toHaveBeenCalled();
		expect(gainNodes[0].gain.value).toBe(1);

		rerender({ gainDb: 12 }); // 10^(12/20) ≈ 3.98x
		await tick();
		expect(gainNodes[0].gain.value).toBeCloseTo(10 ** (12 / 20), 5);
		expect(result.current.level).toBe(100);

		rerender({ gainDb: -24 }); // 10^(-24/20) ≈ 0.063x
		await tick();
		expect(gainNodes[0].gain.value).toBeCloseTo(10 ** (-24 / 20), 5);
		expect(result.current.level).toBeLessThan(base / 5);
		expect(result.current.level).toBeGreaterThan(0);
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
		expect(gainNodes).toHaveLength(1);
		expect(gainNodes[0].gain.value).toBeCloseTo(10 ** (6 / 20), 5);
	});
});
