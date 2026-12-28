import { describe, expect, it } from "vitest";
import { audioNormalizationTarget, normalizationCacheKey } from "./audioNormalization";

describe("audio normalization targets", () => {
	it("preserves legacy voiceover and music behavior", () => {
		expect(audioNormalizationTarget({ kind: "voiceover" })).toBe(-16);
		expect(audioNormalizationTarget({ kind: "music" })).toBeNull();
	});
	it("supports all presets and explicit off", () => {
		for (const preset of ["-23", "-16", "-14", "-12"] as const) {
			expect(audioNormalizationTarget({ kind: "music", normalization: preset })).toBe(
				Number(preset),
			);
		}
		expect(audioNormalizationTarget({ kind: "voiceover", normalization: "off" })).toBeNull();
	});
	it("does not reuse a stale gain for different targets", () => {
		expect(normalizationCacheKey("/take.wav", -16)).toBe("/take.wav");
		expect(normalizationCacheKey("/take.wav", -14)).not.toBe(
			normalizationCacheKey("/take.wav", -12),
		);
	});
});
