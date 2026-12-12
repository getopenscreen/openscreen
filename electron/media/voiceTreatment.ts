import { execFile, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import {
	type FileHandle,
	mkdir,
	mkdtemp,
	open,
	readFile,
	rm,
	stat,
	writeFile,
} from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { setImmediate } from "node:timers/promises";
import { promisify } from "node:util";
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
// Bound the input to both native CLIs. Their offline interfaces load a WAV at once.
const NATIVE_WINDOWS = {
	quality: { bytes: BPS * 30, overlap: BPS },
	enhance: { bytes: BPS * 10, overlap: BPS / 4 },
};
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

export interface VoiceTreatmentAvailabilityDeps {
	hasElevenLabsKey?: () => boolean;
}

export type ElevenLabsIsolateFn = (audioBuffer: Buffer, signal: AbortSignal) => Promise<Buffer>;

function findEngine(mode: "quality" | "enhance") {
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

export function availableVoiceTreatments(
	deps: VoiceTreatmentAvailabilityDeps = {},
): VoiceTreatmentMode[] {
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
	if (deps.hasElevenLabsKey?.()) {
		modes.push("elevenlabs-isolation");
	}
	return modes;
}

async function command(file: string, args: string[], signal: AbortSignal) {
	signal.throwIfAborted();
	await new Promise<void>((resolve, reject) => {
		const child = spawn(file, args, {
			signal,
			windowsHide: true,
			stdio: ["ignore", "ignore", "pipe"],
		});
		let failure: Error | undefined;
		let diagnostic = "";
		child.stderr.setEncoding("utf8").on("data", (message: string) => {
			diagnostic = (diagnostic + message).slice(-8192);
		});
		child.once("error", (error) => {
			failure = error;
		});
		// Wait for the executable and its handles to close before the caller removes its files.
		child.once("close", (code) => {
			if (failure) reject(failure);
			else if (code !== 0)
				reject(new Error(diagnostic.trim() || "Voice engine exited with code " + code));
			else resolve();
		});
	});
}

type ReportProgress = (phase: VoiceTreatmentProgress["phase"], fraction?: number) => void;

async function readPcm(file: FileHandle, start: number, length: number): Promise<Buffer> {
	const samples = Buffer.allocUnsafe(length);
	let offset = 0;
	while (offset < length) {
		const { bytesRead } = await file.read(samples, offset, length - offset, start + offset);
		if (!bytesRead) throw new Error("Unexpected end of decoded PCM");
		offset += bytesRead;
	}
	return samples;
}

async function denoiseFast(
	source: FileHandle,
	destination: FileHandle,
	bytes: number,
	signal: AbortSignal,
	report: ReportProgress,
) {
	const { FRAME, rnnoise } = await import("@audio/neural-denoise");
	const state = rnnoise(await readFile(findRnnoiseWeights()));
	const frame = new Float32Array(FRAME);
	const cleaned = new Float32Array(FRAME);
	const frameBytes = frame.length * 2;
	const batchBytes = frameBytes * 128;
	const output = Buffer.allocUnsafe(batchBytes);
	// Drain and compensate the model's two 10 ms frames of latency without resetting its state.
	const delay = state.latency * 2;
	report("processing");
	for (let start = 0; start < bytes + delay; start += batchBytes) {
		signal.throwIfAborted();
		const input = await readPcm(source, start, Math.max(0, Math.min(batchBytes, bytes - start)));
		let written = 0;
		const end = Math.min(start + batchBytes, bytes + delay);
		for (let offset = start; offset < end; offset += frameBytes) {
			for (let i = 0; i < frame.length; i++) {
				const index = offset - start + i * 2;
				frame[i] = index < input.length ? input.readInt16LE(index) : 0;
			}
			state.run(frame, cleaned);
			for (let i = 0; i < frame.length; i++) {
				const index = offset - delay + i * 2;
				if (index >= 0 && index < bytes) {
					output.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(cleaned[i]))), written);
					written += 2;
				}
			}
			if (offset % (frameBytes * 32) === 0) {
				// Let Electron serve progress, cancel requests and other IPC during inference.
				await setImmediate();
				signal.throwIfAborted();
			}
		}
		await destination.writeFile(output.subarray(0, written));
		if (end < bytes) report("processing", end / bytes);
	}
}

