import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { ALL_FORMATS, FilePathSource, Input } from "mediabunny";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { muxMicrophoneTrack } from "./muxMicrophoneTrack";

const fixtures = path.resolve(__dirname, "../../tests/fixtures");

describe("muxMicrophoneTrack", () => {
	let dir: string;
	let screen: string;

	beforeEach(async () => {
		dir = await fs.mkdtemp(path.join(os.tmpdir(), "mux-mic-"));
		screen = path.join(dir, "recording.mp4");
		// 1 s of H.264 + AAC, the shape the ScreenCaptureKit helper writes.
		await fs.copyFile(path.join(fixtures, "native-mac-screen.mp4"), screen);
	});
	afterEach(async () => {
		vi.restoreAllMocks();
		await fs.rm(dir, { recursive: true, force: true });
	});

	const tracksOf = async (file: string) => {
		const input = new Input({ source: new FilePathSource(file), formats: ALL_FORMATS });
		try {
			const audio = await input.getAudioTracks();
			return {
				video: (await input.getVideoTracks()).map((t) => t.codec),
				audio: audio.map((t) => t.codec),
				micStart: audio.length > 1 ? await audio[1].getFirstTimestamp() : null,
			};
		} finally {
			input.dispose();
		}
	};

	it("adds the microphone as a second audio track and keeps the screen's tracks", async () => {
		await muxMicrophoneTrack(screen, path.join(fixtures, "microphone.m4a"), 0);
		const tracks = await tracksOf(screen);
		expect(tracks.video).toEqual(["avc"]);
		expect(tracks.audio).toEqual(["aac", "aac"]);
		await expect(fs.readdir(dir)).resolves.toEqual(["recording.mp4"]);
	});

	it("drops the microphone's head start", async () => {
		await muxMicrophoneTrack(screen, path.join(fixtures, "microphone.m4a"), -200);
		const { micStart } = await tracksOf(screen);
		expect(micStart).not.toBeNull();
		expect(micStart as number).toBeGreaterThanOrEqual(0);
		expect(micStart as number).toBeLessThan(0.05);
	});

	it("leaves the screen file untouched when the microphone file is unreadable", async () => {
		const before = await fs.readFile(screen);
		const broken = path.join(dir, "broken.webm");
		await fs.writeFile(broken, "not media");
		await expect(muxMicrophoneTrack(screen, broken, 0)).rejects.toThrow();
		expect(Buffer.compare(await fs.readFile(screen), before)).toBe(0);
		await expect(fs.readdir(dir)).resolves.toEqual(["broken.webm", "recording.mp4"].sort());
	});

	it("removes the temporary file when replacing the screen file fails", async () => {
		const before = await fs.readFile(screen);
		vi.spyOn(fs, "rename").mockRejectedValueOnce(new Error("EBUSY"));
		await expect(
			muxMicrophoneTrack(screen, path.join(fixtures, "microphone.m4a"), 0),
		).rejects.toThrow("EBUSY");
		expect(Buffer.compare(await fs.readFile(screen), before)).toBe(0);
		await expect(fs.readdir(dir)).resolves.toEqual(["recording.mp4"]);
	});
});
