// @vitest-environment jsdom
// "Remove all silences" cuts every [silence] pill still in the film as ONE edit, the same
// spans clicking each pill would cut, and leaves pills that are already cut alone.

import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type {
	AxcutAsset,
	AxcutClip,
	AxcutTranscript,
	AxcutTrimRange,
} from "@/lib/ai-edition/schema";
import { type TimelineSpanCut, TranscriptPane } from "./RightPanes";

vi.mock("@/native/client", () => ({
	nativeBridgeClient: { aiEdition: {} },
}));

vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));

const ASSET: AxcutAsset = {
	id: "rec",
	kind: "video",
	label: "rec",
	originalPath: "/rec.mp4",
	durationSec: 6,
	cameraTrack: null,
};

const CLIP: AxcutClip = {
	id: "clip_1",
	assetId: "rec",
	sourceStartSec: 0,
	sourceEndSec: 6,
	timelineStartSec: 0,
	timelineEndSec: 6,
	wordRefs: [],
	origin: "user",
	reason: "",
};

// Silences at 1–3 (between the words) and 4–6 (after the last one).
const TRANSCRIPT: AxcutTranscript = {
	assetId: "rec",
	language: "en",
	segments: [],
	words: [
		{ id: "w1", segmentId: "s", startSec: 0, endSec: 1, text: "Hello" },
		{ id: "w2", segmentId: "s", startSec: 3, endSec: 4, text: "World" },
	],
};

function renderPane(
	trimRanges: AxcutTrimRange[],
	onTrimTimelineSpans?: (spans: TimelineSpanCut[]) => void,
	onTrimTimelineSpan = vi.fn(),
) {
	render(
		<I18nProvider>
			<TranscriptPane
				clips={[CLIP]}
				audioTracks={[]}
				transcripts={[TRANSCRIPT]}
				assets={[ASSET]}
				trimRanges={trimRanges}
				busyAssetIds={[]}
				onSeek={vi.fn()}
				onTrimTimelineSpan={onTrimTimelineSpan}
				onTrimTimelineSpans={onTrimTimelineSpans}
				onRemoveTrimRanges={vi.fn()}
				onSetWordText={vi.fn()}
				onInsertWord={vi.fn()}
				onRemoveWords={vi.fn()}
				onTranscribe={vi.fn()}
				canTranscribe
				isTranscribing={false}
			/>
		</I18nProvider>,
	);
	return screen.getByTestId("transcript-remove-all-silences");
}

const spansOf = (cuts: TimelineSpanCut[]) => cuts.map((c) => [c.startSec, c.endSec]);

afterEach(() => {
	cleanup();
});

describe("remove all silences", () => {
	it("cuts every silence in one batch", () => {
		const onTrimTimelineSpans = vi.fn();
		const button = renderPane([], onTrimTimelineSpans);
		expect(button).toHaveTextContent("Remove all silences (2)");
		fireEvent.click(button);
		expect(onTrimTimelineSpans).toHaveBeenCalledTimes(1);
		expect(spansOf(onTrimTimelineSpans.mock.calls[0][0])).toEqual([
			[1, 3],
			[4, 6],
		]);
	});

	it("skips a silence that is already cut", () => {
		const onTrimTimelineSpans = vi.fn();
		const button = renderPane(
			[
				{
					id: "trim_1",
					assetId: "rec",
					clipId: "clip_1",
					startSec: 1,
					endSec: 3,
					reason: "",
					origin: "user",
				},
			],
			onTrimTimelineSpans,
		);
		fireEvent.click(button);
		expect(spansOf(onTrimTimelineSpans.mock.calls[0][0])).toEqual([[4, 6]]);
	});

	it("falls back to one cut per silence without a batch handler", () => {
		const onTrimTimelineSpan = vi.fn();
		fireEvent.click(renderPane([], undefined, onTrimTimelineSpan));
		expect(onTrimTimelineSpan).toHaveBeenCalledTimes(2);
	});
});
