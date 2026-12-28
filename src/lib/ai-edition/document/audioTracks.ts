// Placement and payload edits for timeline audio tracks (issue #350).
//
// Audio tracks are CLIP-ANCHORED, so unlike the array-only ops this module used
// to hold, placement goes through the shared pill helpers in
// `timeline/timelineMap.ts` — the same machinery zoom, annotation, speed and
// camera-fullscreen regions already use. One user-visible track is one PILL;
// underneath it is one anchored fragment per clip it covers.
//
// The one thing audio needs that no other region kind does is `offsetMs`
// advancement. `anchorRawRegionsToClips` copies a region's payload verbatim
// into every fragment, which is right for value-per-span effects (both halves
// of a split zoom are still "depth 3") and wrong for continuous media: two
// fragments each carrying `offsetMs: 2000` would both restart the file two
// seconds in, so a bed spanning a cut audibly restarts at the boundary, and
// each fragment would re-run the layer's fades. `anchorAudioTrackFragments`
// fixes the payload up afterwards: every fragment's `offsetMs` is advanced by
// the source time its predecessors consumed, and the fades are kept on the
// outer edges only.

import type { AxcutAudioTrack, AxcutClip, AxcutDocument } from "../schema";
import { isGeneratedAssetId } from "../timeline/clip-parts";
import {
	anchorRegionsWithDerivedMs,
	clampSpanAgainstNeighbours,
	hasCompleteClipAnchor,
} from "../timeline/timelineMap";

/** Every fragment of one user-visible track shares this key. */
export function trackGroupId(track: AxcutAudioTrack): string {
	return track.trackId ?? track.id;
}

/**
 * Anchor a track's raw span to the clips it covers, then repair the payload so
 * the fragments play as ONE continuous take:
 *
 *  - `offsetMs` advances by the elapsed source time, so fragment 2 picks up the
 *    file where fragment 1 left off instead of restarting at the track offset.
 *  - `fadeInMs` stays on the first fragment and `fadeOutMs` on the last, so a
 *    split track fades once at each real edge rather than at every cut.
 *  - `trackId` ties the fragments together for the lane, the inspector and
 *    delete.
 *
 * A track that overlaps no clip is returned unanchored (one fragment, the input
 * span), matching how `anchorRegionsWithDerivedMs` treats every other kind.
 */
export function anchorAudioTrackFragments(
	track: AxcutAudioTrack,
	clips: AxcutClip[],
	makeId: () => string,
): AxcutAudioTrack[] {
	const groupId = trackGroupId(track);
	const { endOverflowMs = 0, ...payload } = track;
	const requestedEndMs = track.endMs + (track.kind === "music" ? endOverflowMs : 0);
	const anchored = anchorRegionsWithDerivedMs(
		[{ ...payload, endMs: requestedEndMs }],
		clips,
		makeId,
	) as AxcutAudioTrack[];
	if (anchored.length === 0) return [];
	// Fragments come back in clip order, which is the order they play.
	let elapsedMs = 0;
	const last = anchored.length - 1;
	const programmeEndMs = Math.round(
		Math.max(0, ...clips.map((clip) => clip.timelineEndSec)) * 1000,
	);
	const overflowMs =
		track.kind === "music" && anchored[last].endMs === programmeEndMs
			? Math.max(0, Math.round(requestedEndMs - programmeEndMs))
			: 0;
	return anchored.map((fragment, index) => {
		const spanMs = Math.max(0, fragment.endMs - fragment.startMs);
		const next: AxcutAudioTrack = {
			...fragment,
			trackId: groupId,
			// Looping restarts the window on its own, so an advanced offset would
			// double-count the fold; the mixer and the preview both wrap within
			// `durationSec - offsetMs`, which every fragment shares.
			offsetMs: track.loop ? track.offsetMs : track.offsetMs + elapsedMs,
			fadeInMs: index === 0 ? track.fadeInMs : 0,
			fadeOutMs: index === last ? track.fadeOutMs : 0,
			...(index === last && overflowMs > 0 ? { endOverflowMs: overflowMs } : {}),
		};
		elapsedMs += spanMs;
		return next;
	});
}

