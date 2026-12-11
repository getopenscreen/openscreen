/**
 * The media an added word is spoken over.
 *
 * A word typed into the transcript has no recording behind it. Until there is TTS and frame
 * generation the stand-in is a TEST PATTERN over noise — a real file, with real frames and a
 * real audio track, so everything downstream decodes it like any other media instead of
 * special-casing its absence.
 *
 * ponytail: a mire, on purpose, and not the recording's last frame held. A held frame is
 * indistinguishable on screen from a decoder stuck at the end of a clip, which is exactly
 * the bug it hid. The mire says "this is generated media, and it is playing HERE" at a
 * glance. Swap it for synthesized frames the day there are any.
 *
 * DERIVED, never authored: the word is the truth, this file is regenerable from it. The name
 * carries what it was generated from, so a stale one is simply never asked for again, and a
 * missing one is a regeneration rather than a broken edit.
 */

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { access, mkdir } from "node:fs/promises";
import path from "node:path";
import { isGeneratedAssetId } from "../../src/lib/ai-edition/document/insertion";
import type { AxcutAsset } from "../../src/lib/ai-edition/schema";
import { resolveFfmpeg } from "./audioPeaks";

export interface ExtensionClipSpec {
	durationSec: number;
	/** Matched to the recording so the two concatenate without a re-encode downstream.
	 *  `0` when the asset was imported before the probe filled it in — see the fallbacks. */
	fps: number;
	width: number;
	height: number;
}

export interface FreezeFrameExtensionSpec extends ExtensionClipSpec {
	ttsAudioPath: string;
	sourceVideoPath?: string;
	frameAtSec?: number;
}

export interface AvatarExtensionSpec extends ExtensionClipSpec {
	avatarVideoPath: string;
	ttsAudioPath?: string;
}

/** Noise rather than silence: a silent track is indistinguishable from a broken one, and
 *  this stands in for a voice that will be synthesized later. Loud enough to be unmistakable
 *  while the generated stretch is the thing being debugged. */
const NOISE_AMPLITUDE = 0.2;
const SAMPLE_RATE = 48_000;

/**
 * The H.264 encoder the bundled ffmpeg has. Every bundle is LGPL, so `libx264` is in none.
 * The Windows and Linux ones carry `libopenh264`: BtbN's LGPL builds, and on Nix
 * `nix/ffmpeg-lgpl.nix`. The macOS one is compiled by `scripts/fetch-ffmpeg-macos.mjs` with
 * VideoToolbox and without openh264, so `h264_videotoolbox` is its only H.264 encoder.
 *
 * `-allow_sw 1` lets VideoToolbox fall back to Apple's software encoder where the hardware
 * one cannot open. Measured on an M1: the hardware refused every size tried above 4096x2304,
 * and at 3840x2160 the fallback costs nothing, since the hardware still does the encode.
 */
function videoEncoderArgs(platform: NodeJS.Platform): string[] {
	return platform === "darwin"
		? ["-c:v", "h264_videotoolbox", "-allow_sw", "1"]
		: ["-c:v", "libopenh264"];
}

/** Assets imported before the probe filled `video` carry zeroes, and the live project does.
 *  ponytail: fixed, read the real geometry off the source when the probe backfills it. */
const FALLBACK_FPS = 30;
const FALLBACK_WIDTH = 1920;
const FALLBACK_HEIGHT = 1080;

/**
 * The ffmpeg arguments, as a pure function so the command can be asserted without running it.
 *
 * Two synthetic inputs and nothing else: the recording is not read at all, which is what
 * makes this fast, independent of what the source codec is, and impossible to confuse with
 * the recording once it is on screen.
 */
