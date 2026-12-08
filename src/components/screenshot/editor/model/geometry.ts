import type {
	BoxObject,
	CropRect,
	CurveObject,
	DrawObject,
	ObjectOrder,
	ObjectPatch,
	PathObject,
	Point,
} from "./types";

export function isBoxObject(object: DrawObject): object is BoxObject {
	return (
		object.kind === "rectangle" ||
		object.kind === "redact" ||
		object.kind === "blur" ||
		object.kind === "image" ||
		object.kind === "ellipse" ||
		object.kind === "bracket"
	);
}

export function isPathObject(object: DrawObject): object is PathObject {
	return (
		object.kind === "pen" ||
		object.kind === "arrow" ||
		object.kind === "polyline" ||
		object.kind === "elbow" ||
		object.kind === "curve"
	);
}

/**
 * The three drag handles of a curve, on the image: its two ends and the
 * control point between them, which bends the shaft without moving an end.
 */
export function curveHandles(object: CurveObject): {
	start: Point;
	control: Point;
	end: Point;
} {
	return {
		start: { x: object.x + object.points[0], y: object.y + object.points[1] },
		control: { x: object.x + object.points[2], y: object.y + object.points[3] },
		end: { x: object.x + object.points[4], y: object.y + object.points[5] },
	};
}

/** Puts one curve handle at an image point; the other two stay where they were. */
export function moveCurvePoint(
	object: CurveObject,
	which: "start" | "control" | "end",
	to: Point,
): CurveObject {
	const points = [...object.points];
	const at = which === "start" ? 0 : which === "control" ? 2 : 4;
	points[at] = to.x - object.x;
	points[at + 1] = to.y - object.y;
	return { ...object, points };
}

/** The smallest rectangle that holds an object on the image, for hit tests. */
export function objectBoundsOf(object: DrawObject): CropRect {
	if (isBoxObject(object))
		return { x: object.x, y: object.y, width: object.width, height: object.height };
	if (isPathObject(object) || object.kind === "polygon" || object.kind === "highlightLine") {
		const points = object.points;
		let left = Number.POSITIVE_INFINITY;
		let top = Number.POSITIVE_INFINITY;
		let right = Number.NEGATIVE_INFINITY;
		let bottom = Number.NEGATIVE_INFINITY;
		for (let index = 0; index < points.length; index += 2) {
			left = Math.min(left, points[index]);
			right = Math.max(right, points[index]);
			top = Math.min(top, points[index + 1]);
			bottom = Math.max(bottom, points[index + 1]);
		}
		return { x: object.x + left, y: object.y + top, width: right - left, height: bottom - top };
	}
	if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		const side = object.strokeWidth * 4;
		return { x: object.x - side / 2, y: object.y - side / 2, width: side, height: side };
	}
	// A text's box may be smaller than the text it holds.
	const width = Math.max(object.width, object.fontSize * 5);
	const height = Math.max(object.height, object.fontSize * 1.5);
	return { x: object.x, y: object.y, width, height };
}

/** A rotate gesture reports an unbounded signed angle; stored rotations stay within [0, 360). */
export function normalizeRotation(degrees: number): number {
	if (!Number.isFinite(degrees)) return 0;
	return ((degrees % 360) + 360) % 360;
}

export function clampCrop(start: Point, end: Point, width: number, height: number): CropRect {
	const left = Math.max(0, Math.min(width - 1, Math.round(Math.min(start.x, end.x))));
	const top = Math.max(0, Math.min(height - 1, Math.round(Math.min(start.y, end.y))));
	const right = Math.max(left + 1, Math.min(width, Math.round(Math.max(start.x, end.x))));
	const bottom = Math.max(top + 1, Math.min(height, Math.round(Math.max(start.y, end.y))));
	return { x: left, y: top, width: right - left, height: bottom - top };
}

/** Shrinks or stretches every object with the image, about the image's top-left corner. */
export function scaleObjects<T extends DrawObject>(
	objects: T[],
	scaleX: number,
	scaleY: number,
): T[] {
	return objects.map((object) => scaleOne(object, scaleX, scaleY));
}

