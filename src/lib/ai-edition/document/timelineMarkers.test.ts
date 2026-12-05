import { describe, expect, it } from "vitest";

import type { AxcutClip, AxcutDocument, AxcutTrimRange } from "../schema";
import { projectTimelineMarkers, readTimelineMarkers } from "./timeline";

function docWith(legacy: Record<string, unknown> | null): Pick<AxcutDocument, "legacyEditor"> {
	return { legacyEditor: legacy } as Pick<AxcutDocument, "legacyEditor">;
}

describe("readTimelineMarkers", () => {
	it("returns an empty list when the envelope has none", () => {
		expect(readTimelineMarkers(docWith(null))).toEqual([]);
		expect(readTimelineMarkers(docWith({}))).toEqual([]);
		expect(readTimelineMarkers(docWith({ timelineMarkers: "nope" }))).toEqual([]);
	});

	it("keeps finite non-negative markers in stored order", () => {
		const doc = docWith({ timelineMarkers: [{ tMs: 5000 }, { tMs: 0 }, { tMs: 1200 }] });
		expect(readTimelineMarkers(doc)).toEqual([{ tMs: 5000 }, { tMs: 0 }, { tMs: 1200 }]);
	});

	it("drops unusable entries instead of failing the list", () => {
		const doc = docWith({
			timelineMarkers: [{ tMs: 1000 }, { tMs: -5 }, { tMs: Number.NaN }, { tMs: "x" }, null],
		});
		expect(readTimelineMarkers(doc)).toEqual([{ tMs: 1000 }]);
	});
});

describe("projectTimelineMarkers", () => {
	const clip = (id: string, assetId: string, start: number): AxcutClip =>
		({
			id,
			assetId,
			sourceStartSec: 0,
			sourceEndSec: 10,
			timelineStartSec: start,
			timelineEndSec: start + 10,
		}) as AxcutClip;
	it("retains recording identity when source times overlap or the original clip is removed", () => {
		const markers = [{ tMs: 2000, assetId: "recording-a" }];
		const a = clip("a", "recording-a", 10);
		const b = clip("b", "recording-b", 0);
		expect(projectTimelineMarkers(markers, [b, a], [])).toEqual([
			{ ...markers[0], clipId: "a", rawSec: 12 },
		]);
		expect(projectTimelineMarkers(markers, [b], [])).toEqual([]);
	});
	it("applies only trims on the marker's asset and projects repeated clips", () => {
		const marker = { tMs: 2000, assetId: "a" };
		const a = clip("a1", "a", 0);
		const duplicate = clip("a2", "a", 20);
		const trim = (assetId: string): AxcutTrimRange =>
			({
				id: "trim",
				assetId,
				startSec: 1,
				endSec: 3,
				reason: "",
				origin: "user",
			}) as AxcutTrimRange;
		expect(projectTimelineMarkers([marker], [a, duplicate], [trim("b")])).toEqual([
			{ ...marker, clipId: "a1", rawSec: 2 },
			{ ...marker, clipId: "a2", rawSec: 22 },
		]);
		expect(projectTimelineMarkers([marker], [a], [trim("a")])).toEqual([]);
		expect(projectTimelineMarkers([{ tMs: 2000 }], [a], [])).toEqual([]);
	});
	it("recovers legacy marker identity only for an unambiguous single asset", () => {
		const doc = {
			...docWith({ timelineMarkers: [{ tMs: 1000 }] }),
			assets: [{ id: "a" }] as AxcutDocument["assets"],
		};
		expect(readTimelineMarkers(doc)).toEqual([{ tMs: 1000, assetId: "a" }]);
	});
});
