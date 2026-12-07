import { describe, expect, it } from "vitest";
import {
	clampCrop,
	cropObjects,
	duplicateObject,
	normalizeRotation,
	nudgeObject,
	objectHandles,
	patchObject,
	placeObject,
	reorderObject,
	resizeObject,
	rotateObjects,
	transformObject,
} from "./geometry";
import {
	type ArrowObject,
	type BoxObject,
	type DrawObject,
	type PenObject,
	type RectangleObject,
	type TextObject,
} from "./types";

const arrow: ArrowObject = {
	id: "arrow-1",
	kind: "arrow",
	x: 180,
	y: 120,
	rotation: 0,
	color: "#ef4444",
	strokeWidth: 4,
	points: [0, 0, 80, 40],
};

const label: TextObject = {
	id: "text-1",
	kind: "text",
	x: 50,
	y: 50,
	rotation: 0,
	color: "#111827",
	strokeWidth: 0,
	text: "Uniform",
	fontSize: 24,
	fontFamily: "Arial, sans-serif",
	fontWeight: "normal",
	fontStyle: "normal",
	textDecoration: "none",
	textAlign: "left",
	backgroundColor: "transparent",
	width: 80,
	height: 40,
};

/** A sized object of one of the box kinds, which all transform the same way. */
function boxOf(kind: BoxObject["kind"]): BoxObject {
	const base = {
		id: "box-1",
		x: 180,
		y: 120,
		rotation: 0,
		color: "#ef4444",
		strokeWidth: 4,
		width: 80,
		height: 40,
	};
	switch (kind) {
		case "rectangle":
		case "redact":
			return { ...base, kind };
		case "blur":
			return { ...base, kind, mode: "blur", strength: 12 };
		default:
			return { ...base, kind: "image", imageDataUrl: "data:image/png;base64,AAAA" };
	}
}

/** The gesture that leaves an object exactly as it is. */
function identity(object: DrawObject) {
	return { x: object.x, y: object.y, rotation: object.rotation, scaleX: 1, scaleY: 1 };
}

describe("object patches", () => {
	it("changes only the properties named, and normalizes a rotation", () => {
		const next = patchObject(label, { text: "Edited", rotation: 405, backgroundColor: "#ffff00" });

		expect(next).toEqual({
			...label,
			text: "Edited",
			rotation: 45,
			backgroundColor: "#ffff00",
		});
		// The source is left intact, as undo needs it to be.
		expect(label.text).toBe("Uniform");
		expect(label.rotation).toBe(0);
	});

	it("takes no step for a patch that changes nothing, an empty one, or a rotation that only wraps", () => {
		expect(patchObject(label, { text: "Uniform", fontSize: 24 })).toBeNull();
		expect(patchObject(label, {})).toBeNull();
		expect(patchObject(label, { rotation: 720 })).toBeNull();
	});

	it("ignores properties left out and keeps a kind's own fields", () => {
		const blur = boxOf("blur");

		expect(patchObject(blur, { strength: 30, mode: "blur" })).toEqual({
			...blur,
			strength: 30,
			mode: "blur",
		});
		// A patch may name more than a kind has; a blur has no text to change.
		expect(patchObject(blur, { strokeWidth: 9, text: "ignored" })).toEqual({
			...blur,
			strokeWidth: 9,
		});
	});
});

describe("crop selection", () => {
	it("supports drawing the crop from bottom-right to top-left", () => {
		expect(clampCrop({ x: 420, y: 270 }, { x: 100, y: 90 }, 640, 360)).toEqual({
			x: 100,
			y: 90,
			width: 320,
			height: 180,
		});
	});

	it("clips an overshooting drag to the image rather than adding empty pixels", () => {
		expect(clampCrop({ x: -100, y: -20 }, { x: 900, y: 400 }, 640, 360)).toEqual({
			x: 0,
			y: 0,
			width: 640,
			height: 360,
		});
	});

	it("keeps the final pixel selectable at the lower-right boundary", () => {
		expect(clampCrop({ x: 640, y: 360 }, { x: 900, y: 600 }, 640, 360)).toEqual({
			x: 639,
			y: 359,
			width: 1,
			height: 1,
		});
	});

	it("keeps objects in place relative to the cropped image and leaves the source intact", () => {
		const original = structuredClone(arrow);
		const [cropped] = cropObjects([arrow], { x: 100, y: 90, width: 320, height: 180 });

		expect({
			start: [cropped.x, cropped.y],
			end: [cropped.x + cropped.points[2], cropped.y + cropped.points[3]],
		}).toEqual({
			start: [80, 30],
			end: [160, 70],
		});
		expect(arrow).toEqual(original);
	});
});