/** Re-anchor every track in the document — used after a structural clip edit
 *  reshuffles what each fragment sits over. */
export function reanchorAudioTracks(
	tracks: AxcutAudioTrack[],
	clips: AxcutClip[],
	makeId: () => string,
): AxcutAudioTrack[] {
	// Coalesce back to one raw span per take FIRST: re-anchoring the stored
	// fragments individually would re-ventilate each one and multiply them. Per
	// take, not per `trackId`: the edit may have pulled one take apart.
	//
	// Joined at the PILL level, before ventilation, for the same reason: ventilation
	// deliberately produces fragments that meet and whose offsets continue, so joining
	// after it would undo the split it just made.
	return joinContiguousTakes(collapseTracksToPills(splitDetachedTakes(tracks, clips))).flatMap(
		(track) => anchorAudioTrackFragments(track, clips, makeId),
	);
}

/** Shortening the programme does not choose a new end for its trailing music. */
export function preserveMusicTailsAfterClipEdit(
	before: AxcutAudioTrack[],
	after: AxcutAudioTrack[],
	clips: AxcutClip[],
): AxcutAudioTrack[] {
	const previousById = new Map(before.map((track) => [track.id, track]));
	const tailsByGroup = new Map<string, AxcutAudioTrack>();
	for (const track of before) {
		const key = trackGroupId(track);
		const tail = tailsByGroup.get(key);
		if (!tail || track.endMs > tail.endMs) tailsByGroup.set(key, track);
	}
	const survivingIds = new Set(after.map((track) => track.id));
	const programmeEndMs = Math.round(
		Math.max(0, ...clips.map((clip) => clip.timelineEndSec)) * 1000,
	);
	return after.map((track) => {
		const previous = previousById.get(track.id);
		if (
			track.kind !== "music" ||
			!previous ||
			previous.assetId !== track.assetId ||
			Math.round(track.endMs) !== programmeEndMs
		)
			return track;
		const tail = tailsByGroup.get(trackGroupId(track));
		const tailRemoved = tail && !survivingIds.has(tail.id);
		const endpoint = tailRemoved ? tail : previous;
		// A loop keeps one source offset on every fragment. Measure its missing tail
		// from the surviving fragment's old head; a non-loop's offset already advances.
		const previousSpanMs = Math.max(
			0,
			endpoint.endMs - (tailRemoved && track.loop ? previous.startMs : endpoint.startMs),
		);
		const sourceEndMs = endpoint.offsetMs + previousSpanMs + (endpoint.endOverflowMs ?? 0);
		const endOverflowMs = Math.max(
			0,
			Math.round(sourceEndMs - track.offsetMs - Math.max(0, track.endMs - track.startMs)),
		);
		if (endOverflowMs === (track.endOverflowMs ?? 0) && track.fadeOutMs === endpoint.fadeOutMs)
			return track;
		return { ...track, endOverflowMs: endOverflowMs || undefined, fadeOutMs: endpoint.fadeOutMs };
	});
}

/**
 * Give each stretch of a take that no longer hangs together a `trackId` of its own (#1011).
 *
 * A structural clip edit carries every fragment with its own clip, so after a reorder the
 * fragments of one take may no longer meet, or meet with the file jumping. Folded into ONE span
 * per `trackId`, as every reader folds them, the take swallowed whatever clip now sat between its
 * pieces: re-anchoring that span gave the clip audio it never had and ran `offsetMs` past the end
 * of the file. Cut where it came apart, each piece keeps its clip, its length and its `offsetMs`,
 * and is a take of its own, keyed by its first fragment.
 */
