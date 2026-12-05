import { copyFile, mkdir, mkdtemp, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { expect, it, vi } from "vitest";
import { availableVoiceTreatments } from "./voiceTreatment";

vi.mock("electron", () => ({ app: { isPackaged: true } }));
vi.mock("./audioPeaks", () => ({
	resolveFfmpeg: () => "ffmpeg",
	countAudioStreams: () => 1,
}));

it("only advertises RNNoise when its packaged weights are present", async () => {
	const resources = await mkdtemp(path.join(os.tmpdir(), "openscreen-voice-resources-"));
	const original = Object.getOwnPropertyDescriptor(process, "resourcesPath");
	Object.defineProperty(process, "resourcesPath", { value: resources, configurable: true });
	try {
		expect(availableVoiceTreatments()).toEqual([]);

		const modelDirectory = path.join(resources, "models", "rnnoise");
		await mkdir(modelDirectory, { recursive: true });
		await copyFile(
			path.join(process.cwd(), "node_modules", "@audio", "neural-denoise", "rnnoise.bin"),
			path.join(modelDirectory, "rnnoise.bin"),
		);
		expect(availableVoiceTreatments()).toEqual(["fast"]);
	} finally {
		if (original) Object.defineProperty(process, "resourcesPath", original);
		else Reflect.deleteProperty(process, "resourcesPath");
		await rm(resources, { recursive: true, force: true });
	}
});