async function denoiseNative(
	mode: "quality" | "enhance",
	dir: string,
	source: FileHandle,
	destination: FileHandle,
	bytes: number,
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

	const segment = path.join(dir, "segment.wav");
	const output = path.join(dir, "engine.wav");
	const window = NATIVE_WINDOWS[mode];
	let tail: Buffer | undefined;
	report("processing");
	for (let start = 0; start < bytes; start += window.bytes - window.overlap) {
		signal.throwIfAborted();
		const end = Math.min(start + window.bytes, bytes);
		await writeVoiceWav(segment, await readPcm(source, start, end - start));
		await rm(output, { force: true });
		await command(
			engine,
			mode === "quality"
				? [
						"--num-threads=1",
						"--speech-denoiser-dpdfnet-model=" + weights,
						"--input-wav=" + segment,
						"--output-wav=" + output,
					]
				: [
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
		if (tail) {
			for (let i = 0; i < tail.length; i += 2) {
				const weight = i / window.overlap;
				const value = tail.readInt16LE(i) * (1 - weight) + samples.readInt16LE(i) * weight;
				samples.writeInt16LE(Math.round(value), i);
			}
		}
		const final = end === bytes;
		const writeLength = final ? samples.length : samples.length - window.overlap;
		await destination.writeFile(samples.subarray(0, writeLength));
		if (final) break;
		tail = samples.subarray(writeLength);
		report("processing", (end - window.overlap) / bytes);
	}
}

async function denoiseElevenLabs(
	dir: string,
	ffmpeg: string,
	source: FileHandle,
	destination: FileHandle,
	bytes: number,
	signal: AbortSignal,
	report: ReportProgress,
	isolate: ElevenLabsIsolateFn,
) {
	const segment = path.join(dir, "segment.wav");
	const isolatedFile = path.join(dir, "isolated.audio");
	const decodedPcm = path.join(dir, "isolated.pcm");
	report("processing", 0.15);
	const pcm = await readPcm(source, 0, bytes);
	await writeVoiceWav(segment, pcm);
	const isolatedBytes = await isolate(await readFile(segment), signal);
	signal.throwIfAborted();
	report("processing", 0.75);
	await writeFile(isolatedFile, isolatedBytes);
	await command(
		ffmpeg,
		[
			"-nostdin",
			"-v",
			"error",
			"-i",
			isolatedFile,
			"-af",
			"aresample=first_pts=0",
			...RAW_PCM,
			"-c:a",
			"pcm_s16le",
			decodedPcm,
		],
		signal,
	);
	const fitted = fitVoiceLength(await readFile(decodedPcm), bytes);
	await destination.writeFile(fitted);
}

const RAW_PCM = ["-f", "s16le", "-ar", String(VOICE_SAMPLE_RATE), "-ac", "1"];

export async function processVoiceTreatment(
	input: VoiceTreatmentRequest,
	outputRoot: string,
	signal: AbortSignal,
	{
		report = () => undefined,
		measurePreviewGain,
		isolateWithElevenLabs,
	}: {
		report?: ReportProgress;
		measurePreviewGain?: (source: string) => Promise<number | null>;
		isolateWithElevenLabs?: ElevenLabsIsolateFn;
	} = {},
): Promise<{ path: string; originalPreviewPath?: string; directory: string }> {
	report("preparing");
	const ffmpeg = resolveFfmpeg();
	if (!ffmpeg) throw new VoiceTreatmentError("unavailable");
	const container = path.extname(input.sourcePath).toLowerCase();
	if (input.video && ![".mp4", ".m4v", ".mov", ".webm", ".mkv"].includes(container)) {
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
	const source = path.join(dir, "original.pcm");
	const output = path.join(dir, "treated.pcm");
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
				input.video ? "aresample=async=1:first_pts=0" : "aresample=first_pts=0",
				...RAW_PCM,
				"-c:a",
				"pcm_s16le",
				...(input.preview ? ["-t", String(VOICE_PREVIEW_SECONDS)] : []),
				source,
			],
			signal,
		);
		const bytes = (await stat(source)).size;
		if (!bytes || bytes % 2 !== 0) throw new VoiceTreatmentError("unsupported");
		const sourceFile = await open(source, "r");
		try {
			const outputFile = await open(output, "w");
			try {
				if (input.mode === "fast") {
					await denoiseFast(sourceFile, outputFile, bytes, signal, report);
				} else if (input.mode === "elevenlabs-isolation") {
					if (!isolateWithElevenLabs) throw new VoiceTreatmentError("unavailable");
					await denoiseElevenLabs(
						dir,
						ffmpeg,
						sourceFile,
						outputFile,
						bytes,
						signal,
						report,
						isolateWithElevenLabs,
					);
				} else {
					await denoiseNative(input.mode, dir, sourceFile, outputFile, bytes, signal, report);
				}
			} finally {
				await outputFile.close();
			}
		} finally {
			await sourceFile.close();
		}
		signal.throwIfAborted();
		report("finishing");
		if (input.preview) {
			// Only this branch reads the full files. FFmpeg limits them to the preview window.
			const original = path.join(dir, "original.wav");
			const [pcm, wet] = await Promise.all([readFile(source), readFile(output)]);
			await writeVoiceWav(original, pcm);
			const gain = await measurePreviewGain?.(original).catch(() => null);
			signal.throwIfAborted();
			const [dry, matched] = matchVoicePreview(pcm, wet, gain);
			await Promise.all([writeVoiceWav(original, dry), writeVoiceWav(treated, matched)]);
			await cleanScratch(dir);
			return { path: treated, originalPreviewPath: original, directory: dir };
		}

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
					...RAW_PCM,
					"-i",
					output,
					"-map",
					"0:v:0",
					"-map",
					"1:a:0",
					"-map_metadata",
					"0",
					"-c:v",
					"copy",
					...codec,
					// FFmpeg otherwise selects raw MPEG-4 video for the .m4v suffix.
					...(container === ".m4v" ? ["-f", "mp4"] : []),
					result,
				],
				signal,
			);
		} else {
			await command(
				ffmpeg,
				["-nostdin", "-v", "error", ...RAW_PCM, "-i", output, "-rf64", "auto", treated],
				signal,
			);
		}
		await cleanScratch(dir);
		return { path: result, directory: dir };
	} catch (error) {
		await rm(dir, { recursive: true, force: true }).catch(() => undefined);
		throw error;
	}
}

async function cleanScratch(dir: string): Promise<void> {
	await Promise.all(
		[
			"original.pcm",
			"treated.pcm",
			"segment.wav",
			"engine.wav",
			"isolated.audio",
			"isolated.pcm",
		].map((name) => rm(path.join(dir, name), { force: true })),
	);
}
