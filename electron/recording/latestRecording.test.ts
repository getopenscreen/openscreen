import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { findLatestRecordingFile } from "./latestRecording";

let dir: string;

beforeEach(async () => {
	dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-latest-"));
});

afterEach(async () => {
	await fs.rm(dir, { recursive: true, force: true });
});

async function touch(name: string, mtime: string): Promise<string> {
	const filePath = path.join(dir, name);
	await fs.writeFile(filePath, "x");
	const date = new Date(mtime);
	await fs.utimes(filePath, date, date);
	return filePath;
}

describe("findLatestRecordingFile", () => {
	it("returns the newest screen video", async () => {
		await touch("recording-100.mp4", "2026-01-01");
		const newest = await touch("recording-200.webm", "2026-03-01");
		await touch("recording-150.mp4", "2026-02-01");
		expect(await findLatestRecordingFile(dir)).toBe(newest);
	});

	it("ignores webcam tracks, sidecars and partial files, however new", async () => {
		const screen = await touch("recording-100.mp4", "2026-01-01");
		await touch("recording-100-webcam.webm", "2026-06-01");
		await touch("recording-100.mp4.cursor.json", "2026-06-01");
		await touch("recording-100.session.json", "2026-06-01");
		await touch("recording-300.mp4.partial", "2026-06-01");
		await touch("notes.mp4", "2026-06-01");
		expect(await findLatestRecordingFile(dir)).toBe(screen);
	});

	it("returns null for an empty folder or one that does not exist", async () => {
		expect(await findLatestRecordingFile(dir)).toBeNull();
		expect(await findLatestRecordingFile(path.join(dir, "missing"))).toBeNull();
	});

	it("skips a folder named like a recording", async () => {
		await fs.mkdir(path.join(dir, "recording-9.mp4"));
		expect(await findLatestRecordingFile(dir)).toBeNull();
	});

	it("skips a link named like a recording, whatever it points at", async () => {
		const target = await touch("elsewhere.txt", "2026-06-01");
		try {
			await fs.symlink(target, path.join(dir, "recording-9999.mp4"), "file");
		} catch (error) {
			// Creating a file symlink needs a privilege on Windows.
			if ((error as NodeJS.ErrnoException).code === "EPERM") return;
			throw error;
		}
		const screen = await touch("recording-100.mp4", "2026-01-01");
		expect(await findLatestRecordingFile(dir)).toBe(screen);
	});
});
