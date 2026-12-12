// Unified multi-provider Text-to-Speech (TTS) synthesis & content-hash cache.
//
// Supports:
// - Cloud: Google Gemini TTS (`POST /v1beta/interactions`), ElevenLabs (`POST /v1/text-to-speech/{id}`)
// - Local offline (`sherpa-onnx`): Kokoro & Piper ONNX models managed by `ttsModelManager.ts`
//
// Outputs are stored as immutable content-hashed 48 kHz WAV files so undo/redo
// (`Ctrl+Z` / `Ctrl+Shift+Z`) and MCP checkpoints always reference intact files.

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { app } from "electron";
import { EXTENSIONS_DIR, MIN_EXTENSION_SEC } from "../../src/lib/ai-edition/timeline/clip-parts";
import {
	getAudioProviderDefinition,
	getLocalTtsModelSpec,
	type LocalTtsProviderId,
	type TtsProviderId,
} from "../ai-edition/audio-provider-registry";
import {
	type SynthesizedSpeechResult,
	synthesizeElevenLabsSpeech,
	synthesizeGeminiSpeech,
} from "../ai-edition/tts-providers";
import { renameWithRetry } from "../atomic-rename";
import { resolveFfmpeg } from "./audioPeaks";
import { ensureLocalTtsModel } from "./ttsModelManager";
import { VOICE_SAMPLE_RATE } from "./voiceWav";

export interface SynthesizeTtsRequest {
	text: string;
	providerId: TtsProviderId;
	model?: string;
	voiceId?: string;
	style?: string;
	speed?: number;
	apiKey?: string | null;
	userDataPath?: string;
	hostAssetPath?: string;
	outputDir?: string;
	autoDownloadLocalModel?: boolean;
	signal?: AbortSignal;
}

export interface SynthesizeTtsResult {
	audioPath: string;
	durationSec: number;
	providerId: TtsProviderId;
	model: string;
	voiceId: string;
	cached: boolean;
}

export interface LocalTtsModelFiles {
	onnxPath: string;
	tokensPath: string;
	voicesBinPath?: string;
	dataDirPath?: string;
	lexiconPath?: string;
}

export interface TtsServiceDeps {
	synthesizeGemini?: typeof synthesizeGeminiSpeech;
	synthesizeElevenLabs?: typeof synthesizeElevenLabsSpeech;
	ensureLocalModel?: typeof ensureLocalTtsModel;
	resolveLocalTtsBinary?: () => string | null;
	runLocalTts?: (args: string[], signal?: AbortSignal) => Promise<void>;
	resolveFfmpegBin?: () => string | null;
	runFfmpeg?: (bin: string, args: string[], signal?: AbortSignal) => Promise<string>;
}

export function resolveTtsCacheDir(options: {
	hostAssetPath?: string;
	outputDir?: string;
	userDataPath?: string;
}): string {
	if (options.outputDir) return options.outputDir;
	if (options.hostAssetPath) {
		return path.join(path.dirname(options.hostAssetPath), EXTENSIONS_DIR, "voice-tts");
	}
	const root = options.userDataPath || app?.getPath?.("userData") || os.tmpdir();
	return path.join(root, "voice-tts");
}

export function buildTtsCacheKey(params: {
	providerId: TtsProviderId;
	model: string;
	voiceId: string;
	style?: string;
	speed?: number;
	text: string;
}): string {
	const digest = createHash("sha256")
		.update(
			JSON.stringify({
				v: 1,
				providerId: params.providerId,
				model: params.model,
				voiceId: params.voiceId,
				style: params.style?.trim() || "",
				speed: params.speed ?? 1,
				text: params.text.trim(),
			}),
		)
		.digest("hex");
	return digest.slice(0, 16);
}

/** Measure WAV duration from RIFF `fmt ` + `data` chunks (supports any PCM rate/channels). */
export function measureWavBufferDurationSec(wav: Buffer): number {
	if (
		wav.length < 44 ||
		wav.toString("ascii", 0, 4) !== "RIFF" ||
		wav.toString("ascii", 8, 12) !== "WAVE"
	) {
		throw new Error("Invalid WAV header");
	}
	let byteRate = 0;
	let dataSize = 0;
	for (let offset = 12; offset + 8 <= wav.length; ) {
		const chunkId = wav.toString("ascii", offset, offset + 4);
		const size = wav.readUInt32LE(offset + 4);
		const start = offset + 8;
		if (chunkId === "fmt " && size >= 16 && start + 16 <= wav.length) {
			byteRate = wav.readUInt32LE(start + 8);
		} else if (chunkId === "data") {
			dataSize = Math.min(size, Math.max(0, wav.length - start));
			if (byteRate > 0 && dataSize > 0) {
				return Math.max(MIN_EXTENSION_SEC, dataSize / byteRate);
			}
		}
		offset = start + size + (size % 2);
	}
	throw new Error("WAV file contains no measurable PCM data chunk");
}

