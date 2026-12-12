import type { AxcutAsset, AxcutClip, AxcutDocument } from "@/lib/ai-edition/schema";

export const ASSET_MIME = "application/x-axcut-asset";
export const RECORDING_PATH_MIME = "application/x-axcut-recording-path";

export type MediaScope = "folder" | "project";
export type MediaSortOrder = "newest" | "oldest";

export interface DirectoryRecordingEntry {
	path: string;
	normalizedPath: string;
	fileName: string;
	sizeBytes: number;
	recordedAtMs: number;
	mtimeMs: number;
	hasSessionMetadata: boolean;
	hasCameraCompanion: boolean;
}

export interface MediaWorkspaceItem {
	/** Stable key for list rendering and selection. */
	key: string;
	/** Absolute file path on disk. */
	path: string;
	/** Normalized key for comparing paths across directory entries and project assets. */
	pathKey: string;
	fileName: string;
	/** Primary display title in the current scope (project label or human-readable recording title). */
	displayName: string;
	/** Human-readable default title derived from timestamped recording filenames, or `fileName`. */
	readableTitle: string;
	/** Project-local custom remark when the asset has been explicitly renamed from its filename. */
	customLabel: string | null;
	recordedAtMs: number | null;
	mtimeMs: number | null;
	sizeBytes: number | undefined;
	durationSec: number | undefined;
	asset: AxcutAsset | null;
	inTimeline: boolean;
	/** 1-based clip positions in the active project's timeline (e.g. `[1]` or `[1, 3]`). */
	timelineIndices: number[];
	isStill: boolean;
	hasCameraCompanion: boolean;
}

export interface DateGroup {
	dateKey: string;
	title: string;
	subtitle: string;
	items: MediaWorkspaceItem[];
}

const TIMESTAMP_RECORDING_RE = /^recording-\d{10,16}(?:-[a-z0-9]+)?\.[a-z0-9]+$/i;

export function basename(filePath: string): string {
	return filePath.split(/[\\/]/).pop() ?? filePath;
}

/**
 * Normalize a file path for renderer-side matching between directory scans and
 * `AxcutAsset.originalPath`. Windows drive/UNC paths fold separators and case;
 * POSIX paths keep literal backslashes and case sensitivity intact.
 */
export function normalizePathKey(filePath: string): string {
	const trimmed = filePath.trim();
	const withoutFilePrefix = trimmed.startsWith("file://")
		? trimmed.slice("file://".length)
		: trimmed;
	const isWindows = /^[a-zA-Z]:[\\/]/.test(withoutFilePrefix) || /^\\\\/.test(withoutFilePrefix);
	if (isWindows) {
		const unified = withoutFilePrefix.replace(/\\/g, "/").replace(/\/+/g, "/");
		const stripped = unified.length > 1 ? unified.replace(/\/$/, "") : unified;
		return stripped.toLowerCase();
	}
	const collapsed = withoutFilePrefix.replace(/\/+/g, "/");
	return collapsed.length > 1 ? collapsed.replace(/\/$/, "") : collapsed;
}

export function formatDateKey(timestampMs: number): string {
	const date = new Date(timestampMs);
	const year = date.getFullYear();
	const month = String(date.getMonth() + 1).padStart(2, "0");
	const day = String(date.getDate()).padStart(2, "0");
	return `${year}-${month}-${day}`;
}

export function formatClockTime(timestampMs: number): string {
	const date = new Date(timestampMs);
	const hours = String(date.getHours()).padStart(2, "0");
	const minutes = String(date.getMinutes()).padStart(2, "0");
	return `${hours}:${minutes}`;
}

/**
 * Turn machine-generated timestamp filenames (e.g. `recording-1796647618066.mp4`)
 * into human-readable titles (`09:13 录屏` / `09:13 Recording`) while preserving
 * meaningful user filenames (e.g. `demo.mp4`, `recording-alpha.webm`) untouched.
 */
export function formatReadableRecordingTitle(
	fileName: string,
	recordedAtMs: number | null,
	recordingNoun: string,
): string {
	if (recordedAtMs !== null && TIMESTAMP_RECORDING_RE.test(fileName)) {
		return `${formatClockTime(recordedAtMs)} ${recordingNoun}`;
	}
	return fileName;
}

