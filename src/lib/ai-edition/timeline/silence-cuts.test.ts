import { describe, expect, it } from "vitest";
import {
	type AxcutAsset,
	type AxcutClip,
	type AxcutDocument,
	type AxcutTrimRange,
	createEmptyDocument,
} from "../schema";
import {
	collectSilences,
	type DetectedSilences,
	type DetectSilences,
	decodedNoAudio,
	MIN_SILENCE_CUT_SEC,
	offersSilenceCuts,
	SILENCE_AIR_SEC,
	SILENCE_CUT_REASON,
	silenceCutsForDocument,
	silenceDetectableAssets,
	totalCutSeconds,
} from "./silence-cuts";

const FILE_SEC = 30;

function asset(overrides: Partial<AxcutAsset> = {}): AxcutAsset {
	return {
		id: "asset_1",
		kind: "video",
		label: "rec.mp4",
		originalPath: "C:\\recordings\\rec.mp4",
		durationSec: FILE_SEC,
		video: { codec: "h264", width: 1920, height: 1080, fps: 30 },
		cameraTrack: null,
		...overrides,
	};
}

function clip(id: string, overrides: Partial<AxcutClip> = {}): AxcutClip {
	const sourceStartSec = overrides.sourceStartSec ?? 0;
	const sourceEndSec = overrides.sourceEndSec ?? 10;
	return {
		id,
		assetId: "asset_1",
		sourceStartSec,
		sourceEndSec,
		timelineStartSec: 0,
		timelineEndSec: sourceEndSec - sourceStartSec,
		wordRefs: [],
		origin: "user",
		reason: "",
		...overrides,
	};
}

function trim(
	id: string,
	startSec: number,
	endSec: number,
	overrides: Partial<AxcutTrimRange> = {},
): AxcutTrimRange {
	return {
		id,
		assetId: "asset_1",
		clipId: "clip_a",
		startSec,
		endSec,
		reason: "manual",
		origin: "user",
		...overrides,
	};
}

function documentWith(
	clips: AxcutClip[] = [clip("clip_a")],
	trimRanges: AxcutTrimRange[] = [],
	assets: AxcutAsset[] = [asset()],
): AxcutDocument {
	const doc = createEmptyDocument({ projectId: "p1", title: "Recording" });
	return {
		...doc,
		assets,
		project: { ...doc.project, primaryAssetId: assets[0]?.id },
		timeline: { ...doc.timeline, clips, trimRanges },
	};
}

function silencesOf(
	spans: Array<[number, number]>,
	durationSec = FILE_SEC,
): Map<string, DetectedSilences> {
	return new Map([
		[
			"asset_1",
			{
				silences: spans.map(([startSec, endSec]) => ({ startSec, endSec })),
				durationSec,
			},
		],
	]);
}

function expectSpans(rows: AxcutTrimRange[], expected: Array<[number, number]>) {
	expect(rows).toHaveLength(expected.length);
	rows.forEach((row, index) => {
		expect(row.startSec).toBeCloseTo(expected[index][0], 6);
		expect(row.endSec).toBeCloseTo(expected[index][1], 6);
	});
}

