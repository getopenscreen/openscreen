import { describe, expect, it } from "vitest";
import {
	createImage,
	createText,
	draftIsVisible,
	finalizeDraft,
	isDragTool,
	resizeDraft,
	startDraft,
} from "./draft";
import { defaultSettings } from "./toolSettings";

const settings = { ...defaultSettings(1000), text: "Hello\nthere", textBackground: "#ffff00" };
const at = { x: 100, y: 200 };

describe("drawing drafts", () => {
	it("knows which tools draw by dragging", () => {
		expect([
			isDragTool("pen"),
			isDragTool("blur"),
			isDragTool("select"),
			isDragTool("text"),
		]).toEqual([true, true, false, false]);
	});

	it("starts every drag at the pointer with no size yet", () => {
		expect(startDraft("pen", at, settings, "a")).toEqual({
			kind: "pen",
			id: "a",
			x: 100,
			y: 200,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: null,
			shadow: false,
			points: [0, 0],
		});
		expect(startDraft("blur", at, settings, "b")).toMatchObject({
			kind: "blur",
			x: 100,
			y: 200,
			width: 0,
			height: 0,
			mode: "mosaic",
			strength: 12,
		});
		expect(startDraft("rectangle", at, settings, "c")).toMatchObject({
			kind: "rectangle",
			width: 0,
		});
	});

	it("lets a stroke follow the pointer and an arrow aim at it", () => {
		const stroke = startDraft("pen", at, settings, "a");
		const drawn = resizeDraft(resizeDraft(stroke, at, { x: 130, y: 210 }), at, { x: 160, y: 240 });

		// Points are relative to the stroke's origin, which the drag never moves.
		expect(drawn).toMatchObject({ x: 100, y: 200, points: [0, 0, 30, 10, 60, 40] });
		expect(
			resizeDraft(startDraft("arrow", at, settings, "b"), at, { x: 40, y: 300 }),
		).toMatchObject({
			x: 100,
			y: 200,
			points: [0, 0, -60, 100],
		});
	});

	it("grows a box towards any corner, keeping its top-left corner the smaller one", () => {
		const draft = startDraft("redact", at, settings, "a");

		expect(resizeDraft(draft, at, { x: 250, y: 120 })).toMatchObject({
			x: 100,
			y: 120,
			width: 150,
			height: 80,
		});
		expect(resizeDraft(draft, at, { x: 60, y: 100 })).toMatchObject({
			x: 60,
			y: 100,
			width: 40,
			height: 100,
		});
	});

	it("takes the fill, the shadow, the corner roundness and the arrow heads along", () => {
		const carried = {
			...defaultSettings(800),
			fill: "#22d3ee",
			shadow: true,
			cornerRadius: 9,
			arrowhead: "both" as const,
		};
		const rect = startDraft("rectangle", { x: 10, y: 10 }, carried, "r1");
		expect(rect).toMatchObject({
			fill: "#22d3ee",
			shadow: true,
			cornerRadius: 9,
		});
		const arrow = startDraft("arrow", { x: 10, y: 10 }, carried, "a1");
		expect(arrow).toMatchObject({ arrowhead: "both", shadow: true, fill: null });
		// A stroke has nothing to fill.
		expect(startDraft("pen", { x: 0, y: 0 }, carried, "p1")).toMatchObject({
			fill: null,
			shadow: true,
		});
	});

	it("shapes the new drawings: an oval box, an elbow's two runs, a bracket's spine", () => {
		const at = { x: 100, y: 100 };
		expect(resizeDraft(startDraft("ellipse", at, settings, "e"), at, { x: 160, y: 150 })).toEqual({
			kind: "ellipse",
			id: "e",
			x: 100,
			y: 100,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: null,
			shadow: false,
			width: 60,
			height: 50,
		});
		// The elbow runs across first, then down.
		expect(resizeDraft(startDraft("elbow", at, settings, "l"), at, { x: 160, y: 150 })).toEqual({
			kind: "elbow",
			id: "l",
			x: 100,
			y: 100,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: null,
			shadow: false,
			points: [0, 0, 60, 0, 60, 50],
		});
		expect(resizeDraft(startDraft("bracket", at, settings, "b"), at, { x: 160, y: 150 })).toEqual({
			kind: "bracket",
			id: "b",
			x: 100,
			y: 100,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: null,
			shadow: false,
			width: 60,
			height: 50,
		});
	});

	it("keeps a polygon's corners and closes it, and drops the drag's wobble", () => {
		const at = { x: 100, y: 100 };
		const wobbly = startDraft("polygon", at, settings, "p");
		let drawn = resizeDraft(wobbly, at, { x: 105, y: 100 });
		for (const point of [
			// A one-pixel shake on the way: closer to the last point kept than the tolerance.
			{ x: 106, y: 100 },
			{ x: 152, y: 100 },
			{ x: 150, y: 150 },
			{ x: 101, y: 151 },
		]) {
			drawn = resizeDraft(drawn, at, point);
		}
		const finished = finalizeDraft(drawn);
		// The shake is gone; every turn of the drag at least the tolerance apart stays.
		expect(finished).toEqual({
			kind: "polygon",
			id: "p",
			x: 100,
			y: 100,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: null,
			shadow: false,
			points: [0, 0, 5, 0, 52, 0, 50, 50, 1, 51],
		});
		expect(draftIsVisible(finished)).toBe(true);
		// The polyline keeps the same corners without closing.
		expect(
			finalizeDraft(resizeDraft(startDraft("polyline", at, settings, "q"), at, { x: 160, y: 150 })),
		).toMatchObject({
			kind: "polyline",
			points: [0, 0, 60, 50],
		});
	});

	it("keeps a real drag and drops a click", () => {
		expect(
			draftIsVisible(resizeDraft(startDraft("pen", at, settings, "a"), at, { x: 130, y: 200 })),
		).toBe(true);
		expect(
			draftIsVisible(resizeDraft(startDraft("pen", at, settings, "a"), at, { x: 100.5, y: 200 })),
		).toBe(false);
		expect(draftIsVisible(resizeDraft(startDraft("arrow", at, settings, "a"), at, at))).toBe(false);

		const box = startDraft("blur", at, settings, "a");
		expect(draftIsVisible(resizeDraft(box, at, { x: 300, y: 400 }))).toBe(true);
		// A flat or hairline box is only a slip of the mouse.
		expect(draftIsVisible(resizeDraft(box, at, { x: 300, y: 200.5 }))).toBe(false);
		expect(draftIsVisible(resizeDraft(box, at, { x: 100.5, y: 400 }))).toBe(false);
	});
});

