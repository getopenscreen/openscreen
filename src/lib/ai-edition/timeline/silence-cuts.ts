// Cutting the silent stretches of a recording.
//
// The main process reads each recording's audio and reports where it goes quiet, in that
// file's own seconds. This module turns those spans into ordinary trim rows: the same rows
// the Cut tool and the transcript write, so the user resizes or deletes any of them, Ctrl+Z
// takes the whole batch back, and preview and export skip them through the one trim path.
// Nothing here is a region kind of its own.
//
// Two halves, because the work spans an IPC wait. `collectSilences` is the slow half and
// reads nothing but the document it is handed. `silenceCutsForDocument` is the cheap half
// and runs at WRITE time against whatever the store holds then. Silences are in SOURCE time,
// which a reorder or a trim of the timeline cannot move, so unlike the auto-zoom spans
// (ruler time) they need no second collection when the clips changed during the wait.

import { createId } from "../document/ids";
import type {
	AxcutAsset,
	AxcutAudioTrack,
	AxcutClip,
	AxcutDocument,
	AxcutTrimRange,
} from "../schema";
import { isGeneratedAssetId, isStillAsset } from "./clip-parts";
import { resolveClipSourceEndSec } from "./clipDuration";
import { mergeCloseCuts } from "./cut-breath";
import { type Interval, subtractInterval } from "./intervals";
import { trimAppliesToClip } from "./trim-mapping";

/**
 * Sound kept on each side of a cut silence, where the silence touches sound.
 *
 * More than `CUT_BREATH_SEC` (70 ms) on purpose. Those edges come from word timings, which
 * mark where a word ends. These come from a level threshold, which a decaying word tail
 * crosses early: the detector calls the silence open while the last syllable is still
 * dying away, and a cut placed there clips it. The extra margin is what the tail needs.
 */
export const SILENCE_AIR_SEC = 0.15;

/** A cut that saves less than this is a jump in the picture for nothing. */
export const MIN_SILENCE_CUT_SEC = 0.2;

/** The `reason` on every row this module writes, so the cuts can be told apart in the data. */
export const SILENCE_CUT_REASON = "silence";

/**
 * How close to the file's first or last sample a silence edge must be to count as AT it.
 * The decoded length is never exactly the container's, and the detector reports in steps.
 */
const FILE_EDGE_SEC = 0.05;

/** The rate `mergeCloseCuts` assumes when an asset reports none; the same floor here. */
const FALLBACK_FPS = 30;

const EPS = 1e-6;

export interface SilenceSpan {
	startSec: number;
	endSec: number;
}

/** What one recording's detection came back with. */
export interface DetectedSilences {
	/** Source seconds of that file, UNPADDED, sorted and disjoint. */
	silences: readonly SilenceSpan[];
	/** Decoded audio length of that file: where "the end of the file" is. */
	durationSec: number;
}

/** The detector, injected so this module does not depend on the IPC typing. */
export type DetectSilences = (filePath: string) => Promise<{
	success: boolean;
	silences?: SilenceSpan[];
	durationSec?: number;
	message?: string;
}>;

/**
 * Whether this asset can be asked at all. A still image is a silent video made at import,
 * an inserted word is generated speech with no recording behind it, and a recording whose
 * container was already found to hold no audio track (the persisted verdict of the
 * transcription pass, deterministic) has nothing to analyse. `asset.audio` is NOT the test:
 * nothing populates it, so it is empty on every recording that has sound.
 */
function canCarryRecordedAudio(asset: AxcutAsset): boolean {
	if (!asset.originalPath) return false;
	if (isGeneratedAssetId(asset.id) || isStillAsset(asset)) return false;
	return asset.transcriptionFailure?.kind !== "no-audio";
}

/**
 * The assets some clip draws on that can carry recorded audio, in the order the document
 * lists them. Drives both the detection calls and whether the entry is offered at all, so
 * the button never shows for a timeline it would do nothing on.
 */
export function silenceDetectableAssets(
	assets: readonly AxcutAsset[],
	clips: readonly Pick<AxcutClip, "assetId">[],
): AxcutAsset[] {
	const used = new Set(clips.map((clip) => clip.assetId));
	return assets.filter((asset) => used.has(asset.id) && canCarryRecordedAudio(asset));
}

