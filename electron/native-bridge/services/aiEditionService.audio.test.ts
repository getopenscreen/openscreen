import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("electron", () => ({
	safeStorage: {
		isEncryptionAvailable: () => true,
		encryptString: (plain: string) => Buffer.from(plain, "utf8"),
		decryptString: (encrypted: Buffer) => encrypted.toString("utf8"),
	},
}));

import { AudioConfigStore } from "../../ai-edition/audio-config-store";
import { LlmConfigStore } from "../../ai-edition/llm-config-store";
import { AiEditionService, type AiEditionServiceOptions } from "./aiEditionService";

describe("AiEditionService — Audio/TTS/HeyGen settings & secret isolation", () => {
	let tempDir: string;

	beforeEach(async () => {
		tempDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-ai-audio-svc-"));
	});

	afterEach(async () => {
		await fs.rm(tempDir, { recursive: true, force: true });
	});

	function createService() {
		let audioBuilds = 0;
		const llmStore = new LlmConfigStore(tempDir);
		const audioStore = new AudioConfigStore(tempDir);
		const service = new AiEditionService({
			documents: { listProjects: async () => [] },
			llmConfig: () => llmStore,
			audioConfig: () => {
				audioBuilds += 1;
				return audioStore;
			},
			userDataPath: () => tempDir,
		} as unknown as AiEditionServiceOptions);
		return { service, audioBuilds: () => audioBuilds };
	}

	it("defers building AudioConfigStore until an audio method is called", async () => {
		const { service, audioBuilds } = createService();
		expect(audioBuilds()).toBe(0);
		await service.listProjects();
		expect(audioBuilds()).toBe(0);

		await service.audioGetSnapshot();
		expect(audioBuilds()).toBe(1);
		await service.audioGetSnapshot();
		expect(audioBuilds()).toBe(1);
	});

	it("shares google key with LLM snapshot and never exposes raw API keys", async () => {
		const { service } = createService();
		const secretGemini = "AIza-super-secret-gemini-key";
		const secretEleven = "sk-super-secret-eleven-key";

		await service.audioSetApiKey("google", secretGemini);
		await service.audioSetApiKey("elevenlabs", secretEleven);

		const audioSnap = await service.audioGetSnapshot();
		const llmSnap = await service.llmGetSnapshot();

		expect(audioSnap.connectedProviders).toEqual(["google", "elevenlabs"]);
		expect(llmSnap.connectedProviders).toContain("google");
		expect(llmSnap.connectedProviders).not.toContain("elevenlabs");
		expect(JSON.stringify(audioSnap)).not.toContain(secretGemini);
		expect(JSON.stringify(audioSnap)).not.toContain(secretEleven);
		expect(JSON.stringify(llmSnap)).not.toContain(secretGemini);
	});

	it("resets cloud voice enhancement back to local when elevenlabs is disconnected", async () => {
		const { service } = createService();
		await service.audioSetApiKey("elevenlabs", "el-key");
		await service.audioSetConfig({ voiceEnhancementBackend: "elevenlabs-isolation" });

		const before = await service.audioGetSnapshot();
		expect(before.config.voiceEnhancementBackend).toBe("elevenlabs-isolation");

		const removed = await service.audioRemoveApiKey("elevenlabs");
		expect(removed.success).toBe(true);
		expect(removed.snapshot?.config.voiceEnhancementBackend).toBe("local");
		expect(removed.snapshot?.connectedProviders).not.toContain("elevenlabs");
	});
});