function splitDetachedTakes(tracks: AxcutAudioTrack[], clips: AxcutClip[]): AxcutAudioTrack[] {
	const assetOf = new Map(clips.map((clip) => [clip.id, clip.assetId]));
	const takes = new Map<string, AxcutAudioTrack[]>();
	for (const track of tracks) {
		const key = trackGroupId(track);
		const bucket = takes.get(key);
		if (bucket) bucket.push(track);
		else takes.set(key, [track]);
	}
	return [...takes.values()].flatMap((fragments) => {
		const ordered = [...fragments].sort((a, b) => a.startMs - b.startMs);
		let head = ordered[0];
		return ordered.map((fragment, index) => {
			const previous = ordered[index - 1];
			if (previous && !hangsTogether(previous, fragment, assetOf, clips)) head = fragment;
			return { ...fragment, trackId: head.id };
		});
	});
}

/**
 * The file runs on from `left` into `right`, and nothing plays between them: they meet on the
 * ruler, or sit either side of an inserted word.
 *
 * Running on includes keeping the offset: a loop never advances it, and re-ventilating an orphan
 * or an unanchored take copies it verbatim into every piece, which re-anchoring then repairs.
 * Within a millisecond, because a re-laid boundary rounds to whole ms.
 */
function hangsTogether(
	left: AxcutAudioTrack,
	right: AxcutAudioTrack,
	assetOf: Map<string, string>,
	clips: AxcutClip[],
): boolean {
	const runsOn =
		Math.abs(left.offsetMs - right.offsetMs) <= 1 ||
		(!right.loop && Math.abs(left.offsetMs + (left.endMs - left.startMs) - right.offsetMs) <= 1);
	return (
		runsOn &&
		(Math.abs(left.endMs - right.startMs) <= 1 || mediaRunsOn(left, right, assetOf, clips))
	);
}

/** One stretch of one media, cut in two: what an inserted word leaves either side of it. */
function mediaRunsOn(
	left: AxcutAudioTrack,
	right: AxcutAudioTrack,
	assetOf: Map<string, string>,
	clips: AxcutClip[],
): boolean {
	if (!hasCompleteClipAnchor(left) || !hasCompleteClipAnchor(right)) return false;
	const assetId = assetOf.get(left.clipId);
	return (
		assetId !== undefined &&
		assetId === assetOf.get(right.clipId) &&
		Math.abs(left.sourceEndSec - right.sourceStartSec) < 0.001 &&
		// Source continuity alone also holds after duplicating footage between these
		// fragments, even when that copy absorbs the right clip. Only generated words
		// extend the existing take across the gap; ordinary footage gets no imported audio.
		clips.every(
			(clip) =>
				clip.timelineEndSec <= left.endMs / 1000 + 0.001 ||
				clip.timelineStartSec >= right.startMs / 1000 - 0.001 ||
				isGeneratedAssetId(clip.assetId),
		)
	);
}

/**
 * Two takes that are one continuous stretch of one file are one take.
 *
 * The audio lane's half of the clip list's invariant, and it is what puts a take back
 * together when the insertion that split it is removed. Nothing marks the split: the two
 * halves meet on the ruler and the file continues across the join, which is all the
 * evidence there is and all there needs to be.
 */
function joinContiguousTakes(pills: AxcutAudioTrack[]): AxcutAudioTrack[] {
	const ordered = [...pills].sort((a, b) => a.startMs - b.startMs || a.id.localeCompare(b.id));
	const out: AxcutAudioTrack[] = [];
	for (const pill of ordered) {
		const previous = out[out.length - 1];
		if (previous && takesJoin(previous, pill)) {
			out[out.length - 1] = {
				...previous,
				endMs: pill.endMs,
				fadeOutMs: pill.fadeOutMs,
				endOverflowMs: pill.endOverflowMs,
			};
			continue;
		}
		out.push(pill);
	}
	return out;
}

/** Same file, meeting on the ruler, and the file's own timecode continuing across the join —
 *  plus every payload the two would otherwise have to disagree about. A loop's offset never
 *  advances, so its file says nothing about the join: two loops at one offset are one take when
 *  neither fades across the seam, which is the seam splitting one leaves (#1011). */