export async function measureWavFileDurationSec(filePath: string): Promise<number> {
	const buf = await readFile(filePath);
	return measureWavBufferDurationSec(buf);
}

export function parseFfmpegDurationSec(stderr: string): number | null {
	const match = /Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)/.exec(stderr);
	if (!match) return null;
	const hours = Number(match[1]);
	const minutes = Number(match[2]);
	const seconds = Number(match[3]);
	const total = hours * 3600 + minutes * 60 + seconds;
	return Number.isFinite(total) && total > 0 ? total : null;
}

function defaultRunBinary(
	bin: string,
	args: string[],
	signal?: AbortSignal,
	allowNonZeroExit = false,
): Promise<string> {
	signal?.throwIfAborted();
	return new Promise((resolve, reject) => {
		const child = spawn(bin, args, {
			signal,
			windowsHide: true,
			stdio: ["ignore", "ignore", "pipe"],
		});
		let stderr = "";
		child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
			stderr = (stderr + chunk).slice(-8192);
		});
		child.once("error", reject);
		child.once("close", (code) => {
			if (code === 0 || allowNonZeroExit) resolve(stderr);
			else reject(new Error(stderr.trim() || `${path.basename(bin)} exited with code ${code}`));
		});
	});
}

export function defaultResolveLocalTtsBinary(): string | null {
	const root = app?.isPackaged ? process.resourcesPath : (app?.getAppPath?.() ?? process.cwd());
	const ext = process.platform === "win32" ? ".exe" : "";
	const platformDir = `${process.platform}-${process.arch}`;
	const candidates = [
		path.join(
			root,
			"electron",
			"native",
			"bin",
			platformDir,
			"tts",
			`sherpa-onnx-offline-tts${ext}`,
		),
		path.join(
			root,
			"electron",
			"native",
			"bin",
			platformDir,
			"voice-treatment",
			"tts",
			`sherpa-onnx-offline-tts${ext}`,
		),
	];
	for (const candidate of candidates) {
		if (existsSync(candidate)) return candidate;
	}
	return null;
}

export async function findLocalTtsModelFiles(modelDir: string): Promise<LocalTtsModelFiles> {
	const entries = await readdir(modelDir, { withFileTypes: true });
	const onnxEntry = entries.find((e) => e.isFile() && e.name.endsWith(".onnx"));
	if (!onnxEntry) {
		throw new Error(`No .onnx model file found in ${modelDir}`);
	}
	const tokensEntry = entries.find((e) => e.isFile() && e.name === "tokens.txt");
	if (!tokensEntry) {
		throw new Error(`Missing tokens.txt in local TTS model directory ${modelDir}`);
	}
	const voicesBin = entries.find((e) => e.isFile() && e.name === "voices.bin");
	const dataDir = entries.find((e) => e.isDirectory() && e.name === "espeak-ng-data");
	const lexicon = entries.find((e) => e.isFile() && e.name === "lexicon.txt");
	return {
		onnxPath: path.join(modelDir, onnxEntry.name),
		tokensPath: path.join(modelDir, tokensEntry.name),
		...(voicesBin ? { voicesBinPath: path.join(modelDir, voicesBin.name) } : {}),
		...(dataDir ? { dataDirPath: path.join(modelDir, dataDir.name) } : {}),
		...(lexicon ? { lexiconPath: path.join(modelDir, lexicon.name) } : {}),
	};
}

export function resolveLocalSpeakerId(
	providerId: LocalTtsProviderId,
	modelId: string,
	voiceId?: string,
): number {
	if (voiceId && /^\d+$/.test(voiceId.trim())) {
		return Number(voiceId.trim());
	}
	const spec = getLocalTtsModelSpec(providerId, modelId);
	if (!voiceId) return 0;
	const idx = spec.voices.findIndex((v) => v.id === voiceId);
	return idx >= 0 ? idx : 0;
}

