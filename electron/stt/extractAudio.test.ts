import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { beforeEach, describe, expect, it, vi } from "vitest";

const spawnMock = vi.fn();
const resolveFfmpegMock = vi.fn<() => string | null>();
const audioArgsMock = vi.fn(async (..._args: unknown[]) => ["-vn", "-af", "aresample=first_pts=0"]);

vi.mock("node:child_process", () => ({ spawn: (...args: unknown[]) => spawnMock(...args) }));
vi.mock("../media/audioPeaks", () => ({
	resolveFfmpeg: () => resolveFfmpegMock(),
	mediaClockAudioArgs: (...args: unknown[]) => audioArgsMock(...args),
}));

const {
	extractMono16kPcm,
	FfmpegUnavailableError,
	MediaUnreadableError,
	NoAudioTrackError,
	streamMono16kPcm,
} = await import("./extractAudio");
const { STT_MEDIA_UNREADABLE } = await import("./transcriptionContract");

/** A stand-in for the ffmpeg child: two pipes and a close event, nothing more. */
function fakeChild() {
	const child = new EventEmitter() as EventEmitter & {
		stdout: PassThrough;
		stderr: PassThrough;
		kill: ReturnType<typeof vi.fn>;
	};
	child.stdout = new PassThrough();
	child.stderr = new PassThrough();
	child.kill = vi.fn();
	return child;
}

/** Extraction counts the audio streams before it spawns the decode: let it get there. */
async function spawned(): Promise<void> {
	for (let i = 0; i < 100 && spawnMock.mock.calls.length === 0; i++) await Promise.resolve();
}

/** The little-endian float32 bytes ffmpeg would emit for `values`. */
function f32le(values: number[]): Buffer {
	const buf = Buffer.alloc(values.length * 4);
	values.forEach((v, i) => buf.writeFloatLE(v, i * 4));
	return buf;
}

beforeEach(() => {
	vi.clearAllMocks();
	resolveFfmpegMock.mockReturnValue("/usr/bin/ffmpeg");
});