function scaleOne<T extends DrawObject>(object: T, scaleX: number, scaleY: number): T {
	const base = { ...object, x: object.x * scaleX, y: object.y * scaleY };
	if (isBoxObject(object)) {
		return { ...base, width: object.width * scaleX, height: object.height * scaleY };
	}
	if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier")
		return base;
	if (object.kind === "text") {
		return {
			...base,
			fontSize: object.fontSize * scaleY,
			width: object.width * scaleX,
			height: object.height * scaleY,
		};
	}
	const points = object.points.map(
		(value: number, index: number) => value * (index % 2 === 0 ? scaleX : scaleY),
	);
	return { ...base, points };
}

/**
 * Mirrors every object across the image's vertical or horizontal middle. The
 * run of a stroke flips with the shape; a turn reads mirrored too.
 */
export function flipObjects<T extends DrawObject>(
	objects: T[],
	axis: "horizontal" | "vertical",
	width: number,
	height: number,
): T[] {
	return objects.map((object) => flipOne(object, axis, width, height));
}

function flipOne<T extends DrawObject>(
	object: T,
	axis: "horizontal" | "vertical",
	width: number,
	height: number,
): T {
	const span = objectExtent(object);
	const flip = (value: number, size: number, origin: number) => size - origin - value;
	let next: T;
	if (isBoxObject(object)) {
		next = {
			...object,
			x: axis === "horizontal" ? flip(object.width, width, object.x) : object.x,
			y: axis === "vertical" ? flip(object.height, height, object.y) : object.y,
			rotation:
				axis === "horizontal"
					? normalizeRotation(180 - object.rotation)
					: normalizeRotation(-object.rotation),
		} as T;
	} else if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		next = {
			...object,
			x: axis === "horizontal" ? flip(span.width, width, object.x) : object.x,
			y: axis === "vertical" ? flip(span.height, height, object.y) : object.y,
		} as T;
	} else if (object.kind === "text") {
		next = {
			...object,
			x: axis === "horizontal" ? flip(object.width, width, object.x) : object.x,
			y: axis === "vertical" ? flip(object.height, height, object.y) : object.y,
			rotation:
				axis === "horizontal"
					? normalizeRotation(180 - object.rotation)
					: normalizeRotation(-object.rotation),
		} as T;
	} else {
		const points = object.points.map((value: number, index: number) => {
			const isX = index % 2 === 0;
			if (axis === "horizontal") return isX ? span.width - value : value;
			return isX ? value : span.height - value;
		});
		const originX = axis === "horizontal" ? width - object.x - span.width : object.x;
		const originY = axis === "vertical" ? height - object.y - span.height : object.y;
		next = {
			...object,
			x: originX,
			y: originY,
			points,
			rotation:
				axis === "horizontal"
					? normalizeRotation(180 - object.rotation)
					: normalizeRotation(-object.rotation),
		} as T;
	}
	return next;
}

/** The width and height an object covers, whatever it is built from. */
function objectExtent(object: DrawObject): { width: number; height: number } {
	if (isBoxObject(object)) return { width: object.width, height: object.height };
	if (object.kind === "text") return { width: object.width, height: object.height };
	if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		return { width: object.strokeWidth * 4, height: object.strokeWidth * 4 };
	}
	let maxX = 0;
	let maxY = 0;
	for (let index = 0; index < object.points.length; index += 2) {
		maxX = Math.max(maxX, object.points[index]);
		maxY = Math.max(maxY, object.points[index + 1]);
	}
	return { width: maxX, height: maxY };
}

/**
 * Turns every object by an arbitrary angle about the image's centre. The
 * canvas grows to the turn's bounding box, and each shape rides inside it the
 * way its centre did on the old image.
 */
