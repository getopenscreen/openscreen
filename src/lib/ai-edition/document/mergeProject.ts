import { type AxcutDocument, documentSchema } from "../schema";
import { createId } from "./ids";

/** Append an edited project to the raw timeline without changing either input. */
export function mergeProject(
	destination: AxcutDocument,
	source: AxcutDocument,
	newId: (prefix: string) => string = createId,
): AxcutDocument {
	if (source.timeline.clips.length === 0) throw new Error("The selected project has no clips");
	const assetIds = new Set(source.assets.map((asset) => asset.id));
	const clipIds = new Set(source.timeline.clips.map((clip) => clip.id));
	if (assetIds.size !== source.assets.length || clipIds.size !== source.timeline.clips.length) {
		throw new Error("The selected project contains duplicate IDs");
	}
	for (const clip of source.timeline.clips) {
		if (!assetIds.has(clip.assetId)) throw new Error(`Clip ${clip.id} has no media asset`);
	}
	for (const track of source.audioTracks) {
		if (!assetIds.has(track.assetId)) throw new Error(`Audio track ${track.id} has no media asset`);
	}
	for (const trim of source.timeline.trimRanges) {
		if (!assetIds.has(trim.assetId) || (trim.clipId && !clipIds.has(trim.clipId))) {
			throw new Error(`Cut ${trim.id} has a missing asset or clip`);
		}
	}
	const transcripts = [...source.transcripts];
	if (
		source.transcript &&
		!transcripts.some((item) => item.assetId === source.transcript?.assetId)
	) {
		transcripts.push(source.transcript);
	}
	for (const transcript of transcripts) {
		if (!assetIds.has(transcript.assetId)) throw new Error("A transcript has no media asset");
	}
	const effectIds = new Set((source.shaderEffects ?? []).map((effect) => effect.id));
	for (const effectRange of source.shaderEffectRanges ?? []) {
		if (!effectIds.has(effectRange.effectId))
			throw new Error(`Effect ${effectRange.id} has no definition`);
	}
	for (const item of [
		...source.annotations,
		...source.zoomRanges,
		...source.audioTracks,
		...(source.layoutRegions ?? []),
		...(source.shaderEffectRanges ?? []),
	]) {
		if (item.clipId && !clipIds.has(item.clipId)) {
			throw new Error(`Timeline edit ${item.id} has no clip`);
		}
	}
	const sourceLegacy = source.legacyEditor as Record<string, unknown> | null;
	const destinationLegacy = (destination.legacyEditor ?? {}) as Record<string, unknown>;
	const incomingLegacy = (key: "speedRegions" | "cameraFullscreenRegions") => {
		const value = sourceLegacy?.[key];
		if (value == null) return [];
		if (!Array.isArray(value)) throw new Error(`Invalid ${key}`);
		for (const item of value) {
			if (
				!item ||
				typeof item.id !== "string" ||
				!Number.isFinite(item.startMs) ||
				!Number.isFinite(item.endMs) ||
				item.startMs < 0 ||
				item.endMs < item.startMs ||
				(item.clipId && !clipIds.has(item.clipId))
			) {
				throw new Error(`Invalid ${key} entry`);
			}
		}
		return value as Array<{ id: string; startMs: number; endMs: number; clipId?: string }>;
	};
	const speedRegions = incomingLegacy("speedRegions");
	const cameraFullscreenRegions = incomingLegacy("cameraFullscreenRegions");

	const offsetSec = Math.max(
		0,
		...destination.timeline.clips.map((clip) => clip.timelineEndSec),
		...destination.timeline.gaps.map((gap) => gap.timelineEndSec),
	);
	const offsetMs = offsetSec * 1000;
	const used = new Set<string>([destination.project.id]);
	for (const entry of [
		...destination.assets,
		...destination.timeline.clips,
		...destination.timeline.gaps,
		...destination.timeline.trimRanges,
		...destination.annotations,
		...destination.zoomRanges,
		...destination.audioTracks,
		...(destination.layoutRegions ?? []),
		...(destination.shaderEffects ?? []),
		...(destination.shaderEffectRanges ?? []),
		...destination.transcripts.flatMap((transcript) => [
			...transcript.segments,
			...transcript.words,
		]),
	]) {
		used.add(entry.id);
	}
	for (const track of destination.audioTracks) if (track.trackId) used.add(track.trackId);
	for (const key of ["speedRegions", "cameraFullscreenRegions"] as const) {
		const regions = destinationLegacy[key];
		if (Array.isArray(regions)) {
			for (const item of regions) if (item && typeof item.id === "string") used.add(item.id);
		}
	}
	const sourceIds = [
		...source.assets,
		...source.timeline.clips,
		...source.timeline.gaps,
		...source.timeline.trimRanges,
		...source.annotations,
		...source.zoomRanges,
		...source.audioTracks,
		...(source.layoutRegions ?? []),
		...(source.shaderEffects ?? []),
		...(source.shaderEffectRanges ?? []),
		...transcripts.flatMap((transcript) => [...transcript.segments, ...transcript.words]),
		...speedRegions,
		...cameraFullscreenRegions,
	].map((entry) => entry.id);
	if (new Set(sourceIds).size !== sourceIds.length) {
		throw new Error("The selected project contains duplicate IDs");
	}
	const ids = new Map<string, string>();
	const remap = (id: string, prefix = "import") => {
		let mapped = ids.get(id);
		if (mapped) return mapped;
		do mapped = newId(prefix);
		while (used.has(mapped));
		used.add(mapped);
		ids.set(id, mapped);
		return mapped;
	};
	const asset = (id: string) => remap(id, "asset");
	const clip = (id: string) => remap(id, "clip");
	const region = <T extends { id: string; startMs: number; endMs: number; clipId?: string }>(
		item: T,
		prefix: string,
	): T => ({
		...item,
		id: remap(item.id, prefix),
		startMs: item.startMs + offsetMs,
		endMs: item.endMs + offsetMs,
		...(item.clipId ? { clipId: clip(item.clipId) } : {}),
	});
	const secRange = <T extends { startSec: number; endSec: number }>(item: T): T => ({
		...item,
		startSec: item.startSec + offsetSec,
		endSec: item.endSec + offsetSec,
	});
	const legacyRegions = (key: "speedRegions" | "cameraFullscreenRegions") => {
		const incoming = key === "speedRegions" ? speedRegions : cameraFullscreenRegions;
		const existing = destinationLegacy[key];
		return [
			...(Array.isArray(existing) ? existing : []),
			...incoming.map((item) => region(item, key === "speedRegions" ? "speed" : "camera")),
		];
	};
	const next = {
		...destination,
		project: {
			...destination.project,
			primaryAssetId:
				destination.project.primaryAssetId ??
				destination.assets[0]?.id ??
				(source.assets[0] ? asset(source.assets[0].id) : undefined),
		},
		assets: [
			...destination.assets,
			...source.assets.map((item) => ({ ...item, id: asset(item.id) })),
		],
		transcripts: [
			...destination.transcripts,
			...transcripts.map((item) => ({
				...item,
				assetId: asset(item.assetId),
				segments: item.segments.map((segment) => ({
					...segment,
					id: remap(segment.id, "segment"),
					wordIds: segment.wordIds.map((id) => remap(id, "word")),
				})),
				words: item.words.map((word) => ({
					...word,
					id: remap(word.id, "word"),
					segmentId: remap(word.segmentId, "segment"),
				})),
			})),
		],
		timeline: {
			clips: [
				...destination.timeline.clips,
				...source.timeline.clips.map((item) => ({
					...item,
					id: clip(item.id),
					assetId: asset(item.assetId),
					timelineStartSec: item.timelineStartSec + offsetSec,
					timelineEndSec: item.timelineEndSec + offsetSec,
					wordRefs: item.wordRefs.map((id) => remap(id, "word")),
				})),
			],
			gaps: [
				...destination.timeline.gaps,
				...source.timeline.gaps.map((item) => ({
					...item,
					id: remap(item.id, "gap"),
					timelineStartSec: item.timelineStartSec + offsetSec,
					timelineEndSec: item.timelineEndSec + offsetSec,
				})),
			],
			trimRanges: [
				...destination.timeline.trimRanges,
				...source.timeline.trimRanges.map((item) => ({
					...item,
					id: remap(item.id, "trim"),
					assetId: asset(item.assetId),
					...(item.clipId ? { clipId: clip(item.clipId) } : {}),
				})),
			],
			muteRanges: [...destination.timeline.muteRanges, ...source.timeline.muteRanges.map(secRange)],
			speedRanges: [
				...destination.timeline.speedRanges,
				...source.timeline.speedRanges.map(secRange),
			],
			captionRanges: [
				...destination.timeline.captionRanges,
				...source.timeline.captionRanges.map(secRange),
			],
		},
		annotations: [
			...destination.annotations,
			...source.annotations.map((item) => region(item, "annotation")),
		],
		zoomRanges: [
			...destination.zoomRanges,
			...source.zoomRanges.map((item) => region(item, "zoom")),
		],
		audioTracks: [
			...destination.audioTracks,
			...source.audioTracks.map((item) => ({
				...region(item, "audio"),
				assetId: asset(item.assetId),
				...(item.trackId ? { trackId: remap(item.trackId, "track") } : {}),
			})),
		],
		layoutRegions: [
			...(destination.layoutRegions ?? []),
			...(source.layoutRegions ?? []).map((item) => region(item, "layout")),
		],
		shaderEffects: [
			...(destination.shaderEffects ?? []),
			...(source.shaderEffects ?? []).map((item) => ({
				...item,
				id: remap(item.id, "effect"),
			})),
		],
		shaderEffectRanges: [
			...(destination.shaderEffectRanges ?? []),
			...(source.shaderEffectRanges ?? []).map((item) => ({
				...region(item, "effectRange"),
				effectId: remap(item.effectId, "effect"),
			})),
		],
		legacyEditor: {
			...destinationLegacy,
			speedRegions: legacyRegions("speedRegions"),
			cameraFullscreenRegions: legacyRegions("cameraFullscreenRegions"),
		},
	};
	return documentSchema.parse(next);
}
