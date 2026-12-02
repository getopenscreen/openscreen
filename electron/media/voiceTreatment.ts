import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { setImmediate } from "node:timers/promises";
import { promisify } from "node:util";
import { FRAME, rnnoise } from "@audio/neural-denoise";
import { app } from "electron";
import {
	VOICE_PREVIEW_SECONDS,
	type VoiceTreatmentMode,
	type VoiceTreatmentProgress,
	type VoiceTreatmentRequest,
} from "../../src/lib/ai-edition/voiceTreatment";
import { DOWNLOAD_STALL_MS, ensureFile } from "../stt/modelManager";
import { countAudioStreams, resolveFfmpeg } from "./audioPeaks";
import {
	fitVoiceLength,
	matchVoicePreview,
	readVoiceWav,
	VOICE_SAMPLE_RATE,
	writeVoiceWav,
} from "./voiceWav";

const run = promisify(execFile);
const BPS = VOICE_SAMPLE_RATE * 2;
// Keep working memory bounded on long clips, and cross-fade between chunks.
const SIDON_CHUNK = BPS * 10;
const SIDON_OVERLAP = BPS / 4;
const MODELS = {
	quality: {
		filename: "dpdfnet2_48khz_hr.onnx",
		url: "https://huggingface.co/AudioSRonnx/dpdfnet/resolve/e1b60686e2d6c7bdf2376bef189c670755d94a2c/dpdfnet2_48khz_hr.onnx",
		hash: "7f0575a5cec0ba4ffd8f8bd657e06d007e4ccdd955d76faab922b9d3291dc14b",
		executable: "sherpa-onnx-offline-denoiser",
		folder: "dpdfnet",
	},
	enhance: {
		filename: "sidon-v0.1-q8_0.gguf",
		url: "https://huggingface.co/cstr/Sidon-GGUF/resolve/c4003fa18e69df2b7baa5aa6c7d32c2d6b47da5b/sidon-v0.1-q8_0.gguf",
		hash: "8de6498eba9f1ee53371614cee2dcb8db8a7411cc5a43444cb912a456e023ade",
		executable: "crispasr",
		folder: "sidon",
	},
} as const;

export class VoiceTreatmentError extends Error {
	constructor(readonly code: "unavailable" | "unsupported") {
		super(code);
	}
}

function findEngine(mode: Exclude<VoiceTreatmentMode, "fast">) {
	const model = MODELS[mode];
	const root = app.isPackaged ? process.resourcesPath : app.getAppPath();
	const ext = process.platform === "win32" ? ".exe" : "";
	const file = path.join(
		root,
		"electron",
		"native",
		"bin",
		process.platform + "-" + process.arch,
		"voice-treatment",
		model.folder,
		...(mode === "quality" && process.platform !== "win32" ? ["bin"] : []),
		model.executable + ext,
	);
	if (!existsSync(file)) throw new VoiceTreatmentError("unavailable");
	return file;
}

function findRnnoiseWeights(): string {
	if (app.isPackaged) {
		const file = path.join(process.resourcesPath, "models", "rnnoise", "rnnoise.bin");
		if (existsSync(file)) return file;
		throw new VoiceTreatmentError("unavailable");
	}
	try {
		const require = createRequire(path.join(app.getAppPath(), "package.json"));
		return require.resolve("@audio/neural-denoise/rnnoise.bin");
	} catch {
		throw new VoiceTreatmentError("unavailable");
	}
}

export function availableVoiceTreatments(): VoiceTreatmentMode[] {
	if (!resolveFfmpeg()) return [];
	const modes: VoiceTreatmentMode[] = [];
	for (const mode of ["fast", "quality", "enhance"] as const) {
		try {
			if (mode === "fast") findRnnoiseWeights();
			else findEngine(mode);
			modes.push(mode);
		} catch {
			// The native sidecar isn't part of this build.
		}
	}
	return modes;
}

async function command(file: string, args: string[], signal: AbortSignal) {
	signal.throwIfAborted();
	await run(file, args, { signal, windowsHide: true, maxBuffer: 1024 * 1024 });
}

type ReportProgress = (phase: VoiceTreatmentProgress["phase"], fraction?: number) => void;

async function denoiseFast(
	input: Buffer,
	signal: AbortSignal,
	report: ReportProgress,
): Promise<Buffer> {
	const weights = await readFile(findRnnoiseWeights());
	const state = rnnoise(weights);
	const frame = new Float32Array(FRAME);
	const cleaned = new Float32Array(FRAME);
	const output = Buffer.alloc(input.length);
	const frameBytes = frame.length * 2;
	// Drain and compensate the model's two 10 ms frames of latency.
	const delay = state.latency * 2;
	report("processing");
	for (let offset = 0; offset < input.length + delay; offset += frameBytes) {
		for (let i = 0; i < frame.length; i++) {
			const index = offset + i * 2;
			frame[i] = index < input.length ? input.readInt16LE(index) : 0;
		}
		state.run(frame, cleaned);
		for (let i = 0; i < frame.length; i++) {
			const index = offset - delay + i * 2;
			if (index >= 0 && index < output.length) {
				output.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(cleaned[i]))), index);
			}
		}
		// Yield between batches so the main process can handle cancellation.
		if (offset % (frameBytes * 32) === 0) {
			if (offset > 0 && offset < input.length) report("processing", offset / input.length);
			await setImmediate();
			signal.throwIfAborted();
		}
	}
	return output;
}

