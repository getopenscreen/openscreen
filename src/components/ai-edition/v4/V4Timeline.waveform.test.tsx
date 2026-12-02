// @vitest-environment jsdom
//
// The output-gain slider is the only audio setting this editor still has, and it survived
// review precisely because it is exactly reproducible: the same `10 ** (dB / 20)` scalar
// drives a GainNode in the preview and a per-sample multiply in `finish_audio`. The timeline
// waveform is the only place that claim is VISIBLE, so these tests pin it there.
//
// The export's half of the same claim lives in crates/compositor/src/audio.rs
// (`output_trim_is_the_same_scalar_the_preview_applies` and
// `output_is_clipped_to_full_scale_and_keeps_its_length`). Together they are what makes
// "the waveform shows what you will hear" checkable rather than asserted.
import "@testing-library/jest-dom";
import { fireEvent, render } from "@testing-library/react";
import { beforeAll, describe, expect, it, vi } from "vitest";

const VIEWPORT_PX = 900;
const CLIP_SEC = 10;
const BLOCKS = 200;
/** 900 px over 10 s asks for 320 samples at 2-4 px each; the mock has 200 blocks, one each. */
const BAR_COUNT = 200;

const LOUD = 0.5;
const QUIET = 0.1;

/** `[min, max]` per peak block, `amp(block)` either side of zero. */
function peaksOf(blocks: number, amp: (block: number) => number): Float32Array {
	const peaks = new Float32Array(blocks * 2);
	for (let b = 0; b < blocks; b++) {
		peaks[b * 2] = -amp(b);
		peaks[b * 2 + 1] = amp(b);
	}
	return peaks;
}

vi.mock("@/contexts/I18nContext", () => ({
	useScopedT: () => (key: string) => key,
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), info: vi.fn(), success: vi.fn() } }));

// Peaks are the SOURCE file's amplitude and never carry the gain — they are disk-cached
// under path+size+mtime, so putting gain in them would be a cache-key redesign for what is
// a scalar multiply. The first half of the recording is loud, the second half quiet, which
// is what lets one render distinguish "scaled" from "clamped".
const loudThenQuiet = peaksOf(BLOCKS, (b) => (b < BLOCKS / 2 ? LOUD : QUIET));
let mockPeaks = loudThenQuiet;
vi.mock("@/hooks/useAudioPeaks", () => ({ useAudioPeaks: () => mockPeaks }));

let gainDb = 0;
vi.mock("@/lib/ai-edition/store/useEditorSettings", () => ({
	useEditorSettings: () => ({
		settings: { audioGainDb: gainDb },
		hasDocument: true,
		set: vi.fn(),
		setLive: vi.fn(),
		commit: vi.fn(),
	}),
}));

import { ShortcutsProvider } from "@/contexts/ShortcutsContext";
import type { useTimeline } from "@/lib/ai-edition/store/useTimeline";
import { V4Timeline } from "./V4Timeline";

beforeAll(() => {
	globalThis.ResizeObserver = class {
		observe() {
			/* noop */
		}
		unobserve() {
			/* noop */
		}
		disconnect() {
			/* noop */
		}
	} as unknown as typeof ResizeObserver;
	// jsdom reports 0 for every box, which would leave the timeline "unmeasured".
	Object.defineProperty(HTMLElement.prototype, "clientWidth", {
		configurable: true,
		get: () => measuredPx,
	});
	Object.defineProperty(HTMLElement.prototype, "getBoundingClientRect", {
		configurable: true,
		value: () => ({
			x: 0,
			y: 0,
			left: 0,
			top: 0,
			right: VIEWPORT_PX,
			bottom: 100,
			width: VIEWPORT_PX,
			height: 100,
			toJSON() {
				/* unused by the component */
			},
		}),
	});
});

/** The panel's measured width; 0 is the unmeasured first paint. */
let measuredPx = VIEWPORT_PX;
/** Every coordinate pair of the wave's line, as the DOM carries it. */
let lastWavePoints: Array<[number, number]> = [];

/** The wave's height at each sample, left to right, as a percentage of the wave box. */
function renderBars(atGainDb: number): string[] {
	gainDb = atGainDb;
	const wave = renderWave({});
	lastWavePoints = wave.points;
	return wave.heights.map((h) => `${h}%`);
}

/**
 * One clip of a `clipSec` recording over `peaks`, its in-point at `startSec` (on the ruler and
 * in the source alike) and cut in two at `splitSec` if given, zoomed in by `notches` Ctrl+wheel
 * notches around `clientX`, and its waveform as the DOM carries it. The line is a spline THROUGH
 * the samples, so each one is the end point of a curve segment: the pair after the two control
 * points.
 */