describe("silenceCutsForDocument padding", () => {
	it("keeps air on each side of a silence that touches sound", () => {
		const rows = silenceCutsForDocument(documentWith(), silencesOf([[3, 5]]));
		expectSpans(rows, [[3 + SILENCE_AIR_SEC, 5 - SILENCE_AIR_SEC]]);
	});

	it("does not pad an edge at the start or the end of the file", () => {
		const doc = documentWith([clip("clip_a", { sourceEndSec: FILE_SEC })]);
		const rows = silenceCutsForDocument(
			doc,
			silencesOf([
				[0, 2],
				[28.5, FILE_SEC],
			]),
		);
		expectSpans(rows, [
			[0, 2 - SILENCE_AIR_SEC],
			[28.5 + SILENCE_AIR_SEC, FILE_SEC],
		]);
	});

	it("reads an edge within a hair of the file's end as the end", () => {
		// The decoded length is not the container's to the sample. Padded, this cut would end
		// at 29.83; unpadded it ends 20 ms short of the clip and runs on to the clip's edge.
		const doc = documentWith([clip("clip_a", { sourceEndSec: FILE_SEC })]);
		const rows = silenceCutsForDocument(doc, silencesOf([[28.5, FILE_SEC - 0.02]]));
		expectSpans(rows, [[28.5 + SILENCE_AIR_SEC, FILE_SEC]]);
	});

	it("pads both edges of a silence in the middle of the file even when it is short", () => {
		// 0.5 s of silence leaves exactly the shortest cut once both edges give back their air.
		const rows = silenceCutsForDocument(documentWith(), silencesOf([[3, 3.5]]));
		expectSpans(rows, [[3.15, 3.35]]);
		expect(3.35 - 3.15).toBeGreaterThanOrEqual(MIN_SILENCE_CUT_SEC - 1e-6);
	});

	it("writes rows like the user's own cuts, marked by their reason", () => {
		const [row] = silenceCutsForDocument(documentWith(), silencesOf([[3, 5]]));
		expect(row).toEqual({
			id: expect.stringMatching(/^trim_/),
			assetId: "asset_1",
			clipId: "clip_a",
			startSec: expect.any(Number),
			endSec: expect.any(Number),
			reason: SILENCE_CUT_REASON,
			origin: "user",
		});
	});
});

describe("silenceCutsForDocument clips", () => {
	it("writes one row per clip when two clips draw on one recording", () => {
		const doc = documentWith([
			clip("clip_a"),
			clip("clip_b", { timelineStartSec: 10, timelineEndSec: 20 }),
		]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5]]));
		expect(rows.map((row) => row.clipId)).toEqual(["clip_a", "clip_b"]);
		expectSpans(rows, [
			[3.15, 4.85],
			[3.15, 4.85],
		]);
		expect(new Set(rows.map((row) => row.id)).size).toBe(2);
	});

	it("cuts each clip only where it plays the recording", () => {
		const doc = documentWith([
			clip("clip_a", { sourceStartSec: 0, sourceEndSec: 4 }),
			clip("clip_b", {
				sourceStartSec: 8,
				sourceEndSec: 20,
				timelineStartSec: 4,
				timelineEndSec: 16,
			}),
		]);
		const rows = silenceCutsForDocument(
			doc,
			silencesOf([
				[3, 5],
				[12, 14],
			]),
		);
		// clip_a stops at 4, inside the first silence; clip_b never plays it.
		expect(rows.map((row) => row.clipId)).toEqual(["clip_a", "clip_b"]);
		expectSpans(rows, [
			[3.15, 4],
			[12.15, 13.85],
		]);
	});

	it("starts at the clip's edge when the clip begins inside a silence", () => {
		const doc = documentWith([clip("clip_a", { sourceStartSec: 4, sourceEndSec: 10 })]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 6]]));
		expectSpans(rows, [[4, 6 - SILENCE_AIR_SEC]]);
	});

	it("ends a clip with no end yet at the probed length of its file", () => {
		const doc = documentWith([clip("clip_a", { sourceEndSec: undefined })]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5]], 12));
		expectSpans(rows, [[3.15, 4.85]]);
	});

	it("bounds a clip with no end by what playback plays, not by the detected file length", () => {
		// No recorded end on the clip and no probed length on the asset: playback resolves the
		// end as source start plus the clip's span on the ruler (10 + 5 = 15). Measured against
		// the detector's 30 s instead, this clip read as playing 10-30 and the silence became a
		// cut over everything it plays, which the empties-the-clip guard exists to refuse.
		const doc = documentWith(
			[
				clip("clip_a", {
					sourceStartSec: 10,
					sourceEndSec: undefined,
					timelineStartSec: 0,
					timelineEndSec: 5,
				}),
			],
			[],
			[asset({ durationSec: undefined })],
		);
		expect(silenceCutsForDocument(doc, silencesOf([[9, 16]], 30))).toEqual([]);
	});

	it("stops a cut at the end playback resolves for a clip with no end", () => {
		const doc = documentWith(
			[
				clip("clip_a", {
					sourceStartSec: 10,
					sourceEndSec: undefined,
					timelineStartSec: 0,
					timelineEndSec: 5,
				}),
			],
			[],
			[asset({ durationSec: undefined })],
		);
		// Resolved end 15; the padded silence runs to 19.85.
		expectSpans(silenceCutsForDocument(doc, silencesOf([[12, 20]], 30)), [[12.15, 15]]);
	});

	it("clamps a clip end past the probed file length, as playback does", () => {
		const doc = documentWith(
			[clip("clip_a", { sourceStartSec: 0, sourceEndSec: 20, timelineEndSec: 20 })],
			[],
			[asset({ durationSec: 12 })],
		);
		// The clip claims 20 s of a 12 s file; playback plays to 12. The padded silence runs to
		// 14.85 and is cut where the picture ends.
		expectSpans(silenceCutsForDocument(doc, silencesOf([[8, 15]], 30)), [[8.15, 12]]);
	});

	it("adds nothing to a clip the silence would empty, and still cuts the others", () => {
		const doc = documentWith([
			clip("clip_a", { sourceStartSec: 3.5, sourceEndSec: 4.5 }),
			clip("clip_b", {
				sourceStartSec: 10,
				sourceEndSec: 20,
				timelineStartSec: 1,
				timelineEndSec: 11,
			}),
		]);
		const rows = silenceCutsForDocument(
			doc,
			silencesOf([
				[3, 5],
				[12, 14],
			]),
		);
		expect(rows.map((row) => row.clipId)).toEqual(["clip_b"]);
	});

	it("counts a cut that runs to the clip's edge as emptying it", () => {
		// 50 ms short of each edge is under two frames at 30 fps: the cuts snap onto the edges,
		// and the clip would be nothing but cuts.
		const doc = documentWith([clip("clip_a", { sourceStartSec: 3.1, sourceEndSec: 5.9 })]);
		expect(silenceCutsForDocument(doc, silencesOf([[3, 6]]))).toEqual([]);
	});

	it("adds nothing when the new cuts and the trims already there would empty the clip", () => {
		// The cut starts 50 ms after the trim ends, snaps onto it, and the trim plus the cut
		// are the whole clip.
		const doc = documentWith([clip("clip_a", { sourceEndSec: 4 })], [trim("t1", 0, 3)]);
		expect(silenceCutsForDocument(doc, silencesOf([[2.9, 4.2]]))).toEqual([]);
	});

	it("ignores a recording nothing detected", () => {
		expect(silenceCutsForDocument(documentWith(), new Map())).toEqual([]);
	});
});

