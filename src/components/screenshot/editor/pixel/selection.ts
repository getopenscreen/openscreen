import type { CropRect, SelectionShape } from "../model/types";
import { createCanvas } from "./canvas";
import type { Pixels, Rgb } from "./pixels";

export type {
	EllipseShape,
	PolygonShape,
	RectangleShape,
	SelectionShape,
} from "../model/types";

/**
 * Which pixels of an image a selection covers: 0 outside, 255 inside, and in
 * between along an anti-aliased edge.
 */
export interface Mask {
	width: number;
	height: number;
	data: Uint8Array;
}

/** Rasterizes shapes into one mask for an image of the given size. */
export function rasterizeSelection(shapes: SelectionShape[], width: number, height: number): Mask {
	const context = createCanvas(width, height);
	context.fillStyle = "#ffffff";
	for (const shape of shapes) {
		context.beginPath();
		if (shape.kind === "polygon") {
			context.moveTo(shape.points[0], shape.points[1]);
			for (let index = 2; index < shape.points.length; index += 2) {
				context.lineTo(shape.points[index], shape.points[index + 1]);
			}
			context.closePath();
		} else if (shape.kind === "ellipse") {
			context.ellipse(
				shape.x + shape.width / 2,
				shape.y + shape.height / 2,
				Math.abs(shape.width / 2),
				Math.abs(shape.height / 2),
				0,
				0,
				2 * Math.PI,
			);
		} else {
			context.rect(shape.x, shape.y, shape.width, shape.height);
		}
		context.fill();
	}
	const data = new Uint8Array(width * height);
	const rgba = context.getImageData(0, 0, width, height).data;
	for (let index = 0; index < data.length; index++) data[index] = rgba[index * 4 + 3];
	return { width, height, data };
}

/** The smallest rectangle around every covered pixel, or null for an empty mask. */
export function maskBounds(mask: Mask): CropRect | null {
	let left = mask.width;
	let top = mask.height;
	let right = -1;
	let bottom = -1;
	for (let index = 0; index < mask.data.length; index++) {
		if (mask.data[index] === 0) continue;
		const x = index % mask.width;
		const y = (index - x) / mask.width;
		if (x < left) left = x;
		if (x > right) right = x;
		if (y < top) top = y;
		if (y > bottom) bottom = y;
	}
	if (right < 0) return null;
	return { x: left, y: top, width: right - left + 1, height: bottom - top + 1 };
}

/** The selected pixels of an image, cropped to the bounds they were copied from. */
export interface SelectionPixels {
	pixels: Pixels;
	bounds: CropRect;
}

/**
 * Copies the selected pixels out of an image, transparent wherever the mask
 * does not reach. Returns null for an empty mask. The mask must have been
 * rasterized for this image's size.
 */
export function copyMasked(pixels: Pixels, mask: Mask): SelectionPixels | null {
	const bounds = maskBounds(mask);
	if (!bounds) return null;
	const data = new Uint8ClampedArray(bounds.width * bounds.height * 4);
	for (let y = 0; y < bounds.height; y++) {
		for (let x = 0; x < bounds.width; x++) {
			const coverage = mask.data[(bounds.y + y) * mask.width + bounds.x + x];
			if (coverage === 0) continue;
			const source = ((bounds.y + y) * pixels.width + bounds.x + x) * 4;
			const target = (y * bounds.width + x) * 4;
			data[target] = pixels.data[source];
			data[target + 1] = pixels.data[source + 1];
			data[target + 2] = pixels.data[source + 2];
			data[target + 3] = pixels.data[source + 3] * (coverage / 255);
		}
	}
	return { pixels: { data, width: bounds.width, height: bounds.height }, bounds };
}

/** Turns the selected pixels transparent in place, fading the anti-aliased edge. */
export function clearMasked(pixels: Pixels, mask: Mask): void {
	for (let index = 0; index < mask.data.length; index++) {
		const coverage = mask.data[index];
		if (coverage === 0) continue;
		pixels.data[index * 4 + 3] = pixels.data[index * 4 + 3] * (1 - coverage / 255);
	}
}

/** Reads the colour the option bar's colour input provides: "#rgb" or "#rrggbb". */
export function hexToRgb(color: string): Rgb | null {
	const match = /^#([0-9a-f]{3,8})$/i.exec(color.trim());
	if (!match) return null;
	const hex = match[1];
	if (hex.length === 3) {
		return {
			red: Number.parseInt(hex[0] + hex[0], 16),
			green: Number.parseInt(hex[1] + hex[1], 16),
			blue: Number.parseInt(hex[2] + hex[2], 16),
		};
	}
	return {
		red: Number.parseInt(hex.slice(0, 2), 16),
		green: Number.parseInt(hex.slice(2, 4), 16),
		blue: Number.parseInt(hex.slice(4, 6), 16),
	};
}

/**
 * Paints the selected pixels with one colour, in place, the way a fill would:
 * source over at the mask's coverage, so an anti-aliased edge blends into it.
 */
export function fillMasked(pixels: Pixels, mask: Mask, color: Rgb): void {
	for (let index = 0; index < mask.data.length; index++) {
		const coverage = mask.data[index] / 255;
		if (coverage === 0) continue;
		const offset = index * 4;
		const targetAlpha = pixels.data[offset + 3] / 255;
		const alpha = coverage + targetAlpha * (1 - coverage);
		if (alpha === 0) continue;
		for (let channel = 0; channel < 3; channel++) {
			pixels.data[offset + channel] =
				((channel === 0 ? color.red : channel === 1 ? color.green : color.blue) * coverage +
					pixels.data[offset + channel] * targetAlpha * (1 - coverage)) /
				alpha;
		}
		pixels.data[offset + 3] = alpha * 255;
	}
}

/** Draws pixels onto an image at an offset, in place, as the canvas would: source over. */
export function compositePixels(target: Pixels, source: Pixels, dx: number, dy: number): void {
	const left = Math.max(0, dx);
	const top = Math.max(0, dy);
	const right = Math.min(target.width, dx + source.width);
	const bottom = Math.min(target.height, dy + source.height);
	for (let y = top; y < bottom; y++) {
		for (let x = left; x < right; x++) {
			const sourceOffset = ((y - dy) * source.width + (x - dx)) * 4;
			const sourceAlpha = source.data[sourceOffset + 3] / 255;
			if (sourceAlpha === 0) continue;
			const targetOffset = (y * target.width + x) * 4;
			const targetAlpha = target.data[targetOffset + 3] / 255;
			const alpha = sourceAlpha + targetAlpha * (1 - sourceAlpha);
			for (let channel = 0; channel < 3; channel++) {
				target.data[targetOffset + channel] =
					(source.data[sourceOffset + channel] * sourceAlpha +
						target.data[targetOffset + channel] * targetAlpha * (1 - sourceAlpha)) /
					alpha;
			}
			target.data[targetOffset + 3] = alpha * 255;
		}
	}
}

/**
 * Moves the selected pixels of an image by a whole-pixel offset, in place, or
 * leaves a copy behind them. Returns the rectangle the pixels landed in, or
 * null for an empty mask.
 */
export function moveMasked(
	pixels: Pixels,
	mask: Mask,
	dx: number,
	dy: number,
	mode: "move" | "copy",
): CropRect | null {
	const copied = copyMasked(pixels, mask);
	if (!copied) return null;
	if (mode === "move") clearMasked(pixels, mask);
	const x = copied.bounds.x + Math.round(dx);
	const y = copied.bounds.y + Math.round(dy);
	compositePixels(pixels, copied.pixels, x, y);
	return { x, y, width: copied.bounds.width, height: copied.bounds.height };
}
