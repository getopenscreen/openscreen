// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useAudioLevelMeter } from "./useAudioLevelMeter";

// AnalyserNode's default mapping: bytes are decibels linearly rescaled from
// [minDecibels, maxDecibels] to [0, 255], clipped. A signal gain shifts the
// decibels; it does not multiply the byte coordinates (CodeRabbit on #1631).
const MIN_DB = -100;
const MAX_DB = -30;

function byteForGain(base: number, gainDb: number): number {
	const db = MIN_DB + (base / 255) * (MAX_DB - MIN_DB) + gainDb;
	return Math.max(0, Math.min(255, Math.floor((255 * (db - MIN_DB)) / (MAX_DB - MIN_DB))));
}

function levelForGain(gainDb: number): number {
	const byte = byteForGain(50, gainDb);
	return Math.min(100, (byte / 255) * 100 * 2);
}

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
					// hook must put the trim before this call, and a gain shifts the
					// dB coordinate rather than scaling the byte.
					getByteFrequencyData: (target: Uint8Array) => {
						const gain = gainNodes.at(-1)?.gain.value ?? 1;
						const gainDb = 20 * Math.log10(gain);
						for (let i = 0; i < target.length; i++) {
							target[i] = byteForGain(FREQUENCY[i], gainDb);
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
	it("applies the trim through a GainNode before the dB-to-byte analysis", async () => {
		const { result, rerender } = renderHook(
			({ gainDb }: { gainDb: number }) => useAudioLevelMeter({ enabled: true, gainDb }),
			{ initialProps: { gainDb: 0 } },
		);
		await waitFor(() => expect(rafCallback).not.toBeNull());
		await tick();
		const base = result.current.level;
		expect(base).toBeCloseTo(levelForGain(0), 1);
		expect(gainNodes).toHaveLength(1);
		// Source -> gain -> analyser, never source -> analyser with a scaled byte.
		expect(sources[0].connect).toHaveBeenCalledWith(gainNodes[0]);
		expect(gainNodes[0].connect).toHaveBeenCalled();
		expect(gainNodes[0].gain.value).toBe(1);

		rerender({ gainDb: 12 }); // shifts the byte from ~50 to ~93, not to 255
		await tick();
		expect(gainNodes[0].gain.value).toBeCloseTo(10 ** (12 / 20), 5);
		expect(result.current.level).toBeCloseTo(levelForGain(12), 1);

		rerender({ gainDb: -24 }); // below the analyser floor: clips to zero
		await tick();
		expect(gainNodes[0].gain.value).toBeCloseTo(10 ** (-24 / 20), 5);
		expect(result.current.level).toBe(levelForGain(-24));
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
