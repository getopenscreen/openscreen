import { describe, expect, it } from "vitest";
import { projectRawTimelineSecToPlayback } from "@/lib/ai-edition/document/timeline";
import type { AxcutAudioTrack, AxcutClip, AxcutTrimRange } from "@/lib/ai-edition/schema";
import { removedHeadSec, removedRawSpans } from "@/lib/ai-edition/timeline/programme-time";
import {
	applyPreviewAudioSettings,
	MUSIC_DUCK,
	nextMusicDuckDb,
	PREVIEW_AUDIO_CEILING,
	PREVIEW_AUDIO_HEADROOM,
	type PreviewAudioGraph,
	previewCeilingCurve,
	resolveAudioTrackPlayback,
	resolveTimelineAudioPlayback,
	timelineAudioFadeAt,
} from "./VirtualPreview";

/** Minimal stand-in: the function only ever touches the two nodes' `gain.value`. */
function fakeGraph(): PreviewAudioGraph {
	return {
		context: {} as AudioContext,
		gain: { gain: { value: Number.NaN } } as GainNode,
		voice: { gain: { value: Number.NaN } } as GainNode,
		analyser: {} as AnalyserNode,
		headroom: {} as GainNode,
		ceiling: {} as WaveShaperNode,
	};
}

describe("nextMusicDuckDb", () => {
	// The preview's side of the export's ducker (`duck_curve`): same depth, hold and
	// release, stepped one frame at a time.
	const frame = 1 / 60;
	function run(fromDb: number, sinceVoiceAt: (t: number) => number, seconds: number) {
		let db = fromDb;
		for (let t = 0; t < seconds; t += frame) db = nextMusicDuckDb(db, sinceVoiceAt(t), frame);
		return db;
	}

	it("dips to the export's depth over one attack once the voice is heard", () => {
		expect(run(0, () => 0, MUSIC_DUCK.attackSec / 2)).toBeCloseTo(MUSIC_DUCK.depthDb / 2, 0);
		expect(run(0, () => 0, MUSIC_DUCK.attackSec + frame)).toBe(MUSIC_DUCK.depthDb);
		// And never deeper, however long the voice goes on.
		expect(run(0, () => 0, 10)).toBe(MUSIC_DUCK.depthDb);
	});

	it("stays down through a pause shorter than the hold", () => {
		expect(run(MUSIC_DUCK.depthDb, (t) => t, MUSIC_DUCK.holdSec - 0.05)).toBe(MUSIC_DUCK.depthDb);
	});

	it("comes back up over the release once the pause outlasts the hold", () => {
		const pause = MUSIC_DUCK.holdSec + MUSIC_DUCK.releaseSec + 2 * frame;
		expect(run(MUSIC_DUCK.depthDb, (t) => t, pause)).toBe(0);
		// And never above the level the user set.
		expect(run(0, () => 10, 1)).toBe(0);
	});
});

describe("resolveAudioTrackPlayback", () => {
	it("mirrors the video's time", () => {
		expect(resolveAudioTrackPlayback(1, 10)).toEqual({ targetTimeSec: 1, shouldPlay: true });
	});

	it("parks at the end of a track that is shorter than the video", () => {
		// The supplemental track is extracted separately, so it can run out before the
		// video does; seeking past its end leaves the element stuck in `seeking`.
		expect(resolveAudioTrackPlayback(12, 10)).toEqual({ targetTimeSec: 10, shouldPlay: false });
	});

	it("treats a zero-length track as already ended", () => {
		// An empty extraction is a KNOWN length, not an unknown one. Reading it as
		// unknown parks the element at the video's time with shouldPlay true, and the
		// rAF loop then seeks and calls play() on it for the whole timeline.
		expect(resolveAudioTrackPlayback(1, 0)).toEqual({ targetTimeSec: 0, shouldPlay: false });
	});

	it("plays while the duration is still unknown", () => {
		expect(resolveAudioTrackPlayback(1, Number.NaN)).toEqual({
			targetTimeSec: 1,
			shouldPlay: true,
		});
		// A negative duration is not a length either — same fallback as NaN.
		expect(resolveAudioTrackPlayback(1, -1)).toEqual({ targetTimeSec: 1, shouldPlay: true });
	});

	it("never seeks to a negative time", () => {
		expect(resolveAudioTrackPlayback(-0.5, 10)).toEqual({ targetTimeSec: 0, shouldPlay: false });
	});
});

