/**
 * The editor’s scroll position drives one clock. Its three zooms and speed
 * ramp are staged using the app’s controls and cursor sprites from generated.ts.
 * Each interval ends when the next caption and its panel take over.
 */

import { CONTROLS, EFFECTS } from "./generated.ts";

export const BEATS = [
	{ id: "style", from: 0, to: 7.2 },
	{ id: "effects", from: 7.2, to: 10.4 },
	{ id: "cursor", from: 10.4, to: 15.0 },
	{ id: "timeline", from: 15.0, to: 19.6 },
] as const;

export type BeatId = (typeof BEATS)[number]["id"];
const LAST_BEAT = BEATS[BEATS.length - 1];
export const T_TOTAL = LAST_BEAT.to;

/** The floor arrives here — inside the cursor beat, so the acts change under a
 *  caption that is still up rather than across an empty stage. */
const TL_IN = 14.65;

/* ── the floor ────────────────────────────────────────────────────────────── */

/** Pixels per second of footage. Every object on the rail is placed with it and
 *  the rail is translated by it, so the whole timeline is one transform. */
export const K = 90;
/**
 * How much of the take the rail shows, and why it is not a constant.
 *
 * K is pixels per second of footage. Held fixed, the window it opens is the
 * stage's width divided by it — sixteen seconds at 1440, and four at the width
 * of a phone. Four seconds is not a timeline; it is one pill at a time drifting
 * past, and it makes any portrait layout pointless before it is drawn.
 *
 * So the reference is the SPAN, not the scale: sixteen seconds, which is what
 * 1440px at K already gives, and the scale follows from the width. Capped at K
 * so nothing wider than the reference zooms in — a large display keeps showing
 * more of the take rather than the same amount, larger.
 */
export const RAIL_SECONDS = 1440 / K;
export const railScale = (stageWidth: number) => Math.min(K, stageWidth / RAIL_SECONDS);
/** The playhead's x, as a fraction of the stage. */
export const PLAYHEAD = 0.38;

/** The two clips on the track. */
/* The join is 0.13s — about twelve pixels at 90px/s. The design leaves 0.4s,
   which is 36px of floor showing between two takes that are meant to read as
   consecutive on one track. */
export const CLIPS = [
	{ from: -9, to: 13.1, selected: true },
	{ from: 13.23, to: 42, selected: false },
] as const;

/** Three zooms, each with the scene time the wizard places it.
 *
 *  Two decimals, always: the app labels a zoom pill `scale.toFixed(2) + "×"`
 *  (V4Timeline.tsx), so "1.5×" and "2×" are strings it never renders — the same
 *  class of tell as a hand-typed cursor-size value. */
export const ZOOMS = [
	{ from: 12.6, to: 13.7, label: "1.50×", scale: 1.5, placedAt: 16.15, origin: "52% 58%" },
	{ from: 16.25, to: 17.15, label: "1.80×", scale: 1.8, placedAt: 16.35, origin: "52% 58%" },
	{ from: 17.6, to: 18.45, label: "2.00×", scale: 2, placedAt: 16.55, origin: "36% 30%" },
] as const;

/** The speed ramp, and the window over which the footage clock runs 2.2x. */
export const SPEED = { from: 18.6, to: 20.6, placedAt: 18.25, rate: 2.2, label: "2.2×" } as const;

/* ── the footage ──────────────────────────────────────────────────────────── */

/**
 * The footage clock.
 *
 * It is not the scene clock. While the playhead crosses the speed region the
 * recording runs at 2.2x, and after it the footage is permanently 2.4s ahead —
 * which is exactly what a speed ramp does to everything downstream of it, and
 * the reason the picture and the rail cannot share one number.
 */
export const footageTime = (t: number) =>
	t < SPEED.from
		? t
		: t < SPEED.to
			? SPEED.from + (t - SPEED.from) * SPEED.rate
			: t + (SPEED.to - SPEED.from) * (SPEED.rate - 1);

/** Clicks in the recording, for the recorded pointer's bounce. */
const FOOTAGE_CLICKS = [8.2, 11.6, 15.1, 16.5, 17.9];
/** Clicks the reader makes on the editor, for the demonstration pointer's. */
const UI_CLICKS = [2.0, 3.95, 5.8, 7.95, 12.7, 16.08, 18.25];

/**
 * Click bounce, at parity with the renderer's own `cursor.rs`: the press is a
 * half-sine down to 50% over the first 38% of the window, and the release a
 * sine back up through 132%. Without it a pointer that never flinches reads as
 * a sprite being dragged rather than something clicking.
 */