export function extensionClipArgs(
	spec: ExtensionClipSpec,
	outPath: string,
	platform: NodeJS.Platform,
): string[] {
	const dur = spec.durationSec.toFixed(3);
	const fps = spec.fps > 0 ? spec.fps : FALLBACK_FPS;
	const width = spec.width > 0 ? spec.width : FALLBACK_WIDTH;
	const height = spec.height > 0 ? spec.height : FALLBACK_HEIGHT;
	return [
		"-y",
		"-hide_banner",
		"-loglevel",
		"error",
		"-f",
		"lavfi",
		"-i",
		`testsrc2=size=${width}x${height}:rate=${fps}:duration=${dur}`,
		"-f",
		"lavfi",
		"-i",
		`anoisesrc=c=pink:a=${NOISE_AMPLITUDE}:r=${SAMPLE_RATE}:d=${dur}`,
		"-map",
		"0:v",
		"-map",
		"1:a",
		...videoEncoderArgs(platform),
		"-pix_fmt",
		"yuv420p",
		"-c:a",
		"aac",
		"-t",
		dur,
		outPath,
	];
}

/**
 * Generate a clip carrying real synthesized TTS speech over either a freeze frame held from the
 * host recording (`sourceVideoPath` at `frameAtSec`) or a clean test pattern fallback when no host
 * frame is available.
 */
export function freezeFrameExtensionClipArgs(
	spec: FreezeFrameExtensionSpec,
	outPath: string,
	platform: NodeJS.Platform,
): string[] {
	const dur = spec.durationSec.toFixed(3);
	const fps = spec.fps > 0 ? spec.fps : FALLBACK_FPS;
	const width = spec.width > 0 ? spec.width : FALLBACK_WIDTH;
	const height = spec.height > 0 ? spec.height : FALLBACK_HEIGHT;

	if (spec.sourceVideoPath) {
		const frameAt = Math.max(0, spec.frameAtSec ?? 0).toFixed(3);
		const filter = `[0:v]scale=${width}:${height}:force_original_aspect_ratio=decrease,pad=${width}:${height}:(ow-iw)/2:(oh-ih)/2,fps=${fps},tpad=stop_mode=clone:stop_duration=${dur},format=yuv420p[v]`;
		return [
			"-y",
			"-hide_banner",
			"-loglevel",
			"error",
			"-ss",
			frameAt,
			"-i",
			spec.sourceVideoPath,
			"-i",
			spec.ttsAudioPath,
			"-filter_complex",
			filter,
			"-map",
			"[v]",
			"-map",
			"1:a",
			...videoEncoderArgs(platform),
			"-pix_fmt",
			"yuv420p",
			"-c:a",
			"aac",
			"-ar",
			String(SAMPLE_RATE),
			"-t",
			dur,
			outPath,
		];
	}

	return [
		"-y",
		"-hide_banner",
		"-loglevel",
		"error",
		"-f",
		"lavfi",
		"-i",
		`testsrc2=size=${width}x${height}:rate=${fps}:duration=${dur}`,
		"-i",
		spec.ttsAudioPath,
		"-map",
		"0:v",
		"-map",
		"1:a",
		...videoEncoderArgs(platform),
		"-pix_fmt",
		"yuv420p",
		"-c:a",
		"aac",
		"-ar",
		String(SAMPLE_RATE),
		"-t",
		dur,
		outPath,
	];
}

/**
 * Conform a generated HeyGen avatar MP4 to the host recording's resolution and frame rate so
 * downstream compositor concatenation stays lock-step. Uses `ttsAudioPath` when provided or keeps
 * the avatar MP4's own audio track otherwise.
 */
export function avatarExtensionClipArgs(
	spec: AvatarExtensionSpec,
	outPath: string,
	platform: NodeJS.Platform,
): string[] {
	const dur = spec.durationSec.toFixed(3);
	const fps = spec.fps > 0 ? spec.fps : FALLBACK_FPS;
	const width = spec.width > 0 ? spec.width : FALLBACK_WIDTH;
	const height = spec.height > 0 ? spec.height : FALLBACK_HEIGHT;
	const filter = `[0:v]scale=${width}:${height}:force_original_aspect_ratio=decrease,pad=${width}:${height}:(ow-iw)/2:(oh-ih)/2,fps=${fps},tpad=stop_mode=clone:stop_duration=${dur},format=yuv420p[v]`;
	return [
		"-y",
		"-hide_banner",
		"-loglevel",
		"error",
		"-i",
		spec.avatarVideoPath,
		...(spec.ttsAudioPath ? ["-i", spec.ttsAudioPath] : []),
		"-filter_complex",
		filter,
		"-map",
		"[v]",
		"-map",
		spec.ttsAudioPath ? "1:a" : "0:a",
		...videoEncoderArgs(platform),
		"-pix_fmt",
		"yuv420p",
		"-c:a",
		"aac",
		"-ar",
		String(SAMPLE_RATE),
		"-t",
		dur,
		outPath,
	];
}