/**
 * Map each `assetId` to its 1-based clip indices along the current timeline.
 */
export function buildTimelineIndicesMap(clips: readonly AxcutClip[]): Map<string, number[]> {
	const map = new Map<string, number[]>();
	clips.forEach((clip, index) => {
		const list = map.get(clip.assetId);
		if (list) {
			list.push(index + 1);
		} else {
			map.set(clip.assetId, [index + 1]);
		}
	});
	return map;
}

export function groupItemsByDate(
	items: readonly MediaWorkspaceItem[],
	labels: { today: string; yesterday: string; undated: string },
	now: Date = new Date(),
): DateGroup[] {
	const todayKey = formatDateKey(now.getTime());
	const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
	const yesterdayKey = formatDateKey(yesterday.getTime());

	const groups: DateGroup[] = [];
	const byKey = new Map<string, DateGroup>();

	for (const item of items) {
		const dateKey = item.recordedAtMs !== null ? formatDateKey(item.recordedAtMs) : "__undated__";
		let group = byKey.get(dateKey);
		if (!group) {
			let title: string;
			let subtitle = "";
			if (dateKey === "__undated__") {
				title = labels.undated;
			} else if (dateKey === todayKey) {
				title = labels.today;
				subtitle = dateKey;
			} else if (dateKey === yesterdayKey) {
				title = labels.yesterday;
				subtitle = dateKey;
			} else {
				title = dateKey;
			}
			group = { dateKey, title, subtitle, items: [] };
			byKey.set(dateKey, group);
			groups.push(group);
		}
		group.items.push(item);
	}

	return groups;
}

export const ASSET_LABEL_MAX_CHARS = 120;

/**
 * Return a copy of `document` with `assetId`'s display label updated, or `null`
 * if the trimmed label is empty, unchanged, or the asset does not exist.
 */
export function withAssetLabel(
	document: AxcutDocument,
	assetId: string,
	rawLabel: string,
): AxcutDocument | null {
	const trimmed = rawLabel.trim().slice(0, ASSET_LABEL_MAX_CHARS);
	if (!trimmed) return null;
	const existing = document.assets.find((asset) => asset.id === assetId);
	if (!existing || existing.label === trimmed) return null;
	return {
		...document,
		assets: document.assets.map((asset) =>
			asset.id === assetId ? { ...asset, label: trimmed } : asset,
		),
	};
}

/**
 * Remove an asset from `document` only if no timeline clip references it.
 * Never touches files on disk. Returns `null` when the asset is missing or still on the timeline.
 */
export function withoutUnreferencedAsset(
	document: AxcutDocument,
	assetId: string,
): AxcutDocument | null {
	const exists = document.assets.some((asset) => asset.id === assetId);
	if (!exists) return null;
	const inTimeline = document.timeline.clips.some((clip) => clip.assetId === assetId);
	if (inTimeline) return null;

	const nextAssets = document.assets.filter((asset) => asset.id !== assetId);
	const nextTranscripts = (document.transcripts ?? []).filter((entry) => entry.assetId !== assetId);
	const nextPrimary =
		document.project.primaryAssetId === assetId
			? nextAssets.find((asset) => asset.kind !== "audio")?.id
			: document.project.primaryAssetId;

	const nextProject = { ...document.project };
	if (nextPrimary) {
		nextProject.primaryAssetId = nextPrimary;
	} else {
		delete nextProject.primaryAssetId;
	}

	const nextTopTranscript =
		document.transcript?.assetId === assetId
			? (nextTranscripts.find((entry) => entry.assetId === nextPrimary) ?? null)
			: document.transcript;

	return {
		...document,
		project: nextProject,
		assets: nextAssets,
		transcripts: nextTranscripts,
		transcript: nextTopTranscript,
	};
}

export function findAssetByPath(
	document: AxcutDocument | null,
	filePath: string,
	normalizedPath?: string,
): AxcutAsset | null {
	if (!document) return null;
	const targetKeys = new Set<string>([normalizePathKey(filePath)]);
	if (normalizedPath) targetKeys.add(normalizePathKey(normalizedPath));
	for (const asset of document.assets) {
		if (asset.kind === "audio") continue;
		if (targetKeys.has(normalizePathKey(asset.originalPath))) {
			return asset;
		}
	}
	return null;
}
