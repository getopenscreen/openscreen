import { useEffect, useState } from "react";
import { toFileUrl } from "@/components/video-editor/projectPersistence";

export interface MediaPreviewMetadata {
	thumbnailUrl: string | null;
	durationSec: number | null;
}

const MAX_CONCURRENT_PROBES = 2;
const MAX_CACHE_ENTRIES = 200;
const PROBE_TIMEOUT_MS = 6000;
const THUMB_MAX_WIDTH = 360;

const previewCache = new Map<string, MediaPreviewMetadata>();

interface QueueJob {
	cacheKey: string;
	filePath: string;
	subscribers: number;
	started: boolean;
	listeners: Set<(value: MediaPreviewMetadata) => void>;
}

const queue: QueueJob[] = [];
const jobsByKey = new Map<string, QueueJob>();
let activeCount = 0;

function makeCacheKey(filePath: string, mtimeMs: number | null, sizeBytes: number | undefined) {
	return `${filePath}|${mtimeMs ?? 0}|${sizeBytes ?? 0}`;
}

function setCached(cacheKey: string, value: MediaPreviewMetadata) {
	// Never cache a completely failed/empty probe so transient read errors can retry.
	if (value.thumbnailUrl === null && value.durationSec === null) return;
	if (previewCache.has(cacheKey)) {
		previewCache.delete(cacheKey);
	}
	previewCache.set(cacheKey, value);
	if (previewCache.size > MAX_CACHE_ENTRIES) {
		const oldest = previewCache.keys().next().value;
		if (oldest) previewCache.delete(oldest);
	}
}

function captureVideoFrame(video: HTMLVideoElement): string | null {
	const width = video.videoWidth;
	const height = video.videoHeight;
	if (!width || !height) return null;
	const scale = Math.min(1, THUMB_MAX_WIDTH / width);
	const targetW = Math.max(1, Math.round(width * scale));
	const targetH = Math.max(1, Math.round(height * scale));
	const canvas = document.createElement("canvas");
	canvas.width = targetW;
	canvas.height = targetH;
	const ctx = canvas.getContext("2d");
	if (!ctx) return null;
	try {
		ctx.drawImage(video, 0, 0, targetW, targetH);
		return canvas.toDataURL("image/jpeg", 0.72);
	} catch {
		return null;
	}
}

function probeVideoPreview(filePath: string): Promise<MediaPreviewMetadata> {
	if (typeof document === "undefined") {
		return Promise.resolve({ thumbnailUrl: null, durationSec: null });
	}
	return new Promise<MediaPreviewMetadata>((resolve) => {
		const video = document.createElement("video");
		video.preload = "metadata";
		video.muted = true;
		video.playsInline = true;
		video.crossOrigin = "anonymous";

		let settled = false;
		let durationSec: number | null = null;
		let seekAttempted = false;

		const cleanup = () => {
			clearTimeout(timer);
			video.onloadedmetadata = null;
			video.onloadeddata = null;
			video.onseeked = null;
			video.onerror = null;
			try {
				video.pause();
				video.removeAttribute("src");
				video.load();
			} catch {
				// Ignore teardown errors in test environments.
			}
		};

		const finish = (result: MediaPreviewMetadata) => {
			if (settled) return;
			settled = true;
			cleanup();
			resolve(result);
		};

		const timer = setTimeout(() => {
			const thumb = video.readyState >= 2 ? captureVideoFrame(video) : null;
			finish({ thumbnailUrl: thumb, durationSec });
		}, PROBE_TIMEOUT_MS);

		const readDuration = () => {
			const raw = video.duration;
			if (Number.isFinite(raw) && raw > 0) {
				durationSec = raw;
			}
		};

		video.onloadedmetadata = () => {
			readDuration();
			const targetSec = durationSec && durationSec > 0.5 ? Math.min(0.4, durationSec * 0.1) : 0;
			if (targetSec > 0 && !seekAttempted) {
				seekAttempted = true;
				try {
					video.currentTime = targetSec;
					return;
				} catch {
					// Fall through to loadeddata capture.
				}
			}
			if (video.readyState >= 2) {
				finish({ thumbnailUrl: captureVideoFrame(video), durationSec });
			}
		};

		video.onseeked = () => {
			readDuration();
			finish({ thumbnailUrl: captureVideoFrame(video), durationSec });
		};

		video.onloadeddata = () => {
			readDuration();
			if (!seekAttempted) {
				finish({ thumbnailUrl: captureVideoFrame(video), durationSec });
			}
		};

		video.onerror = () => {
			finish({ thumbnailUrl: null, durationSec });
		};

		try {
			video.src = toFileUrl(filePath);
			video.load();
		} catch {
			finish({ thumbnailUrl: null, durationSec: null });
		}
	});
}

