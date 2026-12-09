import { execFileSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, readdir, rm, stat, writeFile } from "node:fs/promises";
import path from "node:path";
import { expect, it, vi } from "vitest";
import type { VoiceTreatmentProgress } from "../../src/lib/ai-edition/voiceTreatment";
import { availableVoiceTreatments, processVoiceTreatment } from "./voiceTreatment";
import { readVoiceWav } from "./voiceWav";

const profile = process.env.OPENSCREEN_TEST_VOICE_PROFILE;
const recording = process.env.OPENSCREEN_TEST_VOICE_RECORDING;
const ffmpeg = process.env.OPENSCREEN_TEST_VOICE_FFMPEG;
const appMode = vi.hoisted(() => ({ packaged: false }));

vi.mock("electron", () => ({
	app: {
		get isPackaged() {
			return appMode.packaged;
		},
		getAppPath: () => process.cwd(),
		getPath: () => process.env.OPENSCREEN_TEST_VOICE_PROFILE,
	},
}));
vi.mock("./audioPeaks", async (importOriginal) => ({
	...(await importOriginal<typeof import("./audioPeaks")>()),
	resolveFfmpeg: () => process.env.OPENSCREEN_TEST_VOICE_FFMPEG,
}));

it.runIf(Boolean(profile && recording && ffmpeg))(
	"uses the three actual CPU engines and preserves the video stream when applying treatment",
	async () => {
		if (!profile || !recording || !ffmpeg) throw new Error("Missing test media");
		const output = await mkdtemp(path.join(profile, "voice-smoke-"));
		const signal = new AbortController().signal;
		try {
			const modes = availableVoiceTreatments();
			expect(modes).toEqual(["fast", "quality", "enhance"]);
			for (const mode of modes) {
				const reports: Pick<VoiceTreatmentProgress, "phase" | "fraction">[] = [];
				const result = await processVoiceTreatment(
					{ id: "preview", sourcePath: recording, mode, preview: true, video: true },
					output,
					signal,
					{ report: (phase, fraction) => reports.push({ phase, fraction }) },
				);
				expect(reports[0]?.phase).toBe("preparing");
				expect(reports.at(-1)?.phase).toBe("finishing");
				expect(reports).toContainEqual({ phase: "processing", fraction: undefined });
				const measured = reports.flatMap(({ fraction }) =>
					fraction === undefined ? [] : [fraction],
				);
				expect(measured.every((fraction) => fraction > 0 && fraction < 1)).toBe(true);
				expect(measured.length > 0).toBe(mode === "fast");
				expect(result.originalPreviewPath).toBeDefined();
				if (!result.originalPreviewPath) throw new Error("Missing original preview");
				const original = await readVoiceWav(result.originalPreviewPath);
				const treated = await readVoiceWav(result.path);
				expect(original.length).toBe(8 * 48_000 * 2);
				expect(treated.length).toBe(original.length);
				expect(treated.equals(original)).toBe(false);
				expect(treated.some((byte) => byte !== 0)).toBe(true);
			}
			const applied = await processVoiceTreatment(
				{ id: "full", sourcePath: recording, mode: "fast", preview: false, video: true },
				output,
				signal,
			);
			const videoHash = (file: string) =>
				execFileSync(
					ffmpeg,
					["-v", "error", "-i", file, "-map", "0:v:0", "-c:v", "copy", "-f", "hash", "-"],
					{ encoding: "utf8" },
				);
			expect(videoHash(applied.path)).toBe(videoHash(recording));
		} finally {
			await rm(output, { recursive: true, force: true });
		}
	},
	120_000,
);

/** Where the first sound starts, in seconds: the first 10 ms whose level passes a tenth of the loudest. */
function onsetSec(pcm: Buffer): number {
	const window = 960; // 10 ms of 48 kHz mono s16
	const energies: number[] = [];
	for (let start = 0; start + window <= pcm.length; start += window) {
		let energy = 0;
		for (let i = start; i < start + window; i += 2) energy += pcm.readInt16LE(i) ** 2;
		energies.push(energy);
	}
	const loudest = Math.max(...energies);
	return energies.findIndex((energy) => energy > loudest / 100) / 100;
}