export function buildLocalTtsCliArgs(params: {
	providerId: LocalTtsProviderId;
	files: LocalTtsModelFiles;
	text: string;
	speakerId: number;
	speed?: number;
	outputWavPath: string;
}): string[] {
	const { providerId, files, text, speakerId, speed, outputWavPath } = params;
	if (providerId === "kokoro") {
		return [
			`--kokoro-model=${files.onnxPath}`,
			`--kokoro-tokens=${files.tokensPath}`,
			...(files.voicesBinPath ? [`--kokoro-voices=${files.voicesBinPath}`] : []),
			...(files.dataDirPath ? [`--kokoro-data-dir=${files.dataDirPath}`] : []),
			...(files.lexiconPath ? [`--kokoro-lexicon=${files.lexiconPath}`] : []),
			`--sid=${speakerId}`,
			...(speed && speed > 0 ? [`--kokoro-length-scale=${(1 / speed).toFixed(3)}`] : []),
			`--output-wav-filename=${outputWavPath}`,
			text,
		];
	}
	return [
		`--vits-model=${files.onnxPath}`,
		`--vits-tokens=${files.tokensPath}`,
		...(files.dataDirPath ? [`--vits-data-dir=${files.dataDirPath}`] : []),
		...(files.lexiconPath ? [`--vits-lexicon=${files.lexiconPath}`] : []),
		`--sid=${speakerId}`,
		...(speed && speed > 0 ? [`--vits-length-scale=${(1 / speed).toFixed(3)}`] : []),
		`--output-wav-filename=${outputWavPath}`,
		text,
	];
}

function extensionForMime(mimeType: string): string {
	const lower = mimeType.toLowerCase();
	if (lower.includes("mpeg") || lower.includes("mp3")) return ".mp3";
	if (lower.includes("ogg")) return ".ogg";
	if (lower.includes("flac")) return ".flac";
	if (lower.includes("aac") || lower.includes("mp4")) return ".m4a";
	return ".wav";
}

function isPcmWav48kMono(buf: Buffer): boolean {
	if (
		buf.length < 44 ||
		buf.toString("ascii", 0, 4) !== "RIFF" ||
		buf.toString("ascii", 8, 12) !== "WAVE"
	) {
		return false;
	}
	for (let offset = 12; offset + 8 <= buf.length; ) {
		const id = buf.toString("ascii", offset, offset + 4);
		const size = buf.readUInt32LE(offset + 4);
		const start = offset + 8;
		if (id === "fmt " && size >= 16 && start + 16 <= buf.length) {
			return (
				buf.readUInt16LE(start) === 1 &&
				buf.readUInt16LE(start + 2) === 1 &&
				buf.readUInt32LE(start + 4) === VOICE_SAMPLE_RATE &&
				buf.readUInt16LE(start + 14) === 16
			);
		}
		offset = start + size + (size % 2);
	}
	return false;
}

async function writeNormalizedWav(
	audioBuffer: Buffer,
	mimeType: string,
	outWavPath: string,
	signal: AbortSignal | undefined,
	deps: TtsServiceDeps,
): Promise<void> {
	const tmpDir = await mkdtemp(path.join(path.dirname(outWavPath), ".tts-tmp-"));
	try {
		const rawPath = path.join(tmpDir, `raw${extensionForMime(mimeType)}`);
		const normPath = path.join(tmpDir, "normalized.wav");
		await writeFile(rawPath, audioBuffer);
		const ffmpeg = (deps.resolveFfmpegBin ?? resolveFfmpeg)();
		if (ffmpeg) {
			const runFf = deps.runFfmpeg ?? ((bin, args, sig) => defaultRunBinary(bin, args, sig));
			await runFf(
				ffmpeg,
				[
					"-y",
					"-hide_banner",
					"-loglevel",
					"error",
					"-i",
					rawPath,
					"-ar",
					String(VOICE_SAMPLE_RATE),
					"-ac",
					"1",
					"-c:a",
					"pcm_s16le",
					normPath,
				],
				signal,
			);
			await renameWithRetry(normPath, outWavPath);
		} else if (isPcmWav48kMono(audioBuffer)) {
			await renameWithRetry(rawPath, outWavPath);
		} else {
			throw new Error("Bundled ffmpeg is required to normalize TTS audio to 48 kHz WAV.");
		}
	} finally {
		await rm(tmpDir, { recursive: true, force: true }).catch(() => undefined);
	}
}

