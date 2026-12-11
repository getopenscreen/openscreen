// An insertion is a clip. These pin what that buys and what it costs.
//
// The one genuinely delicate part is the inverse: taking the generated clip away has to put
// the halves back together, and must NOT do it when the user has since made them two clips
// he means to keep.

import { describe, expect, it } from "vitest";
import type { AxcutDocument } from "../schema";
import { insertGeneratedClip, removeGeneratedClips, retextGeneratedClip } from "./insertion";
import { moveClip, removeClip, resolvePlaybackSegments } from "./timeline";
import { setDocumentWordText } from "./transcript";

const doc = (over: Partial<AxcutDocument> = {}): AxcutDocument =>
	({
		schemaVersion: 5,
		project: { id: "p1", title: "t", createdAt: "", updatedAt: "", primaryAssetId: "a1" },
		assets: [
			{
				id: "a1",
				kind: "video",
				label: "take",
				originalPath: "C:/rec/take.mp4",
				video: { width: 1920, height: 1080, fps: 30 },
				cameraTrack: null,
			},
		],
		transcript: null,
		transcripts: [
			{
				assetId: "a1",
				language: "en",
				segments: [
					{ id: "s1", kind: "speech", startSec: 0, endSec: 6, text: "a b", wordIds: ["w1", "w2"] },
				],
				words: [
					{ id: "w1", segmentId: "s1", startSec: 1, endSec: 4, text: "hello" },
					{ id: "w2", segmentId: "s1", startSec: 5, endSec: 6, text: "world" },
				],
			},
		],
		timeline: {
			clips: [
				{
					id: "c1",
					assetId: "a1",
					sourceStartSec: 0,
					sourceEndSec: 10,
					timelineStartSec: 0,
					timelineEndSec: 10,
					wordRefs: [],
					origin: "user",
					reason: "",
				},
			],
			gaps: [],
			trimRanges: [],
			muteRanges: [],
			speedRanges: [],
			captionRanges: [],
		},
		annotations: [],
		zoomRanges: [],
		audioTracks: [],
		legacyEditor: null,
		...over,
	}) as unknown as AxcutDocument;

/** Insert "hi" after `w1`, which ends at source second 4. */
const withInsertion = (base = doc()) => insertGeneratedClip(base, "a1", "w1", "after", "hi");
// "hi" is 2 chars at 15/s, under the floor.
const GEN_SEC = 0.15;