function takesJoin(left: AxcutAudioTrack, right: AxcutAudioTrack): boolean {
	const spanMs = left.endMs - left.startMs;
	return (
		left.assetId === right.assetId &&
		left.kind === right.kind &&
		left.loop === right.loop &&
		left.gainDb === right.gainDb &&
		(left.normalization ?? "default") === (right.normalization ?? "default") &&
		left.muted === right.muted &&
		Math.abs(left.endMs - right.startMs) <= 1 &&
		(left.loop
			? left.offsetMs === right.offsetMs && left.fadeOutMs === 0 && right.fadeInMs === 0
			: Math.abs(left.offsetMs + spanMs - right.offsetMs) <= 1)
	);
}

/**
 * A clip edit that cuts a fragment's head off cuts the same stretch off its take's file, so what
 * is left goes on playing the audio over its own footage (#1011). A loop restarts on its own and
 * keeps its offset; a region with no file passes through.
 */
export function cutTakeHead<T extends object>(region: T, cutSec: number): T {
	const take = region as T & { offsetMs?: unknown; loop?: unknown };
	if (!(cutSec > 0) || typeof take.offsetMs !== "number" || take.loop === true) return region;
	return { ...region, offsetMs: take.offsetMs + Math.round(cutSec * 1000) };
}

/**
 * The user-visible tracks: fragments folded back into one span per `trackId`,
 * carrying the FIRST fragment's payload (its `offsetMs` is the track's real
 * offset — later fragments hold advanced copies) and the outer fades.
 */
export function collapseTracksToPills(tracks: AxcutAudioTrack[]): AxcutAudioTrack[] {
	const groups = new Map<string, AxcutAudioTrack[]>();
	for (const track of tracks) {
		const key = trackGroupId(track);
		const bucket = groups.get(key);
		if (bucket) bucket.push(track);
		else groups.set(key, [track]);
	}
	return [...groups.values()].map((fragments) => {
		const ordered = [...fragments].sort((a, b) => a.startMs - b.startMs);
		const head = ordered[0];
		const tail = ordered[ordered.length - 1];
		return {
			...head,
			id: trackGroupId(head),
			trackId: undefined,
			clipId: undefined,
			sourceStartSec: undefined,
			sourceEndSec: undefined,
			startMs: head.startMs,
			endMs: tail.endMs,
			fadeInMs: head.fadeInMs,
			fadeOutMs: tail.fadeOutMs,
			endOverflowMs: tail.endOverflowMs,
		};
	});
}

/**
 * Every take once, keyed by the id of the fragment that plays it: its first. The export and the
 * preview both play a take from there, at 1x, across the whole pill. Played fragment by fragment,
 * each one its own slice, a bed was back on the ruler under a speed region: silent at the end of a
 * slowed clip, then behind; on top of itself through a sped-up one.
 */
export function takesByHeadFragment(tracks: AxcutAudioTrack[]): Map<string, AxcutAudioTrack> {
	const heads = new Map<string, string>();
	for (const track of [...tracks].sort((a, b) => a.startMs - b.startMs)) {
		if (!heads.has(trackGroupId(track))) heads.set(trackGroupId(track), track.id);
	}
	return new Map(
		collapseTracksToPills(tracks).map((pill) => [heads.get(trackGroupId(pill)) ?? pill.id, pill]),
	);
}

/** Drop every fragment of a track, and its asset when nothing else needs it.
 *
 *  An imported audio asset is only ever reachable through its track — audio is
 *  filtered out of the clip lists, so it never becomes a clip — so a deleted
 *  track orphans it, and it would otherwise linger in the document forever,
 *  invisible in every asset list (issue #350). */
export function removeAudioTrack(doc: AxcutDocument, trackId: string): AxcutDocument {
	const doomed = doc.audioTracks.filter((t) => trackGroupId(t) === trackId);
	if (doomed.length === 0) return doc;
	const audioTracks = doc.audioTracks.filter((t) => trackGroupId(t) !== trackId);
	const assetId = doomed[0].assetId;
	const stillReferenced =
		audioTracks.some((t) => t.assetId === assetId) ||
		doc.timeline.clips.some((c) => c.assetId === assetId);
	const assets = stillReferenced ? doc.assets : doc.assets.filter((a) => a.id !== assetId);
	return dropUnusedGeneratedMedia({ ...doc, audioTracks, assets });
}

