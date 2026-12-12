import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AudioConfigStore, DEFAULT_AUDIO_CONFIG } from "./audio-config-store";

describe("AudioConfigStore", () => {
	let tempDir: string;

	beforeEach(async () => {
		tempDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-audio-config-"));
	});

	afterEach(async () => {
		await fs.rm(tempDir, { recursive: true, force: true });
	});

	it("starts with offline-first defaults when no file exists", () => {
		const store = new AudioConfigStore(tempDir);
		expect(store.getConfig()).toEqual(DEFAULT_AUDIO_CONFIG);
	});

	it("persists configuration changes to audio-config.json", async () => {
		const store = new AudioConfigStore(tempDir);
		await store.setConfig({
			ttsProvider: "google",
			ttsModel: "gemini-3.8-flash-lite-tts",
			ttsVoiceId: "Puck",
			voiceEnhancementBackend: "elevenlabs-isolation",
			heygen: { avatarId: "avatar_1", voiceId: "voice_9", aspectRatio: "9:16" },
		});

		const reloaded = new AudioConfigStore(tempDir);
		expect(reloaded.getConfig()).toEqual({
			ttsProvider: "google",
			ttsModel: "gemini-3.8-flash-lite-tts",
			ttsVoiceId: "Puck",
			localKokoroModelId: DEFAULT_AUDIO_CONFIG.localKokoroModelId,
			localPiperModelId: DEFAULT_AUDIO_CONFIG.localPiperModelId,
			voiceEnhancementBackend: "elevenlabs-isolation",
			heygen: { avatarId: "avatar_1", voiceId: "voice_9", aspectRatio: "9:16" },
		});
	});

	it("resets incompatible model and voice defaults when switching ttsProvider", async () => {
		const store = new AudioConfigStore(tempDir);
		await store.setConfig({
			ttsProvider: "google",
			ttsModel: "gemini-3.8-flash-tts",
			ttsVoiceId: "Kore",
		});

		const next = await store.setConfig({ ttsProvider: "piper" });
		expect(next.ttsProvider).toBe("piper");
		expect(next.ttsModel).toBe("vits-piper-en_US-lessac-medium");
		expect(next.ttsVoiceId).toBe("0");
	});

	it("recovers safely from corrupted or invalid config values on disk", async () => {
		await fs.writeFile(
			path.join(tempDir, "audio-config.json"),
			JSON.stringify({
				ttsProvider: "invalid-provider",
				voiceEnhancementBackend: "unknown",
				heygen: { aspectRatio: "42:1" },
			}),
			"utf8",
		);
		const store = new AudioConfigStore(tempDir);
		expect(store.getConfig()).toEqual(DEFAULT_AUDIO_CONFIG);
	});
});