async function denoiseNative(
	mode: "quality" | "enhance",
	dir: string,
	source: string,
	pcm: Buffer,
	signal: AbortSignal,
	report: ReportProgress,
) {
	const engine = findEngine(mode);
	const model = MODELS[mode];
	const weights = path.join(app.getPath("userData"), "models", "voice-treatment", model.filename);
	await ensureFile(weights, model.url, model.hash, {
		signal,
		stallMs: DOWNLOAD_STALL_MS,
		onProgress: () => report("downloading"),
	});
	report("processing");
	const output = path.join(dir, "engine.wav");
	if (mode === "quality") {
		await command(
			engine,
			[
				"--num-threads=1",
				"--speech-denoiser-dpdfnet-model=" + weights,
				"--input-wav=" + source,
				"--output-wav=" + output,
			],
			signal,
		);
		return fitVoiceLength(await readVoiceWav(output), pcm.length);
	}

	const segment = path.join(dir, "segment.wav");
	const restored = Buffer.alloc(pcm.length);
	for (let start = 0; start < pcm.length; start += SIDON_CHUNK - SIDON_OVERLAP) {
		const end = Math.min(start + SIDON_CHUNK, pcm.length);
		await writeVoiceWav(segment, pcm.subarray(start, end));
		await command(
			engine,
			[
				"--s2s",
				"--gpu-backend",
				"cpu",
				"-t",
				"4",
				"-m",
				weights,
				"-f",
				segment,
				"--s2s-output",
				output,
			],
			signal,
		);
		const samples = fitVoiceLength(await readVoiceWav(output), end - start);
		if (start > 0) {
			for (let i = 0; i < Math.min(SIDON_OVERLAP, samples.length); i += 2) {
				const weight = i / SIDON_OVERLAP;
				const value =
					restored.readInt16LE(start + i) * (1 - weight) + samples.readInt16LE(i) * weight;
				samples.writeInt16LE(Math.round(value), i);
			}
		}
		samples.copy(restored, start);
		if (end === pcm.length) break;
		report("processing", end / pcm.length);
	}
	return restored;
}

export async function processVoiceTreatment(
	input: VoiceTreatmentRequest,
	outputRoot: string,
	signal: AbortSignal,
	{
		report = () => undefined,
		measurePreviewGain,
	}: {
		report?: ReportProgress;
		measurePreviewGain?: (source: string) => Promise<number | null>;
	} = {},
): Promise<{ path: string; originalPreviewPath?: string; directory: string }> {
	report("preparing");
	const ffmpeg = resolveFfmpeg();
	if (!ffmpeg) throw new VoiceTreatmentError("unavailable");
	const container = path.extname(input.sourcePath).toLowerCase();
	if (input.video && ![".mp4", ".mov", ".webm", ".mkv"].includes(container)) {
		throw new VoiceTreatmentError("unsupported");
	}
	// A recording with multiple audio streams may contain separate system audio.
	// A single stream may also be mixed, so the inspector requires confirmation.
	if (input.video) {
		const listing = await run(ffmpeg, ["-hide_banner", "-i", input.sourcePath], {
			signal,
			windowsHide: true,
			timeout: 10_000,
		}).catch((error) =>
			typeof error.stderr === "string" ? { stderr: error.stderr } : Promise.reject(error),
		);
		if (countAudioStreams(listing.stderr) !== 1) throw new VoiceTreatmentError("unsupported");
	}
	await mkdir(outputRoot, { recursive: true });
	const dir = await mkdtemp(path.join(outputRoot, "take-"));
	const source = path.join(dir, "original.wav");
	const treated = path.join(dir, "treated.wav");
	try {
		await command(
			ffmpeg,
			[
				"-nostdin",
				"-v",
				"error",
				"-i",
				input.sourcePath,
				"-map",
				"0:a:0",
				"-af",
				"aresample=first_pts=0",
				"-ar",
				"48000",
				"-ac",
				"1",
				"-c:a",
				"pcm_s16le",
				...(input.preview ? ["-t", String(VOICE_PREVIEW_SECONDS)] : []),
				source,
			],
			signal,
		);
		const pcm = await readVoiceWav(source);
		const output =
			input.mode === "fast"
				? await denoiseFast(pcm, signal, report)
				: await denoiseNative(input.mode, dir, source, pcm, signal, report);
		signal.throwIfAborted();
		report("finishing");
		if (input.preview) {
			const gain = await measurePreviewGain?.(source).catch(() => null);
			signal.throwIfAborted();
			const [dry, wet] = matchVoicePreview(pcm, output, gain);
			await Promise.all([writeVoiceWav(source, dry), writeVoiceWav(treated, wet)]);
			return { path: treated, originalPreviewPath: source, directory: dir };
		}
		await writeVoiceWav(treated, output);

		let result = treated;
		if (input.video) {
			result = path.join(dir, "treated" + container);
			const codec =
				container === ".webm"
					? ["-c:a", "opus", "-strict", "experimental"]
					: container === ".mkv"
						? ["-c:a", "pcm_s16le"]
						: ["-c:a", "aac", "-b:a", "160k"];
			await command(
				ffmpeg,
				[
					"-nostdin",
					"-v",
					"error",
					"-i",
					input.sourcePath,
					"-i",
					treated,
					"-map",
					"0:v:0",
					"-map",
					"1:a:0",
					"-map_metadata",
					"0",
					"-c:v",
					"copy",
					...codec,
					result,
				],
				signal,
			);
		}
		for (const name of [
			"original.wav",
			"segment.wav",
			"engine.wav",
			...(input.video ? ["treated.wav"] : []),
		]) {
			await rm(path.join(dir, name), { force: true });
		}
		return { path: result, directory: dir };
	} catch (error) {
		await rm(dir, { recursive: true, force: true }).catch(() => undefined);
		throw error;
	}
}