/**
 * Drop the generated media nothing plays any more.
 *
 * The same rule as the asset drop just above, for the media an inserted word owns. That
 * media is generated FROM the word: exactly one clip or one track plays it, nothing else
 * can want it, and the file is remade from the text on the next save. So when the last
 * thing playing it goes, it goes.
 *
 * It has to live here rather than in the insertion code because the delete the user
 * actually performs is usually not the transcript's: the trash icon on the clip calls
 * `removeClip` and the assistant calls the tool of the same name, neither of which has
 * ever heard of an insertion. Leaving the asset behind left the deleted word in the
 * transcript pane, playing nowhere.
 *
 * Scoped to generated ids on purpose. A recording whose last clip is deleted must stay in
 * the document — "Restore full timeline" has to have something to restore.
 */
export function dropUnusedGeneratedMedia(doc: AxcutDocument): AxcutDocument {
	const played = new Set([
		...doc.timeline.clips.map((c) => c.assetId),
		...doc.audioTracks.map((t) => t.assetId),
	]);
	const dead = (id: string) => isGeneratedAssetId(id) && !played.has(id);
	if (!doc.assets.some((a) => dead(a.id)) && !doc.transcripts.some((t) => dead(t.assetId))) {
		return doc;
	}
	return {
		...doc,
		assets: doc.assets.filter((a) => !dead(a.id)),
		transcripts: doc.transcripts.filter((t) => !dead(t.assetId)),
	};
}

/** Patch the shared payload of every fragment of one track. Payload edits (gain,
 *  mute, loop, offset) must hit ALL fragments or the halves of a split track
 *  disagree; `offsetMs` keeps its per-fragment advance. */
export function patchAudioTrack(
	doc: AxcutDocument,
	trackId: string,
	patch: Partial<
		Pick<AxcutAudioTrack, "gainDb" | "muted" | "loop" | "fadeInMs" | "fadeOutMs" | "normalization">
	> & {
		offsetMs?: number;
	},
): AxcutDocument {
	const fragments = doc.audioTracks.filter((t) => trackGroupId(t) === trackId);
	if (fragments.length === 0) return doc;
	const ordered = [...fragments].sort((a, b) => a.startMs - b.startMs);
	const baseOffset = ordered[0].offsetMs;
	const last = ordered[ordered.length - 1].id;
	return {
		...doc,
		audioTracks: doc.audioTracks.map((t) => {
			if (trackGroupId(t) !== trackId) return t;
			const isFirst = t.id === ordered[0].id;
			const isLast = t.id === last;
			return {
				...t,
				...(patch.gainDb === undefined ? {} : { gainDb: patch.gainDb }),
				...(patch.normalization === undefined ? {} : { normalization: patch.normalization }),
				...(patch.muted === undefined ? {} : { muted: patch.muted }),
				...(patch.loop === undefined ? {} : { loop: patch.loop }),
				// Fades live on the outer edges; an interior fragment keeps none.
				...(patch.fadeInMs === undefined ? {} : { fadeInMs: isFirst ? patch.fadeInMs : 0 }),
				...(patch.fadeOutMs === undefined ? {} : { fadeOutMs: isLast ? patch.fadeOutMs : 0 }),
				// Shift the whole track by the delta so each fragment keeps the
				// advance that makes it continuous with its predecessor.
				...(patch.offsetMs === undefined
					? {}
					: { offsetMs: Math.max(0, t.offsetMs + (patch.offsetMs - baseOffset)) }),
			};
		}),
	};
}

/**
 * Longest fade a track is given, by the inspector and the agent alike. Past a few seconds a fade
 * stops reading as a fade and starts reading as a level change, and the track's own span caps it
 * anyway (`resolveFadeSecs` reduces one that does not fit).
 */
export const AUDIO_FADE_MAX_MS = 5000;

