import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { fitVoiceLength, matchVoicePreview, readVoiceWav, writeVoiceWav } from "./voiceWav";

function pcm(values: number[]) {
	const samples = Buffer.alloc(values.length * 2);
	values.forEach((sample, index) => samples.writeInt16LE(sample, index * 2));
	return samples;
}

describe("voice PCM", () => {
	it("round-trips mono 48 kHz PCM and rejects malformed audio", async () => {
		const directory = await mkdtemp(path.join(os.tmpdir(), "voice-wav-"));
		try {
			const file = path.join(directory, "áudio.wav");
			const samples = pcm([1, -1001, 32000]);
			await writeVoiceWav(file, samples);
			expect(await readVoiceWav(file)).toEqual(samples);
			await writeFile(file, Buffer.alloc(45));
			await expect(readVoiceWav(file)).rejects.toThrow("Expected a WAV file");
		} finally {
			await rm(directory, { recursive: true, force: true });
		}
	});

	it("preserves the source length and pads short engine output", () => {
		expect(fitVoiceLength(pcm([2, 4]), 6)).toEqual(pcm([2, 4, 0]));
		expect(fitVoiceLength(pcm([2, 4]), 2)).toEqual(pcm([2]));
	});

	it("matches preview levels without changing the source samples or clipping", () => {
		const original = pcm([31500, -31500]);
		const treated = pcm([15750, -15750]);
		const [dry, wet] = matchVoicePreview(original, treated);
		expect(dry).toEqual(wet);
		expect(dry.readInt16LE(0)).toBeLessThan(32767);
		expect(original.readInt16LE(0)).toBe(31500);
	});

	it("levels a quiet preview to the editor reference with peak protection on both sides", () => {
		const quiet = pcm([2000, -2000, 24000, -24000]);
		const treated = pcm([1000, -1000, 12000, -12000]);
		const [dry, wet] = matchVoicePreview(quiet, treated, 10 * Math.log10(4));
		expect(dry).toEqual(wet);
		expect(dry.readInt16LE(0)).toBe(4000);
		expect(dry.readInt16LE(4)).toBeGreaterThan(30000);
		expect(dry.readInt16LE(4)).toBeLessThan(32767);
		expect(quiet.readInt16LE(0)).toBe(2000);
	});
});
