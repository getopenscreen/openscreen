import type { CropRect, Point, PolygonShape, SelectionShape } from "./types";

/** The shapes a selection may take, in the wording of the Select dropdown. */
export type SelectionMode = "rectangle" | "ellipse" | "polygon" | "freehand";

/** A selection needs a side this long to be kept; a smaller drag was a click. */
const MIN_SHAPE = 1;

/** The smallest rectangle that holds a shape. */
export function shapeBounds(shape: SelectionShape): CropRect {
	if (shape.kind === "polygon") {
		const xs: number[] = [];
		const ys: number[] = [];
		for (let index = 0; index < shape.points.length; index += 2) {
			xs.push(shape.points[index]);
			ys.push(shape.points[index + 1]);
		}
		const left = Math.min(...xs);
		const top = Math.min(...ys);
		return {
			x: left,
			y: top,
			width: Math.max(...xs) - left,
			height: Math.max(...ys) - top,
		};
	}
	return { x: shape.x, y: shape.y, width: shape.width, height: shape.height };
}

/** The rectangle that holds every shape, or null when there is no selection. */
export function unionBounds(shapes: readonly SelectionShape[]): CropRect | null {
	if (shapes.length === 0) return null;
	const bounds = shapes.map(shapeBounds);
	const left = Math.min(...bounds.map((bound) => bound.x));
	const top = Math.min(...bounds.map((bound) => bound.y));
	const right = Math.max(...bounds.map((bound) => bound.x + bound.width));
	const bottom = Math.max(...bounds.map((bound) => bound.y + bound.height));
	return { x: left, y: top, width: right - left, height: bottom - top };
}

/** Whether a point of the image lies inside one chosen region. */
export function shapeContains(shape: SelectionShape, point: Point): boolean {
	if (shape.kind === "polygon") {
		// Ray casting: a point is inside when a ray towards the right crosses the
		// outline an odd number of times.
		let inside = false;
		const count = shape.points.length / 2;
		for (let index = 0; index < count; index++) {
			const ax = shape.points[index * 2];
			const ay = shape.points[index * 2 + 1];
			const bx = shape.points[((index + 1) % count) * 2];
			const by = shape.points[((index + 1) % count) * 2 + 1];
			if (ay > point.y !== by > point.y) {
				const crossing = ax + ((point.y - ay) / (by - ay)) * (bx - ax);
				if (point.x < crossing) inside = !inside;
			}
		}
		return inside;
	}
	if (shape.kind === "ellipse") {
		const rx = Math.abs(shape.width / 2);
		const ry = Math.abs(shape.height / 2);
		if (rx === 0 || ry === 0) return false;
		const dx = (point.x - (shape.x + shape.width / 2)) / rx;
		const dy = (point.y - (shape.y + shape.height / 2)) / ry;
		return dx * dx + dy * dy <= 1;
	}
	return (
		point.x >= shape.x &&
		point.y >= shape.y &&
		point.x <= shape.x + shape.width &&
		point.y <= shape.y + shape.height
	);
}

/** Whether a point of the image lies inside any chosen region. */
export function selectionsContain(shapes: readonly SelectionShape[], point: Point): boolean {
	return shapes.some((shape) => shapeContains(shape, point));
}

/** Shifts a shape, keeping its size. */
export function moveShape(shape: SelectionShape, dx: number, dy: number): SelectionShape {
	if (shape.kind === "polygon") {
		const points = shape.points.map((value, index) => (index % 2 === 0 ? value + dx : value + dy));
		return { ...shape, points };
	}
	return { ...shape, x: shape.x + dx, y: shape.y + dy };
}

/**
 * Grows a shape by one pixel out of one edge (a negative delta shrinks it).
 * Returns the shape, or null when shrinking would collapse that side: the key
 * press then does nothing rather than turning the selection inside out.
 */
export function resizeShapeEdge(
	shape: SelectionShape,
	edge: "left" | "right" | "top" | "bottom",
	delta: number,
): SelectionShape | null {
	if (shape.kind === "polygon") {
		const bounds = shapeBounds(shape);
		const grown = resizeBox(bounds, edge, delta);
		if (!grown || grown.width < MIN_SHAPE || grown.height < MIN_SHAPE) return null;
		const scaleX = grown.width / Math.max(1, bounds.width);
		const scaleY = grown.height / Math.max(1, bounds.height);
		const points = shape.points.map((value, index) => {
			const base = index % 2 === 0 ? bounds.x : bounds.y;
			const scale = index % 2 === 0 ? scaleX : scaleY;
			const origin = index % 2 === 0 ? grown.x : grown.y;
			return origin + (value - base) * scale;
		});
		return { ...shape, points };
	}
	return resizeBox(shape, edge, delta) as SelectionShape | null;
}

/** The box grown by the delta out of one edge, or null when that side would collapse. */
function resizeBox(
	box: CropRect,
	edge: "left" | "right" | "top" | "bottom",
	delta: number,
): CropRect | null {
	const next = { ...box };
	// A positive delta always makes the box bigger, whichever edge it names.
	if (edge === "left") {
		next.x -= delta;
		next.width += delta;
	} else if (edge === "right") {
		next.width += delta;
	} else if (edge === "top") {
		next.y -= delta;
		next.height += delta;
	} else {
		next.height += delta;
	}
	if (next.width < MIN_SHAPE || next.height < MIN_SHAPE) return null;
	return next;
}

/** A polygon from drag or click points, or null until it has enough of them. */
export function closePolygon(points: Point[]): PolygonShape | null {
	const flat: number[] = [];
	for (const point of points) {
		// A repeated tail point says nothing about the outline.
		const last = flat.length;
		if (last >= 2 && flat[last - 2] === point.x && flat[last - 1] === point.y) continue;
		flat.push(point.x, point.y);
	}
	if (flat.length < 6) return null;
	return { kind: "polygon", points: flat };
}

/**
 * The polygon a freehand drag leaves: corners that only retrace the path are
 * dropped, so a wobbly loop stays a handful of points.
 */
export function simplifyFreehand(points: Point[], tolerance = 2): Point[] {
	if (points.length < 3) return points;
	const kept: Point[] = [points[0]];
	for (const point of points.slice(1)) {
		const last = kept[kept.length - 1];
		if (Math.hypot(point.x - last.x, point.y - last.y) >= tolerance) kept.push(point);
	}
	return kept;
}