it.runIf(Boolean(profile && ffmpeg)).each([
	{ extension: ".mkv", muxer: "matroska" },
	{ extension: ".m4v", muxer: "mp4" },
])(
	"keeps the picture and the audio timing, across a timestamp gap or none, in $extension previews and applied media",
	async ({ extension, muxer }) => {
		if (!profile || !ffmpeg) throw new Error("Missing test environment");
		const output = await mkdtemp(path.join(profile, "voice-gapped-"));
		const signal = new AbortController().signal;
		// A 4 s take: its picture, a 440 Hz tone shaped by `audioFilter`, and every output.
		const treat = async (name: string, audioFilter: string) => {
			const source = path.join(output, `${name}${extension}`);
			execFileSync(ffmpeg, [
				"-v",
				"error",
				"-f",
				"lavfi",
				"-i",
				"color=s=64x64:r=10:d=4",
				"-f",
				"lavfi",
				"-i",
				"sine=f=440:r=48000:d=4",
				"-af",
				audioFilter,
				"-c:v",
				"mpeg4",
				"-c:a",
				extension === ".m4v" ? "aac" : "pcm_s16le",
				"-f",
				muxer,
				source,
			]);
			const request = { id: name, sourcePath: source, mode: "fast", video: true } as const;
			const preview = await processVoiceTreatment({ ...request, preview: true }, output, signal);
			expect(preview.originalPreviewPath).toBeDefined();
			if (!preview.originalPreviewPath) throw new Error("Missing original preview");
			const applied = await processVoiceTreatment({ ...request, preview: false }, output, signal);
			expect(path.extname(applied.path)).toBe(extension);
			return {
				source,
				appliedPath: applied.path,
				original: await readVoiceWav(preview.originalPreviewPath),
				treated: await readVoiceWav(preview.path),
				applied: execFileSync(ffmpeg, [
					"-v",
					"error",
					"-i",
					applied.path,
					"-map",
					"0:a:0",
					"-f",
					"s16le",
					"-",
				]),
			};
		};
		// AAC encodes whole 1024-sample frames, so allow one frame of trailing padding.
		const sameLength = (pcm: Buffer, reference: Buffer) =>
			expect(Math.abs(pcm.length - reference.length)).toBeLessThanOrEqual(
				extension === ".m4v" ? 2048 : 960,
			);
		try {
			// Sound 0-1 s and 3-4 s, and no audio packets in between.
			const gapped = await treat("gapped", "aselect='lt(t,1)+gte(t,3)'");
			const between = (start: number, end: number) =>
				gapped.original.subarray(start * 96_000, end * 96_000);
			expect(between(0.2, 0.8).some((sample) => sample !== 0)).toBe(true);
			expect(between(1.2, 2.8).every((sample) => sample === 0)).toBe(true);
			expect(between(3.2, 3.8).some((sample) => sample !== 0)).toBe(true);
			const videoHash = (file: string) =>
				execFileSync(
					ffmpeg,
					["-v", "error", "-i", file, "-map", "0:v:0", "-c:v", "copy", "-f", "hash", "-"],
					{ encoding: "utf8" },
				);
			expect(videoHash(gapped.appliedPath)).toBe(videoHash(gapped.source));
			sameLength(gapped.treated, gapped.original);
			sameLength(gapped.applied, gapped.original);

			// The same gap, with the tone only after it. The denoiser keeps the first sound after
			// silence and suppresses a tone it has already heard, so this is the sound that can
			// be timed on its output: it must still start at 3 s, not at 1 s, where it lands if
			// the gap is closed up.
			const afterGap = await treat(
				"after-gap",
				"volume='gte(t,3)':eval=frame,aselect='lt(t,1)+gte(t,3)'",
			);
			for (const pcm of [afterGap.original, afterGap.treated, afterGap.applied]) {
				expect(onsetSec(pcm)).toBeCloseTo(3, 1);
			}
			sameLength(afterGap.treated, afterGap.original);
			sameLength(afterGap.applied, afterGap.original);

			// A continuous track, with nothing for the gap filling to insert: a burst at 2 s stays there.
			const continuous = await treat("continuous", "volume='between(t,2,2.5)':eval=frame");
			for (const pcm of [continuous.original, continuous.treated, continuous.applied]) {
				expect(onsetSec(pcm)).toBeCloseTo(2, 1);
			}
			sameLength(continuous.treated, continuous.original);
			sameLength(continuous.applied, continuous.original);
		} finally {
			await rm(output, { recursive: true, force: true });
		}
	},
	60_000,
);