describe("applyPreviewAudioSettings", () => {
	// This is the PR's parity claim, on the preview side. `finish_audio` applies
	// `10f32.powf(gain_db / 20.0)` per sample natively and has its own test pinning that
	// identity; if these two ever disagree, the editor stops meaning what it plays.
	it("feeds the gain node the same scalar the export applies", () => {
		for (const gainDb of [-12, -6.0206, 0, 6.0206, 12]) {
			const graph = fakeGraph();
			applyPreviewAudioSettings(graph, [], gainDb);
			expect(graph.gain.gain.value).toBeCloseTo(10 ** (gainDb / 20), 6);
		}
	});

	it("caps the element-volume fallback at unity, which is why the gain node exists", () => {
		const element = { volume: Number.NaN } as HTMLAudioElement;

		// Attenuation survives the fallback intact...
		applyPreviewAudioSettings(null, [element, null], -6.0206);
		expect(element.volume).toBeCloseTo(0.5, 4);

		// ...but `HTMLMediaElement.volume` has no headroom above 1, so a boost is lost
		// wherever WebAudio is unavailable. Degraded on purpose, not silent.
		applyPreviewAudioSettings(null, [element], 6.0206);
		expect(element.volume).toBe(1);
	});

	it("silences a muted recording on its own gain, leaving the output gain to the tracks (#1104)", () => {
		const graph = fakeGraph();
		applyPreviewAudioSettings(graph, [], 0, Number.NEGATIVE_INFINITY);
		expect(graph.voice.gain.value).toBe(0);
		expect(graph.gain.gain.value).toBe(1);
		const element = { volume: 1 } as HTMLAudioElement;
		applyPreviewAudioSettings(null, [element], 0, Number.NEGATIVE_INFINITY);
		expect(element.volume).toBe(0);
	});

	it("resets the elements to unity once the graph is carrying the gain", () => {
		// Their audio no longer reaches the default output, so `volume` would only
		// scale the signal a second time on its way into the node: a recording opened
		// muted (volume 0 before the graph existed) would stay silent once unmuted.
		const graph = fakeGraph();
		const element = { volume: 0 } as HTMLAudioElement;
		applyPreviewAudioSettings(graph, [element, null], -6.0206);
		expect(element.volume).toBe(1);
		expect(graph.gain.gain.value).toBeCloseTo(0.5, 4);
	});

	it("levels the recording with the export's loudness gain, under the output trim", () => {
		// The export multiplies each clip by `loudness_gain_db` of its file, then the whole
		// mix by the trim. The preview has to play the same product, or the voice is heard
		// at one level while editing and another in the file.
		const graph = fakeGraph();
		applyPreviewAudioSettings(graph, [], -6.0206, 9.5424);
		expect(graph.voice.gain.value).toBeCloseTo(3, 3);
		expect(graph.gain.gain.value).toBeCloseTo(0.5, 4);
		// No measurement yet (or nothing to correct): unity, the file as recorded.
		applyPreviewAudioSettings(graph, [], 0);
		expect(graph.voice.gain.value).toBe(1);
	});

	it("applies monitoring gain to the whole playback mix while preserving voice gain", () => {
		const graph = fakeGraph();
		applyPreviewAudioSettings(graph, [], -3, 4, 9);
		expect(graph.gain.gain.value).toBeCloseTo(10 ** (6 / 20), 5);
		expect(graph.voice.gain.value).toBeCloseTo(10 ** (4 / 20), 5);
	});

	it("folds the loudness gain into the element-volume fallback, still capped at unity", () => {
		const element = { volume: Number.NaN } as HTMLAudioElement;
		applyPreviewAudioSettings(null, [element], -12.0412, 6.0206);
		expect(element.volume).toBeCloseTo(0.5, 4);
		applyPreviewAudioSettings(null, [element], 0, 6.0206);
		expect(element.volume).toBe(1);
	});
});

