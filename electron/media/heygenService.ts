// HeyGen Avatar / Lip-Sync video generation & local MP4 cache.
//
// Submits `POST https://api.heygen.com/v3/videos`, polls `GET /v3/videos/{video_id}`
// with AbortSignal & timeout support, and caches the resulting MP4 atomically beside
// the project's `.openscreen-extensions/heygen/` folder (or `<userData>/heygen/`).

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, rm, stat } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { app } from "electron";
import { EXTENSIONS_DIR } from "../../src/lib/ai-edition/timeline/clip-parts";
import type { HeygenAspectRatio } from "../ai-edition/audio-provider-registry";
import { createHeyGenAvatarVideo, pollHeyGenVideo } from "../ai-edition/tts-providers";
import { renameWithRetry } from "../atomic-rename";
import { ensureFile } from "../stt/modelManager";
import { resolveFfmpeg } from "./audioPeaks";
import { parseFfmpegDurationSec } from "./ttsService";

export interface HeygenSynthesizeRequest {
	avatarId: string;
	script?: string;
	voiceId?: string;
	audioUrl?: string;
	aspectRatio?: HeygenAspectRatio;
	apiKey?: string | null;
	hostAssetPath?: string;
	outputDir?: string;
	userDataPath?: string;
	pollIntervalMs?: number;
	timeoutMs?: number;
	signal?: AbortSignal;
}

export interface HeygenSynthesizeResult {
	videoPath: string;
	durationSec?: number;
	videoId: string;
	cached: boolean;
}

export interface HeygenServiceDeps {
	createVideo?: typeof createHeyGenAvatarVideo;
	pollVideo?: typeof pollHeyGenVideo;
	downloadVideo?: (url: string, destPath: string, signal?: AbortSignal) => Promise<void>;
	probeDurationSec?: (filePath: string, signal?: AbortSignal) => Promise<number | undefined>;
}

export function resolveHeygenCacheDir(options: {
	hostAssetPath?: string;
	outputDir?: string;
	userDataPath?: string;
}): string {
	if (options.outputDir) return options.outputDir;
	if (options.hostAssetPath) {
		return path.join(path.dirname(options.hostAssetPath), EXTENSIONS_DIR, "heygen");
	}
	const root = options.userDataPath || app?.getPath?.("userData") || os.tmpdir();
	return path.join(root, "heygen");
}

export function buildHeygenCacheKey(params: {
	avatarId: string;
	voiceId?: string;
	aspectRatio?: HeygenAspectRatio;
	script?: string;
	audioUrl?: string;
}): string {
	const digest = createHash("sha256")
		.update(
			JSON.stringify({
				v: 1,
				avatarId: params.avatarId,
				voiceId: params.voiceId || "",
				aspectRatio: params.aspectRatio || "16:9",
				script: params.script?.trim() || "",
				audioUrl: params.audioUrl || "",
			}),
		)
		.digest("hex");
	return digest.slice(0, 16);
}

async function defaultProbeMediaDurationSec(
	filePath: string,
	signal?: AbortSignal,
): Promise<number | undefined> {
	const ffmpeg = resolveFfmpeg();
	if (!ffmpeg) return undefined;
	return new Promise((resolve) => {
		const child = spawn(ffmpeg, ["-hide_banner", "-i", filePath], {
			signal,
			windowsHide: true,
			stdio: ["ignore", "ignore", "pipe"],
		});
		let stderr = "";
		child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
			stderr = (stderr + chunk).slice(-8192);
		});
		child.once("error", () => resolve(undefined));
		child.once("close", () => {
			resolve(parseFfmpegDurationSec(stderr) ?? undefined);
		});
	});
}

async function defaultDownloadVideo(
	url: string,
	destPath: string,
	signal?: AbortSignal,
): Promise<void> {
	const partial = `${destPath}.partial`;
	await ensureFile(partial, url, null, { signal });
	await renameWithRetry(partial, destPath);
}

export async function synthesizeHeyGenAvatar(
	request: HeygenSynthesizeRequest,
	deps: HeygenServiceDeps = {},
): Promise<HeygenSynthesizeResult> {
	if (!request.apiKey) {
		throw new Error("HeyGen API key is not configured.");
	}
	const avatarId = request.avatarId.trim();
	if (!avatarId) {
		throw new Error(
			"HeyGen avatarId is required. Select a default avatar in Settings -> Voice & Audio.",
		);
	}
	const script = request.script?.trim();
	const audioUrl = request.audioUrl?.trim();
	if (!script && !audioUrl) {
		throw new Error("HeyGen video generation requires either script text or an audioUrl.");
	}
	request.signal?.throwIfAborted();

	const cacheDir = resolveHeygenCacheDir({
		hostAssetPath: request.hostAssetPath,
		outputDir: request.outputDir,
		userDataPath: request.userDataPath,
	});
	const cacheKey = buildHeygenCacheKey({
		avatarId,
		voiceId: request.voiceId,
		aspectRatio: request.aspectRatio,
		script,
		audioUrl,
	});
	const videoPath = path.join(cacheDir, `avatar_${cacheKey}.mp4`);
	const prober = deps.probeDurationSec ?? defaultProbeMediaDurationSec;

	if (existsSync(videoPath)) {
		const info = await stat(videoPath).catch(() => null);
		if (info && info.size > 0) {
			const durationSec = await prober(videoPath, request.signal).catch(() => undefined);
			return { videoPath, durationSec, videoId: "cached", cached: true };
		}
	}

	await mkdir(cacheDir, { recursive: true });
	const create = deps.createVideo ?? createHeyGenAvatarVideo;
	const poll = deps.pollVideo ?? pollHeyGenVideo;
	const download = deps.downloadVideo ?? defaultDownloadVideo;

	const { videoId } = await create({
		apiKey: request.apiKey,
		avatarId,
		script,
		voiceId: request.voiceId,
		audioUrl,
		aspectRatio: request.aspectRatio,
		signal: request.signal,
	});

	const completed = await poll({
		apiKey: request.apiKey,
		videoId,
		intervalMs: request.pollIntervalMs,
		timeoutMs: request.timeoutMs,
		signal: request.signal,
	});

	if (!completed.videoUrl) {
		throw new Error(`HeyGen video ${videoId} completed without a video_url.`);
	}

	request.signal?.throwIfAborted();
	try {
		await download(completed.videoUrl, videoPath, request.signal);
	} catch (error) {
		await rm(videoPath, { force: true }).catch(() => undefined);
		throw error;
	}

	const probedDuration = await prober(videoPath, request.signal).catch(() => undefined);
	return {
		videoPath,
		durationSec: probedDuration ?? completed.durationSec,
		videoId,
		cached: false,
	};
}