it.runIf(Boolean(profile && recording && ffmpeg))(
	"loads the bundled RNNoise weights from the installed resources layout",
	async () => {
		if (!profile || !recording) throw new Error("Missing test media");
		const resources = await mkdtemp(path.join(profile, "voice-resources-smoke-"));
		const original = Object.getOwnPropertyDescriptor(process, "resourcesPath");
		Object.defineProperty(process, "resourcesPath", { value: resources, configurable: true });
		appMode.packaged = true;
		try {
			const models = path.join(resources, "models", "rnnoise");
			await mkdir(models, { recursive: true });
			await copyFile(
				path.join(process.cwd(), "node_modules", "@audio", "neural-denoise", "rnnoise.bin"),
				path.join(models, "rnnoise.bin"),
			);
			const result = await processVoiceTreatment(
				{ id: "packaged", sourcePath: recording, mode: "fast", preview: true, video: true },
				resources,
				new AbortController().signal,
			);
			expect((await readVoiceWav(result.path)).length).toBe(8 * 48_000 * 2);
		} finally {
			appMode.packaged = false;
			if (original) Object.defineProperty(process, "resourcesPath", original);
			else Reflect.deleteProperty(process, "resourcesPath");
			await rm(resources, { recursive: true, force: true });
		}
	},
);

it.runIf(Boolean(profile && recording && ffmpeg))(
	"rejects a video with separate audio streams before processing",
	async () => {
		if (!profile || !recording || !ffmpeg) throw new Error("Missing test media");
		const output = await mkdtemp(path.join(profile, "voice-multistream-smoke-"));
		try {
			const input = path.join(output, "two-tracks.mp4");
			execFileSync(ffmpeg, [
				"-v",
				"error",
				"-i",
				recording,
				"-map",
				"0:v:0",
				"-map",
				"0:a:0",
				"-map",
				"0:a:0",
				"-c",
				"copy",
				input,
			]);
			await expect(
				processVoiceTreatment(
					{ id: "multistream", sourcePath: input, mode: "fast", preview: false, video: true },
					output,
					new AbortController().signal,
				),
			).rejects.toMatchObject({ code: "unsupported" });
		} finally {
			await rm(output, { recursive: true, force: true });
		}
	},
);

function repeatedPcm(
	ffmpeg: string,
	recording: string,
	directory: string,
	seconds: number,
): string {
	const source = path.join(directory, "long.wav");
	const loop = path.join(directory, "fixture.wav");
	execFileSync(ffmpeg, [
		"-v",
		"error",
		"-i",
		recording,
		"-vn",
		"-t",
		"8",
		"-ar",
		"48000",
		"-ac",
		"1",
		"-c:a",
		"pcm_s16le",
		loop,
	]);
	execFileSync(ffmpeg, [
		"-v",
		"error",
		"-stream_loop",
		"-1",
		"-i",
		loop,
		"-t",
		String(seconds),
		"-c:a",
		"pcm_s16le",
		source,
	]);
	return source;
}

