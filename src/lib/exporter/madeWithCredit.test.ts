import { describe, expect, it } from "vitest";
import type { AxcutAsset, AxcutClip, AxcutDocument } from "@/lib/ai-edition/schema";
import { axcutSchemaVersion } from "@/lib/ai-edition/schema";
import { buildSceneDescription } from "@/native/sceneDescription";
import {
	MADE_WITH_CREDIT_ID,
	MADE_WITH_CREDIT_TEXT,
	madeWithLink,
	madeWithShareUrl,
	withMadeWithCredit,
} from "./madeWithCredit";

function asset(id: string, durationSec: number): AxcutAsset {
	return {
		id,
		kind: "video",
		label: id,
		originalPath: `/tmp/${id}.mp4`,
		durationSec,
		cameraTrack: null,
	};
}

function clip(
	overrides: Pick<
		AxcutClip,
		"id" | "assetId" | "sourceStartSec" | "timelineStartSec" | "timelineEndSec"
	> &
		Partial<AxcutClip>,
): AxcutClip {
	return { wordRefs: [], origin: "system", reason: "", ...overrides };
}

function doc(
	clips: AxcutClip[],
	assets: AxcutAsset[],
	extra: Partial<AxcutDocument> = {},
): AxcutDocument {
	const createdAt = "2026-01-01T00:00:00.000Z";
	return {
		schemaVersion: axcutSchemaVersion,
		project: {
			id: "p",
			title: "T",
			createdAt,
			updatedAt: createdAt,
			primaryAssetId: assets[0]?.id,
		},
		assets,
		transcript: null,
		transcripts: [],
		timeline: {
			clips,
			gaps: [],
			trimRanges: [],
			muteRanges: [],
			speedRanges: [],
			captionRanges: [],
		},
		annotations: [],
		zoomRanges: [],
		audioTracks: [],
		legacyEditor: null,
		...extra,
	};
}

const oneClip = doc(
	[
		clip({
			id: "c1",
			assetId: "a1",
			sourceStartSec: 0,
			sourceEndSec: 20,
			timelineStartSec: 0,
			timelineEndSec: 20,
		}),
	],
	[asset("a1", 20)],
);

describe("withMadeWithCredit", () => {
	it("puts the credit over the last 3 seconds, in the frame's bottom-right corner", () => {
		const out = withMadeWithCredit(oneClip, 16 / 9);
		const credit = out.annotations.find((a) => a.id === MADE_WITH_CREDIT_ID);
		expect(credit).toMatchObject({
			type: "text",
			content: MADE_WITH_CREDIT_TEXT,
			space: "frame",
			clipId: "c1",
			sourceStartSec: 17,
			sourceEndSec: 20,
			startMs: 17000,
			endMs: 20000,
		});
		if (!credit) throw new Error("no credit");
		expect(credit.position.x + credit.size.width).toBeLessThan(100);
		expect(credit.position.y + credit.size.height).toBeLessThan(100);
		expect(credit.position.x).toBeGreaterThan(50);
		expect(credit.position.y).toBeGreaterThan(80);
	});

	it("never touches the document it is given", () => {
		withMadeWithCredit(oneClip, 16 / 9);
		expect(oneClip.annotations).toEqual([]);
	});

	it("is wider in a vertical frame, where the same text takes more of the width", () => {
		const wide = withMadeWithCredit(oneClip, 16 / 9).annotations[0];
		const tall = withMadeWithCredit(oneClip, 9 / 16).annotations[0];
		expect(tall.size.width).toBeGreaterThan(wide.size.width * 2);
		expect(tall.size.height).toBeCloseTo(wide.size.height, 6);
		expect(tall.position.x).toBeGreaterThanOrEqual(0);
	});

	it("lands on the last kept segment when the end of the take is trimmed away", () => {
		const trimmed = doc(oneClip.timeline.clips, oneClip.assets, {
			timeline: {
				...oneClip.timeline,
				trimRanges: [
					{ id: "t1", assetId: "a1", startSec: 15, endSec: 20, reason: "", origin: "user" },
				],
			},
		});
		const credit = withMadeWithCredit(trimmed, 16 / 9).annotations[0];
		expect(credit.sourceEndSec).toBeCloseTo(15, 3);
		expect(credit.sourceStartSec).toBeCloseTo(12, 3);
	});

	it("covers a clip shorter than 3 seconds from its first frame", () => {
		const short = doc(
			[
				clip({
					id: "c1",
					assetId: "a1",
					sourceStartSec: 0,
					sourceEndSec: 2,
					timelineStartSec: 0,
					timelineEndSec: 2,
				}),
			],
			[asset("a1", 2)],
		);
		const credit = withMadeWithCredit(short, 16 / 9).annotations[0];
		expect(credit.sourceStartSec).toBe(0);
		expect(credit.sourceEndSec).toBe(2);
	});

	it("sits above every annotation of the user's", () => {
		const withCallout = doc(oneClip.timeline.clips, oneClip.assets, {
			annotations: [
				{
					id: "mine",
					startMs: 18000,
					endMs: 20000,
					clipId: "c1",
					sourceStartSec: 18,
					sourceEndSec: 20,
					type: "text",
					content: "Hi",
					space: "frame",
					position: { x: 10, y: 10 },
					size: { width: 20, height: 10 },
					style: {
						color: "#fff",
						backgroundColor: "transparent",
						fontSize: 32,
						fontFamily: "Inter",
						fontWeight: "bold",
						fontStyle: "normal",
						textDecoration: "none",
						textAlign: "center",
					},
					zIndex: 4,
				},
			],
		});
		const out = withMadeWithCredit(withCallout, 16 / 9);
		expect(out.annotations.map((a) => a.id)).toEqual(["mine", MADE_WITH_CREDIT_ID]);
		expect(out.annotations[1].zIndex).toBe(5);
	});

	it("reaches the scene the compositor renders, as text on the last clip", () => {
		const scene = buildSceneDescription(withMadeWithCredit(oneClip, 16 / 9));
		const credit = scene.annotations.find((a) => a.id === MADE_WITH_CREDIT_ID);
		expect(credit).toMatchObject({
			kind: "text",
			space: "frame",
			clipIndex: 0,
			startSec: 17,
			endSec: 20,
			text: { content: MADE_WITH_CREDIT_TEXT },
		});
	});

	it("returns an empty timeline unchanged", () => {
		const empty = doc([], []);
		expect(withMadeWithCredit(empty, 16 / 9)).toBe(empty);
	});
});

describe("made-with links", () => {
	it("tags every link with ref=made-with and the place it was shared to", () => {
		expect(madeWithLink("app-x")).toBe("https://getopenscreen.com/?ref=made-with&utm_source=app-x");
	});

	it("opens X's composer with the credit and its link", () => {
		const url = new URL(madeWithShareUrl());
		expect(url.origin).toBe("https://x.com");
		expect(url.searchParams.get("text")).toBe(
			`🎬 ${MADE_WITH_CREDIT_TEXT} https://getopenscreen.com/?ref=made-with&utm_source=app-x`,
		);
	});
});