export async function ensureDocumentExtensions(document: {
	assets: ReadonlyArray<{
		id: string;
		kind?: string;
		originalPath?: string;
		durationSec?: number;
		video?: { width: number; height: number; fps: number };
		tts?: AxcutAsset["tts"];
	}>;
}): Promise<void> {
	const fallbackHostVideoPath = document.assets.find(
		(a) => !isGeneratedAssetId(a.id) && (a.kind ?? "video") === "video" && a.originalPath,
	)?.originalPath;

	for (const asset of document.assets) {
		if (!isGeneratedAssetId(asset.id) || !asset.originalPath || !asset.durationSec) continue;
		try {
			await ensureExtensionClip(
				{
					durationSec: asset.durationSec,
					fps: asset.video?.fps ?? 0,
					width: asset.video?.width ?? 0,
					height: asset.video?.height ?? 0,
					tts: asset.tts,
					fallbackHostVideoPath,
				},
				asset.originalPath,
			);
		} catch (error) {
			console.error(`[insertion] ${asset.id}: ${(error as Error).message}`);
		}
	}
}

export async function ensureExtensionClip(
	spec: ExtensionClipSpec & {
		tts?: AxcutAsset["tts"];
		fallbackHostVideoPath?: string;
	},
	outPath: string,
): Promise<string> {
	try {
		await access(outPath);
		return outPath;
	} catch {
		// Not there yet — generate it.
	}
	const ffmpeg = resolveFfmpeg();
	if (!ffmpeg) throw new Error("no bundled ffmpeg to generate the extension clip with");
	await mkdir(path.dirname(outPath), { recursive: true });

	const tts = spec.tts;
	let args: string[];
	if (
		tts?.visualMode === "heygen-avatar" &&
		tts.avatarVideoPath &&
		existsSync(tts.avatarVideoPath)
	) {
		args = avatarExtensionClipArgs(
			{
				...spec,
				avatarVideoPath: tts.avatarVideoPath,
				ttsAudioPath: tts.audioPath && existsSync(tts.audioPath) ? tts.audioPath : undefined,
			},
			outPath,
			process.platform,
		);
	} else if (tts?.audioPath && existsSync(tts.audioPath)) {
		const candidateSource = tts.sourceRecordingPath || spec.fallbackHostVideoPath;
		const sourceVideoPath =
			candidateSource && existsSync(candidateSource) ? candidateSource : undefined;
		args = freezeFrameExtensionClipArgs(
			{
				...spec,
				ttsAudioPath: tts.audioPath,
				sourceVideoPath,
				frameAtSec: tts.frameAtSec,
			},
			outPath,
			process.platform,
		);
	} else {
		args = extensionClipArgs(spec, outPath, process.platform);
	}

	await run(ffmpeg, args);
	return outPath;
}

function run(bin: string, args: string[]): Promise<void> {
	return new Promise((resolve, reject) => {
		const child = spawn(bin, args, { stdio: ["ignore", "ignore", "pipe"] });
		let stderr = "";
		child.stderr?.on("data", (chunk) => {
			stderr += String(chunk);
		});
		child.on("error", reject);
		child.on("close", (code) =>
			code === 0
				? resolve()
				: reject(new Error(`ffmpeg exited ${code}${stderr ? `: ${stderr.trim()}` : ""}`)),
		);
	});
}