const longSeconds = Number(process.env.OPENSCREEN_TEST_VOICE_LONG_FAST_SECONDS ?? 0);

it.runIf(Boolean(profile && recording && ffmpeg && longSeconds > 30))(
	"processes a long take without materializing the full PCM in Electron",
	async () => {
		if (!profile || !recording || !ffmpeg) throw new Error("Missing test media");
		const directory = await mkdtemp(path.join(profile, "voice-long-smoke-"));
		const abort = new AbortController();
		try {
			const source = repeatedPcm(ffmpeg, recording, directory, longSeconds);
			const sourceBytes = (await stat(source)).size;
			const before = process.resourceUsage().maxRSS;
			const started = performance.now();
			let lastProgress = 0;
			const result = await processVoiceTreatment(
				{ id: "long", sourcePath: source, mode: "fast", preview: false, video: false },
				directory,
				abort.signal,
				{
					report: (_phase, fraction) => {
						if (fraction !== undefined) lastProgress = fraction;
					},
				},
			);
			const total = (await stat(result.path)).size;
			const expected = longSeconds * 48_000 * 2;
			expect(Math.abs(total - sourceBytes)).toBeLessThan(256);
			expect(Math.abs(sourceBytes - expected)).toBeLessThan(256);
			expect(lastProgress).toBeGreaterThan(0.98);
			expect(await readdir(result.directory)).toEqual(["treated.wav"]);
			const metrics = {
				mode: "fast",
				sourceSeconds: longSeconds,
				seconds: (performance.now() - started) / 1000,
				rssBeforeMiB: before / 1024,
				peakRssMiB: process.resourceUsage().maxRSS / 1024,
				outputBytes: total,
			};
			const report = process.env.OPENSCREEN_TEST_VOICE_METRICS;
			if (report) await writeFile(report, JSON.stringify(metrics, null, 2) + "\n");
		} finally {
			await rm(directory, { recursive: true, force: true });
		}
	},
	360_000,
);

it.runIf(Boolean(profile && recording && ffmpeg))(
	"cancels after partially processing the audio and removes the scratch files",
	async () => {
		if (!profile || !recording) throw new Error("Missing test media");
		const directory = await mkdtemp(path.join(profile, "voice-cancel-smoke-"));
		const abort = new AbortController();
		try {
			await expect(
				processVoiceTreatment(
					{ id: "cancel", sourcePath: recording, mode: "fast", preview: false, video: true },
					directory,
					abort.signal,
					{
						report: (_phase, fraction) => {
							if (fraction !== undefined) abort.abort();
						},
					},
				),
			).rejects.toMatchObject({ name: "AbortError" });
			expect(await readdir(directory)).toEqual([]);
		} finally {
			await rm(directory, { recursive: true, force: true });
		}
	},
);

it.runIf(Boolean(profile && recording && ffmpeg && process.env.OPENSCREEN_TEST_VOICE_CHUNKED))(
	"crossfades native chunks without changing the sample count",
	async () => {
		if (!profile || !recording || !ffmpeg) throw new Error("Missing test media");
		for (const [mode, seconds] of [
			["quality", 34],
			["enhance", 13],
		] as const) {
			const directory = await mkdtemp(path.join(profile, "voice-chunk-smoke-"));
			try {
				const source = repeatedPcm(ffmpeg, recording, directory, seconds);
				const progress: number[] = [];
				const result = await processVoiceTreatment(
					{ id: "chunks", sourcePath: source, mode, preview: false, video: false },
					directory,
					new AbortController().signal,
					{
						report: (_phase, fraction) => {
							if (fraction !== undefined) progress.push(fraction);
						},
					},
				);
				expect(progress.length).toBeGreaterThan(0);
				expect((await readVoiceWav(result.path)).byteLength).toBe(seconds * 48_000 * 2);
				expect(await readdir(result.directory)).toEqual(["treated.wav"]);
			} finally {
				await rm(directory, { recursive: true, force: true });
			}
		}
	},
	120_000,
);