describe("silenceCutsForDocument existing trims", () => {
	it("subtracts what the clip already cuts", () => {
		const doc = documentWith([clip("clip_a")], [trim("t1", 3, 4)]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5]]));
		expectSpans(rows, [[4, 4.85]]);
	});

	it("splits one silence into a row per piece the clip's trims leave", () => {
		// A trim in the middle of a silence cuts it in two; each piece long enough is its own
		// row, so a silence is not always one row.
		const doc = documentWith([clip("clip_a")], [trim("t1", 2, 3)]);
		const rows = silenceCutsForDocument(doc, silencesOf([[0, 5]]));
		expectSpans(rows, [
			[0, 2],
			[3, 5 - SILENCE_AIR_SEC],
		]);
		expect(rows.map((row) => row.clipId)).toEqual(["clip_a", "clip_a"]);
	});

	it("is applied to the clip it is anchored to, not to a twin over the same recording", () => {
		const doc = documentWith(
			[clip("clip_a"), clip("clip_b", { timelineStartSec: 10, timelineEndSec: 20 })],
			[trim("t1", 3, 4, { clipId: "clip_a" })],
		);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5]]));
		expect(rows.map((row) => row.clipId)).toEqual(["clip_a", "clip_b"]);
		expectSpans(rows, [
			[4, 4.85],
			[3.15, 4.85],
		]);
	});

	it("treats a trim with no clip as covering every clip of its recording", () => {
		const unanchored: AxcutTrimRange = {
			id: "t1",
			assetId: "asset_1",
			startSec: 3,
			endSec: 5,
			reason: "",
			origin: "user",
		};
		const doc = documentWith(
			[clip("clip_a"), clip("clip_b", { timelineStartSec: 10, timelineEndSec: 20 })],
			[unanchored],
		);
		expect(silenceCutsForDocument(doc, silencesOf([[3, 5]]))).toEqual([]);
	});

	it("adds nothing the second time", () => {
		const doc = documentWith();
		const silences = silencesOf([
			[3, 5],
			[7, 9],
		]);
		const first = silenceCutsForDocument(doc, silences);
		expect(first).toHaveLength(2);
		const again = documentWith([clip("clip_a")], first);
		expect(silenceCutsForDocument(again, silences)).toEqual([]);
	});

	it("adds nothing the second time when snapping widened the first cuts", () => {
		const doc = documentWith([clip("clip_a")], [trim("t1", 5, 6)]);
		const silences = silencesOf([[3, 5.13]]);
		const first = silenceCutsForDocument(doc, silences);
		expect(first).toHaveLength(1);
		const again = documentWith([clip("clip_a")], [trim("t1", 5, 6), ...first]);
		expect(silenceCutsForDocument(again, silences)).toEqual([]);
	});

	it("drops what is left of a silence once the trims have taken their share", () => {
		// A 0.15 s remainder is a jump for nothing.
		const doc = documentWith([clip("clip_a")], [trim("t1", 3.1, 4.7)]);
		expect(silenceCutsForDocument(doc, silencesOf([[3, 5]]))).toEqual([]);
	});
});