describe("previewCeilingCurve", () => {
	const curve = previewCeilingCurve();
	/** What the preview plays for a mix at `level`: the headroom gain, then a WaveShaperNode as
	 *  the Web Audio spec defines it (clamped to [-1, 1], linear between curve points). */
	const played = (level: number) => {
		const input = Math.min(1, Math.max(-1, level / PREVIEW_AUDIO_HEADROOM));
		const position = ((input + 1) / 2) * (curve.length - 1);
		const below = Math.floor(position);
		const above = Math.min(curve.length - 1, below + 1);
		return curve[below] + (curve[above] - curve[below]) * (position - below);
	};

	it("plays everything under the export's ceiling exactly as the export writes it", () => {
		for (let level = -PREVIEW_AUDIO_CEILING; level <= PREVIEW_AUDIO_CEILING; level += 0.001) {
			expect(Math.abs(played(level) - level)).toBeLessThan(1e-5);
		}
	});

	it("keeps a boosted peak within full scale instead of letting the device clip it", () => {
		// 1.226 is the measured case: a −7.1 dBFS peak under an 8.9 dB loudness boost. Far up
		// the knee float32 rounds the curve onto 1 itself, which is full scale, not past it.
		let previous = PREVIEW_AUDIO_CEILING;
		for (const level of [0.9, 1, 1.226, 2, 4, 16, 64]) {
			const out = played(level);
			expect(out).toBeGreaterThanOrEqual(previous);
			expect(out).toBeLessThanOrEqual(1);
			expect(played(-level)).toBeCloseTo(-out, 9);
			previous = out;
		}
		expect(played(1.226)).toBeLessThan(1);
	});

	it("leaves the identity without a corner", () => {
		// Same slope on both sides of the knee, so the shaping starts as a bend, not a click.
		const step = 1e-3;
		const below = (played(PREVIEW_AUDIO_CEILING) - played(PREVIEW_AUDIO_CEILING - step)) / step;
		const above = (played(PREVIEW_AUDIO_CEILING + step) - played(PREVIEW_AUDIO_CEILING)) / step;
		expect(below).toBeCloseTo(1, 2);
		expect(above).toBeCloseTo(1, 1);
	});
});

