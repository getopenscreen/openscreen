import { describe, expect, it } from "vitest";
import {
	closePolygon,
	moveShape,
	resizeShapeEdge,
	selectionsContain,
	shapeBounds,
	shapeContains,
	simplifyFreehand,
	unionBounds,
} from "./selection";
import type { EllipseShape, PolygonShape, RectangleShape } from "./types";

const rect: RectangleShape = { kind: "rectangle", x: 10, y: 20, width: 100, height: 50 };
const ellipse: EllipseShape = { kind: "ellipse", x: 0, y: 0, width: 30, height: 40 };
const triangle: PolygonShape = { kind: "polygon", points: [5, 5, 25, 5, 15, 30] };

describe("selection shapes", () => {
	it("bounds a shape by its outline, and unions them", () => {
		expect(shapeBounds(rect)).toEqual({ x: 10, y: 20, width: 100, height: 50 });
		expect(shapeBounds(ellipse)).toEqual({ x: 0, y: 0, width: 30, height: 40 });
		expect(shapeBounds(triangle)).toEqual({ x: 5, y: 5, width: 20, height: 25 });

		expect(unionBounds([rect, ellipse])).toEqual({ x: 0, y: 0, width: 110, height: 70 });
		expect(unionBounds([])).toBeNull();
	});

	it("moves a shape by whole pixels, its points along with it", () => {
		expect(moveShape(rect, -3, 7)).toEqual({
			kind: "rectangle",
			x: 7,
			y: 27,
			width: 100,
			height: 50,
		});
		expect(moveShape(triangle, 5, 0)).toEqual({ kind: "polygon", points: [10, 5, 30, 5, 20, 30] });
	});

	it("grows one edge by a pixel, and refuses to collapse a side", () => {
		expect(resizeShapeEdge(rect, "right", 1)).toMatchObject({ x: 10, width: 101 });
		expect(resizeShapeEdge(rect, "left", 1)).toMatchObject({ x: 9, y: 20, width: 101 });
		expect(resizeShapeEdge(rect, "left", -1)).toMatchObject({ x: 11, width: 99 });
		// Shrinking a side to nothing is refused instead of turning inside out.
		expect(resizeShapeEdge(rect, "left", -101)).toBeNull();

		// A polygon resizes with its box: every point scales with it.
		const grown = resizeShapeEdge(triangle, "bottom", 5) as PolygonShape;
		expect(shapeBounds(grown)).toEqual({ x: 5, y: 5, width: 20, height: 30 });
		// The apex stays on the outline the same relative way up.
		expect(grown.points).toEqual([5, 5, 25, 5, 15, 35]);
	});

	it("closes a polygon from click points, ignoring a repeated tail", () => {
		expect(closePolygon([])).toBeNull();
		expect(
			closePolygon([
				{ x: 0, y: 0 },
				{ x: 10, y: 0 },
			]),
		).toBeNull();
		expect(
			closePolygon([
				{ x: 0, y: 0 },
				{ x: 10, y: 0 },
				{ x: 5, y: 10 },
			]),
		).toEqual({
			kind: "polygon",
			points: [0, 0, 10, 0, 5, 10],
		});
		// The double-click that closes a polygon adds its point twice.
		expect(
			closePolygon([
				{ x: 0, y: 0 },
				{ x: 10, y: 0 },
				{ x: 5, y: 10 },
				{ x: 5, y: 10 },
			]),
		).toEqual({ kind: "polygon", points: [0, 0, 10, 0, 5, 10] });
	});

	it("keeps a freehand outline's turns and drops the wobble between them", () => {
		const points = [
			{ x: 0, y: 0 },
			{ x: 1, y: 0 },
			{ x: 1.5, y: 0 },
			{ x: 40, y: 0 },
			{ x: 41, y: 1 },
			{ x: 40, y: 40 },
		];
		expect(simplifyFreehand(points)).toEqual([
			{ x: 0, y: 0 },
			{ x: 40, y: 0 },
			{ x: 40, y: 40 },
		]);
		// Points closer than the tolerance at the start stay, or there is nothing left to draw.
		expect(
			simplifyFreehand([
				{ x: 0, y: 0 },
				{ x: 1, y: 1 },
			]),
		).toEqual([
			{ x: 0, y: 0 },
			{ x: 1, y: 1 },
		]);
	});
});

describe("point in a chosen region", () => {
	it("takes a point inside or on the edge of a rectangle, and refuses one outside", () => {
		expect(shapeContains(rect, { x: 10, y: 20 })).toBe(true);
		expect(shapeContains(rect, { x: 110, y: 70 })).toBe(true);
		expect(shapeContains(rect, { x: 60, y: 45 })).toBe(true);
		expect(shapeContains(rect, { x: 9, y: 45 })).toBe(false);
		expect(shapeContains(rect, { x: 111, y: 45 })).toBe(false);
		expect(shapeContains(rect, { x: 60, y: 19 })).toBe(false);
		expect(shapeContains(rect, { x: 60, y: 71 })).toBe(false);
	});

	it("takes a point inside an ellipse and refuses one in its box's corner", () => {
		expect(shapeContains(ellipse, { x: 15, y: 20 })).toBe(true);
		// The centre's neighbours, but the corner of the bounding box lies outside the curve.
		expect(shapeContains(ellipse, { x: 0, y: 0 })).toBe(false);
		expect(shapeContains(ellipse, { x: 30, y: 40 })).toBe(false);
	});

	it("takes a point inside a polygon by crossing its outline, concave included", () => {
		expect(shapeContains(triangle, { x: 15, y: 10 })).toBe(true);
		// Under the line the two top corners make, though the bounding box covers it.
		expect(shapeContains(triangle, { x: 6, y: 20 })).toBe(false);
		expect(shapeContains(triangle, { x: 15, y: 20 })).toBe(true);
	});

	it("asks every chosen region, any of which may take the point", () => {
		expect(selectionsContain([rect], { x: 60, y: 45 })).toBe(true);
		expect(selectionsContain([rect, triangle], { x: 15, y: 10 })).toBe(true);
		expect(selectionsContain([rect, triangle], { x: 0, y: 0 })).toBe(false);
		expect(selectionsContain([], { x: 60, y: 45 })).toBe(false);
	});
});