describe("silenceCutsForDocument slivers and snapping", () => {
	it("drops a silence that is too short once padded", () => {
		// 0.45 s of silence is 0.15 s of cut.
		expect(silenceCutsForDocument(documentWith(), silencesOf([[3, 3.45]]))).toEqual([]);
	});

	it("drops a silence the padding eats entirely", () => {
		expect(silenceCutsForDocument(documentWith(), silencesOf([[3, 3.3]]))).toEqual([]);
	});

	it("snaps a cut onto a neighbouring trim when under two frames of picture would be left", () => {
		// The padded end is 4.98: 20 ms before the trim at 5.
		const doc = documentWith([clip("clip_a")], [trim("t1", 5, 6)]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5.13]]));
		expectSpans(rows, [[3.15, 5]]);
	});

	it("leaves a gap of two frames or more alone", () => {
		// The padded end is 4.9: 100 ms before the trim, three frames of picture.
		const doc = documentWith([clip("clip_a")], [trim("t1", 5, 6)]);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 5.05]]));
		expectSpans(rows, [[3.15, 4.9]]);
	});

	it("reads the gap in the asset's frames, not in thirtieths", () => {
		// 50 ms is under two frames at 30 fps and over two frames at 120 fps.
		const slow = documentWith([clip("clip_a")], [trim("t1", 5, 6)]);
		const fast = documentWith(
			[clip("clip_a")],
			[trim("t1", 5, 6)],
			[asset({ video: { codec: "h264", width: 1920, height: 1080, fps: 120 } })],
		);
		const silences = silencesOf([[3, 5.1]]);
		expectSpans(silenceCutsForDocument(slow, silences), [[3.15, 5]]);
		expectSpans(silenceCutsForDocument(fast, silences), [[3.15, 4.95]]);
	});

	it("runs a cut to the clip's edge when it stops under two frames short", () => {
		const doc = documentWith([clip("clip_a", { sourceEndSec: 10 })]);
		// The padded end is 9.95: 50 ms before the clip ends.
		const rows = silenceCutsForDocument(doc, silencesOf([[9, 10.1]]));
		expectSpans(rows, [[9.15, 10]]);
	});

	it("never reaches outside the clip when it snaps", () => {
		// A trim that ends 20 ms before the clip begins would pull the cut's start out of the
		// clip if the snap were not clamped to it.
		const doc = documentWith(
			[clip("clip_a", { sourceStartSec: 4, sourceEndSec: 10 })],
			[trim("t1", 3, 3.98)],
		);
		const rows = silenceCutsForDocument(doc, silencesOf([[3, 6]]));
		expectSpans(rows, [[4, 5.85]]);
	});
});