/**
 * Whether a voiceover is on the timeline. The one test behind both "is the entry offered"
 * (`offersSilenceCuts`, at render) and "may the cuts be written" (at write time, after a wait
 * in which a voiceover recording can finish and be placed), so the two cannot disagree.
 */
export function hasVoiceover(audioTracks: readonly Pick<AxcutAudioTrack, "kind">[]): boolean {
	return audioTracks.some((track) => track.kind === "voiceover");
}

/**
 * Whether the timeline can be cut by its recordings' silences at all. It needs a recording
 * to read (`silenceDetectableAssets`), and it must have no voiceover: the detector judges
 * the clips' own audio, and a voiceover track is placed on the ruler, not inside the
 * recording, so cutting by the recording's pauses would slide the narration under different
 * picture. Mixed inputs get no automatic mode. A music bed is not judged and is expected to
 * run under the cuts, so it does not block.
 */
export function offersSilenceCuts(timeline: {
	assets: readonly AxcutAsset[];
	clips: readonly Pick<AxcutClip, "assetId">[];
	audioTracks: readonly Pick<AxcutAudioTrack, "kind">[];
}): boolean {
	if (hasVoiceover(timeline.audioTracks)) return false;
	return silenceDetectableAssets(timeline.assets, timeline.clips).length > 0;
}

/**
 * Ask the detector about each recording the timeline plays, one after another: it decodes
 * a whole file, and the machine is better served by one pass at a time than by all of them.
 * Keyed by asset id; an asset that cannot carry audio is simply absent.
 */
export async function collectSilences(
	document: AxcutDocument,
	detect: DetectSilences,
): Promise<Map<string, DetectedSilences>> {
	const byAsset = new Map<string, DetectedSilences>();
	for (const asset of silenceDetectableAssets(document.assets, document.timeline.clips)) {
		const result = await detect(asset.originalPath);
		if (!result.success) {
			throw new Error(result.message ?? `Silence detection failed for ${asset.label}`);
		}
		byAsset.set(asset.id, {
			silences: result.silences ?? [],
			durationSec: result.durationSec ?? asset.durationSec ?? 0,
		});
	}
	return byAsset;
}

/**
 * Whether every recording that was analysed decoded no audio at all. The main process answers
 * a file without an audio stream as a success: no silences, decoded length 0. A file with
 * decoded audio always has a length above 0, so 0 is the one telling "there is no sound here"
 * from "there is sound and none of it is quiet". Nothing analysed is not an answer either way,
 * so an empty map is false. Reached when the menu row was offered before transcription had
 * persisted its `no-audio` verdict (`canCarryRecordedAudio`), so the click can say what is
 * wrong instead of "no silences".
 */
export function decodedNoAudio(silencesByAsset: ReadonlyMap<string, DetectedSilences>): boolean {
	if (silencesByAsset.size === 0) return false;
	for (const detected of silencesByAsset.values()) {
		if (detected.durationSec > 0) return false;
	}
	return true;
}

/** `silence` pulled in from the sound at each edge that touches sound; file edges stay. */
function withAir(silence: SilenceSpan, durationSec: number): Interval {
	const atFileStart = silence.startSec <= FILE_EDGE_SEC;
	const atFileEnd = durationSec > 0 && durationSec - silence.endSec <= FILE_EDGE_SEC;
	return {
		startSec: atFileStart ? silence.startSec : silence.startSec + SILENCE_AIR_SEC,
		endSec: atFileEnd ? silence.endSec : silence.endSec - SILENCE_AIR_SEC,
	};
}

/**
 * The cuts for one clip, in that clip's source time. The clip ends where playback ends it
 * (`resolveClipSourceEndSec`), not where the detected file does: a clip with no recorded end
 * and no probed asset length plays its span on the ruler, and one that claims more than the
 * file holds is clamped to it. The detected length is kept for `withAir`, which only asks
 * where the decoded audio stops.
 */