describe("rotation", () => {
	it("turns objects around the image corner instead of their own centres", () => {
		const [rotated] = rotateObjects([arrow], 360);

		expect(rotated).toMatchObject({ x: 240, y: 180, rotation: 90, points: [0, 0, 80, 40] });
		expect(arrow).toMatchObject({ x: 180, y: 120, rotation: 0 });
	});

	it("returns every object to its initial geometry after four quarter turns", () => {
		let objects: DrawObject[] = [{ ...arrow, rotation: 270 }, label];
		const initial = structuredClone(objects);

		for (const imageHeight of [360, 640, 360, 640]) {
			objects = rotateObjects(objects, imageHeight);
		}

		expect(objects).toEqual(initial);
	});
});

describe("object placement", () => {
	it("stores the angle and the origin that a rotate gesture moved the object to", () => {
		const placed = placeObject([arrow], "arrow-1", { x: 200, y: 140, rotation: 45 });

		expect(placed?.[0]).toMatchObject({ x: 200, y: 140, rotation: 45 });
	});

	it("turns a counter-clockwise drag into an equivalent positive angle", () => {
		const placed = placeObject([arrow], "arrow-1", { x: 180, y: 120, rotation: -90 });

		expect(placed?.[0].rotation).toBe(270);
	});

	it("reports no change so a plain click does not push an undo step", () => {
		expect(placeObject([arrow], "arrow-1", { x: 180, y: 120, rotation: 0 })).toBeNull();
		expect(placeObject([arrow], "missing", { x: 10, y: 10, rotation: 10 })).toBeNull();
	});

	it("leaves the previous state intact so undo still restores it", () => {
		const original = structuredClone(arrow);

		placeObject([arrow], "arrow-1", { x: 300, y: 300, rotation: 33 });

		expect(arrow).toEqual(original);
	});

	it("keeps a full turn and a rejected angle from corrupting stored rotation", () => {
		expect(normalizeRotation(360)).toBe(0);
		expect(normalizeRotation(-450)).toBe(270);
		expect(normalizeRotation(Number.NaN)).toBe(0);
	});
});

describe("object transforms", () => {
	it("scales text uniformly without stretching it and normalizes its rotation", () => {
		const original = structuredClone(label);
		const transformed = transformObject(label, {
			x: 40,
			y: 55,
			rotation: -90,
			scaleX: 2,
			scaleY: 1.5,
		});

		expect(transformed).toMatchObject({
			x: 40,
			y: 55,
			rotation: 270,
			fontSize: 36,
			width: 160,
			height: 60,
		});
		expect(transformed).not.toBe(label);
		expect(label).toEqual(original);
	});

	it("leaves a text box that sizes itself to its content unscaled", () => {
		const autosized: TextObject = { ...label, width: 0, height: 0 };
		const transformed = transformObject(autosized, {
			...identity(autosized),
			scaleX: 2,
			scaleY: 2,
		});

		expect(transformed).toMatchObject({ fontSize: 48, width: 0, height: 0 });
	});

	it.each([
		"rectangle",
		"redact",
		"image",
		"blur",
	] as const)("resizes a %s independently on each axis", (kind) => {
		const box = boxOf(kind);
		const original = structuredClone(box);
		const transformed = transformObject(box, {
			x: 200,
			y: 150,
			rotation: 400,
			scaleX: 1.5,
			scaleY: 2,
		});

		expect(transformed).toMatchObject({
			x: 200,
			y: 150,
			rotation: 40,
			width: 120,
			height: 80,
		});
		expect(box).toEqual(original);
	});

	it("absorbs each gesture axis into every point of a pen stroke", () => {
		const stroke: PenObject = { ...arrow, kind: "pen", points: [0, 0, 20, 10, 40, -5] };
		const original = structuredClone(stroke);
		const transformed = transformObject(stroke, { ...identity(stroke), scaleX: 2, scaleY: 3 });

		expect(transformed?.points).toEqual([0, 0, 40, 30, 80, -15]);
		expect(transformed?.points).not.toBe(stroke.points);
		expect(stroke).toEqual(original);
	});

	it("returns null when the gesture changes nothing", () => {
		expect(transformObject(arrow, identity(arrow))).toBeNull();
		expect(transformObject(label, identity(label))).toBeNull();
	});

	it("rejects non-finite and collapsed gestures without touching the source", () => {
		const original = structuredClone(arrow);
		const valid = identity(arrow);
		const invalid = [
			{ ...valid, x: Number.NaN },
			{ ...valid, y: Number.POSITIVE_INFINITY },
			{ ...valid, rotation: Number.NaN },
			{ ...valid, scaleX: 0 },
			{ ...valid, scaleX: -1 },
			{ ...valid, scaleY: 0.009 },
		];

		for (const transform of invalid) expect(transformObject(arrow, transform)).toBeNull();
		expect(
			transformObject({ ...label, fontSize: 6 }, { ...identity(label), scaleX: 0.5 }),
		).toBeNull();
		const tiny: RectangleObject = { ...boxOf("rectangle"), kind: "rectangle", width: 1, height: 1 };
		expect(transformObject(tiny, { ...identity(tiny), scaleX: 0.5 })).toBeNull();
		expect(transformObject({ ...arrow, points: [0, 0, 0.5, 0.5] }, valid)).toBeNull();
		expect(arrow).toEqual(original);
	});
});