describe("extractMono16kPcm", () => {
	it("asks ffmpeg for exactly what whisper wants", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/tmp/a.mp3");
		await spawned();
		child.stdout.end(f32le([0.5]));
		child.emit("close", 0);
		await promise;

		const args = spawnMock.mock.calls[0][1] as string[];
		// Mono, 16 kHz, float32 little-endian, no video. Anything else and whisper is
		// reading the samples wrong rather than failing loudly.
		expect(args).toContain("-vn");
		expect(args.join(" ")).toContain("-ac 1");
		expect(args.join(" ")).toContain("-ar 16000");
		expect(args.join(" ")).toContain("-f f32le");
	});

	it("decodes the samples ffmpeg writes", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/tmp/a.mp3");
		await spawned();
		child.stdout.end(f32le([0, 0.5, -0.25]));
		child.emit("close", 0);

		const out = await promise;
		expect(Array.from(out)).toEqual([0, 0.5, -0.25]);
	});

	it("carries a float split across two chunks instead of dropping it", async () => {
		// THE defect worth a test here: stdout chunk boundaries do not respect sample
		// boundaries. Dropping the partial tail would shift every following sample and
		// detune the whole track — audible, and invisible in a length check.
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/tmp/a.mp3");
		await spawned();
		const bytes = f32le([0.25, -0.75, 1]);
		child.stdout.write(bytes.subarray(0, 6)); // one whole float + half of the next
		child.stdout.write(bytes.subarray(6));
		child.stdout.end();
		child.emit("close", 0);

		const out = await promise;
		expect(Array.from(out)).toEqual([0.25, -0.75, 1]);
	});

	it("reports a file with no audio track", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/tmp/silent.mp4");
		await spawned();
		child.stderr.end("Stream map '0:a' matches no streams");
		child.stdout.end();
		child.emit("close", 1);

		await expect(promise).rejects.toBeInstanceOf(NoAudioTrackError);
	});

	// Issue #968: the renderer explains these as "check folder access" and retries
	// them, so both must carry the marker, which is all that survives the IPC.
	it("reports a read the OS refused as unreadable media, not as no audio", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/Users/me/Downloads/a.mp4");
		await spawned();
		child.stderr.end("/Users/me/Downloads/a.mp4: Operation not permitted");
		child.stdout.end();
		child.emit("close", 1);

		await expect(promise).rejects.toBeInstanceOf(MediaUnreadableError);
		await expect(promise).rejects.toThrow(STT_MEDIA_UNREADABLE);
	});

	it("reports an ffmpeg that hangs opening the file as unreadable media", async () => {
		vi.useFakeTimers();
		try {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = extractMono16kPcm("/Users/me/Downloads/a.mp4");
			await spawned();
			const settled = expect(promise).rejects.toThrow(STT_MEDIA_UNREADABLE);
			await vi.advanceTimersByTimeAsync(60_000);
			await settled;
			expect(child.kill).toHaveBeenCalled();
		} finally {
			vi.useRealTimers();
		}
	});

	it("reports a timeout AFTER audio came out as a plain stall, not unreadable media", async () => {
		// The file was readable; pointing the user at folder access would be wrong.
		vi.useFakeTimers();
		try {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = extractMono16kPcm("/Users/me/Downloads/a.mp4");
			await spawned();
			const settled = promise.then(
				() => {
					throw new Error("expected a rejection");
				},
				(error: Error) => error,
			);
			child.stdout.write(f32le([0.5]));
			await vi.advanceTimersByTimeAsync(60_000);
			const error = await settled;
			expect(error).not.toBeInstanceOf(MediaUnreadableError);
			expect(error.message).not.toContain(STT_MEDIA_UNREADABLE);
			expect(error.message).toBe("ffmpeg timed out after 60000ms on /Users/me/Downloads/a.mp4");
			expect(child.kill).toHaveBeenCalledWith("SIGKILL");
		} finally {
			vi.useRealTimers();
		}
	});

	it("keeps the samples when ffmpeg exits non-zero AFTER writing audio", async () => {
		// A truncated file still yields usable audio; throwing it away would lose a
		// transcript over a trailing byte.
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = extractMono16kPcm("/tmp/truncated.mp3");
		await spawned();
		child.stdout.end(f32le([0.1, 0.2]));
		child.emit("close", 1);

		expect(Array.from(await promise)).toEqual([expect.closeTo(0.1, 6), expect.closeTo(0.2, 6)]);
	});

	it("says ffmpeg is missing when none resolves", async () => {
		// The message is all that crosses the IPC boundary, and nothing falls back on it:
		// it is what the editor, the CLI and MCP show.
		resolveFfmpegMock.mockReturnValue(null);
		await expect(extractMono16kPcm("/tmp/a.mp3")).rejects.toBeInstanceOf(FfmpegUnavailableError);
		await expect(extractMono16kPcm("/tmp/a.mp3")).rejects.toThrow(/^ffmpeg is missing/);
		expect(spawnMock).not.toHaveBeenCalled();
	});

	it("kills the child when the caller aborts", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const controller = new AbortController();
		const promise = extractMono16kPcm("/tmp/a.mp3", { signal: controller.signal });
		await spawned();
		controller.abort();

		await expect(promise).rejects.toMatchObject({ name: "AbortError" });
		// Not merely stopping to await: ffmpeg would keep decoding a long file for
		// minutes, which is the same leak the STT cancel path exists to prevent.
		expect(child.kill).toHaveBeenCalled();
	});

	it("hands the abort to the stream probe, and does not decode after it", async () => {
		// The probe is a process too: a cancel must not wait out a wedged one.
		const controller = new AbortController();
		audioArgsMock.mockImplementationOnce(async (..._args: unknown[]) => {
			controller.abort();
			return ["-vn"];
		});
		await expect(
			extractMono16kPcm("/tmp/a.mp3", { signal: controller.signal }),
		).rejects.toMatchObject({ name: "AbortError" });
		expect(audioArgsMock).toHaveBeenCalledWith("/usr/bin/ffmpeg", "/tmp/a.mp3", controller.signal);
		expect(spawnMock).not.toHaveBeenCalled();
	});

	it("does not spawn at all when the signal is already aborted", async () => {
		const controller = new AbortController();
		controller.abort();
		await expect(
			extractMono16kPcm("/tmp/a.mp3", { signal: controller.signal }),
		).rejects.toMatchObject({ name: "AbortError" });
		expect(spawnMock).not.toHaveBeenCalled();
	});
});

