import { beforeEach, describe, expect, it, vi } from "vitest";

const streamMock = vi.fn();
vi.mock("../stt/extractAudio", async (importOriginal) => ({
	...(await importOriginal<typeof import("../stt/extractAudio")>()),
	streamMono16kPcm: (...args: unknown[]) => streamMock(...args),
}));

const { FfmpegUnavailableError, MediaUnreadableError, NoAudioTrackError, SAMPLE_RATE } =
	await import("../stt/extractAudio");
const { detectSilences, MIN_SILENCE_SEC, SilenceDetector } = await import("./silenceDetection");

// One 20 ms window: the tolerance on where a silence starts and ends.
const WINDOW_SEC = 0.02;

function mulberry32(seed: number): () => number {
	let a = seed;
	return () => {
		a = (a + 0x6d2b79f5) | 0;
		let t = Math.imul(a ^ (a >>> 15), 1 | a);
		t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

const amplitude = (db: number) => 10 ** (db / 20);

/** One word: a few harmonics, a syllable-rate swell, 10 ms edges, scaled to `levelDb` RMS. */
function word(samples: number, rand: () => number, levelDb: number): Float32Array {
	const f0 = 110 + rand() * 110;
	const syllableHz = 4 + rand() * 2;
	const edge = 0.01 * SAMPLE_RATE;
	const out = new Float32Array(samples);
	let sumSquares = 0;
	for (let i = 0; i < samples; i++) {
		const t = i / SAMPLE_RATE;
		let v = 0;
		for (let k = 1; k <= 4; k++) v += Math.sin(2 * Math.PI * k * f0 * t) / k;
		const swell = 0.65 + 0.35 * Math.sin(2 * Math.PI * syllableHz * t);
		const ramp = Math.min(1, i / edge, (samples - 1 - i) / edge);
		out[i] = v * swell * 0.5 * (1 - Math.cos(Math.PI * ramp));
		sumSquares += out[i] * out[i];
	}
	const scale = amplitude(levelDb) / Math.sqrt(sumSquares / samples);
	for (let i = 0; i < samples; i++) out[i] *= scale;
	return out;
}

/** `seconds` of speech: words of 150-400 ms, breaths of 60-250 ms between them (never
 *  half a second, so a breath is never a silence), ending on a word. */
function speech(seconds: number, rand: () => number, levelDb = -20): Float32Array {
	const total = Math.round(seconds * SAMPLE_RATE);
	const out = new Float32Array(total);
	for (let at = 0; at < total; ) {
		let length = Math.round((0.15 + rand() * 0.25) * SAMPLE_RATE);
		const breath = Math.round((0.06 + rand() * 0.19) * SAMPLE_RATE);
		if (total - at - length < 0.4 * SAMPLE_RATE) length = total - at;
		out.set(word(length, rand, levelDb), at);
		at += length + breath;
	}
	return out;
}

function addRoomTone(pcm: Float32Array, db: number, rand: () => number): void {
	const sigma = amplitude(db);
	for (let i = 0; i < pcm.length; i++) {
		pcm[i] += sigma * Math.sqrt(-2 * Math.log(1 - rand())) * Math.cos(2 * Math.PI * rand());
	}
}

type Part = { speechSec: number } | { gapSec: number };

/** The parts laid end to end, with `roomToneDb` of noise under all of it, or none: digital zero. */
function render(parts: Part[], roomToneDb: number | null, seed = 1) {
	const rand = mulberry32(seed);
	const pieces: Float32Array[] = [];
	const gaps: Array<{ startSec: number; endSec: number }> = [];
	let at = 0;
	for (const part of parts) {
		const piece =
			"speechSec" in part
				? speech(part.speechSec, rand)
				: new Float32Array(Math.round(part.gapSec * SAMPLE_RATE));
		if ("gapSec" in part)
			gaps.push({ startSec: at / SAMPLE_RATE, endSec: (at + piece.length) / SAMPLE_RATE });
		pieces.push(piece);
		at += piece.length;
	}
	const pcm = new Float32Array(at);
	let offset = 0;
	for (const piece of pieces) {
		pcm.set(piece, offset);
		offset += piece.length;
	}
	if (roomToneDb !== null) addRoomTone(pcm, roomToneDb, rand);
	return { pcm, gaps, durationSec: at / SAMPLE_RATE };
}

function detect(pcm: Float32Array, chunkSizes: number[] = [pcm.length]) {
	const detector = new SilenceDetector();
	for (let at = 0, i = 0; at < pcm.length; i++) {
		const size = chunkSizes[i % chunkSizes.length];
		detector.push(pcm.subarray(at, at + size));
		at += size;
	}
	return detector.finish();
}

function expectStretches(
	found: Array<{ startSec: number; endSec: number }>,
	truth: Array<{ startSec: number; endSec: number }>,
) {
	expect(found).toHaveLength(truth.length);
	truth.forEach((expected, i) => {
		expect(Math.abs(found[i].startSec - expected.startSec)).toBeLessThanOrEqual(WINDOW_SEC + 1e-9);
		expect(Math.abs(found[i].endSec - expected.endSec)).toBeLessThanOrEqual(WINDOW_SEC + 1e-9);
		expect(found[i].endSec - found[i].startSec).toBeGreaterThanOrEqual(MIN_SILENCE_SEC);
	});
}

describe("SilenceDetector", () => {
	describe.each([-50, -42])("with room tone at %i dBFS under everything", (roomToneDb) => {
		it("finds pauses of 0.8, 2 and 5 s to within a window", () => {
			const { pcm, gaps } = render(
				[
					{ speechSec: 3.0137 },
					{ gapSec: 0.8 },
					{ speechSec: 2.9 },
					{ gapSec: 2 },
					{ speechSec: 3.31 },
					{ gapSec: 5 },
					{ speechSec: 2.5 },
				],
				roomToneDb,
			);
			expectStretches(detect(pcm).silences, gaps);
		});

		it("does not report a 0.3 s pause: that is a breath", () => {
			const { pcm } = render([{ speechSec: 4 }, { gapSec: 0.3 }, { speechSec: 4 }], roomToneDb);
			expect(detect(pcm).silences).toEqual([]);
		});

		it("finds leading and trailing silence, the last one running to the end of the audio", () => {
			// 0.9007 s is not a whole number of windows: the audio ends part-way through one.
			const { pcm, gaps, durationSec } = render(
				[{ gapSec: 1.2 }, { speechSec: 4 }, { gapSec: 0.9007 }],
				roomToneDb,
			);
			const found = detect(pcm);
			expectStretches(found.silences, gaps);
			expect(found.silences[0].startSec).toBe(0);
			expect(found.silences[1].endSec).toBe(durationSec);
			expect(found.durationSec).toBe(durationSec);
		});

		it("finds the same silences however the samples are chunked", () => {
			const { pcm } = render(
				[{ speechSec: 3 }, { gapSec: 0.8 }, { speechSec: 3 }, { gapSec: 2 }, { speechSec: 2 }],
				roomToneDb,
			);
			const whole = detect(pcm);
			expect(whole.silences).toHaveLength(2);
			// Odd sizes that straddle the 320-sample window both ways, and a one-sample chunk.
			expect(detect(pcm, [1, 7, 319, 321, 1000, 4097])).toEqual(whole);
			expect(detect(pcm, [333])).toEqual(whole);
		});
	});

	it("finds digital-zero gaps with no room tone at all", () => {
		const { pcm, gaps } = render(
			[{ speechSec: 3 }, { gapSec: 0.8 }, { speechSec: 3.3 }, { gapSec: 2 }, { speechSec: 3 }],
			null,
		);
		expectStretches(detect(pcm).silences, gaps);
	});

	it("finds a muted stretch inside a steady tone, where nothing else stands out", () => {
		// Floor and loud end are the same tone, 0 dB apart: the spread rule says "no pause
		// stands out", yet a second of exact zeros in the middle is silence all the same.
		const tone = (seconds: number) =>
			Float32Array.from({ length: Math.round(seconds * SAMPLE_RATE) }, (_, i) =>
				Math.fround(0.1 * Math.sin((2 * Math.PI * 440 * i) / SAMPLE_RATE)),
			);
		const pcm = new Float32Array(13 * SAMPLE_RATE);
		pcm.set(tone(6), 0);
		pcm.set(tone(6), 7 * SAMPLE_RATE);
		expectStretches(detect(pcm).silences, [{ startSec: 6, endSec: 7 }]);
	});

	it("keeps the soft tail of a word as sound when loud speech sits over room tone", () => {
		// A word's last 100 ms, about 9 dB over a -42 dBFS room tone, after speech near -12 dBFS.
		// A threshold a third of the way up that spread sat above the tail and the silence began
		// 100 ms early; the threshold has to clear the room tone's fluctuation, not the tail.
		const rand = mulberry32(21);
		const before = speech(3, rand, -12);
		const after = speech(3, rand, -12);
		const hum = Float32Array.from({ length: Math.round(0.1 * SAMPLE_RATE) }, (_, i) =>
			Math.fround(amplitude(-34) * Math.SQRT2 * Math.sin((2 * Math.PI * 300 * i) / SAMPLE_RATE)),
		);
		const gap = Math.round(1.5 * SAMPLE_RATE);
		const pcm = new Float32Array(before.length + hum.length + gap + after.length);
		pcm.set(before, 0);
		pcm.set(hum, before.length);
		pcm.set(after, before.length + hum.length + gap);
		addRoomTone(pcm, -42, rand);

		const tailEnd = (before.length + hum.length) / SAMPLE_RATE;
		expectStretches(detect(pcm).silences, [{ startSec: tailEnd, endSec: tailEnd + 1.5 }]);
	});

	it("finds one pause among a minute of speech, where pauses are under 5% of the audio", () => {
		const { pcm, gaps } = render([{ speechSec: 30.3 }, { gapSec: 0.8 }, { speechSec: 29.1 }], -45);
		expectStretches(detect(pcm).silences, gaps);
	});

	it("finds the silence around a few seconds of speech in a long quiet clip", () => {
		// Sound is under 5% of the windows here: the loud end must still be the speech.
		const { pcm, gaps } = render([{ gapSec: 30 }, { speechSec: 2 }, { gapSec: 28 }], -50);
		expectStretches(detect(pcm).silences, gaps);
	});

	it("reports nothing for silence alone: a clip that is all silent is not one big cut", () => {
		const zeros = detect(new Float32Array(10 * SAMPLE_RATE));
		expect(zeros).toEqual({ silences: [], durationSec: 10 });
		// Under the digital-silence line, like a 16-bit file's dither.
		const rand = mulberry32(3);
		const dither = Float32Array.from({ length: 10 * SAMPLE_RATE }, () => (rand() - 0.5) * 1e-5);
		expect(detect(dither).silences).toEqual([]);
	});

	it("reports nothing for room tone alone", () => {
		const { pcm } = render([{ gapSec: 10 }], -50);
		expect(detect(pcm).silences).toEqual([]);
	});

	it("reports nothing for sound with no pause in it", () => {
		const steady = Float32Array.from({ length: 10 * SAMPLE_RATE }, (_, i) =>
			Math.fround(0.1 * Math.sin((2 * Math.PI * 440 * i) / SAMPLE_RATE)),
		);
		expect(detect(steady).silences).toEqual([]);
		// Speech whose breaths all stay under half a second.
		const { pcm } = render([{ speechSec: 20 }], -50);
		expect(detect(pcm).silences).toEqual([]);
	});

	it("reports nothing, and a zero length, for no samples at all", () => {
		expect(new SilenceDetector().finish()).toEqual({ silences: [], durationSec: 0 });
	});
});

describe("detectSilences", () => {
	beforeEach(() => {
		streamMock.mockReset();
	});

	it("measures what the decoder streams, in as many pieces as it sends", async () => {
		const { pcm, gaps, durationSec } = render(
			[{ speechSec: 3 }, { gapSec: 1.5 }, { speechSec: 3 }],
			-50,
		);
		streamMock.mockImplementation(async (_path: string, onSamples: (c: Float32Array) => void) => {
			onSamples(pcm.subarray(0, 50_001));
			onSamples(pcm.subarray(50_001));
			return pcm.length;
		});

		const result = await detectSilences("/tmp/a.mp4");
		expect(result.success).toBe(true);
		expect(result.durationSec).toBe(durationSec);
		expectStretches(result.silences ?? [], gaps);
		expect(streamMock.mock.calls[0][0]).toBe("/tmp/a.mp4");
	});

	it("asks the decoder for a clean exit, so a decode that died halfway is not measured as the whole", async () => {
		// Transcription keeps the samples of a truncated file; a silence list for the decoded
		// prefix would offer cuts against a file whose end was never seen.
		streamMock.mockResolvedValue(0);
		await detectSilences("/tmp/a.mp4");
		expect(streamMock.mock.calls[0][2]).toMatchObject({ requireCleanExit: true });
	});

	it("fails, naming the file by its base name, when the decode ends partway", async () => {
		streamMock.mockRejectedValue(
			// The wording `streamMono16kPcm` gives it (extractAudio.test.ts pins that text).
			new Error(
				"ffmpeg exited with code 1 after decoding 12.3 s of /rec/a.mp4: Conversion failed!",
			),
		);
		expect(await detectSilences("/rec/a.mp4")).toEqual({
			success: false,
			message: "ffmpeg exited with code 1 after decoding 12.3 s of a.mp4: Conversion failed!",
		});
	});

	// The stderr below is what ffmpeg n8.1.2 printed for each case, through the decode's own
	// arguments, with the file name changed.
	const VIDEO_ONLY = [
		"[out#0/f32le @ 000001718d917b80] Output file does not contain any stream",
		"Error opening output file -.",
		"Error opening output files: Invalid argument",
	].join("\n");
	const MISSING = [
		"[in#0 @ 000001460fe1a880] Error opening input: No such file or directory",
		"Error opening input file /rec/gone.mp4.",
		"Error opening input files: No such file or directory",
	].join("\n");
	const CORRUPT = [
		"[in#0 @ 000002033befcb80] moov atom not found",
		"[in#0 @ 000002033befd080] Error opening input: Invalid data found when processing input",
		"Error opening input file /rec/broken.mp4.",
		"Error opening input files: Invalid data found when processing input",
	].join("\n");

	it("treats a file with no audio track as nothing to cut, not as a failure", async () => {
		streamMock.mockRejectedValue(new NoAudioTrackError("/rec/video.mp4", VIDEO_ONLY));
		expect(await detectSilences("/rec/video.mp4")).toEqual({
			success: true,
			silences: [],
			durationSec: 0,
		});
	});

	it("reads the wording of a stream map with no audio in it as nothing to cut as well", async () => {
		streamMock.mockRejectedValue(
			new NoAudioTrackError("/rec/video.mp4", "Stream map '0:a' matches no streams"),
		);
		expect(await detectSilences("/rec/video.mp4")).toEqual({
			success: true,
			silences: [],
			durationSec: 0,
		});
	});

	it("fails, not 'no silences', when ffmpeg stopped with nothing to say (a kill from outside)", async () => {
		// The decoder files a null exit code with an empty stderr under NoAudioTrackError too.
		streamMock.mockRejectedValue(new NoAudioTrackError("/rec/a.mp4", ""));
		expect(await detectSilences("/rec/a.mp4")).toEqual({
			success: false,
			message: "Cannot read a.mp4: ffmpeg stopped without saying why",
		});
	});

	it("fails for a decode that died with a stderr that does not say the audio is absent", async () => {
		streamMock.mockRejectedValue(new NoAudioTrackError("/rec/a.mp4", "Conversion failed!"));
		expect(await detectSilences("/rec/a.mp4")).toEqual({
			success: false,
			message: "Cannot read a.mp4: Conversion failed!",
		});
	});

	it("fails for a file that was moved or deleted, naming it by its base name", async () => {
		streamMock.mockRejectedValue(new NoAudioTrackError("/rec/gone.mp4", MISSING));
		expect(await detectSilences("/rec/gone.mp4")).toEqual({
			success: false,
			message: "Cannot read gone.mp4: No such file or directory",
		});
	});

	it("reads the older wording that leads with the file name", async () => {
		streamMock.mockRejectedValue(
			new NoAudioTrackError("/rec/gone.mp4", "/rec/gone.mp4: No such file or directory"),
		);
		expect((await detectSilences("/rec/gone.mp4")).message).toBe(
			"Cannot read gone.mp4: No such file or directory",
		);
	});

	it("fails for a corrupt file instead of reporting that it has no silences", async () => {
		streamMock.mockRejectedValue(new NoAudioTrackError("/rec/broken.mp4", CORRUPT));
		expect(await detectSilences("/rec/broken.mp4")).toEqual({
			success: false,
			message: "Cannot read broken.mp4: moov atom not found",
		});
	});

	it("words a read the OS refused for a person, without the internal marker or the path", async () => {
		streamMock.mockRejectedValue(
			new MediaUnreadableError(
				"/Users/me/Downloads/a.mp4",
				"/Users/me/Downloads/a.mp4: Operation not permitted",
			),
		);
		const result = await detectSilences("/Users/me/Downloads/a.mp4");
		expect(result).toEqual({
			success: false,
			message: "Cannot read a.mp4: Operation not permitted",
		});
		expect(result.message).not.toContain("stt:");
	});

	it("says what to do when ffmpeg is missing, without talking about transcription", async () => {
		streamMock.mockRejectedValue(new FfmpegUnavailableError());
		const result = await detectSilences("/tmp/a.mp4");
		expect(result).toEqual({
			success: false,
			message:
				"ffmpeg is missing: reinstall OpenScreen, or set OPENSCREEN_FFMPEG_PATH to an ffmpeg executable.",
		});
	});

	it("keeps the decoder's own message for any other failure, with the file by its base name", async () => {
		streamMock.mockRejectedValue(new Error("ffmpeg timed out after 60000ms on /rec/long.mp4"));
		expect(await detectSilences("/rec/long.mp4")).toEqual({
			success: false,
			message: "ffmpeg timed out after 60000ms on long.mp4",
		});
	});
});