describe("insertGeneratedClip", () => {
	it("cuts the clip in two and puts the generated clip between the halves", () => {
		const clips = withInsertion().timeline.clips;
		expect(clips.map((c) => c.assetId)).toEqual(["a1", "ext:synth_1", "a1"]);
		expect(clips[1].timelineEndSec - clips[1].timelineStartSec).toBeCloseTo(GEN_SEC, 6);
	});

	it("leaves both halves on the source seconds they always had", () => {
		const clips = withInsertion().timeline.clips;
		expect([clips[0].sourceStartSec, clips[0].sourceEndSec]).toEqual([0, 4]);
		expect([clips[2].sourceStartSec, clips[2].sourceEndSec]).toEqual([4, 10]);
	});

	it("lays them end to end, so the film grew by exactly the insertion", () => {
		const clips = withInsertion().timeline.clips;
		expect(clips[0].timelineStartSec).toBe(0);
		for (const [i, clip] of clips.slice(0, -1).entries()) {
			expect(clip.timelineEndSec).toBeCloseTo(clips[i + 1].timelineStartSec, 9);
		}
		expect(clips[2].timelineEndSec).toBeCloseTo(10 + GEN_SEC, 6);
	});

	it("gives the generated clip its own media, and its own transcript to be read from", () => {
		const next = withInsertion();
		const asset = next.assets.find((a) => a.id === "ext:synth_1");
		expect(asset?.originalPath).toBe("C:/rec/.openscreen-extensions/synth_1_150.mp4");
		const transcript = next.transcripts.find((t) => t.assetId === "ext:synth_1");
		expect(transcript?.words).toEqual([
			{
				id: "synth_1",
				segmentId: "seg_1",
				startSec: 0,
				endSec: GEN_SEC,
				text: "hi",
				source: "synth",
			},
		]);
	});

	it("keeps a trim authored across the cut cutting on both sides of it", () => {
		// Anchored to the clip that no longer exists as one. Copied onto both halves, each
		// subtracting its own overlap — so the film loses the same 3..5 it did before.
		const base = doc();
		base.timeline.trimRanges = [
			{ id: "t1", clipId: "c1", assetId: "a1", startSec: 3, endSec: 5 },
		] as unknown as AxcutDocument["timeline"]["trimRanges"];
		const next = withInsertion(base);
		const kept = resolvePlaybackSegments(next.timeline.clips, next.timeline.trimRanges)
			.filter((s) => s.assetId === "a1")
			.map((s) => [s.sourceStartSec, s.sourceEndSec]);
		expect(kept).toEqual([
			[0, 3],
			[5, 10],
		]);
	});

	it("keeps the speed and Full Camera regions of the right half, and both sides of one across the cut (#1037)", () => {
		const region = (id: string, startSec: number, endSec: number) => ({
			id,
			clipId: "c1",
			sourceStartSec: startSec,
			sourceEndSec: endSec,
			startMs: startSec * 1000,
			endMs: endSec * 1000,
		});
		const next = withInsertion(
			doc({
				legacyEditor: {
					speedRegions: [
						{ ...region("right", 6, 8), speed: 2 },
						{ ...region("across", 3, 5), speed: 2 },
					],
					cameraFullscreenRegions: [region("right", 7, 9), region("across", 3, 5)],
				},
			} as Partial<AxcutDocument>),
		);
		const rightId = next.timeline.clips[2].id;
		const spans = (rows: unknown) =>
			(rows as { clipId: string; sourceStartSec: number; sourceEndSec: number }[])
				.map((r) => [r.clipId === rightId ? "right" : r.clipId, r.sourceStartSec, r.sourceEndSec])
				.sort((a, b) => Number(a[1]) - Number(b[1]));
		const legacy = next.legacyEditor as Record<string, unknown>;
		expect(spans(legacy.speedRegions)).toEqual([
			["c1", 3, 4],
			["right", 4, 5],
			["right", 6, 8],
		]);
		expect(spans(legacy.cameraFullscreenRegions)).toEqual([
			["c1", 3, 4],
			["right", 4, 5],
			["right", 7, 9],
		]);
	});
});

describe("removeGeneratedClips", () => {
	it("puts the clip back exactly as it was", () => {
		const back = removeGeneratedClips(withInsertion(), ["synth_1"]);
		expect(back.timeline.clips).toHaveLength(1);
		expect(back.timeline.clips[0]).toMatchObject({
			assetId: "a1",
			sourceStartSec: 0,
			sourceEndSec: 10,
			timelineStartSec: 0,
			timelineEndSec: 10,
		});
	});

	it("takes the media it was the only user of with it", () => {
		const back = removeGeneratedClips(withInsertion(), ["synth_1"]);
		expect(back.assets.map((a) => a.id)).toEqual(["a1"]);
		expect(back.transcripts.map((t) => t.assetId)).toEqual(["a1"]);
	});

	it("does NOT rejoin halves the user has since made different clips", () => {
		// A crop on one half is an edit the user made deliberately. Rejoining would throw it
		// away to make the inverse look tidy, which is the one thing this must never do.
		const next = withInsertion();
		const cropped = {
			...next,
			timeline: {
				...next.timeline,
				clips: next.timeline.clips.map((c, i) =>
					i === 2 ? { ...c, cropRegion: { x: 0.1, y: 0.1, width: 0.5, height: 0.5 } } : c,
				),
			},
		};
		const back = removeGeneratedClips(cropped, ["synth_1"]);
		expect(back.timeline.clips).toHaveLength(2);
		expect(back.timeline.clips[1].timelineStartSec).toBeCloseTo(4, 6);
	});

	it("rejoins the recording when the generated clip is dragged away instead", () => {
		// Nothing in `insertion.ts` knows this happens. The clip list holds the invariant, so
		// moving the insertion out of the middle heals the cut exactly as deleting it does.
		const next = withInsertion();
		const moved = moveClip(next, "ext:synth_1", 2, "user", "");
		expect(moved.timeline.clips.map((c) => c.assetId)).toEqual(["a1", "ext:synth_1"]);
		expect(moved.timeline.clips[0]).toMatchObject({ sourceStartSec: 0, sourceEndSec: 10 });
	});

	it("is a no-op for a word that has no clip", () => {
		const base = doc();
		expect(removeGeneratedClips(base, ["synth_9"])).toBe(base);
	});
});