export function rotateObjectsAny<T extends DrawObject>(
	objects: T[],
	degrees: number,
	oldWidth: number,
	oldHeight: number,
	newWidth: number,
	newHeight: number,
): T[] {
	const radians = (degrees * Math.PI) / 180;
	const cos = Math.cos(radians);
	const sin = Math.sin(radians);
	const shiftX = (newWidth - oldWidth) / 2;
	const shiftY = (newHeight - oldHeight) / 2;
	const centreX = oldWidth / 2;
	const centreY = oldHeight / 2;
	return objects.map((object) => {
		const extent = objectExtent(object);
		const boxX =
			isBoxObject(object) || object.kind === "text" ? extent.width / 2 : extent.width / 2;
		const centre = {
			x: object.x + boxX,
			y: object.y + extent.height / 2,
		};
		const turned = {
			x: centreX + (centre.x - centreX) * cos - (centre.y - centreY) * sin + shiftX,
			y: centreY + (centre.x - centreX) * sin + (centre.y - centreY) * cos + shiftY,
		};
		const origin = {
			x: turned.x - boxX,
			y: turned.y - extent.height / 2,
		};
		if (isPathObject(object) || object.kind === "polygon" || object.kind === "highlightLine") {
			// The shape turns about its own box's centre, so it stays centred under the origin.
			const localCentreX = extent.width / 2;
			const localCentreY = extent.height / 2;
			const points = object.points.map((value, index) => {
				const px = index % 2 === 0 ? value : 0;
				const py = index % 2 === 0 ? 0 : value;
				const dx = px - localCentreX;
				const dy = py - localCentreY;
				const rx = dx * cos - dy * sin;
				const ry = dx * sin + dy * cos;
				return index % 2 === 0 ? localCentreX + rx : localCentreY + ry;
			});
			return {
				...object,
				...origin,
				rotation: normalizeRotation(object.rotation + degrees),
				points,
			} as T;
		}
		return { ...object, ...origin, rotation: normalizeRotation(object.rotation + degrees) } as T;
	});
}

/** Shifts every object by the crop's origin so it keeps its place on the cropped image. */
export function cropObjects<T extends DrawObject>(objects: T[], crop: CropRect): T[] {
	return objects.map((object) => ({ ...object, x: object.x - crop.x, y: object.y - crop.y }));
}

/**
 * Quarter turn of an image that was `oldHeight` pixels tall: objects turn with
 * the image around its corner, not around their own centres.
 */
export function rotateObjects<T extends DrawObject>(objects: T[], oldHeight: number): T[] {
	return objects.map((object) => ({
		...object,
		x: oldHeight - object.y,
		y: object.x,
		rotation: normalizeRotation(object.rotation + 90),
	}));
}

/**
 * Applies a drag or rotate gesture to one object. Returns null when the
 * gesture left it exactly where it was, so the caller can skip the undo step
 * that a plain click on a shape would otherwise push onto the history.
 */
export function placeObject<T extends DrawObject>(
	objects: T[],
	id: string,
	placement: { x: number; y: number; rotation: number },
): T[] | null {
	const original = objects.find((object) => object.id === id);
	if (!original) return null;
	const rotation = normalizeRotation(placement.rotation);
	if (original.x === placement.x && original.y === placement.y && original.rotation === rotation) {
		return null;
	}
	return objects.map((object) =>
		object.id === id ? { ...object, x: placement.x, y: placement.y, rotation } : object,
	);
}

/** Copies one object to sit directly above its source in paint order. */
export function duplicateObject<T extends DrawObject>(
	objects: T[],
	id: string,
	newId: string,
	offset = 12,
): T[] | null {
	const index = objects.findIndex((object) => object.id === id);
	if (
		index < 0 ||
		!newId ||
		objects.some((object) => object.id === newId) ||
		!Number.isFinite(offset)
	)
		return null;
	const source = objects[index];
	const x = source.x + offset;
	const y = source.y + offset;
	if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
	const moved = { ...source, id: newId, x, y };
	const duplicate: T = isPathObject(source) ? { ...moved, points: [...source.points] } : moved;
	return [...objects.slice(0, index + 1), duplicate, ...objects.slice(index + 1)];
}

/** Moves one object by a precise delta without mutating the current state. */
export function nudgeObject<T extends DrawObject>(
	objects: T[],
	id: string,
	dx: number,
	dy: number,
): T[] | null {
	if (!Number.isFinite(dx) || !Number.isFinite(dy) || (dx === 0 && dy === 0)) return null;
	const index = objects.findIndex((object) => object.id === id);
	if (index < 0) return null;
	const source = objects[index];
	const x = source.x + dx;
	const y = source.y + dy;
	if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
	const next = [...objects];
	next[index] = { ...source, x, y };
	return next;
}