describe("streamMono16kPcm", () => {
	it("hands over each chunk as it arrives and resolves with the sample count", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const seen: number[][] = [];
		const promise = streamMono16kPcm("/tmp/a.mp3", (chunk) => seen.push(Array.from(chunk)));
		await spawned();
		const bytes = f32le([0.25, -0.5, 1]);
		// The second chunk starts inside the second float: the carry has to join the halves.
		child.stdout.write(bytes.subarray(0, 6));
		child.stdout.write(bytes.subarray(6));
		child.stdout.end();
		child.emit("close", 0);

		expect(await promise).toBe(3);
		expect(seen.flat()).toEqual([0.25, -0.5, 1]);
		expect(seen.length).toBeGreaterThan(1);
	});

	// `requireCleanExit` is silence detection's: it measures the whole file or says it could not.
	// Without it a non-zero exit after samples keeps them, which transcription relies on: see
	// "keeps the samples when ffmpeg exits non-zero AFTER writing audio" above.
	describe("requireCleanExit", () => {
		const ignoreSamples = (): void => undefined;

		it("rejects when ffmpeg exits non-zero after audio came out, with the path, the code and why", async () => {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = streamMono16kPcm("/tmp/truncated.mp3", ignoreSamples, {
				requireCleanExit: true,
			});
			await spawned();
			child.stderr.end(
				"[aac @ 0x1] Error while decoding\n[out#0/f32le @ 0x2] Conversion failed!\n",
			);
			child.stdout.end(f32le(new Array(8000).fill(0.1))); // half a second
			child.emit("close", 1);

			const error = await promise.then(
				() => {
					throw new Error("expected a rejection");
				},
				(e: Error) => e,
			);
			expect(error).not.toBeInstanceOf(NoAudioTrackError);
			// The last stderr line, without ffmpeg's `[out#0/f32le @ 0x2]` prefix.
			expect(error.message).toBe(
				"ffmpeg exited with code 1 after decoding 0.5 s of /tmp/truncated.mp3: Conversion failed!",
			);
		});

		it("rejects when ffmpeg was killed from outside after audio came out", async () => {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = streamMono16kPcm("/tmp/a.mp3", ignoreSamples, { requireCleanExit: true });
			await spawned();
			child.stdout.end(f32le([0.1]));
			child.emit("close", null);

			await expect(promise).rejects.toThrow(/\/tmp\/a\.mp3.*killed|killed.*\/tmp\/a\.mp3/);
		});

		it("still resolves when ffmpeg exits cleanly", async () => {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = streamMono16kPcm("/tmp/a.mp3", ignoreSamples, { requireCleanExit: true });
			await spawned();
			child.stdout.end(f32le([0.1, 0.2, 0.3]));
			child.emit("close", 0);

			expect(await promise).toBe(3);
		});

		it("keeps reporting nothing decoded as NoAudioTrackError, not as a partial decode", async () => {
			const child = fakeChild();
			spawnMock.mockReturnValue(child);
			const promise = streamMono16kPcm("/tmp/silent.mp4", ignoreSamples, {
				requireCleanExit: true,
			});
			await spawned();
			child.stderr.end("Output file does not contain any stream");
			child.stdout.end();
			child.emit("close", 1);

			await expect(promise).rejects.toBeInstanceOf(NoAudioTrackError);
		});
	});

	it("stops the decode and rejects when the consumer throws, instead of throwing from the pipe", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		const promise = streamMono16kPcm("/tmp/a.mp3", () => {
			throw new Error("consumer failed");
		});
		await spawned();
		child.stdout.write(f32le([0.5]));

		await expect(promise).rejects.toThrow("consumer failed");
		expect(child.kill).toHaveBeenCalledWith("SIGKILL");
	});

	it("does not call the consumer again once it has rejected", async () => {
		const child = fakeChild();
		spawnMock.mockReturnValue(child);
		let calls = 0;
		const promise = streamMono16kPcm("/tmp/a.mp3", () => {
			calls++;
			throw new Error("consumer failed");
		});
		const settled = promise.catch(() => undefined);
		await spawned();
		child.stdout.write(f32le([0.5]));
		child.stdout.write(f32le([0.25]));
		await settled;
		await new Promise((resolve) => setImmediate(resolve));

		expect(calls).toBe(1);
	});
});