describe("a music bed over the cut (#1011)", () => {
	// 2–8 s of c1, so the word typed at 4 s cuts it in two.
	const withBed = () =>
		doc({
			audioTracks: [
				{
					id: "bed",
					trackId: "bed",
					assetId: "music",
					kind: "music",
					clipId: "c1",
					sourceStartSec: 2,
					sourceEndSec: 8,
					startMs: 2000,
					endMs: 8000,
					durationSec: 30,
					offsetMs: 0,
					gainDb: -18,
					loop: false,
					fadeInMs: 1000,
					fadeOutMs: 1000,
					muted: false,
					label: "bed",
					origin: "user",
				},
			],
		} as Partial<AxcutDocument>);
	/** Each piece of the bed in ruler order: c1, the word, or the right half (a minted id). */
	const spans = (d: AxcutDocument) =>
		[...d.audioTracks]
			.sort((a, b) => a.startMs - b.startMs)
			.map((t) => [
				t.clipId?.startsWith("clip_") ? "right" : t.clipId,
				t.startMs,
				t.endMs,
				t.offsetMs,
			]);

	it("plays on through the word, as one take", () => {
		const next = withInsertion(withBed());
		expect(spans(next)).toEqual([
			["c1", 2000, 4000, 0],
			["ext:synth_1", 4000, 4150, 2000],
			["right", 4150, 8150, 2150],
		]);
		expect(new Set(next.audioTracks.map((t) => t.trackId)).size).toBe(1);
	});

	it("stays on the recording when the word is deleted", () => {
		// The rejoined clip used to be re-cut against the clips as they were before the join,
		// which put the right half's id back, and the bed lost everything after the word. Each
		// piece keeps its place in the file: what played under the word stays played.
		const back = removeGeneratedClips(withInsertion(withBed()), ["synth_1"]);
		expect(spans(back)).toEqual([
			["c1", 2000, 4000, 0],
			["c1", 4000, 8000, 2150],
		]);
	});

	it("stays on the recording when the word is dragged away", () => {
		// The same join, reached by a reorder. The word takes the bed it carried with it.
		const moved = moveClip(withInsertion(withBed()), "ext:synth_1", 2, "user", "");
		expect(spans(moved)).toEqual([
			["c1", 2000, 4000, 0],
			["c1", 4000, 8000, 2150],
			["ext:synth_1", 10_000, 10_150, 2000],
		]);
	});
});

describe("deleting the amber clip from the TIMELINE, not from the transcript", () => {
	// The trash icon on the clip calls `removeClip`, and so does the agent's tool. Neither
	// goes through `removeGeneratedClips`, so if the media were only dropped there, the
	// deleted word would still be in the transcript pane and its file still on disk.
	it("takes the generated media with it, like the transcript path does", () => {
		const back = removeClip(withInsertion(), "ext:synth_1");
		expect(back.assets.map((a) => a.id)).toEqual(["a1"]);
		expect(back.transcripts.map((t) => t.assetId)).toEqual(["a1"]);
	});

	it("leaves the recording in the document when its LAST clip goes", () => {
		// Why the sweep is scoped to generated ids rather than "anything nothing plays":
		// `restoreFullTimeline` reads the primary asset's duration, so emptying the
		// timeline must not take the recording with it or the button has nothing to
		// restore. This is the branch that empties it.
		const back = removeClip(doc(), "c1");
		expect(back.timeline.clips).toEqual([]);
		expect(back.assets.map((a) => a.id)).toEqual(["a1"]);
	});

	it("leaves generated media alone when an ORDINARY clip goes and the insertion stays", () => {
		// The other way an over-eager sweep goes wrong: a delete somewhere else must not
		// collect media that is still on the timeline.
		const back = removeClip(withInsertion(), "c1");
		expect(back.timeline.clips.some((c) => c.assetId === "ext:synth_1")).toBe(true);
		expect(back.assets.map((a) => a.id)).toEqual(["a1", "ext:synth_1"]);
	});
});