describe("object duplication", () => {
	const objects: ArrowObject[] = [
		{ ...arrow, id: "back" },
		{ ...arrow, id: "source", x: 20, y: 30, points: [0, 0, 10, 20] },
		{ ...arrow, id: "front" },
	];

	it("inserts an independent copy immediately above its source", () => {
		const original = structuredClone(objects);
		const duplicated = duplicateObject(objects, "source", "copy");

		expect(duplicated?.map(({ id }) => id)).toEqual(["back", "source", "copy", "front"]);
		expect(duplicated?.[2]).toMatchObject({ id: "copy", x: 32, y: 42 });
		expect(duplicated?.[2]).not.toBe(objects[1]);
		expect(duplicated?.[2].points).not.toBe(objects[1].points);
		expect(duplicated?.[0]).toBe(objects[0]);
		expect(duplicated?.[1]).toBe(objects[1]);
		expect(duplicated?.[3]).toBe(objects[2]);
		expect(objects).toEqual(original);
	});

	it("copies a box or text object without inventing a point list for it", () => {
		const text = duplicateObject([label], "text-1", "copy", 0)?.[1];

		expect(text).toEqual({ ...label, id: "copy" });
		expect(text).not.toBe(label);
	});

	it("accepts an explicit offset, including zero", () => {
		expect(duplicateObject(objects, "source", "copy", 0)?.[2]).toMatchObject({
			x: 20,
			y: 30,
		});
		expect(duplicateObject(objects, "source", "copy", -5)?.[2]).toMatchObject({
			x: 15,
			y: 25,
		});
	});

	it("returns null for a missing source, invalid id, duplicate id, or invalid offset", () => {
		const original = structuredClone(objects);
		expect(duplicateObject(objects, "missing", "copy")).toBeNull();
		expect(duplicateObject(objects, "source", "")).toBeNull();
		expect(duplicateObject(objects, "source", "front")).toBeNull();
		expect(duplicateObject(objects, "source", "copy", Number.NaN)).toBeNull();
		expect(objects).toEqual(original);
	});
});

describe("object nudging", () => {
	it("moves only the requested object and leaves the input intact", () => {
		const objects: ArrowObject[] = [
			{ ...arrow, id: "first" },
			{ ...arrow, id: "selected", x: 10, y: 20 },
			{ ...arrow, id: "last" },
		];
		const original = structuredClone(objects);
		const nudged = nudgeObject(objects, "selected", -3, 10);

		expect(nudged?.[1]).toMatchObject({ x: 7, y: 30 });
		expect(nudged).not.toBe(objects);
		expect(nudged?.[0]).toBe(objects[0]);
		expect(nudged?.[1]).not.toBe(objects[1]);
		expect(nudged?.[2]).toBe(objects[2]);
		expect(objects).toEqual(original);
	});

	it("returns null for a missing target, zero delta, invalid delta, or overflow", () => {
		const objects: ArrowObject[] = [{ ...arrow, x: Number.MAX_VALUE }];
		const original = structuredClone(objects);
		expect(nudgeObject(objects, "missing", 1, 1)).toBeNull();
		expect(nudgeObject(objects, arrow.id, 0, 0)).toBeNull();
		expect(nudgeObject(objects, arrow.id, Number.NaN, 1)).toBeNull();
		expect(nudgeObject(objects, arrow.id, Number.MAX_VALUE, 0)).toBeNull();
		expect(objects).toEqual(original);
	});
});

