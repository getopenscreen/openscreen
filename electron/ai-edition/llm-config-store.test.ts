import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const encryptionState = vi.hoisted(() => ({ available: true }));

vi.mock("electron", () => ({
	safeStorage: {
		isEncryptionAvailable: () => encryptionState.available,
		encryptString: (plain: string) => Buffer.from(`enc:${plain}`, "utf8"),
		decryptString: (encrypted: Buffer) => {
			const text = encrypted.toString("utf8");
			if (!text.startsWith("enc:")) throw new Error("corrupt encrypted payload");
			return text.slice(4);
		},
	},
}));

import { LlmConfigStore } from "./llm-config-store";
import { PROVIDER_DEFINITIONS } from "./provider-registry";

describe("LlmConfigStore", () => {
	let tempDir: string;

	beforeEach(async () => {
		encryptionState.available = true;
		tempDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-llm-store-"));
	});

	afterEach(async () => {
		await fs.rm(tempDir, { recursive: true, force: true });
		vi.unstubAllEnvs();
	});

	it("stores google, elevenlabs, and heygen keys encrypted in llm-credentials.enc", async () => {
		const store = new LlmConfigStore(tempDir);
		await store.setCredential("google", { kind: "api-key", apiKey: "  gem-secret-123  " });
		await store.setCredential("elevenlabs", { kind: "api-key", apiKey: "el-secret-456" });
		await store.setCredential("heygen", { kind: "api-key", apiKey: "hg-secret-789" });

		const raw = await fs.readFile(path.join(tempDir, "llm-credentials.enc"), "utf8");
		expect(raw.startsWith("enc:")).toBe(true);

		const reloaded = new LlmConfigStore(tempDir);
		expect(reloaded.getApiKey("google")).toBe("gem-secret-123");
		expect(reloaded.getApiKey("elevenlabs")).toBe("el-secret-456");
		expect(reloaded.getApiKey("heygen")).toBe("hg-secret-789");
		expect(reloaded.hasCredential("elevenlabs")).toBe(true);
	});

	it("keeps elevenlabs and heygen excluded from chat LLM PROVIDER_DEFINITIONS", () => {
		const llmIds = PROVIDER_DEFINITIONS.map((def) => def.id);
		expect(llmIds).toContain("google");
		expect(llmIds).not.toContain("elevenlabs");
		expect(llmIds).not.toContain("heygen");
		expect(llmIds).not.toContain("kokoro");
		expect(llmIds).not.toContain("piper");
	});

	it("removes a single provider credential without touching others", async () => {
		const store = new LlmConfigStore(tempDir);
		await store.setCredential("google", { kind: "api-key", apiKey: "gem-1" });
		await store.setCredential("elevenlabs", { kind: "api-key", apiKey: "el-1" });

		await store.removeCredential("elevenlabs");
		expect(store.hasCredential("elevenlabs")).toBe(false);
		expect(store.getApiKey("google")).toBe("gem-1");
	});

	it("throws instead of falling back to plaintext when safeStorage is unavailable", async () => {
		encryptionState.available = false;
		const store = new LlmConfigStore(tempDir);
		await expect(
			store.setCredential("elevenlabs", { kind: "api-key", apiKey: "el-secret" }),
		).rejects.toThrow(/safeStorage/);
	});
});
