import { createCanvas, type Drawable } from "./canvas";

/**
 * Draws an image at a new pixel size. The highest smoothing setting averages
 * a wide enough neighbourhood that a one-pixel line survives an eightfold
 * shrink; the lower settings drop it.
 */
export function resizeCanvas(source: Drawable, width: number, height: number): OffscreenCanvas {
	const context = createCanvas(width, height);
	context.imageSmoothingQuality = "high";
	context.drawImage(source, 0, 0, width, height);
	return context.canvas;
}
