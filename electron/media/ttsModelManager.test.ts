import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	ensureLocalTtsModel,
	type LocalTtsDownloadProgress,
	listLocalTtsModels,
	removeLocalTtsModel,
} from "./ttsModelManager";

const tempDirs: string[] = [];

async function makeTempDir() {
	const dir = await mkdtemp(path.join(os.tmpdir(), "openscreen-tts-mgr-"));
	tempDirs.push(dir);
	return dir;
}

afterEach(async () => {
	vi.restoreAllMocks();
	while (tempDirs.length > 0) {
		const dir = tempDirs.pop();
		if (dir) await rm(dir, { recursive: true, force: true });
	}
});

describe("ttsModelManager", () => {
	it("lists Kokoro and Piper catalog models and reflects installed state on disk", async () => {
		const userData = await makeTempDir();
		const initial = listLocalTtsModels(userData);
		expect(initial.some((m) => m.providerId === "kokoro" && !m.installed)).toBe(true);
		expect(initial.some((m) => m.providerId === "piper" && !m.installed)).toBe(true);

		const piperEntry = initial.find((m) => m.providerId === "piper");
		expect(piperEntry).toBeDefined();
		if (!piperEntry) return;
		await mkdir(piperEntry.modelDir, { recursive: true });
		await writeFile(path.join(piperEntry.modelDir, "en_US-lessac-medium.onnx"), "onnx");

		const updated = listLocalTtsModels(userData);
		const updatedPiper = updated.find((m) => m.modelId === piperEntry.modelId);
		expect(updatedPiper?.installed).toBe(true);
	});

	it("downloads, extracts nested sherpa-onnx directory, reports progress, and removes model", async () => {
		const userData = await makeTempDir();
		const events: LocalTtsDownloadProgress[] = [];
		const payload = new Uint8Array([1, 2, 3, 4, 5, 6]);
		const fetcher = vi.fn<typeof fetch>().mockResolvedValue(
			new Response(payload, {
				status: 200,
				headers: { "content-length": String(payload.byteLength) },
			}),
		);

		const result = await ensureLocalTtsModel({
			userDataPath: userData,
			providerId: "piper",
			modelId: "vits-piper-en_US-lessac-medium",
			fetcher,
			onProgress: (event) => events.push(event),
			extractArchive: async (_archivePath, destinationDir) => {
				const nested = path.join(destinationDir, "vits-piper-en_US-lessac-medium");
				await mkdir(nested, { recursive: true });
				await writeFile(path.join(nested, "en_US-lessac-medium.onnx"), "model-bytes");
				await writeFile(path.join(nested, "tokens.txt"), "a 0\n");
			},
		});

		expect(result.downloaded).toBe(true);
		expect(existsSync(path.join(result.modelDir, "en_US-lessac-medium.onnx"))).toBe(true);
		expect(await readFile(path.join(result.modelDir, "en_US-lessac-medium.onnx"), "utf8")).toBe(
			"model-bytes",
		);
		expect(events.map((e) => e.phase)).toContain("downloading");
		expect(events.map((e) => e.phase)).toContain("extracting");
		expect(events.at(-1)?.phase).toBe("ready");

		// Second call short-circuits without fetching again
		const cached = await ensureLocalTtsModel({
			userDataPath: userData,
			providerId: "piper",
			modelId: "vits-piper-en_US-lessac-medium",
			fetcher,
		});
		expect(cached.downloaded).toBe(false);
		expect(fetcher).toHaveBeenCalledTimes(1);

		const removed = await removeLocalTtsModel(userData, "piper", "vits-piper-en_US-lessac-medium");
		expect(removed.removed).toBe(true);
		expect(existsSync(result.modelDir)).toBe(false);
	});
});