/**
 * Fade lengths in seconds, reduced to fit inside `spanSec`.
 *
 * Fades that do not fit share the span in proportion rather than being clamped
 * independently: clamping each to the span first would turn an asymmetric pair
 * into a symmetric one, losing the shape the user asked for. An unreduced
 * fade-in longer than the span is worse than cosmetic — it holds the gain at
 * zero for the whole track.
 *
 * Mirrored by `resolve_fade_samples` in `crates/compositor/src/audio.rs`; the
 * preview reads this one, the render reads that one, and they must agree.
 */
export function resolveFadeSecs(
	fadeInMs: number,
	fadeOutMs: number,
	spanSec: number,
): { fadeInSec: number; fadeOutSec: number } {
	const fadeInSec = Math.max(0, fadeInMs / 1000);
	const fadeOutSec = Math.max(0, fadeOutMs / 1000);
	const total = fadeInSec + fadeOutSec;
	if (total <= spanSec) return { fadeInSec, fadeOutSec };
	const scale = Math.max(0, spanSec) / total;
	return { fadeInSec: fadeInSec * scale, fadeOutSec: fadeOutSec * scale };
}

/**
 * Assign each track a ROW in the audio lane, so two tracks that overlap in time
 * never sit on top of each other.
 *
 * Greedy first-fit over tracks in start order: a track takes the topmost row
 * whose last occupant has already finished, and opens a new row only when every
 * existing one is still busy. Tracks that do not overlap therefore keep sharing
 * one row — the lane stays a single line for the common case, and grows only as
 * far as the actual overlap demands.
 *
 * Stacking is the whole point: a lane that draws every track at the same height
 * turns three voiceovers into one illegible pile where the user cannot tell
 * which pill they are about to drag.
 *
 * Returns the row index per track id, plus how many rows the lane needs.
 */
/**
 * The rest of the tape a pill is a window onto: where the file's own content still
 * sits to the left and right of it, in timeline seconds.
 *
 * An audio pill is the only timeline object that edits media you cannot see. Every
 * other pill holds a value over a span, and a clip's crop produces a clip that is
 * right there on screen; resizing an audio pill crops an invisible file, and nothing
 * said where in that file the edges had landed. The edges already stop at the
 * content (see the `lowerLeft` / `maxEnd` clamps in the lane drag) — this is what
 * makes the stop legible before you hit it.
 *
 * Clamped to the programme, so the element stays bounded however long the file is:
 * a four-minute bed under a five-second view would otherwise ask for a box tens of
 * screens wide. Returns null when there is nothing to show — no known duration (a
 * failed probe must never draw a bound it cannot measure), or a file no longer than
 * the window onto it.
 */
export function audioGhostExtent(
	offsetSec: number,
	spanSec: number,
	durationSec: number | null | undefined,
	pillStartT: number,
	pillEndT: number,
	totalT: number,
): { startT: number; endT: number; sourceStartSec: number; sourceEndSec: number } | null {
	if (durationSec == null || !(durationSec > 0)) return null;
	const startT = Math.max(0, pillStartT - Math.max(0, offsetSec));
	const endT = Math.min(totalT, pillEndT + Math.max(0, durationSec - (offsetSec + spanSec)));
	if (endT - startT <= pillEndT - pillStartT + 1e-6) return null;
	return {
		startT,
		endT,
		sourceStartSec: offsetSec - (pillStartT - startT),
		sourceEndSec: offsetSec + (endT - pillStartT),
	};
}

/**
 * Slip: slide the media under a pill whose span does not move.
 *
 * The gesture the ghost makes necessary rather than optional. An edge drag sets the
 * in-point at TIMELINE scale, which is unusable the moment the file is much longer
 * than the region it fills — reaching 3:00 inside a four-minute bed on a five-second
 * view means dragging three minutes of ruler. Slip separates the two questions a
 * pill conflates: *where it plays* (the span) and *what plays* (`offsetMs`).
 *
 * The RATE is the caller's business, not this function's — it takes a delta already
 * in source ms, because the timeline's own scale is the wrong one here and that is
 * the whole point. What belongs here is the clamp: an offset outside
 * `[0, duration - span]` windows past one end of the file, which is silence nobody
 * asked for.
 *
 * Returns null when there is nothing to slip, on the same two conditions the ghost
 * refuses on.
 */