export async function synthesizeTts(
	request: SynthesizeTtsRequest,
	deps: TtsServiceDeps = {},
): Promise<SynthesizeTtsResult> {
	const text = request.text.trim();
	if (!text) {
		throw new Error("TTS synthesis requires non-empty text.");
	}
	request.signal?.throwIfAborted();

	const def = getAudioProviderDefinition(request.providerId);
	const model =
		request.model?.trim() ||
		(request.providerId === "kokoro" || request.providerId === "piper"
			? getLocalTtsModelSpec(request.providerId).id
			: (def?.defaultModel ?? ""));
	const voiceId =
		request.voiceId?.trim() ||
		(request.providerId === "kokoro" || request.providerId === "piper"
			? getLocalTtsModelSpec(request.providerId, model).defaultVoiceId
			: (def?.defaultVoiceId ?? ""));

	const cacheDir = resolveTtsCacheDir({
		hostAssetPath: request.hostAssetPath,
		outputDir: request.outputDir,
		userDataPath: request.userDataPath,
	});
	const cacheKey = buildTtsCacheKey({
		providerId: request.providerId,
		model,
		voiceId,
		style: request.style,
		speed: request.speed,
		text,
	});
	const audioPath = path.join(cacheDir, `${request.providerId}_${cacheKey}.wav`);

	if (existsSync(audioPath)) {
		const info = await stat(audioPath).catch(() => null);
		if (info && info.size > 44) {
			const durationSec = await measureWavFileDurationSec(audioPath);
			return {
				audioPath,
				durationSec,
				providerId: request.providerId,
				model,
				voiceId,
				cached: true,
			};
		}
	}

	await mkdir(cacheDir, { recursive: true });

	let rawResult: SynthesizedSpeechResult;
	if (request.providerId === "google") {
		if (!request.apiKey) {
			throw new Error("Google Gemini API key is not configured.");
		}
		rawResult = await (deps.synthesizeGemini ?? synthesizeGeminiSpeech)({
			apiKey: request.apiKey,
			text,
			model,
			voiceId,
			style: request.style,
			sampleRate: VOICE_SAMPLE_RATE,
			signal: request.signal,
		});
	} else if (request.providerId === "elevenlabs") {
		if (!request.apiKey) {
			throw new Error("ElevenLabs API key is not configured.");
		}
		rawResult = await (deps.synthesizeElevenLabs ?? synthesizeElevenLabsSpeech)({
			apiKey: request.apiKey,
			text,
			modelId: model,
			voiceId,
			signal: request.signal,
		});
	} else {
		const localProvider = request.providerId as LocalTtsProviderId;
		const binary = (deps.resolveLocalTtsBinary ?? defaultResolveLocalTtsBinary)();
		if (!binary) {
			throw new Error(
				"Local TTS runtime (sherpa-onnx-offline-tts) is not bundled in this build. Configure Gemini or ElevenLabs, or install the sherpa-onnx TTS runtime.",
			);
		}
		const userDataPath = request.userDataPath || app?.getPath?.("userData") || os.tmpdir();
		const ensureModel = deps.ensureLocalModel ?? ensureLocalTtsModel;
		if (request.autoDownloadLocalModel) {
			await ensureModel({
				userDataPath,
				providerId: localProvider,
				modelId: model,
				signal: request.signal,
			});
		}
		const spec = getLocalTtsModelSpec(localProvider, model);
		const modelDir = path.join(userDataPath, "models", "tts", localProvider, spec.id);
		if (!existsSync(modelDir)) {
			throw new Error(
				`Local TTS model "${spec.id}" is not downloaded yet. Download it in Settings -> Voice & Audio.`,
			);
		}
		const files = await findLocalTtsModelFiles(modelDir);
		const speakerId = resolveLocalSpeakerId(localProvider, spec.id, voiceId);
		const tmpSynthDir = await mkdtemp(path.join(cacheDir, ".local-tts-"));
		try {
			const localOut = path.join(tmpSynthDir, "synth.wav");
			const args = buildLocalTtsCliArgs({
				providerId: localProvider,
				files,
				text,
				speakerId,
				speed: request.speed,
				outputWavPath: localOut,
			});
			const runner =
				deps.runLocalTts ??
				((cliArgs, sig) => defaultRunBinary(binary, cliArgs, sig).then(() => undefined));
			await runner(args, request.signal);
			rawResult = {
				audioBuffer: await readFile(localOut),
				mimeType: "audio/wav",
			};
		} finally {
			await rm(tmpSynthDir, { recursive: true, force: true }).catch(() => undefined);
		}
	}

	request.signal?.throwIfAborted();
	await writeNormalizedWav(
		rawResult.audioBuffer,
		rawResult.mimeType,
		audioPath,
		request.signal,
		deps,
	);
	const durationSec = await measureWavFileDurationSec(audioPath);
	return {
		audioPath,
		durationSec,
		providerId: request.providerId,
		model,
		voiceId,
		cached: false,
	};
}