function bounce(t: number, win: number, clicks: number[]): number {
	let last = -1;
	for (const c of clicks) {
		if (c <= t) last = c;
		else break;
	}
	if (last < 0) return 1;
	const e = (t - last) / win;
	if (e >= 1) return 1;
	return e < 0.38
		? 1 - Math.sin((e / 0.38) * Math.PI) * 0.5
		: 1 + Math.sin(((e - 0.38) / 0.62) * Math.PI) * 0.32;
}

/**
 * The recorded pointer's path, on the footage clock.
 *
 * A keyframe is either a place in the frame — percentages, so no pixel is baked
 * in — or the NAME of something in it, matched against `[data-shot]` and
 * resolved by the driver against what that thing actually measures.
 *
 * The names are the point. Coordinates copied from the design describe the
 * design's frame, not ours: our padding comes off the vendored document, so the
 * recorded window sits somewhere else, and the pointer parked outside the very
 * window it had just clicked. A name cannot drift, because whatever moves the
 * window moves the answer with it.
 *
 * The wandering between clicks stays in coordinates. It is not aimed at
 * anything, so there is nothing for it to name.
 */
export type ShotKey =
	| readonly [at: number, x: number, y: number]
	| readonly [at: number, on: string, fx: number, fy: number];

export const SHOT_PATH: readonly ShotKey[] = [
	[0.8, 38, 60],
	[3.5, 52, 55],
	[6.4, 46, 50],
	/* Follow the call to action as the page scrolls. */
	[7.4, "cta", 0.5, 0.5],
	[8.9, "cta", 0.5, 0.5],
	[10.5, 52, 58],
	[11.2, 46, 64],
	[12.3, 46, 64],
	[13.8, 50, 60],
	[14.6, 44, 62],
	[15.5, 44, 62],
	/* The button it is about to press. */
	[15.9, "app-go", 0.5, 0.5],
	[16.9, "app-go", 0.5, 0.5],
	/* On the window's own title bar, a fifth of the way along it — where a hand
	   goes to move a window. Named, so the padding can move the window without
	   taking the pointer off it. */
	[17.4, "app-bar", 0.2, 0.5],
	[18.3, "app-bar", 0.2, 0.5],
	[19.2, 35, 68],
	[20.2, 58, 58],
	[21.3, 34.5, 49],
];

const PAGE_PATH: number[][] = [
	[0, 0],
	[5.5, 0],
	[6.6, -6],
	[8.4, -6],
	[9.6, -26],
	[12.8, -26],
	[13.6, -40],
	[18.8, -40],
	[20.3, -62],
];

/* ── interpolation ────────────────────────────────────────────────────────── */

function kf(t: number, points: readonly number[][]): number[] {
	if (t <= points[0][0]) return points[0].slice(1);
	for (let i = 1; i < points.length; i++) {
		if (t <= points[i][0]) {
			const a = points[i - 1];
			const b = points[i];
			const k = (t - a[0]) / (b[0] - a[0]);
			return a.slice(1).map((v, j) => v + (b[j + 1] - v) * k);
		}
	}
	return points[points.length - 1].slice(1);
}

const clamp01 = (v: number) => (v < 0 ? 0 : v > 1 ? 1 : v);

/** Smoothstep. Used only where a value is held at both ends — a ramp that
 *  starts and stops is the one place linear reads as mechanical. */
const ease = (v: number) => {
	const k = clamp01(v);
	return k * k * (3 - 2 * k);
};

/* ── sub-beat moments ─────────────────────────────────────────────────────── */

/** The three background picks. The cursor beat picks no pack: the app ships
 *  only the default one, so the recorded pointer wears it for the whole take. */
const BG_PICKS = [2.0, 3.95, 5.8];

export const WALLPAPER_COUNT_SHOWN = 11;

/* ── the frame ────────────────────────────────────────────────────────────── */

