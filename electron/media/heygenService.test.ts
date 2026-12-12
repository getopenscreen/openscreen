import { existsSync } from "node:fs";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { synthesizeHeyGenAvatar } from "./heygenService";

const tempDirs: string[] = [];

async function makeTempDir() {
	const dir = await mkdtemp(path.join(os.tmpdir(), "openscreen-heygen-svc-"));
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

describe("heygenService", () => {
	it("creates, polls, downloads and caches an avatar MP4 beside .openscreen-extensions/heygen", async () => {
		const root = await makeTempDir();
		const hostPath = path.join(root, "rec.mp4");
		await writeFile(hostPath, "host");

		const createMock = vi.fn().mockResolvedValue({ videoId: "hg_vid_1" });
		const pollMock = vi.fn().mockResolvedValue({
			videoId: "hg_vid_1",
			status: "completed",
			videoUrl: "https://cdn.heygen.test/vid.mp4",
			durationSec: 2.4,
		});
		const downloadMock = vi.fn(async (_url: string, destPath: string) => {
			await writeFile(destPath, "mp4-bytes");
		});
		const probeMock = vi.fn().mockResolvedValue(2.45);

		const first = await synthesizeHeyGenAvatar(
			{
				avatarId: "avatar_anna",
				voiceId: "voice_en",
				aspectRatio: "16:9",
				script: "Welcome to OpenScreen",
				apiKey: "hg-secret",
				hostAssetPath: hostPath,
			},
			{
				createVideo: createMock,
				pollVideo: pollMock,
				downloadVideo: downloadMock,
				probeDurationSec: probeMock,
			},
		);

		expect(first.cached).toBe(false);
		expect(first.videoId).toBe("hg_vid_1");
		expect(first.durationSec).toBeCloseTo(2.45, 2);
		expect(first.videoPath).toContain(path.join(".openscreen-extensions", "heygen"));
		expect(existsSync(first.videoPath)).toBe(true);
		expect(createMock).toHaveBeenCalledTimes(1);
		expect(pollMock).toHaveBeenCalledTimes(1);

		const second = await synthesizeHeyGenAvatar(
			{
				avatarId: "avatar_anna",
				voiceId: "voice_en",
				aspectRatio: "16:9",
				script: "Welcome to OpenScreen",
				apiKey: "hg-secret",
				hostAssetPath: hostPath,
			},
			{
				createVideo: createMock,
				pollVideo: pollMock,
				downloadVideo: downloadMock,
				probeDurationSec: probeMock,
			},
		);

		expect(second.cached).toBe(true);
		expect(second.videoPath).toBe(first.videoPath);
		expect(createMock).toHaveBeenCalledTimes(1);
	});

	it("fails cleanly when API key or avatarId is missing", async () => {
		await expect(
			synthesizeHeyGenAvatar({
				avatarId: "avatar_anna",
				script: "Hello",
				apiKey: null,
			}),
		).rejects.toThrow(/API key/i);

		await expect(
			synthesizeHeyGenAvatar({
				avatarId: "",
				script: "Hello",
				apiKey: "hg-secret",
			}),
		).rejects.toThrow(/avatarId/i);
	});
});