export function slipAudioOffsetMs(
	offsetMs: number,
	spanMs: number,
	durationSec: number | null | undefined,
	deltaMs: number,
): number | null {
	if (durationSec == null || !(durationSec > 0)) return null;
	const slackMs = durationSec * 1000 - spanMs;
	if (!(slackMs > 0)) return null;
	return Math.round(Math.min(slackMs, Math.max(0, offsetMs + deltaMs)));
}

/** The document's user-visible pills of one kind, in ruler order. */
export function audioLanePills(
	tracks: AxcutAudioTrack[],
	kind: AxcutAudioTrack["kind"],
): AxcutAudioTrack[] {
	return collapseTracksToPills(tracks)
		.filter((pill) => pill.kind === kind)
		.sort((a, b) => a.startMs - b.startMs);
}

/**
 * The first head at or after `headMs` where a `spanMs` pill fits between its neighbours.
 *
 * For CREATING one. Two takes recorded from the same playhead used to land on top of each
 * other, which is what forced a second voiceover row into existence; the later one now
 * queues behind the first instead.
 */
export function firstFreeHeadMs(
	pills: Array<{ startMs: number; endMs: number }>,
	headMs: number,
	spanMs: number,
): number {
	let head = Math.max(0, headMs);
	for (const pill of [...pills].sort((a, b) => a.startMs - b.startMs)) {
		if (pill.endMs <= head) continue;
		if (pill.startMs >= head + spanMs) break; // it fits in front of this one
		head = pill.endMs;
	}
	return head;
}

/**
 * Lay a pill down in the document, clamped so its own kind keeps ONE row (issue #560).
 *
 * The single door every writer goes through. There were seven hand-rolled
 * `[...others, ...fragments]` splices before this, and each one was a way to end up with
 * two voiceover rows — which is what made the transcript tab's lane switch incoherent:
 * "the voiceover" has to name one thing.
 *
 * The mode is the gesture, and each resolves an overlap differently:
 *   - "resize" stops the dragged EDGE at the neighbour, keeping the head still.
 *   - "resize-start" trims the head while retaining an automatically clipped tail.
 *   - "move" keeps the DURATION and parks the pill against the wall. A take must never be
 *     silently cropped because it was dragged somewhere crowded.
 *   - "create" queues behind whatever is already there.
 *
 * Deliberately NOT `regionIdentityKey`: `assetId` is in `NON_IDENTITY_FIELDS`, so two
 * different voiceover files with matching payload hash the same and would MERGE into one
 * pill — silently splicing two takes together.
 *
 * Only same-kind pills clamp. A voiceover over a music bed is the normal case.
 */
export function placeAudioTrackInDocument(
	doc: AxcutDocument,
	pill: AxcutAudioTrack,
	makeId: () => string,
	mode: "move" | "resize" | "resize-start" | "create",
): AxcutDocument {
	const groupId = trackGroupId(pill);
	const lane = audioLanePills(doc.audioTracks, pill.kind);
	const others = lane
		.filter((other) => trackGroupId(other) !== groupId)
		.map((other) => ({
			...other,
			endMs: other.endMs + (other.kind === "music" ? (other.endOverflowMs ?? 0) : 0),
		}));
	const overflowMs = mode !== "resize" && pill.kind === "music" ? (pill.endOverflowMs ?? 0) : 0;
	const spanMs = Math.max(0, pill.endMs - pill.startMs) + overflowMs;

	let startMs = pill.startMs;
	let endMs = pill.endMs + overflowMs;
	if (mode === "create") {
		startMs = firstFreeHeadMs(others, pill.startMs, spanMs);
		endMs = startMs + spanMs;
	} else if (mode === "move") {
		startMs = firstFreeHeadMs(others, pill.startMs, spanMs);
		endMs = startMs + spanMs;
	} else {
		// Where the pill sat before the edit is what says which side of a neighbour it is on.
		const before = lane.find((other) => trackGroupId(other) === groupId) ?? pill;
		const clamped = clampSpanAgainstNeighbours(
			{ start: startMs, end: endMs },
			others.map((other) => ({ start: other.startMs, end: other.endMs })),
			{
				start: before.startMs,
				end: before.endMs + (before.kind === "music" ? (before.endOverflowMs ?? 0) : 0),
			},
		);
		startMs = clamped.start;
		endMs = clamped.end;
	}

	const placed = { ...pill, startMs, endMs, endOverflowMs: undefined };
	const fragments = anchorAudioTrackFragments(placed, doc.timeline.clips, makeId);
	if (fragments.length === 0) return doc;
	const kept = doc.audioTracks.filter((track) => trackGroupId(track) !== groupId);
	return { ...doc, audioTracks: [...kept, ...fragments] };
}