describe("object paint order", () => {
	const objects: ArrowObject[] = [
		{ ...arrow, id: "back" },
		{ ...arrow, id: "middle" },
		{ ...arrow, id: "front" },
	];

	it.each([
		["middle", "backward", ["middle", "back", "front"]],
		["middle", "forward", ["back", "front", "middle"]],
		["front", "back", ["front", "back", "middle"]],
		["back", "front", ["middle", "front", "back"]],
	] as const)("moves %s %s while preserving object identity", (id, direction, expected) => {
		const original = structuredClone(objects);
		const reordered = reorderObject(objects, id, direction);

		expect(reordered?.map((item) => item.id)).toEqual(expected);
		for (const item of objects) expect(reordered).toContain(item);
		expect(objects).toEqual(original);
	});

	it("returns null at every boundary and for an unknown object", () => {
		const original = structuredClone(objects);
		expect(reorderObject(objects, "back", "backward")).toBeNull();
		expect(reorderObject(objects, "back", "back")).toBeNull();
		expect(reorderObject(objects, "front", "forward")).toBeNull();
		expect(reorderObject(objects, "front", "front")).toBeNull();
		expect(reorderObject(objects, "missing", "front")).toBeNull();
		expect(objects).toEqual(original);
	});
});

describe("object handles", () => {
	it("puts the handles on the two ends of an arrow", () => {
		expect(objectHandles(arrow)).toEqual({
			start: { x: 180, y: 120 },
			end: { x: 260, y: 160 },
		});
	});

	it("carries the end handle around with the object's own rotation", () => {
		const turned = objectHandles({ ...arrow, rotation: 90 });

		expect(turned.start).toEqual({ x: 180, y: 120 });
		expect(turned.end.x).toBeCloseTo(140);
		expect(turned.end.y).toBeCloseTo(200);
	});

	it("drops the end handle exactly where the drag released it, keeping the start fixed", () => {
		const next = resizeObject(arrow, "end", { x: 300, y: 300 });

		expect([next.x, next.y]).toEqual([180, 120]);
		const handles = objectHandles(next);
		expect(handles.end.x).toBeCloseTo(300);
		expect(handles.end.y).toBeCloseTo(300);
	});

	it("pins the far end in place when the start handle is the one dragged", () => {
		const next = resizeObject(arrow, "start", { x: 100, y: 100 });

		expect([next.x, next.y]).toEqual([100, 100]);
		const handles = objectHandles(next);
		expect(handles.end.x).toBeCloseTo(260);
		expect(handles.end.y).toBeCloseTo(160);
	});

	it("stretches text by its font size rather than by a scale factor", () => {
		const next = resizeObject(label, "end", { x: 170, y: 50 }, 60);

		expect(next.fontSize).toBeCloseTo(48);
		expect(next.rotation).toBeCloseTo(0);
	});

	it("keeps a stretched rectangle's proportions while re-aiming its diagonal", () => {
		const box: RectangleObject = {
			id: "box-1",
			kind: "rectangle",
			x: 10,
			y: 20,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			width: 60,
			height: 80,
		};
		const next = resizeObject(box, "end", { x: 10, y: 220 });

		expect([next.width, next.height]).toEqual([120, 160]);
		expect(next.rotation).toBeCloseTo(36.8699);
	});

	it("scales every point of a freehand stroke, not just its ends", () => {
		const stroke: PenObject = { ...arrow, kind: "pen", points: [0, 0, 20, 0, 40, 0] };
		const next = resizeObject(stroke, "end", { x: 260, y: 120 }, 0);

		expect(next.points).toEqual([0, 0, 40, 0, 80, 0]);
	});

	it("refuses a drag that would collapse the two handles together", () => {
		expect(resizeObject(arrow, "end", { x: 180, y: 120 })).toBe(arrow);
		expect(resizeObject(arrow, "end", { x: Number.NaN, y: 0 })).toBe(arrow);
	});

	it("keeps stretched text legible instead of shrinking it to nothing", () => {
		const next = resizeObject(label, "end", { x: 52, y: 50 }, 60);

		expect(next.fontSize).toBe(6);
	});

	it("leaves the object it was given untouched", () => {
		const original = structuredClone(arrow);

		resizeObject(arrow, "end", { x: 500, y: 40 });

		expect(arrow).toEqual(original);
	});
});
