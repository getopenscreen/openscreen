import { execFileSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, rm } from "node:fs/promises";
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