describe("placed objects", () => {
	it("gives a new text a box sized to its lines, clear of the image's edge", () => {
		const text = createText(at, "Hello\nthere", settings, 1000, "text-1");

		// Two lines of 24 px at 1.2 leading, with air around them, in a box a quarter of the image wide.
		expect(text.height).toBeCloseTo(2 * 24 * 1.2 + 8);
		expect(text.width).toBeCloseTo(250);
		expect(text).toMatchObject({
			kind: "text",
			id: "text-1",
			strokeWidth: 0,
			text: "Hello\nthere",
			fontSize: 24,
			fontWeight: "bold",
			backgroundColor: "#ffff00",
		});
		// Near the right edge the box stops short of it instead of hanging over.
		expect(createText({ x: 850, y: 200 }, "Hi", settings, 1000, "text-2").width).toBeCloseTo(150);
		// On a small image five characters' width is wider than a quarter of it.
		expect(createText({ x: 0, y: 0 }, "Hi", defaultSettings(300), 300, "text-3").width).toBeCloseTo(
			120,
		);
	});

	it("inserts a picture at its own size in the middle of the image", () => {
		expect(
			createImage(
				"data:image/png;base64,AA",
				{ width: 80, height: 50 },
				{ width: 400, height: 240 },
				settings,
				"img",
			),
		).toEqual({
			kind: "image",
			id: "img",
			x: 160,
			y: 95,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			shadow: false,
			width: 80,
			height: 50,
			imageDataUrl: "data:image/png;base64,AA",
		});
	});

	it("shrinks an oversized picture to keep it under half the image", () => {
		const image = { width: 1000, height: 400 };
		// The height is the limiting side: 45% of 400 is 180, a fifth of the picture's own height.
		const shrunk = createImage("x", { width: 800, height: 900 }, image, settings, "img");

		expect(shrunk.width).toBeCloseTo(160);
		expect(shrunk.height).toBeCloseTo(180);
		expect(shrunk.x).toBeCloseTo(420);
		expect(shrunk.y).toBeCloseTo(110);
	});
});
