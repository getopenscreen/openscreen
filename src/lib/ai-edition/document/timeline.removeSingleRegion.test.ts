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

	it("keeps overlapping identical annotations separate and deletes only the targeted id", () => {
		const base = createEmptyDocument({ projectId: "p3", title: "Annotations" });
		const doc = {
			...base,
			annotations: [
				{
					id: "ann1",
					type: "text" as const,
					startMs: 1_000,
					endMs: 5_000,
					content: "same",
					position: { x: 10, y: 10 },
					size: { width: 20, height: 10 },
					zIndex: 1,
					style: {
						color: "#fff",
						backgroundColor: "#000",
						fontSize: 16,
						fontFamily: "sans-serif",
						fontWeight: "normal" as const,
						fontStyle: "normal" as const,
						textDecoration: "none" as const,
						textAlign: "left" as const,
					},
				},
				{
					id: "ann2",
					type: "text" as const,
					startMs: 1_000,
					endMs: 5_000,
					content: "same",
					position: { x: 10, y: 10 },
					size: { width: 20, height: 10 },
					zIndex: 2,
					style: {
						color: "#fff",
						backgroundColor: "#000",
						fontSize: 16,
						fontFamily: "sans-serif",
						fontWeight: "normal" as const,
						fontStyle: "normal" as const,
						textDecoration: "none" as const,
						textAlign: "left" as const,
					},
				},
			],
		};
		const after = removeSingleRegion(doc, "annotation", "ann2");
		expect(after.annotations.map((a) => a.id)).toEqual(["ann1"]);
	});

	it("guards non-array legacy speedRegions and prunes unused shaderEffects", () => {
		const base = createEmptyDocument({ projectId: "p4", title: "Legacy" });
		const corrupt = { ...base, legacyEditor: { speedRegions: "not-an-array" } };
		const afterSpeed = removeSingleRegion(corrupt, "speed", "s1");
		expect((afterSpeed.legacyEditor as Record<string, unknown>).speedRegions).toEqual([]);

		const withShader = {
			...base,
			shaderEffects: [
				{
					id: "fx1",
					name: "Glow",
					description: "",
					contract: 1,
					code: "",
					params: [],
					origin: "user" as const,
				},
			],
			shaderEffectRanges: [
				{
					id: "sr1",
					effectId: "fx1",
					startMs: 0,
					endMs: 5_000,
					values: {},
					target: "both" as const,
				},
			],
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
				],
				trimRanges: [
					{
						id: "tr1",
						assetId: "a1",
						startSec: 2,
						endSec: 4,
						reason: "",
						origin: "user" as const,
						clipId: "c1",
					},
				],
			},
		};
		const afterShader = removeSingleRegion(withShader, "shaderEffect", "sr1");
		expect(afterShader.shaderEffectRanges).toEqual([]);
		expect(afterShader.shaderEffects).toEqual([]);
		expect(removeSingleRegion(withShader, "trim", "tr1").timeline.trimRanges).toEqual([]);
	});
});