function cutsForClip(
	clip: AxcutClip,
	asset: AxcutAsset | undefined,
	existing: readonly Interval[],
	detected: DetectedSilences,
): Interval[] {
	const fps = asset?.video?.fps ?? 0;
	const clipStart = clip.sourceStartSec;
	const clipEnd = resolveClipSourceEndSec(clip, asset);
	if (clipEnd - clipStart <= EPS) return [];

	// Pad, then keep only the part this clip plays.
	let pieces: Interval[] = [];
	for (const silence of detected.silences) {
		const padded = withAir(silence, detected.durationSec);
		const startSec = Math.max(padded.startSec, clipStart);
		const endSec = Math.min(padded.endSec, clipEnd);
		if (endSec > startSec) pieces.push({ startSec, endSec });
	}

	// What is already cut stays as it is, and a second run finds nothing left to add.
	for (const cut of existing) pieces = subtractInterval(pieces, cut);
	pieces = pieces
		.filter((piece) => piece.endSec - piece.startSec >= MIN_SILENCE_CUT_SEC - EPS)
		.sort((a, b) => a.startSec - b.startSec);

	// No flash of picture between two cuts, nor between a cut and the clip's edge: the clip's
	// outside counts as a neighbour, so a cut stopping a frame short of it runs to it.
	const neighbours: Interval[] = [
		{ startSec: clipStart - 1, endSec: clipStart },
		{ startSec: clipEnd, endSec: clipEnd + 1 },
		...existing,
	];
	const placed: Interval[] = [];
	for (const piece of pieces) {
		const snapped = mergeCloseCuts(piece, [...neighbours, ...placed], fps);
		placed.push({
			startSec: Math.max(snapped.startSec, clipStart),
			endSec: Math.min(snapped.endSec, clipEnd),
		});
	}

	// A recording that is silent from end to end has no silences to cut, only a clip to
	// delete, and that is the user's call. Nothing is added to a clip these would empty.
	let kept: Interval[] = [{ startSec: clipStart, endSec: clipEnd }];
	for (const cut of [...existing, ...placed]) kept = subtractInterval(kept, cut);
	const keptSec = kept.reduce((sum, span) => sum + (span.endSec - span.startSec), 0);
	const minKeptSec = 2 / (fps > 0 ? fps : FALLBACK_FPS);
	if (keptSec < minKeptSec - EPS) return [];
	return placed;
}

/**
 * The trim rows that cut `silencesByAsset` out of `document`, ready to append to
 * `timeline.trimRanges`. Rows are per clip: two clips over one recording share its
 * silences, and a trim names exactly one clip (`trimAppliesToClip`). Within a clip a silence
 * gives at most one row, except where an existing trim of that clip lies strictly inside it
 * and splits it: then each piece left that is at least `MIN_SILENCE_CUT_SEC` long is a row
 * of its own. A silence can also give none (too short once padded, already cut, outside the
 * clip, or the clip would be emptied).
 *
 * `origin` is "user" and `reason` is "silence". Nothing reads a trim's `origin`, and
 * every other writer of trim rows stamps "user" (the Cut tool, the transcript, the agent's
 * own `add_trim_range`), so "user" is what keeps these behaving as the user's own cuts
 * should the rule ever be asked: the click that wrote them was theirs, and the guard that
 * once tested `origin === "user"` existed to protect exactly that. No surface shows a trim's
 * `reason`, so "silence" is a data marker and needs no translation.
 */
export function silenceCutsForDocument(
	document: AxcutDocument,
	silencesByAsset: ReadonlyMap<string, DetectedSilences>,
): AxcutTrimRange[] {
	const rows: AxcutTrimRange[] = [];
	for (const clip of document.timeline.clips) {
		const detected = silencesByAsset.get(clip.assetId);
		if (!detected) continue;
		const asset = document.assets.find((candidate) => candidate.id === clip.assetId);
		const existing = document.timeline.trimRanges
			.filter((trim) => trimAppliesToClip(trim, clip))
			.map(({ startSec, endSec }) => ({ startSec, endSec }));
		for (const cut of cutsForClip(clip, asset, existing, detected)) {
			rows.push({
				id: createId("trim"),
				assetId: clip.assetId,
				clipId: clip.id,
				startSec: cut.startSec,
				endSec: cut.endSec,
				reason: SILENCE_CUT_REASON,
				origin: "user",
			});
		}
	}
	return rows;
}

/** Source seconds the rows remove, for the toast. */
export function totalCutSeconds(rows: readonly Interval[]): number {
	return rows.reduce((sum, row) => sum + (row.endSec - row.startSec), 0);
}