/** Reorders one object in the array used as the paint order. */
export function reorderObject<T extends DrawObject>(
	objects: T[],
	id: string,
	direction: ObjectOrder,
): T[] | null {
	const index = objects.findIndex((object) => object.id === id);
	if (index < 0) return null;
	const last = objects.length - 1;
	const target =
		direction === "back"
			? 0
			: direction === "front"
				? last
				: direction === "backward"
					? index - 1
					: index + 1;
	if (target < 0 || target > last || target === index) return null;
	const next = [...objects];
	const [moved] = next.splice(index, 1);
	next.splice(target, 0, moved);
	return next;
}

/** Below this the handles sit on top of each other and the angle is meaningless. */
const MIN_HANDLE_SPAN = 1;
const MIN_FONT_SIZE = 6;
const MIN_TRANSFORM_SCALE = 0.01;

/**
 * Vector from an object's origin to its far handle, in its own unrotated
 * space. Only the renderer knows how wide a text run is, so callers measure it
 * and pass it in; the fallback keeps the handle far enough away to stay
 * draggable when the measurement is unavailable.
 */
function localSpan(object: DrawObject, textSpan: number): Point {
	if (object.kind === "text") {
		return { x: Math.max(textSpan, object.fontSize, MIN_HANDLE_SPAN), y: 0 };
	}
	if (isBoxObject(object)) return { x: object.width, y: object.height };
	// A badge or an emoji has no far end to reach for.
	if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		return { x: MIN_HANDLE_SPAN, y: 0 };
	}
	const points = object.points;
	if (points.length < 4) return { x: MIN_HANDLE_SPAN, y: 0 };
	return {
		x: points[points.length - 2] - points[0],
		y: points[points.length - 1] - points[1],
	};
}

function rotatePoint(point: Point, degrees: number): Point {
	const radians = (degrees * Math.PI) / 180;
	const cos = Math.cos(radians);
	const sin = Math.sin(radians);
	return { x: point.x * cos - point.y * sin, y: point.x * sin + point.y * cos };
}

/**
 * The two drag handles of an object: its origin and its far end. Dragging
 * either one both re-aims and rescales the object, so a single pair of
 * handles covers rotation and stretching.
 */
export function objectHandles(object: DrawObject, textSpan = 0): { start: Point; end: Point } {
	const span = rotatePoint(localSpan(object, textSpan), object.rotation);
	const start = { x: object.x, y: object.y };
	return { start, end: { x: start.x + span.x, y: start.y + span.y } };
}

/**
 * Re-aims and resizes an object so the dragged handle lands on `to` while the
 * opposite handle stays put. Stroke width is deliberately left alone: it is a
 * tool setting, not part of the shape's geometry.
 */
export function resizeObject<T extends DrawObject>(
	object: T,
	handle: "start" | "end",
	to: Point,
	textSpan = 0,
): T {
	if (!Number.isFinite(to.x) || !Number.isFinite(to.y)) return object;
	const local = localSpan(object, textSpan);
	const baseLength = Math.hypot(local.x, local.y);
	if (baseLength < MIN_HANDLE_SPAN) return object;
	const handles = objectHandles(object, textSpan);
	const start = handle === "end" ? handles.start : to;
	const end = handle === "end" ? to : handles.end;
	const vector = { x: end.x - start.x, y: end.y - start.y };
	const length = Math.hypot(vector.x, vector.y);
	if (length < MIN_HANDLE_SPAN) return object;
	const scale = length / baseLength;
	const rotation = normalizeRotation(
		((Math.atan2(vector.y, vector.x) - Math.atan2(local.y, local.x)) * 180) / Math.PI,
	);
	const placed = { x: start.x, y: start.y, rotation };
	if (object.kind === "text") {
		return { ...object, ...placed, fontSize: Math.max(MIN_FONT_SIZE, object.fontSize * scale) };
	}
	if (isBoxObject(object)) {
		return { ...object, ...placed, width: object.width * scale, height: object.height * scale };
	}
	if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		return { ...object, ...placed };
	}
	return { ...object, ...placed, points: object.points.map((value: number) => value * scale) };
}