describe("collectSilences", () => {
	function detecting(
		byPath: Record<string, { silences: Array<[number, number]>; durationSec?: number }>,
		calls: string[] = [],
	): DetectSilences {
		return async (filePath) => {
			calls.push(filePath);
			const found = byPath[filePath];
			if (!found) return { success: false, message: `no such file: ${filePath}` };
			return {
				success: true,
				silences: found.silences.map(([startSec, endSec]) => ({ startSec, endSec })),
				durationSec: found.durationSec,
			};
		};
	}

	it("asks once per recording, even when two clips draw on it", async () => {
		const doc = documentWith([
			clip("clip_a"),
			clip("clip_b", { timelineStartSec: 10, timelineEndSec: 20 }),
		]);
		const calls: string[] = [];
		const found = await collectSilences(
			doc,
			detecting({ "C:\\recordings\\rec.mp4": { silences: [[3, 5]], durationSec: 29.9 } }, calls),
		);
		expect(calls).toEqual(["C:\\recordings\\rec.mp4"]);
		expect(found.get("asset_1")).toEqual({
			silences: [{ startSec: 3, endSec: 5 }],
			durationSec: 29.9,
		});
	});

	it("falls back to the asset's length when the detector reports none", async () => {
		const found = await collectSilences(
			documentWith(),
			detecting({ "C:\\recordings\\rec.mp4": { silences: [] } }),
		);
		expect(found.get("asset_1")?.durationSec).toBe(FILE_SEC);
	});

	it("asks one recording at a time", async () => {
		const second = asset({ id: "asset_2", label: "b.mp4", originalPath: "C:\\recordings\\b.mp4" });
		const doc = documentWith(
			[
				clip("clip_a"),
				clip("clip_b", { assetId: "asset_2", timelineStartSec: 10, timelineEndSec: 20 }),
			],
			[],
			[asset(), second],
		);
		let running = 0;
		let overlapped = false;
		const order: string[] = [];
		await collectSilences(doc, async (filePath) => {
			running += 1;
			overlapped ||= running > 1;
			order.push(filePath);
			await new Promise((resolve) => setTimeout(resolve, 5));
			running -= 1;
			return { success: true, silences: [], durationSec: 30 };
		});
		expect(overlapped).toBe(false);
		expect(order).toEqual(["C:\\recordings\\rec.mp4", "C:\\recordings\\b.mp4"]);
	});

	it("skips inserted words, still images and recordings known to have no sound", async () => {
		const assets = [
			asset(),
			asset({ id: "ext:synth_1", label: "word", originalPath: "C:\\recordings\\.ext\\w.mp4" }),
			asset({ id: "asset_still", label: "logo", originalPath: "C:\\recordings\\logo.still.mp4" }),
			asset({
				id: "asset_mute",
				label: "mute.mp4",
				originalPath: "C:\\recordings\\mute.mp4",
				transcriptionFailure: { kind: "no-audio", message: "" },
			}),
			asset({ id: "asset_unused", label: "unused", originalPath: "C:\\recordings\\unused.mp4" }),
		];
		const doc = documentWith(
			[
				clip("clip_a"),
				clip("clip_w", { assetId: "ext:synth_1" }),
				clip("clip_s", { assetId: "asset_still" }),
				clip("clip_m", { assetId: "asset_mute" }),
			],
			[],
			assets,
		);
		const calls: string[] = [];
		const found = await collectSilences(
			doc,
			detecting({ "C:\\recordings\\rec.mp4": { silences: [], durationSec: 30 } }, calls),
		);
		expect(calls).toEqual(["C:\\recordings\\rec.mp4"]);
		expect([...found.keys()]).toEqual(["asset_1"]);
	});

	it("throws the detector's message when it fails", async () => {
		await expect(collectSilences(documentWith(), detecting({}))).rejects.toThrow(
			"no such file: C:\\recordings\\rec.mp4",
		);
	});

	it("still throws, with a message of its own, when the detector gives none", async () => {
		await expect(collectSilences(documentWith(), async () => ({ success: false }))).rejects.toThrow(
			"rec.mp4",
		);
	});

	it("keeps the cuts it asked for in source time, whatever the clips do next", async () => {
		// Detection runs before the write and the clips can move meanwhile. The cuts are
		// computed against the document at the write, so nothing here depends on the old one.
		const found = await collectSilences(
			documentWith(),
			detecting({ "C:\\recordings\\rec.mp4": { silences: [[3, 5]], durationSec: 30 } }),
		);
		const moved = documentWith([clip("clip_a", { timelineStartSec: 50, timelineEndSec: 60 })]);
		expectSpans(silenceCutsForDocument(moved, found), [[3.15, 4.85]]);
	});
});