describe("resolveTimelineAudioPlayback", () => {
	// A 6s track placed 10s into the RAW timeline, playing the source from 2s in.
	const track: AxcutAudioTrack = {
		id: "t1",
		assetId: "a1",
		kind: "music",
		startMs: 10_000,
		endMs: 16_000,
		durationSec: 20,
		offsetMs: 2000,
		gainDb: 0,
		loop: false,
		fadeInMs: 0,
		fadeOutMs: 0,
		muted: false,
		label: "",
		origin: "user",
	};
	const spanSec = (t: AxcutAudioTrack) => (t.endMs - t.startMs) / 1000;

	// Second arg is the track head projected to output seconds; with no trims it is
	// just the raw head (10), so these read the same as before the output-space
	// change — the projection is exercised separately below.
	it("maps the playhead to a source position offset by the track offset", () => {
		// 3s into the track's span → 2 (offset) + 3 = 5s of source.
		expect(resolveTimelineAudioPlayback(13, 10, track, spanSec(track))).toEqual({
			targetTimeSec: 5,
			shouldPlay: true,
		});
	});

	it("does not play before the track starts, parked at the in-point", () => {
		expect(resolveTimelineAudioPlayback(9, 10, track, spanSec(track))).toEqual({
			targetTimeSec: 2,
			shouldPlay: false,
		});
	});

	it("does not play past the end of its span, parked at the out-point", () => {
		expect(resolveTimelineAudioPlayback(16, 10, track, spanSec(track))).toEqual({
			targetTimeSec: 8,
			shouldPlay: false,
		});
	});

	it("goes silent when the file runs out before the span does", () => {
		// A 5s file under a 10s span: at 6s in there is no source left, and the
		// element holds at the end rather than restarting.
		const short = { ...track, endMs: 20_000, offsetMs: 0, durationSec: 5 };
		expect(resolveTimelineAudioPlayback(14, 10, short, spanSec(short))).toEqual({
			targetTimeSec: 4,
			shouldPlay: true,
		});
		expect(resolveTimelineAudioPlayback(16, 10, short, spanSec(short)).shouldPlay).toBe(false);
	});

	it("folds a looping track back into its window, in phase with the export", () => {
		// 4s of source (offset 0, 4s file) under a 10s span.
		const looped = { ...track, endMs: 20_000, offsetMs: 0, durationSec: 4, loop: true };
		const span = spanSec(looped);
		expect(resolveTimelineAudioPlayback(13, 10, looped, span).targetTimeSec).toBeCloseTo(3, 6);
		// 5s in is 1s into the second repeat — the export's second mix entry agrees.
		expect(resolveTimelineAudioPlayback(15, 10, looped, span).targetTimeSec).toBeCloseTo(1, 6);
		expect(resolveTimelineAudioPlayback(15, 10, looped, span).shouldPlay).toBe(true);
		// Past the span it stops, however much file is left.
		expect(resolveTimelineAudioPlayback(21, 10, looped, span).shouldPlay).toBe(false);
	});

	// The regression: an interior trim must NOT skip the track's own content, so the
	// preview stays byte-for-byte with `audio::mix_external_tracks`, which overlays the
	// decoded window contiguously. Same scenario as Etienne's review and the projection's
	// own test: a 10s clip with raw 2..4 cut, background track at raw head 0 spanning 0..10.
	it("plays contiguously across an interior trim, matching the export", () => {
		const clip: AxcutClip = {
			id: "clip_1",
			assetId: "asset_1",
			sourceStartSec: 0,
			sourceEndSec: 10,
			timelineStartSec: 0,
			timelineEndSec: 10,
			wordRefs: [],
			origin: "user",
			reason: "",
		};
		const trim: AxcutTrimRange = {
			id: "trim_1",
			assetId: "asset_1",
			startSec: 2,
			endSec: 4,
			origin: "user",
			reason: "",
		};
		const bgm: AxcutAudioTrack = {
			...track,
			id: "bgm",
			assetId: "a2",
			startMs: 0,
			endMs: 10_000,
			durationSec: 10,
			offsetMs: 0,
		};
		const project = (rawSec: number) => projectRawTimelineSecToPlayback([clip], [trim], rawSec, []);
		const outputStart = project(bgm.startMs / 1000); // 0

		// Raw playhead 5 sits 1s past the 2s cut → output 3. The track is a contiguous
		// block, so it must be at source 3 — NOT source 5, which the old raw-space
		// `local` produced (the 2s desync).
		expect(resolveTimelineAudioPlayback(project(5), outputStart, bgm, spanSec(bgm))).toEqual({
			targetTimeSec: 3,
			shouldPlay: true,
		});
		// Just before the cut is unaffected: raw 1 → output 1 → source 1.
		expect(
			resolveTimelineAudioPlayback(project(1), outputStart, bgm, spanSec(bgm)).targetTimeSec,
		).toBeCloseTo(1, 6);
	});
});

