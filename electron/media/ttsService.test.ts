import { existsSync } from "node:fs";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	buildLocalTtsCliArgs,
	buildTtsCacheKey,
	measureWavBufferDurationSec,
	parseFfmpegDurationSec,
	synthesizeTts,
} from "./ttsService";

const tempDirs: string[] = [];

async function makeTempDir() {
	const dir = await mkdtemp(path.join(os.tmpdir(), "openscreen-tts-svc-"));
	tempDirs.push(dir);
	return dir;
}

function makePcmWav(durationSec: number, sampleRate = 48_000): Buffer {
	const numSamples = Math.round(durationSec * sampleRate);
	const dataSize = numSamples * 2;
	const buf = Buffer.alloc(44 + dataSize);
	buf.write("RIFF", 0);
	buf.writeUInt32LE(36 + dataSize, 4);
	buf.write("WAVEfmt ", 8);
	buf.writeUInt32LE(16, 16);
	buf.writeUInt16LE(1, 20);
	buf.writeUInt16LE(1, 22);
	buf.writeUInt32LE(sampleRate, 24);
	buf.writeUInt32LE(sampleRate * 2, 28);
	buf.writeUInt16LE(2, 32);
	buf.writeUInt16LE(16, 34);
	buf.write("data", 36);
	buf.writeUInt32LE(dataSize, 40);
	return buf;
}

afterEach(async () => {
	vi.restoreAllMocks();
	while (tempDirs.length > 0) {
		const dir = tempDirs.pop();
		if (dir) await rm(dir, { recursive: true, force: true });
	}
});

describe("ttsService", () => {
	it("measures PCM WAV duration accurately and parses ffmpeg duration output", () => {
		const wav = makePcmWav(1.25, 24_000);
		expect(measureWavBufferDurationSec(wav)).toBeCloseTo(1.25, 3);
		expect(parseFfmpegDurationSec("  Duration: 00:01:04.50, bitrate: 128 kb/s")).toBeCloseTo(
			64.5,
			2,
		);
	});

	it("synthesizes Gemini TTS, writes to immutable .openscreen-extensions/voice-tts cache, and hits cache", async () => {
		const root = await makeTempDir();
		const hostPath = path.join(root, "recording.mp4");
		await writeFile(hostPath, "dummy");

		const geminiMock = vi.fn().mockResolvedValue({
			audioBuffer: makePcmWav(0.85),
			mimeType: "audio/wav",
		});

		const first = await synthesizeTts(
			{
				text: "Bonjour tout le monde",
				providerId: "google",
				model: "gemini-3.8-flash-tts",
				voiceId: "Kore",
				apiKey: "gem-key",
				hostAssetPath: hostPath,
			},
			{
				synthesizeGemini: geminiMock,
				resolveFfmpegBin: () => null,
			},
		);

		expect(first.cached).toBe(false);
		expect(first.durationSec).toBeCloseTo(0.85, 2);
		expect(first.audioPath).toContain(path.join(".openscreen-extensions", "voice-tts"));
		expect(existsSync(first.audioPath)).toBe(true);
		expect(geminiMock).toHaveBeenCalledTimes(1);

		const second = await synthesizeTts(
			{
				text: "Bonjour tout le monde",
				providerId: "google",
				model: "gemini-3.8-flash-tts",
				voiceId: "Kore",
				apiKey: "gem-key",
				hostAssetPath: hostPath,
			},
			{
				synthesizeGemini: geminiMock,
				resolveFfmpegBin: () => null,
			},
		);

		expect(second.cached).toBe(true);
		expect(second.audioPath).toBe(first.audioPath);
		expect(geminiMock).toHaveBeenCalledTimes(1);
	});

	it("synthesizes ElevenLabs TTS and normalizes via ffmpeg when available", async () => {
		const root = await makeTempDir();
		const elevenMock = vi.fn().mockResolvedValue({
			audioBuffer: Buffer.from("mp3-bytes"),
			mimeType: "audio/mpeg",
		});
		const ffmpegMock = vi.fn(async (_bin: string, args: string[]) => {
			const out = args[args.length - 1];
			await writeFile(out, makePcmWav(1.4));
			return "";
		});

		const res = await synthesizeTts(
			{
				text: "Studio voiceover test",
				providerId: "elevenlabs",
				model: "eleven_multilingual_v2",
				voiceId: "voice_rachel",
				apiKey: "el-key",
				outputDir: root,
			},
			{
				synthesizeElevenLabs: elevenMock,
				resolveFfmpegBin: () => "ffmpeg",
				runFfmpeg: ffmpegMock,
			},
		);

		expect(elevenMock).toHaveBeenCalledWith(
			expect.objectContaining({
				apiKey: "el-key",
				voiceId: "voice_rachel",
				modelId: "eleven_multilingual_v2",
				text: "Studio voiceover test",
			}),
		);
		expect(ffmpegMock).toHaveBeenCalledTimes(1);
		expect(res.durationSec).toBeCloseTo(1.4, 2);
		expect(existsSync(res.audioPath)).toBe(true);
	});

	it("builds sherpa-onnx CLI args for Kokoro and Piper and runs offline synthesis", async () => {
		const kokoroArgs = buildLocalTtsCliArgs({
			providerId: "kokoro",
			files: {
				onnxPath: "/m/model.onnx",
				tokensPath: "/m/tokens.txt",
				voicesBinPath: "/m/voices.bin",
				dataDirPath: "/m/espeak-ng-data",
			},
			text: "Hello local Kokoro",
			speakerId: 2,
			speed: 1.25,
			outputWavPath: "/out/kokoro.wav",
		});
		expect(kokoroArgs).toContain("--kokoro-model=/m/model.onnx");
		expect(kokoroArgs).toContain("--kokoro-voices=/m/voices.bin");
		expect(kokoroArgs).toContain("--sid=2");
		expect(kokoroArgs.at(-1)).toBe("Hello local Kokoro");

		const userData = await makeTempDir();
		const outDir = await makeTempDir();
		const modelDir = path.join(
			userData,
			"models",
			"tts",
			"piper",
			"vits-piper-en_US-lessac-medium",
		);
		await mkdir(modelDir, { recursive: true });
		await writeFile(path.join(modelDir, "en_US-lessac-medium.onnx"), "onnx");
		await writeFile(path.join(modelDir, "tokens.txt"), "a 0\n");

		const runLocalMock = vi.fn(async (args: string[]) => {
			const outFlag = args.find((a) => a.startsWith("--output-wav-filename="));
			const outWav = outFlag?.slice("--output-wav-filename=".length) ?? "";
			await writeFile(outWav, makePcmWav(0.95));
		});

		const res = await synthesizeTts(
			{
				text: "Offline Piper speech",
				providerId: "piper",
				model: "vits-piper-en_US-lessac-medium",
				voiceId: "en_US-lessac-medium",
				userDataPath: userData,
				outputDir: outDir,
			},
			{
				resolveLocalTtsBinary: () => "/bin/sherpa-onnx-offline-tts",
				runLocalTts: runLocalMock,
				resolveFfmpegBin: () => null,
			},
		);

		expect(runLocalMock).toHaveBeenCalledTimes(1);
		expect(res.durationSec).toBeCloseTo(0.95, 2);
		expect(
			buildTtsCacheKey({
				providerId: "piper",
				model: "vits-piper-en_US-lessac-medium",
				voiceId: "en_US-lessac-medium",
				text: "Offline Piper speech",
			}),
		).toHaveLength(16);
	});
});
