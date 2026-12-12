import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readEditableProjectForImport } from "../../../../electron/ai-edition/project-import";
import {
	type AxcutDocument,
	createEmptyDocument,
	documentSchema,
	parseDocumentFile,
} from "../schema";
import { mergeProject } from "./mergeProject";

const tempDirs: string[] = [];
afterEach(async () => {
	await Promise.all(tempDirs.splice(0).map((dir) => fs.rm(dir, { recursive: true, force: true })));
});

function editedProject(id: string, mediaPath: string): AxcutDocument {
	const base = createEmptyDocument({ projectId: id, title: id });
	return documentSchema.parse({
		...base,
		project: { ...base.project, primaryAssetId: "asset_shared" },
		assets: [
			{
				id: "asset_shared",
				label: "wide",
				originalPath: mediaPath,
				kind: "video",
				durationSec: 12,
				video: { codec: "h264", width: 1920, height: 1080, fps: 30 },
				cameraTrack: { sourcePath: mediaPath, startMs: 0, offsetMs: 25, visible: true },
			},
			{
				id: "asset_tall",
				label: "tall",
				originalPath: mediaPath,
				kind: "video",
				durationSec: 8,
				video: { codec: "h264", width: 1080, height: 1920, fps: 30 },
			},
			{
				id: "asset_music",
				label: "music",
				originalPath: mediaPath.replace(/\.mp4$/, ".wav"),
				kind: "audio",
			},
		],
		transcripts: [
			{
				assetId: "asset_shared",
				language: "en",
				segments: [
					{
						id: "seg_shared",
						kind: "speech",
						startSec: 1,
						endSec: 2,
						text: "corrected",
						wordIds: ["word_shared"],
					},
				],
				words: [
					{
						id: "word_shared",
						segmentId: "seg_shared",
						startSec: 1,
						endSec: 2,
						text: "corrected",
						originalText: "raw",
						source: "user",
					},
				],
			},
		],
		timeline: {
			...base.timeline,
			clips: [
				{
					id: "clip_shared",
					assetId: "asset_shared",
					sourceStartSec: 0,
					sourceEndSec: 5,
					timelineStartSec: 0,
					timelineEndSec: 5,
					origin: "user",
					wordRefs: ["word_shared"],
					cropRegion: { x: 0.1, y: 0.1, width: 0.8, height: 0.8 },
				},
				{
					id: "clip_tall",
					assetId: "asset_tall",
					sourceStartSec: 2,
					sourceEndSec: 6,
					timelineStartSec: 5,
					timelineEndSec: 9,
					origin: "user",
					rotation: 180,
				},
			],
			trimRanges: [
				{
					id: "trim_shared",
					assetId: "asset_shared",
					clipId: "clip_shared",
					startSec: 2,
					endSec: 3,
					origin: "user",
				},
			],
			muteRanges: [{ startSec: 1, endSec: 2 }],
			captionRanges: [{ startSec: 0, endSec: 4 }],
		},
		annotations: [
			{
				id: "annotation_shared",
				clipId: "clip_shared",
				startMs: 1000,
				endMs: 2000,
				type: "text",
				content: "editable",
				position: { x: 5, y: 5 },
				size: { width: 20, height: 10 },
				style: {},
				zIndex: 0,
			},
		],
		zoomRanges: [
			{
				id: "zoom_shared",
				clipId: "clip_tall",
				startMs: 6000,
				endMs: 7500,
				depth: 2,
				focus: { cx: 0.5, cy: 0.5 },
			},
		],
		audioTracks: [
			{
				id: "audio_shared",
				trackId: "track_shared",
				assetId: "asset_music",
				clipId: "clip_shared",
				startMs: 0,
				endMs: 4000,
				kind: "music",
				durationSec: 10,
			},
		],
		layoutRegions: [
			{
				id: "layout_shared",
				clipId: "clip_tall",
				startMs: 5000,
				endMs: 9000,
				preset: "camera-only",
			},
		],
		shaderEffects: [
			{
				id: "effect_shared",
				name: "Tint",
				description: "Synthetic effect",
				contract: 1,
				code: "fn main() {}",
				params: [],
				origin: "user",
			},
		],
		shaderEffectRanges: [
			{
				id: "effect_range_shared",
				effectId: "effect_shared",
				clipId: "clip_tall",
				startMs: 5500,
				endMs: 6500,
				values: {},
				target: "image",
			},
		],
		legacyEditor: {
			aspectRatio: "9:16",
			wallpaper: "#123456",
			speedRegions: [
				{ id: "speed_shared", clipId: "clip_shared", startMs: 0, endMs: 3000, speed: 2 },
			],
			cameraFullscreenRegions: [
				{ id: "cam_shared", clipId: "clip_tall", startMs: 5000, endMs: 7000 },
			],
		},
	});
}