function drainQueue() {
	while (activeCount < MAX_CONCURRENT_PROBES && queue.length > 0) {
		const job = queue.shift();
		if (!job) break;
		if (job.subscribers <= 0) {
			jobsByKey.delete(job.cacheKey);
			continue;
		}
		job.started = true;
		activeCount += 1;
		void probeVideoPreview(job.filePath)
			.then((result) => {
				setCached(job.cacheKey, result);
				for (const listener of job.listeners) listener(result);
			})
			.catch(() => {
				const empty: MediaPreviewMetadata = { thumbnailUrl: null, durationSec: null };
				for (const listener of job.listeners) listener(empty);
			})
			.finally(() => {
				jobsByKey.delete(job.cacheKey);
				activeCount -= 1;
				drainQueue();
			});
	}
}

export function subscribeMediaPreview(
	filePath: string,
	mtimeMs: number | null,
	sizeBytes: number | undefined,
	onResult: (value: MediaPreviewMetadata) => void,
): () => void {
	const cacheKey = makeCacheKey(filePath, mtimeMs, sizeBytes);
	const cached = previewCache.get(cacheKey);
	if (cached) {
		onResult(cached);
		return () => undefined;
	}

	let job = jobsByKey.get(cacheKey);
	if (!job) {
		job = {
			cacheKey,
			filePath,
			subscribers: 0,
			started: false,
			listeners: new Set(),
		};
		jobsByKey.set(cacheKey, job);
		queue.push(job);
	}
	job.subscribers += 1;
	job.listeners.add(onResult);
	drainQueue();

	return () => {
		if (!job) return;
		job.listeners.delete(onResult);
		job.subscribers = Math.max(0, job.subscribers - 1);
		// Drop queued work that has not started yet once its last subscriber leaves.
		if (!job.started && job.subscribers === 0) {
			const idx = queue.indexOf(job);
			if (idx >= 0) queue.splice(idx, 1);
			jobsByKey.delete(cacheKey);
		}
	};
}

export function loadMediaPreview(
	filePath: string,
	mtimeMs: number | null,
	sizeBytes: number | undefined,
): Promise<MediaPreviewMetadata> {
	const cached = getCachedMediaPreview(filePath, mtimeMs, sizeBytes);
	if (cached) return Promise.resolve(cached);
	return new Promise<MediaPreviewMetadata>((resolve) => {
		const unsubscribe = subscribeMediaPreview(filePath, mtimeMs, sizeBytes, (result) => {
			unsubscribe();
			resolve(result);
		});
	});
}

export function getCachedMediaPreview(
	filePath: string,
	mtimeMs: number | null,
	sizeBytes: number | undefined,
): MediaPreviewMetadata | null {
	return previewCache.get(makeCacheKey(filePath, mtimeMs, sizeBytes)) ?? null;
}

export function clearMediaPreviewCache() {
	previewCache.clear();
}

export function useMediaPreview(
	filePath: string,
	mtimeMs: number | null,
	sizeBytes: number | undefined,
	visible: boolean,
): MediaPreviewMetadata | null {
	const cached = getCachedMediaPreview(filePath, mtimeMs, sizeBytes);
	const [preview, setPreview] = useState<MediaPreviewMetadata | null>(cached);

	useEffect(() => {
		setPreview(getCachedMediaPreview(filePath, mtimeMs, sizeBytes));
	}, [filePath, mtimeMs, sizeBytes]);

	useEffect(() => {
		if (!visible || preview !== null) return;
		let active = true;
		const unsubscribe = subscribeMediaPreview(filePath, mtimeMs, sizeBytes, (result) => {
			if (active) setPreview(result);
		});
		return () => {
			active = false;
			unsubscribe();
		};
	}, [filePath, mtimeMs, sizeBytes, visible, preview]);

	return preview;
}