/**
 * Push any same-kind pill whose head fell inside its predecessor forward to that
 * predecessor's end, so each kind is back to one row.
 *
 * REPAIR, not refusal. The generic region pipeline re-derives audio spans with no audio
 * code running — a clip reorder or a removed clip can slide two disjoint takes into
 * overlap — and a schema refine there would surface as a thrown save and a "failed to
 * save" toast on an ordinary clip drag, and would make existing documents unloadable.
 *
 * Deterministic, order-preserving and idempotent. It cannot lose audio: a pill pushed
 * past the end of the programme still plays, because removal is defined by trims and
 * gaps only and the projection is the identity out there.
 */
export function separateAudioLanes(tracks: AxcutAudioTrack[]): AxcutAudioTrack[] {
	const shift = new Map<string, number>();
	for (const kind of ["voiceover", "music"] as const) {
		let cursor = Number.NEGATIVE_INFINITY;
		for (const pill of audioLanePills(tracks, kind)) {
			const spanMs =
				Math.max(0, pill.endMs - pill.startMs) +
				(pill.kind === "music" ? (pill.endOverflowMs ?? 0) : 0);
			const startMs = Math.max(pill.startMs, cursor);
			if (startMs !== pill.startMs) shift.set(trackGroupId(pill), startMs - pill.startMs);
			cursor = startMs + spanMs;
		}
	}
	if (shift.size === 0) return tracks;
	return tracks.map((track) => {
		const by = shift.get(trackGroupId(track));
		return by === undefined
			? track
			: { ...track, startMs: track.startMs + by, endMs: track.endMs + by };
	});
}

export function packAudioTrackRows(tracks: Array<{ id: string; startMs: number; endMs: number }>): {
	rowOf: Map<string, number>;
	rowCount: number;
} {
	const ordered = [...tracks].sort((a, b) => a.startMs - b.startMs || a.endMs - b.endMs);
	// The end of the last track placed in each row, in the same index order.
	const rowEnds: number[] = [];
	const rowOf = new Map<string, number>();
	for (const track of ordered) {
		let row = rowEnds.findIndex((end) => end <= track.startMs);
		if (row === -1) {
			row = rowEnds.length;
			rowEnds.push(track.endMs);
		} else {
			rowEnds[row] = track.endMs;
		}
		rowOf.set(track.id, row);
	}
	return { rowOf, rowCount: Math.max(1, rowEnds.length) };
}

export const AUDIO_ROW_HEIGHT_PX = 26;
export const AUDIO_ROW_GAP_PX = 3;
export const AUDIO_LANE_PAD_PX = 3;
export const AUDIO_ROW_EXPANSION_PX = AUDIO_ROW_HEIGHT_PX + AUDIO_ROW_GAP_PX;

/**
 * Compute the total stacked rows required to render the project's audio tracks,
 * mirroring V4Timeline's packing logic (separating voiceovers and background music).
 */
export function computeAudioRowCount(tracks: AxcutAudioTrack[]): number {
	const pills = collapseTracksToPills(tracks);
	const voice = pills.filter((p) => p.kind === "voiceover");
	const music = pills.filter((p) => p.kind !== "voiceover");
	const voiceRows = packAudioTrackRows(voice);
	const musicRows = packAudioTrackRows(music);
	const base = voice.length > 0 ? voiceRows.rowCount : 0;
	return Math.max(1, base + (music.length > 0 ? musicRows.rowCount : 0));
}
