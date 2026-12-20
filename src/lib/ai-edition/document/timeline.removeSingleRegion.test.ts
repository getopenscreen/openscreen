import { describe, expect, it } from "vitest";
import { createEmptyDocument } from "../schema";
import { removeRegion, removeSingleRegion } from "./timeline";

function makeMergedZoomDoc() {
	const base = createEmptyDocument({ projectId: "p1", title: "Merged" });
	return {
		...base,
		timeline: {
			...base.timeline,
			clips: [
				{
					id: "c1",
					assetId: "a1",
					sourceStartSec: 0,
					sourceEndSec: 20,
					timelineStartSec: 0,
					timelineEndSec: 20,
					wordRefs: [],
					origin: "user" as const,
					reason: "",
				},
			],
		},
		zoomRanges: [
			{
				id: "z1",
				startMs: 0,
				endMs: 10_000,
				clipId: "c1",
				sourceStartSec: 0,
				sourceEndSec: 10,
				depth: 2 as const,
				focus: { cx: 0.5, cy: 0.5 },
			},
			{
				id: "z2",
				startMs: 10_000,
				endMs: 20_000,
				clipId: "c1",
				sourceStartSec: 10,
				sourceEndSec: 20,
				depth: 2 as const,
				focus: { cx: 0.5, cy: 0.5 },
			},
		],
	};
}

describe("removeSingleRegion", () => {
	it("deletes only the pointed zoom region on the same clip while keeping its merged neighbour", () => {
		const doc = makeMergedZoomDoc();
		const after = removeSingleRegion(doc, "zoom", "z2");
		expect(after.zoomRanges.map((z) => z.id)).toEqual(["z1"]);
	});

	it("deletes both cross-clip fragments of a single region split across a clip boundary", () => {
		const base = createEmptyDocument({ projectId: "p2", title: "Cross-clip" });
		const doc = {
			...base,
			timeline: {
				...base.timeline,
				clips: [
					{
						id: "c1",
						assetId: "a1",
						sourceStartSec: 0,
						sourceEndSec: 10,
						timelineStartSec: 0,
						timelineEndSec: 10,
						wordRefs: [],
						origin: "user" as const,
						reason: "",
					},
					{
						id: "c2",
						assetId: "a1",
						sourceStartSec: 10,
						sourceEndSec: 20,
						timelineStartSec: 10,
						timelineEndSec: 20,
						wordRefs: [],
						origin: "user" as const,
						reason: "",
					},
				],
			},
			zoomRanges: [
				{
					id: "z1",
					startMs: 5_000,
					endMs: 10_000,
					clipId: "c1",
					sourceStartSec: 5,
					sourceEndSec: 10,
					depth: 2 as const,
					focus: { cx: 0.5, cy: 0.5 },
				},
				{
					id: "z2",
					startMs: 10_000,
					endMs: 15_000,
					clipId: "c2",
					sourceStartSec: 10,
					sourceEndSec: 15,
					depth: 2 as const,
					focus: { cx: 0.5, cy: 0.5 },
				},
			],
		};
		const after = removeSingleRegion(doc, "zoom", "z2");
		expect(after.zoomRanges).toEqual([]);
	});

	it("preserves removeRegion whole-pill deletion behavior", () => {
		const doc = makeMergedZoomDoc();
		const after = removeRegion(doc, "zoom", "z2");
		expect(after.zoomRanges).toEqual([]);
	});
});