describe("resolveTimelineAudioPlayback under a trim", () => {
	const clip: AxcutClip = {
		id: "clip_1",
		assetId: "asset_1",
		sourceStartSec: 0,
		sourceEndSec: 20,
		timelineStartSec: 0,
		timelineEndSec: 20,
		wordRefs: [],
		origin: "user",
		reason: "",
	};
	const trim: AxcutTrimRange = {
		id: "trim_1",
		assetId: "asset_1",
		startSec: 4,
		endSec: 8,
		origin: "user",
		reason: "",
	};
	const project = (rawSec: number) => projectRawTimelineSecToPlayback([clip], [trim], rawSec, []);

	const buried: AxcutAudioTrack = {
		id: "buried",
		assetId: "a1",
		kind: "music",
		startMs: 5000,
		endMs: 7000,
		durationSec: 30,
		offsetMs: 0,
		gainDb: 0,
		loop: false,
		fadeInMs: 0,
		fadeOutMs: 0,
		muted: false,
		label: "",
		origin: "user",
	};

	it("never plays a track buried inside the trim", () => {
		// Both ends project onto the cut, so the track's OUTPUT span is zero. Read
		// off the raw span instead it stayed 2s long and played at the boundary,
		// with nothing on screen to explain the sound.
		const outStart = project(buried.startMs / 1000);
		const outSpan = project(buried.endMs / 1000) - outStart;
		expect(outSpan).toBeCloseTo(0, 6);
		for (const raw of [3, 5, 6, 9, 12]) {
			expect(resolveTimelineAudioPlayback(project(raw), outStart, buried, outSpan).shouldPlay).toBe(
				false,
			);
		}
	});

	it("plays a track that merely crosses the trim, for the length that survives", () => {
		const crossing = { ...buried, id: "crossing", startMs: 2000, endMs: 12_000 };
		const outStart = project(crossing.startMs / 1000);
		const outSpan = project(crossing.endMs / 1000) - outStart;
		// Raw 2..12 with raw 4..8 cut leaves 6s of programme.
		expect(outSpan).toBeCloseTo(6, 6);
		expect(resolveTimelineAudioPlayback(project(3), outStart, crossing, outSpan).shouldPlay).toBe(
			true,
		);
		// Just past the end of what survives.
		expect(
			resolveTimelineAudioPlayback(outStart + 6.1, outStart, crossing, outSpan).shouldPlay,
		).toBe(false);
	});

	// Issue #1522: what a cut takes off a bed's head is gone with the video; a cut further in
	// is played through.
	const removed = removedRawSpans([clip], [trim]);
	const playAt = (t: AxcutAudioTrack, rawSec: number) => {
		const outStart = project(t.startMs / 1000);
		const outSpan = project(t.endMs / 1000) - outStart;
		const head = removedHeadSec(removed, t.startMs / 1000);
		return resolveTimelineAudioPlayback(project(rawSec), outStart, t, outSpan, head);
	};

	it("skips the head of a bed that starts inside a cut, so it stays on the film", () => {
		const headCut = { ...buried, id: "head", startMs: 6000, endMs: 12_000 };
		expect(removedHeadSec(removed, 6)).toBe(2);
		// Raw 10 is 4s after the bed's head on the ruler: 4s of file, as before the cut.
		expect(playAt(headCut, 10)).toEqual({ targetTimeSec: 4, shouldPlay: true });
		expect(playAt({ ...headCut, loop: true, durationSec: 3 }, 10).targetTimeSec).toBeCloseTo(1, 6);
	});

	it("plays a bed through a cut inside it", () => {
		const crossing = { ...buried, id: "crossing", startMs: 2000, endMs: 12_000 };
		expect(removedHeadSec(removed, 2)).toBe(0);
		// Raw 9 is output 5, 3s into the bed: 3s of file, the cut's 4s not skipped.
		expect(playAt(crossing, 9)).toEqual({ targetTimeSec: 3, shouldPlay: true });
	});
});

describe("timelineAudioFadeAt", () => {
	const track: AxcutAudioTrack = {
		id: "t1",
		assetId: "a1",
		kind: "music",
		startMs: 0,
		endMs: 10_000,
		durationSec: 20,
		offsetMs: 0,
		gainDb: 0,
		loop: false,
		fadeInMs: 1000,
		fadeOutMs: 2000,
		muted: false,
		label: "",
		origin: "user",
	};

	it("ramps in and out over the track's own edges", () => {
		expect(timelineAudioFadeAt(track, 0, 10)).toBe(0);
		expect(timelineAudioFadeAt(track, 0.5, 10)).toBeCloseTo(0.5, 6);
		expect(timelineAudioFadeAt(track, 5, 10)).toBe(1);
		expect(timelineAudioFadeAt(track, 9, 10)).toBeCloseTo(0.5, 6);
		expect(timelineAudioFadeAt(track, 10, 10)).toBe(0);
	});

	it("is silent when muted", () => {
		expect(timelineAudioFadeAt({ ...track, muted: true }, 5, 10)).toBe(0);
	});

	it("still reaches full volume when a fade is longer than the span", () => {
		// Unreduced, the ramp never completes and the track plays near-silent.
		const long = { ...track, fadeInMs: 20_000, fadeOutMs: 0 };
		expect(timelineAudioFadeAt(long, 2, 2)).toBe(1);
	});
});