function renderWave({
	clipSec = CLIP_SEC,
	startSec = 0,
	splitSec,
	peaks = loudThenQuiet,
	notches = 0,
	clientX = 0,
	viewportPx = VIEWPORT_PX,
}: {
	clipSec?: number;
	startSec?: number;
	splitSec?: number;
	peaks?: Float32Array;
	notches?: number;
	clientX?: number;
	viewportPx?: number;
}) {
	mockPeaks = peaks;
	measuredPx = viewportPx;
	const cuts = splitSec === undefined ? [startSec, clipSec] : [startSec, splitSec, clipSec];
	const tl = {
		// Marks for added words come from the transcript; this project has none.
		transcripts: [],
		clips: cuts.slice(1).map((end, k) => ({
			id: `c${k}`,
			assetId: "a1",
			timelineStartSec: cuts[k] ?? 0,
			timelineEndSec: end,
			sourceStartSec: cuts[k] ?? 0,
			sourceEndSec: end,
		})),
		assets: [{ id: "a1", label: "rec", durationSec: clipSec }],
		annotationRegions: [],
		speedRegions: [],
		cameraFullscreenRegions: [],
		shaderEffectRanges: [],
		shaderEffects: [],
		layoutSegments: [],
		hasDoc: true,
		zoomRegions: [],
		trimRanges: [],
		selection: null,
		multiSelection: [],
		clipSelection: null,
		audioTracks: [],
		selectedAudioTrackId: null,
		selectAudioTrack: vi.fn(),
		clearSelection: vi.fn(),
		selectRegion: vi.fn(),
		selectClip: vi.fn(),
		updateAnnotationSpan: vi.fn(async () => undefined),
		addZoom: vi.fn(async () => undefined),
	};
	const view = render(
		<ShortcutsProvider>
			<V4Timeline
				tl={tl as unknown as ReturnType<typeof useTimeline>}
				videoSources={[{ id: "a1", src: "file:///tmp/rec.mp4", label: "rec" }]}
				setCurrentTime={vi.fn()}
				playing={false}
				onTogglePlay={vi.fn()}
				onEditClip={vi.fn()}
				onAddVoiceover={vi.fn()}
			/>
		</ShortcutsProvider>,
	);
	const tracks = document.querySelector("[class*=tlTracks]") as HTMLElement;
	for (let i = 0; i < notches; i++)
		fireEvent.wheel(tracks, { ctrlKey: true, deltaY: -100, clientX });
	const svg = document.querySelector<SVGSVGElement>('svg[class*="tlWave"]');
	const spans = [...document.querySelectorAll('svg[class*="tlWave"]')].map((el) =>
		Number(el.getAttribute("viewBox")?.split(" ")[2]),
	);
	const d = svg?.querySelector('[class*="tlWaveLine"]')?.getAttribute("d") ?? "";
	const box = {
		viewBox: svg?.getAttribute("viewBox") ?? "",
		left: Number.parseFloat(svg?.style.left ?? ""),
		width: Number.parseFloat(svg?.style.width ?? ""),
	};
	view.unmount();
	const points = [...d.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)].map((m): [number, number] => [
		Number(m[1]),
		Number(m[2]),
	]);
	const onCurve = [points[0], ...points.slice(1).filter((_, i) => i % 3 === 2)];
	return {
		...box,
		spans,
		d,
		points,
		heights: onCurve.map((p) => Math.round(100 - (p?.[1] ?? 100))),
	};
}

describe("ClipWaveform output gain", () => {
	it("draws the source amplitude when the gain is unity", () => {
		const bars = renderBars(0);
		expect(bars).toHaveLength(BAR_COUNT);
		expect(bars[0]).toBe("50%");
		expect(bars[BAR_COUNT - 1]).toBe("10%");
	});

	it("scales quiet bars and flattens loud ones when the gain is boosted", () => {
		// +12 dB is x3.98. The loud half would reach 199% — the number the old code
		// computed and merely hid behind the clip's `overflow` — and pins flat at 100%
		// instead, because `finish_audio` clamps the samples it writes to +/-1. The quiet
		// half is nowhere near full scale, so it just gets louder. That difference between
		// the two halves IS clipping, drawn.
		const bars = renderBars(12);
		expect(bars[0]).toBe("100%");
		expect(bars[BAR_COUNT - 1]).toBe("40%");
		// Smoothed, but never past full scale or under the baseline: the curve stays inside
		// its control points, and those are held inside the box.
		for (const [, y] of lastWavePoints) {
			expect(y).toBeGreaterThanOrEqual(0);
			expect(y).toBeLessThanOrEqual(100);
		}
	});

	it("shrinks the bars when the gain is cut, down to the empty-clip floor", () => {
		// -12 dB is x0.251. The quiet half lands at 2.5%, below the 8% floor that exists so
		// an empty clip still reads as a clip — the floor is not amplitude and is not scaled.
		const bars = renderBars(-12);
		expect(bars[0]).toBe("13%");
		expect(bars[BAR_COUNT - 1]).toBe("8%");
	});
});

