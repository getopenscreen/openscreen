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
import { render } from "@testing-library/react";
import { beforeAll, describe, expect, it, vi } from "vitest";

const VIEWPORT_PX = 900;
const CLIP_SEC = 10;
/** Peak blocks the mocked recording carries. */
const PEAK_BLOCKS = 200;
/** The 10s clip fills the 900px viewport (90 px/s, built at 128), which asks for one
 *  sample per 3px — more than the peaks hold, so it draws one sample per block. */
const BAR_COUNT = PEAK_BLOCKS;

const LOUD = 0.5;
const QUIET = 0.1;

vi.mock("@/contexts/I18nContext", () => ({
	useScopedT: () => (key: string) => key,
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), info: vi.fn(), success: vi.fn() } }));

// Peaks are the SOURCE file's amplitude and never carry the gain — they are disk-cached
// under path+size+mtime, so putting gain in them would be a cache-key redesign for what is
// a scalar multiply. The first half of the recording is loud, the second half quiet, which
// is what lets one render distinguish "scaled" from "clamped".
vi.mock("@/hooks/useAudioPeaks", () => ({
	useAudioPeaks: () => {
		const blocks = PEAK_BLOCKS;
		const peaks = new Float32Array(blocks * 2);
		for (let b = 0; b < blocks; b++) {
			const amp = b < blocks / 2 ? LOUD : QUIET;
			peaks[b * 2] = -amp;
			peaks[b * 2 + 1] = amp;
		}
		return peaks;
	},
}));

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
import { V4Timeline, waveformDetailScale, waveformSampleCount } from "./V4Timeline";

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
		get: () => VIEWPORT_PX,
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

/** Every coordinate pair of the wave's line, as the DOM carries it. */
let lastWavePoints: Array<[number, number]> = [];

/**
 * The wave's height at each sample, left to right, as a percentage of the wave box. The line
 * is a spline THROUGH the samples, so each one is the end point of a curve segment: the pair
 * after the segment's two control points.
 */
function renderBars(atGainDb: number): string[] {
	gainDb = atGainDb;
	const tl = {
		// Marks for added words come from the transcript; this project has none.
		transcripts: [],
		clips: [
			{
				id: "c0",
				assetId: "a1",
				timelineStartSec: 0,
				timelineEndSec: CLIP_SEC,
				sourceStartSec: 0,
				sourceEndSec: CLIP_SEC,
			},
		],
		assets: [{ id: "a1", label: "rec", durationSec: CLIP_SEC }],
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
	const d = document.querySelector('[class*="tlWaveLine"]')?.getAttribute("d") ?? "";
	view.unmount();
	lastWavePoints = [...d.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)].map((m) => [
		Number(m[1]),
		Number(m[2]),
	]);
	const onCurve = [lastWavePoints[0], ...lastWavePoints.slice(1).filter((_, i) => i % 3 === 2)];
	return onCurve.map((point) => `${Math.round(100 - (point?.[1] ?? 100))}%`);
}

describe("ClipWaveform detail follows the zoom (issue #1628)", () => {
	it("buckets the scale to powers of two, rounding up, and 0 while unmeasured", () => {
		expect(waveformDetailScale(0)).toBe(0);
		expect(waveformDetailScale(Number.NaN)).toBe(0);
		expect(waveformDetailScale(90)).toBe(128);
		expect(waveformDetailScale(128)).toBe(128);
		expect(waveformDetailScale(0.3)).toBe(0.5);
	});

	it("keeps the zoom-independent rule while unmeasured or zoomed out", () => {
		expect(waveformSampleCount(10, 0, 2000)).toBe(80);
		// 30 minutes squeezed into ~900px: fewer pixels than the old rule's 400 samples.
		expect(waveformSampleCount(1800, 0.5, 24_000)).toBe(400);
	});

	it("adds samples as the clip widens on screen, up to the peaks' own resolution", () => {
		// 10s at 64 px/s is 640px: one sample per 3px.
		expect(waveformSampleCount(10, 64, 2000)).toBe(213);
		expect(waveformSampleCount(10, 256, 2000)).toBe(853);
		// Never finer than the peak data holds.
		expect(waveformSampleCount(10, 1024, 2000)).toBe(2000);
		// And never an unbounded path, however deep the zoom.
		expect(waveformSampleCount(600, 1024, 24_000)).toBe(4000);
	});
});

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
