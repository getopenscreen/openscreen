// Downloads, extracts, verifies, and removes local sherpa-onnx TTS models
// (Kokoro and Piper) under `<userData>/models/tts/<providerId>/<modelId>/`.
//
// Reuses `ensureFile` from `electron/stt/modelManager.ts` for atomic `.partial`
// streaming, retry/backoff, and stall detection.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readdir, rm } from "node:fs/promises";
import path from "node:path";
import {
	getLocalTtsModelSpec,
	KOKORO_LOCAL_MODELS,
	type LocalTtsModelSpec,
	type LocalTtsProviderId,
	PIPER_LOCAL_MODELS,
} from "../ai-edition/audio-provider-registry";
import {
	isLocalTtsModelInstalled,
	localTtsModelDir,
	type VoiceOption,
} from "../ai-edition/tts-providers";
import { renameWithRetry } from "../atomic-rename";
import { DOWNLOAD_STALL_MS, ensureFile } from "../stt/modelManager";

export interface LocalTtsModelCatalogEntry {
	providerId: LocalTtsProviderId;
	modelId: string;
	label: string;
	languages: string[];
	sizeMb: number;
	installed: boolean;
	modelDir: string;
	voices: VoiceOption[];
}

export interface LocalTtsDownloadProgress {
	providerId: LocalTtsProviderId;
	modelId: string;
	phase: "downloading" | "extracting" | "ready";
	downloadedBytes?: number;
	totalBytes?: number;
}

export interface EnsureLocalTtsModelOptions {
	userDataPath: string;
	providerId: LocalTtsProviderId;
	modelId?: string;
	signal?: AbortSignal;
	fetcher?: typeof fetch;
	stallMs?: number;
	onProgress?: (progress: LocalTtsDownloadProgress) => void;
	extractArchive?: (
		archivePath: string,
		destinationDir: string,
		signal?: AbortSignal,
	) => Promise<void>;
}

function toCatalogEntry(
	userDataPath: string,
	providerId: LocalTtsProviderId,
	spec: LocalTtsModelSpec,
): LocalTtsModelCatalogEntry {
	const modelDir = localTtsModelDir(userDataPath, providerId, spec.id);
	return {
		providerId,
		modelId: spec.id,
		label: spec.label,
		languages: [...spec.languages],
		sizeMb: spec.sizeMb,
		installed: isLocalTtsModelInstalled(modelDir),
		modelDir,
		voices: spec.voices.map((v) => ({
			id: v.id,
			name: v.name,
			language: v.language,
			gender: v.gender,
			source: "local",
		})),
	};
}

export function listLocalTtsModels(userDataPath: string): LocalTtsModelCatalogEntry[] {
	return [
		...KOKORO_LOCAL_MODELS.map((spec) => toCatalogEntry(userDataPath, "kokoro", spec)),
		...PIPER_LOCAL_MODELS.map((spec) => toCatalogEntry(userDataPath, "piper", spec)),
	];
}

async function defaultExtractArchive(
	archivePath: string,
	destinationDir: string,
	signal?: AbortSignal,
): Promise<void> {
	await mkdir(destinationDir, { recursive: true });
	await new Promise<void>((resolve, reject) => {
		const child = spawn("tar", ["-xf", archivePath, "-C", destinationDir], {
			signal,
			windowsHide: true,
			stdio: ["ignore", "ignore", "pipe"],
		});
		let stderr = "";
		child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
			stderr = (stderr + chunk).slice(-4096);
		});
		child.once("error", reject);
		child.once("close", (code) => {
			if (code === 0) resolve();
			else reject(new Error(stderr.trim() || `tar exited with code ${code}`));
		});
	});
}

/**
 * sherpa-onnx tarballs unpack into a single top-level `<model-id>/` folder.
 * Accept either direct `.onnx` files or a single nested folder containing them.
 */
async function resolveExtractedModelRoot(stageDir: string): Promise<string> {
	if (isLocalTtsModelInstalled(stageDir)) return stageDir;
	const entries = await readdir(stageDir, { withFileTypes: true });
	const subdirs = entries.filter((entry) => entry.isDirectory());
	if (subdirs.length === 1) {
		const nested = path.join(stageDir, subdirs[0].name);
		if (isLocalTtsModelInstalled(nested)) return nested;
	}
	throw new Error("Extracted TTS archive contains no .onnx model file.");
}

export async function ensureLocalTtsModel(options: EnsureLocalTtsModelOptions): Promise<{
	providerId: LocalTtsProviderId;
	modelId: string;
	modelDir: string;
	downloaded: boolean;
}> {
	const spec = getLocalTtsModelSpec(options.providerId, options.modelId);
	const modelDir = localTtsModelDir(options.userDataPath, options.providerId, spec.id);
	if (isLocalTtsModelInstalled(modelDir)) {
		options.onProgress?.({
			providerId: options.providerId,
			modelId: spec.id,
			phase: "ready",
		});
		return {
			providerId: options.providerId,
			modelId: spec.id,
			modelDir,
			downloaded: false,
		};
	}

	const providerRoot = path.dirname(modelDir);
	const downloadsDir = path.join(providerRoot, ".downloads");
	const archiveName =
		path.basename(new URL(spec.url).pathname) || `${spec.id}.${spec.archiveFormat}`;
	const archivePath = path.join(downloadsDir, archiveName);
	const stageDir = path.join(downloadsDir, `${spec.id}-extract-${Date.now()}`);

	await mkdir(downloadsDir, { recursive: true });
	try {
		const approxBytes = spec.sizeMb * 1024 * 1024;
		await ensureFile(archivePath, spec.url, null, {
			signal: options.signal,
			fetcher: options.fetcher,
			stallMs: options.stallMs ?? DOWNLOAD_STALL_MS,
			onProgress: (downloadedBytes) => {
				options.onProgress?.({
					providerId: options.providerId,
					modelId: spec.id,
					phase: "downloading",
					downloadedBytes,
					totalBytes: approxBytes,
				});
			},
		});

		options.signal?.throwIfAborted();
		options.onProgress?.({
			providerId: options.providerId,
			modelId: spec.id,
			phase: "extracting",
		});

		const extract = options.extractArchive ?? defaultExtractArchive;
		await extract(archivePath, stageDir, options.signal);
		options.signal?.throwIfAborted();

		const extractedRoot = await resolveExtractedModelRoot(stageDir);
		if (existsSync(modelDir)) {
			await rm(modelDir, { recursive: true, force: true });
		}
		await mkdir(path.dirname(modelDir), { recursive: true });
		await renameWithRetry(extractedRoot, modelDir);

		options.onProgress?.({
			providerId: options.providerId,
			modelId: spec.id,
			phase: "ready",
		});
		return {
			providerId: options.providerId,
			modelId: spec.id,
			modelDir,
			downloaded: true,
		};
	} finally {
		await rm(archivePath, { force: true }).catch(() => undefined);
		await rm(stageDir, { recursive: true, force: true }).catch(() => undefined);
	}
}

export async function removeLocalTtsModel(
	userDataPath: string,
	providerId: LocalTtsProviderId,
	modelId?: string,
): Promise<{ providerId: LocalTtsProviderId; modelId: string; removed: boolean }> {
	const spec = getLocalTtsModelSpec(providerId, modelId);
	const modelDir = localTtsModelDir(userDataPath, providerId, spec.id);
	const existed = existsSync(modelDir);
	if (existed) {
		await rm(modelDir, { recursive: true, force: true });
	}
	return { providerId, modelId: spec.id, removed: existed };
}