describe("ClipWaveform detail follows the zoom (#1628)", () => {
	it("opens up a short pause between two words once zoomed in on it", () => {
		gainDb = 0;
		// A minute of speech at the decoder's 200 blocks a second, silent only for 150 ms
		// at 0.40-0.55 s. The old rule drew it at 150 ms a sample at any zoom.
		const speech = peaksOf(60 * 200, (b) => (b >= 80 && b < 110 ? 0 : LOUD));
		// Zoomed out a sample is 250 ms: the pause shares every one it touches with speech.
		const out = renderWave({ clipSec: 60, peaks: speech });
		expect(Math.min(...out.heights)).toBeGreaterThan(8);
		// Zoomed all the way in at the start, a sample is one block, and the pause comes
		// down to the empty-clip floor: the only silence there is, so it is drawn there.
		const zoomed = renderWave({ clipSec: 60, peaks: speech, notches: 40 });
		expect(Math.min(...zoomed.heights)).toBe(8);
	});

	it("puts only the stretch around the screen into the path", () => {
		gainDb = 0;
		// Two minutes at the full 50x zoom, centred: 2.4 s of a 45000 px wide clip on screen.
		// Silent but for one 5 ms block at exactly 60 s, the middle of the clip.
		const visible = 0.02;
		const wave = renderWave({
			clipSec: 120,
			peaks: peaksOf(24000, (b) => (b === 12000 ? LOUD : 0)),
			notches: 40,
			clientX: VIEWPORT_PX / 2,
		});
		// The line runs exactly over the viewBox's samples...
		const [i0, , span] = wave.viewBox.split(" ").map(Number);
		expect(wave.points[0]?.[0]).toBe(i0);
		expect(wave.points[wave.points.length - 1]?.[0]).toBe(i0 + span);
		expect(wave.heights).toHaveLength(span + 1);
		// ...and the svg puts that block where it is: half way along the clip, within a
		// sample (2-4 px).
		const loudAt = wave.heights.flatMap((h, k) => (h === 50 ? [k] : []));
		expect(loudAt).toHaveLength(1);
		const loudPct = wave.left + ((loudAt[0] ?? 0) / span) * wave.width;
		expect(Math.abs(((loudPct - 50) / 100) * (VIEWPORT_PX / visible))).toBeLessThanOrEqual(4);
		// It covers the 49-51% on screen, at 2-4 px a sample, and stops a few screens out
		// rather than running the ~50 screens the clip spans.
		expect(wave.left).toBeLessThan(50 - visible * 50);
		expect(wave.left + wave.width).toBeGreaterThan(50 + visible * 50);
		const pxPerSample = ((wave.width / 100) * VIEWPORT_PX) / visible / span;
		expect(pxPerSample).toBeGreaterThanOrEqual(2);
		expect(pxPerSample).toBeLessThanOrEqual(4);
		expect(wave.width).toBeLessThan(6 * visible * 100);
	});

	it("moves the svg, not the path, when a trim moves the clip's edge by less than a tile", () => {
		gainDb = 0;
		// Zoomed in on the middle of two minutes, then the in-point trimmed by 50 ms. The
		// samples sit on the recording's clock, so the same ones are drawn; only the svg's
		// place in the (now shorter) box changes.
		const take = {
			clipSec: 120,
			peaks: peaksOf(24000, (b) => (b % 7) / 14),
			notches: 40,
			clientX: VIEWPORT_PX / 2,
		};
		const before = renderWave(take);
		const after = renderWave({ ...take, startSec: 0.05 });
		expect(after.d).toBe(before.d);
		expect(after.left).not.toBe(before.left);
	});

	it("draws each clip over its own samples, not the whole tile it touches", () => {
		gainDb = 0;
		// Two minutes unzoomed is 240 samples, less than one tile; cut in half, each clip
		// owns ~120 of them and may round its ends out by up to 16.
		const wave = renderWave({ clipSec: 120, splitSec: 60, peaks: peaksOf(24000, () => LOUD) });
		expect(wave.spans).toHaveLength(2);
		for (const span of wave.spans) expect(span).toBeLessThanOrEqual(120 + 2 * 16);
	});

	it("keeps the old rule over the whole clip until the panel is measured", () => {
		gainDb = 0;
		// No width to go by: one sample per ~125 ms capped at 400, so 400 for a minute.
		const wave = renderWave({ clipSec: 60, peaks: peaksOf(12000, () => LOUD), viewportPx: 0 });
		expect(wave.heights).toHaveLength(400);
		expect(wave.viewBox).toBe("0 0 399 100");
		expect([wave.left, wave.width]).toEqual([0, 100]);
	});
});
