import { normalizeRotation } from "../model/geometry";
import { createCanvas, type Drawable, sizeOf } from "./canvas";

/** The pixel size that holds an image once it is turned by `degrees`, clockwise. */
export function rotatedSize(
	width: number,
	height: number,
	degrees: number,
): { width: number; height: number } {
	const turn = normalizeRotation(degrees);
	if (turn === 90 || turn === 270) return { width: height, height: width };
	if (turn === 0 || turn === 180) return { width, height };
	const radians = (turn * Math.PI) / 180;
	const cos = Math.abs(Math.cos(radians));
	const sin = Math.abs(Math.sin(radians));
	return {
		width: Math.ceil(width * cos + height * sin),
		height: Math.ceil(width * sin + height * cos),
	};
}

/**
 * Turns an image clockwise by `degrees` about its centre. The result is sized
 * to keep every corner; what the turn leaves free stays transparent. Quarter
 * turns and half turns move pixels without resampling them.
 */
export function rotateCanvas(source: Drawable, degrees: number): OffscreenCanvas {
	const { width, height } = sizeOf(source);
	const turn = normalizeRotation(degrees);
	const size = rotatedSize(width, height, turn);
	const context = createCanvas(size.width, size.height);
	context.imageSmoothingQuality = "high";
	if (turn === 90) {
		context.translate(height, 0);
		context.rotate(Math.PI / 2);
	} else if (turn === 180) {
		context.translate(width, height);
		context.rotate(Math.PI);
	} else if (turn === 270) {
		context.translate(0, width);
		context.rotate(-Math.PI / 2);
	} else {
		context.translate(size.width / 2, size.height / 2);
		context.rotate((turn * Math.PI) / 180);
		context.drawImage(source, -width / 2, -height / 2);
		return context.canvas;
	}
	context.drawImage(source, 0, 0);
	return context.canvas;
}

/** Mirrors an image left to right, or top to bottom. */
export function flipCanvas(source: Drawable, axis: "horizontal" | "vertical"): OffscreenCanvas {
	const { width, height } = sizeOf(source);
	const context = createCanvas(width, height);
	context.translate(axis === "horizontal" ? width : 0, axis === "vertical" ? height : 0);
	context.scale(axis === "horizontal" ? -1 : 1, axis === "vertical" ? -1 : 1);
	context.drawImage(source, 0, 0);
	return context.canvas;
}