/**
 * Changes some properties of one object. Returns null when the patch leaves
 * it exactly as it was, so a form that is submitted unchanged takes no undo
 * step. A rotation is stored normalized like any other, and a property the
 * object's kind does not have is ignored rather than added.
 */
export function patchObject<T extends DrawObject>(object: T, patch: ObjectPatch): T | null {
	const next: Record<string, unknown> = { ...object };
	let changed = false;
	for (const key of Object.keys(patch) as (keyof ObjectPatch)[]) {
		const value = patch[key];
		if (value === undefined || !(key in object)) continue;
		const stored =
			typeof value === "number" && key === "rotation" ? normalizeRotation(value) : value;
		if (Object.is(next[key], stored)) continue;
		next[key] = stored;
		changed = true;
	}
	return changed ? (next as unknown as T) : null;
}

export interface ObjectTransform {
	x: number;
	y: number;
	rotation: number;
	scaleX: number;
	scaleY: number;
}

/**
 * Commits a drag, rotate or scale gesture into the object's stored geometry.
 * The gesture's scale is deliberately not persisted: text remains uniformly
 * sized, while boxes and point paths absorb each axis independently. Returns
 * null when the gesture changed nothing or would collapse the object.
 */
export function transformObject<T extends DrawObject>(
	object: T,
	transform: ObjectTransform,
): T | null {
	const { x, y, rotation: rawRotation, scaleX, scaleY } = transform;
	if (
		![x, y, rawRotation, scaleX, scaleY].every(Number.isFinite) ||
		scaleX < MIN_TRANSFORM_SCALE ||
		scaleY < MIN_TRANSFORM_SCALE
	)
		return null;

	const rotation = normalizeRotation(rawRotation);
	let next: T;
	let geometryChanged: boolean;

	if (object.kind === "text") {
		const fontSize = object.fontSize * Math.min(scaleX, scaleY);
		if (!Number.isFinite(fontSize) || fontSize < MIN_FONT_SIZE) return null;
		const boxed = object.width > 0 && object.height > 0;
		const width = boxed ? object.width * scaleX : object.width;
		const height = boxed ? object.height * scaleY : object.height;
		next = { ...object, x, y, rotation, fontSize, width, height };
		geometryChanged =
			fontSize !== object.fontSize || width !== object.width || height !== object.height;
	} else if (isBoxObject(object)) {
		const width = object.width * scaleX;
		const height = object.height * scaleY;
		if (
			!Number.isFinite(width) ||
			!Number.isFinite(height) ||
			width < MIN_HANDLE_SPAN ||
			height < MIN_HANDLE_SPAN
		)
			return null;
		next = { ...object, x, y, rotation, width, height };
		geometryChanged = width !== object.width || height !== object.height;
	} else if (object.kind === "badge" || object.kind === "emoji" || object.kind === "magnifier") {
		next = { ...object, x, y, rotation };
		geometryChanged =
			next.x !== object.x || next.y !== object.y || next.rotation !== object.rotation;
	} else {
		const points = object.points.map(
			(value: number, index: number) => value * (index % 2 === 0 ? scaleX : scaleY),
		);
		if (points.some((value) => !Number.isFinite(value))) return null;
		const xs = points.filter((_value, index) => index % 2 === 0);
		const ys = points.filter((_value, index) => index % 2 === 1);
		const width = Math.max(...xs) - Math.min(...xs);
		const height = Math.max(...ys) - Math.min(...ys);
		if (!Number.isFinite(width) || !Number.isFinite(height) || Math.max(width, height) < 1)
			return null;
		next = { ...object, x, y, rotation, points };
		geometryChanged = points.some((value, index) => value !== object.points[index]);
	}

	if (!geometryChanged && x === object.x && y === object.y && rotation === object.rotation)
		return null;
	return next;
}