// The main process answers a file with no audio stream as a success with no silences and a
// decoded length of 0; a file with decoded audio always has a length above 0. Telling the two
// apart is what lets the toast say "no recorded sound" instead of "no silences".
describe("decodedNoAudio", () => {
	const mute: DetectedSilences = { silences: [], durationSec: 0 };
	const heard: DetectedSilences = { silences: [], durationSec: 30 };

	it("is true when every analysed recording decoded no audio", () => {
		expect(
			decodedNoAudio(
				new Map([
					["asset_1", mute],
					["asset_2", mute],
				]),
			),
		).toBe(true);
	});

	it("is false as soon as one recording decoded audio, silent or not", () => {
		expect(
			decodedNoAudio(
				new Map([
					["asset_1", mute],
					["asset_2", heard],
				]),
			),
		).toBe(false);
		expect(decodedNoAudio(new Map([["asset_1", { silences: [], durationSec: 0.04 }]]))).toBe(false);
	});

	it("is false when nothing was analysed, so an empty answer is not blamed on the sound", () => {
		expect(decodedNoAudio(new Map())).toBe(false);
	});
});

describe("silenceDetectableAssets", () => {
	it("lists the recordings some clip plays, in document order", () => {
		const second = asset({ id: "asset_2", label: "b.mp4", originalPath: "C:\\recordings\\b.mp4" });
		const unused = asset({ id: "asset_3", label: "c.mp4", originalPath: "C:\\recordings\\c.mp4" });
		const clips = [clip("clip_b", { assetId: "asset_2" }), clip("clip_a")];
		expect(silenceDetectableAssets([asset(), second, unused], clips).map((a) => a.id)).toEqual([
			"asset_1",
			"asset_2",
		]);
	});

	it("is empty for a timeline of nothing but stills", () => {
		const still = asset({ id: "asset_still", originalPath: "C:\\recordings\\logo.still.mp4" });
		expect(silenceDetectableAssets([still], [clip("clip_s", { assetId: "asset_still" })])).toEqual(
			[],
		);
	});

	it("is empty for no clips", () => {
		expect(silenceDetectableAssets([asset()], [])).toEqual([]);
	});
});

describe("offersSilenceCuts", () => {
	const assets = [asset()];
	const clips = [clip("clip_a")];

	it("is offered on a recording with no audio track placed over it", () => {
		expect(offersSilenceCuts({ assets, clips, audioTracks: [] })).toBe(true);
	});

	it("lets a music bed run under the cuts", () => {
		expect(offersSilenceCuts({ assets, clips, audioTracks: [{ kind: "music" }] })).toBe(true);
	});

	it("is not offered once a voiceover is on the timeline, music or not", () => {
		expect(offersSilenceCuts({ assets, clips, audioTracks: [{ kind: "voiceover" }] })).toBe(false);
		expect(
			offersSilenceCuts({ assets, clips, audioTracks: [{ kind: "music" }, { kind: "voiceover" }] }),
		).toBe(false);
	});

	it("is not offered when no clip plays a recording that can carry sound", () => {
		expect(offersSilenceCuts({ assets, clips: [], audioTracks: [] })).toBe(false);
		const still = asset({ id: "asset_still", originalPath: "C:\\recordings\\logo.still.mp4" });
		expect(
			offersSilenceCuts({
				assets: [still],
				clips: [clip("clip_s", { assetId: "asset_still" })],
				audioTracks: [],
			}),
		).toBe(false);
	});
});

describe("totalCutSeconds", () => {
	it("adds up what the rows remove", () => {
		expect(
			totalCutSeconds([
				{ startSec: 1, endSec: 2.5 },
				{ startSec: 4, endSec: 4.25 },
			]),
		).toBeCloseTo(1.75, 6);
		expect(totalCutSeconds([])).toBe(0);
	});
});
