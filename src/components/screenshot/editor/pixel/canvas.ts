import type { Pixels } from "./pixels";

/** What the pixel ops take as an image: a bitmap, a canvas or a decoded element. */
export type Drawable = ImageBitmap | HTMLCanvasElement | OffscreenCanvas | HTMLImageElement;

/**
 * A software-backed 2D canvas. Every pixel op reads its pixels back sooner or
 * later, so a GPU-backed canvas would only add a round trip.
 */
export function createCanvas(width: number, height: number): OffscreenCanvasRenderingContext2D {
	const canvas = new OffscreenCanvas(width, height);
	const context = canvas.getContext("2d", { willReadFrequently: true });
	if (!context) throw new Error("Canvas is unavailable");
	return context;
}

/** The pixel size an image draws at, whatever kind of drawable it is. */
export function sizeOf(source: Drawable): { width: number; height: number } {
	if (source instanceof HTMLImageElement) {
		return { width: source.naturalWidth, height: source.naturalHeight };
	}
	return { width: source.width, height: source.height };
}

/** Reads a drawable's pixels at its own size. */
export function pixelsOf(source: Drawable): Pixels {
	const { width, height } = sizeOf(source);
	const context = createCanvas(width, height);
	context.drawImage(source, 0, 0);
	return { data: context.getImageData(0, 0, width, height).data, width, height };
}

/** Puts pixels on a canvas of the same size, to draw or encode them. */
export function canvasOf(pixels: Pixels): OffscreenCanvas {
	const context = createCanvas(pixels.width, pixels.height);
	context.putImageData(new ImageData(pixels.data, pixels.width, pixels.height), 0, 0);
	return context.canvas;
}

/** Freezes a canvas into an immutable bitmap. The canvas is left blank. */
export function bitmapOf(canvas: OffscreenCanvas): ImageBitmap {
	return canvas.transferToImageBitmap();
}
