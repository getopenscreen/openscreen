import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
	isDirectoryApproved,
	listRecordingDirectory,
	normalizeComparePath,
} from "./recordingLibrary";

const ALLOWED_VIDEO_EXTENSIONS = new Set([".mp4", ".webm", ".mov", ".mkv"]);

describe("recordingLibrary", () => {
	let tmpDir: string;

	beforeEach(async () => {
		tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-rec-lib-"));
	});

	afterEach(async () => {
		await fs.rm(tmpDir, { recursive: true, force: true });
	});

	it("lists top-level main recordings only and excludes companion files", async () => {
		const mainMp4 = path.join(tmpDir, "recording-100.mp4");
		const webcamMp4 = path.join(tmpDir, "recording-100-webcam.mp4");
		const namedCam = path.join(tmpDir, "camera-take.webm");
		const mainWebm = path.join(tmpDir, "demo.webm");
		const registryCam = path.join(tmpDir, "linked-cam.mov");
		const nestedDir = path.join(tmpDir, "nested");

		await fs.writeFile(mainMp4, "main-mp4-bytes");
		await fs.writeFile(webcamMp4, "webcam-bytes");
		await fs.writeFile(namedCam, "named-cam-bytes");
		await fs.writeFile(mainWebm, "main-webm-bytes");
		await fs.writeFile(registryCam, "registry-cam-bytes");
		await fs.writeFile(
			path.join(tmpDir, "recording-100.session.json"),
			JSON.stringify({
				screenVideoPath: mainMp4,
				webcamVideoPath: webcamMp4,
				createdAt: 1_700_000_100_000,
			}),
		);
		await fs.writeFile(
			path.join(tmpDir, "demo.session.json"),
			JSON.stringify({
				screenVideoPath: mainWebm,
				webcamVideoPath: namedCam,
				createdAt: 1_700_000_200_000,
			}),
		);
		await fs.writeFile(`${mainWebm}.cursor.json`, JSON.stringify({ samples: [] }));
		await fs.writeFile(
			path.join(tmpDir, "media-links.registry.json"),
			JSON.stringify({
				version: 1,
				entries: [
					{
						lastKnownPath: mainMp4,
						webcamVideoPath: registryCam,
					},
				],
			}),
		);
		await fs.writeFile(path.join(tmpDir, "notes.txt"), "ignore me");
		await fs.mkdir(nestedDir);
		await fs.writeFile(path.join(nestedDir, "child.mp4"), "nested-ignored");

		const result = await listRecordingDirectory(tmpDir, {
			allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
		});

		expect(result.success).toBe(true);
		if (!result.success) return;

		expect(result.items.map((item) => item.fileName)).toEqual(["demo.webm", "recording-100.mp4"]);
		expect(result.items[0]).toMatchObject({
			fileName: "demo.webm",
			recordedAtMs: 1_700_000_200_000,
			hasSessionMetadata: true,
			hasCameraCompanion: true,
		});
		expect(result.items[1]).toMatchObject({
			fileName: "recording-100.mp4",
			recordedAtMs: 1_700_000_100_000,
			hasSessionMetadata: true,
			hasCameraCompanion: true,
		});
	});

	it("falls back to file mtime when session metadata is absent or invalid", async () => {
		const bareVideo = path.join(tmpDir, "plain.mp4");
		await fs.writeFile(bareVideo, "video");
		const fixedTime = new Date("2026-12-07T08:30:00Z");
		await fs.utimes(bareVideo, fixedTime, fixedTime);
		await fs.writeFile(path.join(tmpDir, "plain.session.json"), "{ invalid json");

		const result = await listRecordingDirectory(tmpDir, {
			allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
		});

		expect(result.success).toBe(true);
		if (!result.success) return;
		expect(result.items).toHaveLength(1);
		expect(result.items[0].hasSessionMetadata).toBe(false);
		expect(Math.abs(result.items[0].recordedAtMs - fixedTime.getTime())).toBeLessThan(2000);
	});

	it("reports not_found and not_directory cleanly", async () => {
		const missing = await listRecordingDirectory(path.join(tmpDir, "does-not-exist"), {
			allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
		});
		expect(missing.success).toBe(false);
		if (!missing.success) expect(missing.reason).toBe("not_found");

		const filePath = path.join(tmpDir, "single.mp4");
		await fs.writeFile(filePath, "video");
		const notDir = await listRecordingDirectory(filePath, {
			allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
		});
		expect(notDir.success).toBe(false);
		if (!notDir.success) expect(notDir.reason).toBe("not_directory");
	});

	it("checks directory approval accurately and rejects unapproved directories", async () => {
		const otherDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-rec-other-"));
		try {
			expect(await isDirectoryApproved(tmpDir, [tmpDir])).toBe(true);
			expect(await isDirectoryApproved(`${tmpDir} `, [tmpDir])).toBe(false);
			expect(await isDirectoryApproved(otherDir, [tmpDir])).toBe(false);
			expect(await isDirectoryApproved("", [tmpDir])).toBe(false);
			expect(normalizeComparePath("C:\\Videos\\Clip.MP4", "win32")).toBe(
				path.resolve("C:\\Videos\\Clip.MP4").toLowerCase(),
			);
		} finally {
			await fs.rm(otherDir, { recursive: true, force: true });
		}
	});

	it("rejects symlinks that escape allowed directories or point to non-video files", async () => {
		const outsideDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-rec-outside-"));
		try {
			const secretTxt = path.join(outsideDir, "secret.txt");
			const outsideMp4 = path.join(outsideDir, "outside.mp4");
			const localSecret = path.join(tmpDir, "notes.txt");
			const validMp4 = path.join(tmpDir, "real-take.mp4");
			await fs.writeFile(secretTxt, "top-secret");
			await fs.writeFile(outsideMp4, "outside-video");
			await fs.writeFile(localSecret, "local-notes");
			await fs.writeFile(validMp4, "real-video");

			await fs.symlink(secretTxt, path.join(tmpDir, "leak.mp4"));
			await fs.symlink(outsideMp4, path.join(tmpDir, "escape.mp4"));
			await fs.symlink(localSecret, path.join(tmpDir, "disguised.mp4"));

			const result = await listRecordingDirectory(tmpDir, {
				allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
				allowedTargetDirs: [tmpDir],
			});
			expect(result.success).toBe(true);
			if (!result.success) return;
			expect(result.items.map((item) => item.fileName)).toEqual(["real-take.mp4"]);
		} finally {
			await fs.rm(outsideDir, { recursive: true, force: true });
		}
	});

	it("does not exclude an unrelated local video by webcam basename from an orphaned manifest", async () => {
		const localTake = path.join(tmpDir, "camera-take.webm");
		await fs.writeFile(localTake, "unrelated-video");
		await fs.writeFile(
			path.join(tmpDir, "orphan.session.json"),
			JSON.stringify({
				screenVideoPath: "/nonexistent/archive/orphan.webm",
				webcamVideoPath: "/nonexistent/archive/camera-take.webm",
				createdAt: 1_700_000_000_000,
			}),
		);

		const result = await listRecordingDirectory(tmpDir, {
			allowedExtensions: ALLOWED_VIDEO_EXTENSIONS,
		});
		expect(result.success).toBe(true);
		if (!result.success) return;
		expect(result.items.map((item) => item.fileName)).toEqual(["camera-take.webm"]);
	});
});
