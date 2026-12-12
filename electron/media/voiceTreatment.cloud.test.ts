import { EventEmitter } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { VoiceTreatmentProgress } from "../../src/lib/ai-edition/voiceTreatment";

const hoisted = vi.hoisted(() => ({
	appDir: "",
	spawnCalls: [] as string[][],
}));

vi.mock("electron", () => ({
	app: {
		isPackaged: false,
		getAppPath: () => hoisted.appDir || process.cwd(),
		getPath: () => hoisted.appDir || os.tmpdir(),
	},
}));

vi.mock("./audioPeaks", () => ({
	resolveFfmpeg: () => "ffmpeg-mock",
	countAudioStreams: () => 1,
}));

vi.mock("node:child_process", async (importOriginal) => {
	const actual = await importOriginal<typeof import("node:child_process")>();
	return {
		...actual,
		spawn: (_file: string, args: string[]) => {
			hoisted.spawnCalls.push(args);
			const emitter = new EventEmitter() as EventEmitter & {
				stderr: EventEmitter & { setEncoding: () => EventEmitter };
			};
			const stderr = new EventEmitter() as EventEmitter & { setEncoding: () => EventEmitter };
			stderr.setEncoding = () => stderr;
			emitter.stderr = stderr;

			const outputPath = args[args.length - 1];
			queueMicrotask(async () => {
				try {
					if (outputPath) {
						// Produce 0.1s of 48 kHz mono 16-bit PCM (9600 bytes)
						const pcm = Buffer.alloc(9600);
						for (let i = 0; i < pcm.length; i += 2) {
							pcm.writeInt16LE(i % 4 === 0 ? 1200 : -1200, i);
						}
						await writeFile(outputPath, pcm);
					}
					emitter.emit("close", 0);
				} catch (error) {
					emitter.emit("error", error);
				}
			});
			return emitter;
		},
	};
});

import {
	availableVoiceTreatments,
	processVoiceTreatment,
	VoiceTreatmentError,
} from "./voiceTreatment";

const tempDirs: string[] = [];

async function makeTempDir() {
	const dir = await mkdtemp(path.join(os.tmpdir(), "openscreen-vt-cloud-"));
	tempDirs.push(dir);
	return dir;
}

afterEach(async () => {
	hoisted.spawnCalls = [];
	hoisted.appDir = "";
	while (tempDirs.length > 0) {
		const dir = tempDirs.pop();
		if (dir) await rm(dir, { recursive: true, force: true });
	}
});

describe("voiceTreatment cloud backend (elevenlabs-isolation)", () => {
	it("includes elevenlabs-isolation in availableVoiceTreatments only when key is configured", async () => {
		const tempRoot = await makeTempDir();
		hoisted.appDir = tempRoot;
		expect(availableVoiceTreatments({ hasElevenLabsKey: () => false })).not.toContain(
			"elevenlabs-isolation",
		);
		expect(availableVoiceTreatments({ hasElevenLabsKey: () => true })).toContain(
			"elevenlabs-isolation",
		);
	});

	it("processes audio via isolateWithElevenLabs callback and reports progress", async () => {
		const outRoot = await makeTempDir();
		const sourceWav = path.join(outRoot, "source.wav");
		await writeFile(sourceWav, Buffer.from("RIFFdummy"));
		const isolateMock = vi.fn(async (wavBuffer: Buffer) => {
			expect(wavBuffer.subarray(0, 4).toString("ascii")).toBe("RIFF");
			return Buffer.from("isolated-mp3-bytes");
		});
		const phases: VoiceTreatmentProgress["phase"][] = [];

		const result = await processVoiceTreatment(
			{
				id: "job-1",
				sourcePath: sourceWav,
				mode: "elevenlabs-isolation",
				preview: true,
				video: false,
			},
			outRoot,
			new AbortController().signal,
			{
				report: (phase) => phases.push(phase),
				isolateWithElevenLabs: isolateMock,
			},
		);

		expect(isolateMock).toHaveBeenCalledTimes(1);
		expect(result.path).toMatch(/treated\.wav$/);
		expect(result.originalPreviewPath).toMatch(/original\.wav$/);
		expect(phases).toEqual(["preparing", "processing", "processing", "finishing"]);
		expect(hoisted.spawnCalls.length).toBe(2);
	});

	it("throws VoiceTreatmentError('unavailable') if elevenlabs-isolation runs without callback", async () => {
		const outRoot = await makeTempDir();
		const sourceWav = path.join(outRoot, "source.wav");
		await writeFile(sourceWav, Buffer.from("RIFFdummy"));

		await expect(
			processVoiceTreatment(
				{
					id: "job-2",
					sourcePath: sourceWav,
					mode: "elevenlabs-isolation",
					preview: false,
					video: false,
				},
				outRoot,
				new AbortController().signal,
			),
		).rejects.toMatchObject({
			name: "Error",
			code: "unavailable",
		} satisfies Partial<VoiceTreatmentError>);
	});
});