describe("editable project import", () => {
	it("appends multiple edited clips with remapped IDs and keeps the destination look", () => {
		const destination = editedProject("destination", "/synthetic/first.mp4");
		const source = editedProject("source", "/synthetic/second.mp4");
		const destinationBefore = structuredClone(destination);
		const sourceBefore = structuredClone(source);
		const merged = mergeProject(destination, source);
		expect(merged.timeline.clips).toHaveLength(4);
		expect(
			merged.timeline.clips.slice(2).map((clip) => [clip.timelineStartSec, clip.timelineEndSec]),
		).toEqual([
			[9, 14],
			[14, 18],
		]);
		const imported = merged.timeline.clips[2];
		expect(imported.id).not.toBe("clip_shared");
		expect(imported.assetId).not.toBe("asset_shared");
		expect(imported.cropRegion).toEqual(source.timeline.clips[0].cropRegion);
		expect(
			merged.assets.find((item) => item.id === merged.timeline.clips[3].assetId)?.video,
		).toMatchObject({ width: 1080, height: 1920 });
		expect(merged.timeline.trimRanges[1]).toMatchObject({
			assetId: imported.assetId,
			clipId: imported.id,
			startSec: 2,
			endSec: 3,
		});
		expect(merged.annotations[1]).toMatchObject({
			clipId: imported.id,
			startMs: 10000,
			content: "editable",
		});
		expect(merged.zoomRanges[1].startMs).toBe(15000);
		expect(merged.layoutRegions?.[1]).toMatchObject({ startMs: 14000, endMs: 18000 });
		expect(merged.shaderEffectRanges?.[1]).toMatchObject({
			startMs: 14500,
			effectId: merged.shaderEffects?.[1].id,
		});
		expect(merged.timeline.captionRanges[1]).toMatchObject({ startSec: 9, endSec: 13 });
		expect(merged.timeline.muteRanges[1]).toMatchObject({ startSec: 10, endSec: 11 });
		expect(merged.audioTracks[1]).toMatchObject({ startMs: 9000, endMs: 13000, durationSec: 10 });
		expect(merged.transcripts[1].words[0]).toMatchObject({
			text: "corrected",
			originalText: "raw",
			source: "user",
		});
		expect(merged.transcripts[1].words[0].id).not.toBe("word_shared");
		expect(merged.timeline.clips[2].wordRefs).toEqual([merged.transcripts[1].words[0].id]);
		expect(merged.assets[3].cameraTrack?.sourcePath).toBe("/synthetic/second.mp4");
		expect((merged.legacyEditor as { aspectRatio: string }).aspectRatio).toBe("9:16");
		expect(
			(merged.legacyEditor as { speedRegions: Array<{ startMs: number }> }).speedRegions[1].startMs,
		).toBe(9000);
		expect(destination).toEqual(destinationBefore);
		expect(source).toEqual(sourceBefore);
	});

	it("rejects missing references before producing a partial merge", () => {
		const destination = editedProject("destination", "/synthetic/first.mp4");
		const source = editedProject("source", "/synthetic/second.mp4");
		source.timeline.clips[0].assetId = "missing";
		expect(() => mergeProject(destination, source)).toThrow(/no media asset/);
		expect(destination.timeline.clips).toHaveLength(2);
	});

	it("reads synthetic files, rejects missing media, and reopens the saved merge", async () => {
		const dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-import-"));
		tempDirs.push(dir);
		const first = path.join(dir, "first.mp4");
		const second = path.join(dir, "second.mp4");
		await fs.writeFile(first, "synthetic video one");
		await fs.writeFile(second, "synthetic video two");
		await fs.writeFile(path.join(dir, "first.wav"), "synthetic audio one");
		await fs.writeFile(path.join(dir, "second.wav"), "synthetic audio two");
		const source = editedProject("source", second);
		const sourceFile = path.join(dir, "source.openscreen");
		await fs.writeFile(sourceFile, JSON.stringify(source));
		const originalBytes = await fs.readFile(sourceFile, "utf8");
		const realDir = await fs.realpath(dir);
		const loaded = await readEditableProjectForImport(
			sourceFile,
			dir,
			(candidate) => candidate.startsWith(dir) || candidate.startsWith(realDir),
		);
		const destination = editedProject("destination", first);
		const destinationFile = path.join(dir, "destination.openscreen");
		await fs.writeFile(destinationFile, JSON.stringify(destination));
		const destinationBytes = await fs.readFile(destinationFile, "utf8");
		const mergedFile = path.join(dir, "merged.openscreen");
		await fs.writeFile(mergedFile, JSON.stringify(mergeProject(destination, loaded)));
		const reopened = parseDocumentFile(JSON.parse(await fs.readFile(mergedFile, "utf8")));
		expect(reopened.timeline.clips).toHaveLength(4);
		expect(reopened.transcripts[1].words[0].originalText).toBe("raw");
		expect(reopened.audioTracks[1].startMs).toBe(9000);
		expect(await fs.readFile(sourceFile, "utf8")).toBe(originalBytes);
		expect(await fs.readFile(destinationFile, "utf8")).toBe(destinationBytes);
		await fs.rm(second);
		await expect(readEditableProjectForImport(sourceFile, dir, () => true)).rejects.toThrow(
			/Missing or unapproved media/,
		);
	});

	it("does not substitute a same-named file for a forbidden declared recording", async () => {
		const dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-import-"));
		tempDirs.push(dir);
		const sibling = path.join(dir, "recording.mp4");
		await fs.writeFile(sibling, "different synthetic recording");
		const base = createEmptyDocument({ projectId: "source", title: "source" });
		const source = documentSchema.parse({
			...base,
			assets: [
				{
					id: "asset",
					kind: "video",
					label: "recording",
					originalPath: "/forbidden/recording.mp4",
				},
			],
			timeline: {
				...base.timeline,
				clips: [
					{
						id: "clip",
						assetId: "asset",
						sourceStartSec: 0,
						sourceEndSec: 2,
						timelineStartSec: 0,
						timelineEndSec: 2,
						wordRefs: [],
						origin: "user",
					},
				],
			},
		});
		const sourceFile = path.join(dir, "source.openscreen");
		await fs.writeFile(sourceFile, JSON.stringify(source));
		const realDir = await fs.realpath(dir);
		const policy = (candidate: string) =>
			candidate.startsWith(dir) || candidate.startsWith(realDir);

		await expect(readEditableProjectForImport(sourceFile, dir, policy)).rejects.toThrow(
			/Missing or unapproved media: recording.mp4/,
		);
		const located = await readEditableProjectForImport(sourceFile, dir, policy, {
			locateMedia: async () => sibling,
		});
		expect(located.assets[0].originalPath).toBe(sibling);
	});

	it("probes a legacy recording before offsetting its clip and edits", async () => {
		const dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-import-"));
		tempDirs.push(dir);
		const video = path.join(dir, "legacy.mp4");
		await fs.writeFile(video, "synthetic legacy recording");
		const legacyFile = path.join(dir, "legacy.openscreen");
		await fs.writeFile(
			legacyFile,
			JSON.stringify({
				version: 2,
				media: { screenVideoPath: video },
				editor: {
					zoomRegions: [
						{
							id: "legacy_zoom",
							startMs: 1000,
							endMs: 2000,
							depth: 2,
							focus: { cx: 0.5, cy: 0.5 },
						},
					],
				},
			}),
		);
		const source = await readEditableProjectForImport(legacyFile, dir, () => true, {
			probeVideoDuration: async () => 4,
		});
		expect(source.timeline.clips[0].timelineEndSec).toBe(4);
		expect(source.assets[0].durationSec).toBe(4);
		const merged = mergeProject(editedProject("destination", path.join(dir, "first.mp4")), source);
		expect(merged.timeline.clips.at(-1)?.timelineStartSec).toBe(9);
		expect(merged.timeline.clips.at(-1)?.timelineEndSec).toBe(13);
		expect(merged.zoomRanges.at(-1)?.startMs).toBe(10000);
	});

	it("preserves a measured clip trimmed to the placeholder length", async () => {
		const dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-import-"));
		tempDirs.push(dir);
		const video = path.join(dir, "measured.mp4");
		await fs.writeFile(video, "synthetic measured recording");
		const base = createEmptyDocument({ projectId: "measured", title: "Measured" });
		const source = documentSchema.parse({
			...base,
			assets: [
				{ id: "asset", kind: "video", label: "measured", originalPath: video, durationSec: 120 },
			],
			timeline: {
				...base.timeline,
				clips: [
					{
						id: "clip",
						assetId: "asset",
						sourceStartSec: 0,
						sourceEndSec: 60,
						timelineStartSec: 0,
						timelineEndSec: 60,
						wordRefs: [],
						origin: "user",
					},
				],
			},
		});
		const sourceFile = path.join(dir, "measured.openscreen");
		await fs.writeFile(sourceFile, JSON.stringify(source));
		const probe = vi.fn(async () => 120);
		const loaded = await readEditableProjectForImport(sourceFile, dir, () => true, {
			probeVideoDuration: probe,
		});
		expect(probe).not.toHaveBeenCalled();
		expect(loaded.timeline.clips[0].sourceEndSec).toBe(60);
		expect(loaded.timeline.clips[0].timelineEndSec).toBe(60);
	});
});