export interface Frame {
	t: number;
	beat: BeatId;
	/** 0 before the floor arrives, 1 after. */
	tl: number;
	/** The footage clock, which the speed ramp pushes ahead of `t`. */
	tf: number;
	/** Which wallpaper is selected, 0-3. */
	bg: number;
	/** `paddingFit`, by the app's formula, and what the slider reads. */
	fit: number;
	padding: number;
	paddingPct: number;
	/** Uniform scale on the recorded window — v4 scales the frame rather than
	 *  insetting it, so the page's internal layout never reflows. */
	frameScale: number;
	/** The recorded app window's entrance, 0-1. */
	winVis: number;
	cursorSize: number;
	cursorSizePct: number;
	/** The size drag as 0-1, which is what the recorded cursor scales on. */
	cursorSizeU: number;
	zoom: number;
	zoomOrigin: string;
	zoomLabel: string;
	zoomActive: number;
	shotBounce: number;
	uiBounce: number;
	pageY: number;
	/** How many of the three zooms the wizard has placed, and whether the speed
	 *  region is down. */
	zoomsPlaced: number;
	speedPlaced: number;
	panel: number;
	palette: number;
	wand: number;
	comment: number;
}

export function frameAt(p: number): Frame {
	const t = clamp01(p) * T_TOTAL;
	const tf = footageTime(t);

	// Keep the palette and its caption visible at the exact end of the sticky range.
	const beat = (BEATS.find((b) => t < b.to) ?? LAST_BEAT).id;
	// A ramp, not a switch.
	//
	// This used to be 0/1 with a 0.75s CSS transition doing the easing, and that
	// is a scroll-driven value being animated by a clock that is not the scroll:
	// the floor chased a target it only reached long after `--tl` had settled, so
	// it sat ~16px below its own `bottom: 0` and cut the bottom off the clips.
	// Easing the value here instead means every rule that reads `--tl` — the
	// floor, the panel's top and height, the composite's box — moves together and
	// lands exactly.
	//
	// Spread the timeline entrance over several wheel increments.
	const tl = ease(clamp01((t - TL_IN) / 1.5));

	const bg = BG_PICKS.reduce((n, at) => (t >= at ? n + 1 : n), 0);

	// Padding starts wide — the backgrounds have to be visible for the beat that
	// is about them — and comes down once, slowly, during the Effects beat.
	const padU = 1 - clamp01((t - 7.95) / 1.05);
	const padding = Math.round(30 + padU * 55);
	const fit = Math.min(
		1,
		Math.max(EFFECTS.paddingFitMin, 1 - (padding / 100) * EFFECTS.paddingFitFactor),
	);

	const sizeU = clamp01((t - 12.7) / 0.5);
	// In the app's own units, over SETTING_BOUNDS (1.5–6): a drag from 3 to 5.
	const cursorSize = 3 + sizeU * 2;

	const live = ZOOMS.slice(1).find((z) => t >= z.from && t <= z.to);
	const zoomsPlaced = ZOOMS.filter((z) => t >= z.placedAt).length;

	const [pageY] = kf(tf, PAGE_PATH);

	const paletteOn = beat === "timeline";

	return {
		t,
		beat,
		tl,
		tf,
		bg,
		fit,
		padding,
		paddingPct:
			((padding - CONTROLS.padding.min) / (CONTROLS.padding.max - CONTROLS.padding.min)) * 100,
		frameScale: 1 - padU * 0.36,
		/* The window opens and shuts on the footage clock, so it rides the speed
		   ramp with everything else in the recording. Here and not in the
		   stylesheet, because the pointer has to aim at a window this scales: it
		   is the third transform between a named target and the frame, after the
		   page's scroll and the padding. The `* 8` IS the ease — nothing may
		   transition on top of it. */
		winVis: Math.min(clamp01((tf - 15.25) * 8), clamp01((17.95 - tf) * 8)),
		cursorSize,
		cursorSizeU: sizeU,
		cursorSizePct:
			((cursorSize - CONTROLS.cursorSize.min) /
				(CONTROLS.cursorSize.max - CONTROLS.cursorSize.min)) *
			100,
		zoom: live ? live.scale : 1,
		zoomOrigin: live ? live.origin : "52% 58%",
		zoomLabel: live ? live.label : ZOOMS[1].label,
		zoomActive: live ? 1 : 0,
		shotBounce: bounce(tf, 0.32, FOOTAGE_CLICKS),
		uiBounce: bounce(t, 0.42, UI_CLICKS),
		pageY,
		zoomsPlaced,
		speedPlaced: t >= SPEED.placedAt ? 1 : 0,
		panel: paletteOn ? 0 : 1,
		palette: paletteOn ? 1 : 0,
		wand: t >= 15.0 && t < 17.0 && t >= 15.0 + (17.0 - 15.0) * 0.54 ? 1 : 0,
		comment: t >= 17.3 && t < 19.2 && t >= 17.3 + (19.2 - 17.3) * 0.5 ? 1 : 0,
	};
}