describe("the join is blind to what made the clips contiguous", () => {
	it("also heals two halves when an ORDINARY clip between them goes", () => {
		// The accepted cost of the rule, on the record. Two clips of one recording whose media
		// timecodes meet are one clip whatever put a third between them, so deleting that third
		// joins them. Nothing is lost: they were indistinguishable — same media, same framing,
		// one continuing where the other stops — and the film plays identically either way.
		const base = doc({
			assets: [
				...doc().assets,
				{
					id: "a2",
					kind: "video",
					label: "broll",
					originalPath: "C:/rec/broll.mp4",
					cameraTrack: null,
				},
			],
		} as never);
		base.timeline.clips = [
			{ ...base.timeline.clips[0], id: "left", sourceEndSec: 4, timelineEndSec: 4 },
			{
				...base.timeline.clips[0],
				id: "broll",
				assetId: "a2",
				sourceStartSec: 0,
				sourceEndSec: 2,
				timelineStartSec: 4,
				timelineEndSec: 6,
			},
			{
				...base.timeline.clips[0],
				id: "right",
				sourceStartSec: 4,
				sourceEndSec: 10,
				timelineStartSec: 6,
				timelineEndSec: 12,
			},
		];
		const after = removeClip(base, "broll");
		expect(after.timeline.clips.map((c) => c.id)).toEqual(["left"]);
		expect(after.timeline.clips[0]).toMatchObject({ sourceStartSec: 0, sourceEndSec: 10 });
	});

	it("leaves them alone when the media does not continue across the join", () => {
		const base = doc();
		base.timeline.clips = [
			{ ...base.timeline.clips[0], id: "left", sourceEndSec: 4, timelineEndSec: 4 },
			{
				...base.timeline.clips[0],
				id: "broll",
				assetId: "a1",
				sourceStartSec: 20,
				sourceEndSec: 22,
				timelineStartSec: 4,
				timelineEndSec: 6,
			},
			{
				...base.timeline.clips[0],
				id: "right",
				sourceStartSec: 6,
				sourceEndSec: 10,
				timelineStartSec: 6,
				timelineEndSec: 10,
			},
		];
		const after = removeClip(base, "broll");
		expect(after.timeline.clips.map((c) => c.id)).toEqual(["left", "right"]);
	});
});

describe("editing an insertion's text, through the path the pane actually calls", () => {
	it("regrows the clip and the film with it", () => {
		// The pane hands `setDocumentWordText` the SECTION's asset, which for an insertion is
		// its own `ext:` one. Its length is its text, so the edit has to reach the clip and the
		// file — a correction that left the duration alone would play the old media.
		const before = withInsertion();
		const after = setDocumentWordText(before, "ext:synth_1", "synth_1", "a much longer line");
		const seconds = "a much longer line".length / 15;
		const clip = after.timeline.clips.find((c) => c.id === "ext:synth_1");
		expect(clip?.sourceEndSec).toBeCloseTo(seconds, 6);
		expect(clip?.timelineEndSec ?? 0).toBeCloseTo((clip?.timelineStartSec ?? 0) + seconds, 6);
		// The whole film is longer by the difference, so the ruler agrees with the media.
		const end = (cs: typeof after.timeline.clips) => cs[cs.length - 1].timelineEndSec;
		expect(end(after.timeline.clips) - end(before.timeline.clips)).toBeCloseTo(
			seconds - GEN_SEC,
			6,
		);
	});

	it("shrinks it back when the text gets shorter", () => {
		// The same path, and nothing in it is directional — but "grew" and "shrank" are two
		// claims and only one of them was pinned.
		const long = insertGeneratedClip(doc(), "a1", "w1", "after", "a much longer line");
		const short = setDocumentWordText(long, "ext:synth_1", "synth_1", "hi");
		const clip = short.timeline.clips.find((c) => c.id === "ext:synth_1");
		expect(clip?.sourceEndSec).toBeCloseTo(GEN_SEC, 6);
		expect((clip?.timelineEndSec ?? 0) - (clip?.timelineStartSec ?? 0)).toBeCloseTo(GEN_SEC, 6);
		const clips = short.timeline.clips;
		expect(clips[clips.length - 1].timelineEndSec).toBeCloseTo(10 + GEN_SEC, 6);
	});

	it("renames the file, so the save generates the media the new text needs", () => {
		const after = setDocumentWordText(withInsertion(), "ext:synth_1", "synth_1", "longer");
		expect(after.assets.find((a) => a.id === "ext:synth_1")?.originalPath).toBe(
			`C:/rec/.openscreen-extensions/synth_1_${Math.round((6 / 15) * 1000)}.mp4`,
		);
	});

	it("leaves a recorded word's correction alone — it changes no media", () => {
		const before = doc();
		const after = setDocumentWordText(before, "a1", "w1", "HELLO");
		expect(after.timeline.clips).toEqual(before.timeline.clips);
	});
});

describe("retextGeneratedClip", () => {
	it("resizes the clip to the new text and renames the file it plays", () => {
		const next = retextGeneratedClip(withInsertion(), "synth_1", "a much longer sentence");
		const seconds = "a much longer sentence".length / 15;
		const clip = next.timeline.clips.find((c) => c.id === "ext:synth_1");
		expect(clip?.sourceEndSec).toBeCloseTo(seconds, 6);
		expect(clip?.timelineEndSec ?? 0 - (clip?.timelineStartSec ?? 0)).toBeGreaterThan(0);
		expect(next.assets.find((a) => a.id === "ext:synth_1")?.originalPath).toBe(
			`C:/rec/.openscreen-extensions/synth_1_${Math.round(seconds * 1000)}.mp4`,
		);
	});

	it("honors measured TTS duration, freeze-frame metadata, and immutable variant tags", () => {
		const inserted = insertGeneratedClip(doc(), "a1", "w1", "after", "Bonjour", {
			durationSec: 1.82,
			tts: {
				text: "Bonjour",
				provider: "kokoro",
				model: "kokoro-multi-lang-v1_0",
				voiceId: "ff_siwis",
				visualMode: "freeze-frame",
				audioPath: "C:/rec/.openscreen-extensions/voice-tts/kokoro_1.wav",
			},
		});
		const asset1 = inserted.assets.find((a) => a.id === "ext:synth_1");
		expect(asset1?.durationSec).toBeCloseTo(1.82, 3);
		expect(asset1?.tts?.frameAtSec).toBeCloseTo(4, 3);
		expect(asset1?.tts?.sourceRecordingPath).toBe("C:/rec/take.mp4");
		expect(asset1?.originalPath).toMatch(/synth_1_1820_[0-9a-f]{8}\.mp4$/);

		const regenerated = retextGeneratedClip(inserted, "synth_1", "Bonjour", {
			durationSec: 1.82,
			tts: {
				text: "Bonjour",
				provider: "heygen",
				visualMode: "heygen-avatar",
				avatarId: "av_1",
				avatarVideoPath: "C:/rec/.openscreen-extensions/heygen/avatar_1.mp4",
			},
		});
		const asset2 = regenerated.assets.find((a) => a.id === "ext:synth_1");
		expect(asset2?.tts?.visualMode).toBe("heygen-avatar");
		expect(asset2?.originalPath).not.toBe(asset1?.originalPath);
	});
});
