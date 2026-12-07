import { bitmapOf, createCanvas, type Drawable } from "./canvas";
import type { Pixels, Rgb } from "./pixels";

/** Paints a frame of the colour just inside every edge, in place. */
export function framePixels(pixels: Pixels, width: number, color: Rgb): void {
	const band = Math.max(1, Math.round(width));
	for (let y = 0; y < pixels.height; y++) {
		for (let x = 0; x < pixels.width; x++) {
			const onFrame = x < band || y < band || x >= pixels.width - band || y >= pixels.height - band;
			if (!onFrame) continue;
			const offset = (y * pixels.width + x) * 4;
			pixels.data[offset] = color.red;
			pixels.data[offset + 1] = color.green;
			pixels.data[offset + 2] = color.blue;
			pixels.data[offset + 3] = 255;
		}
	}
}

/**
 * Puts the picture in drop shadow: the canvas grows by the margin all round,
 * a soft dark block sits behind the picture, and the picture lands on it.
 */
export function shadowCanvas(source: Drawable, margin: number, color: Rgb): ImageBitmap {
	const band = Math.max(2, Math.round(margin));
	const width = source.width + band * 2;
	const height = source.height + band * 2;
	const context = createCanvas(width, height);
	// The shadow: the picture's own rectangle, offset, darkened and blurred.
	const shadow = createCanvas(width, height);
	shadow.fillStyle = `rgba(${color.red}, ${color.green}, ${color.blue}, 0.6)`;
	shadow.fillRect(band / 2, band / 2, source.width + band, source.height + band);
	const softened = shadow.canvas;
	const blur = createCanvas(width, height);
	blur.filter = "blur(6px)";
	blur.drawImage(softened, 0, 0);
	context.drawImage(blur.canvas, 0, 0);
	context.drawImage(source, band, band);
	return bitmapOf(context.canvas);
}

/**
 * Tears every edge: the outer band's pixels go clear at random, denser towards
 * the paper's edge, the way a torn strip reads.
 */
export function tornPixels(pixels: Pixels, width: number): void {
	const band = Math.max(2, Math.round(width));
	for (let y = 0; y < pixels.height; y++) {
		for (let x = 0; x < pixels.width; x++) {
			const depth = Math.min(x, y, pixels.width - 1 - x, pixels.height - 1 - y);
			if (depth >= band) continue;
			// The nearer the edge, the likelier the tear takes the pixel away.
			const chance = 1 - depth / band;
			if (Math.random() > chance * 0.9) continue;
			pixels.data[(y * pixels.width + x) * 4 + 3] = 0;
		}
	}
}

/**
 * Fades every edge into the colour over the band, in place — or, with no
 * colour, out to clear.
 */
export function fadePixels(pixels: Pixels, width: number, color: Rgb | null): void {
	const band = Math.max(2, Math.round(width));
	for (let y = 0; y < pixels.height; y++) {
		for (let x = 0; x < pixels.width; x++) {
			const depth = Math.min(x, y, pixels.width - 1 - x, pixels.height - 1 - y);
			if (depth >= band) continue;
			// 0 at the very edge, fully itself at the band's inner line.
			const t = depth / band;
			const offset = (y * pixels.width + x) * 4;
			for (let channel = 0; channel < 3; channel++) {
				const target = color
					? [color.red, color.green, color.blue][channel]
					: pixels.data[offset + channel];
				pixels.data[offset + channel] = pixels.data[offset + channel] * t + target * (1 - t);
			}
			if (!color) pixels.data[offset + 3] = pixels.data[offset + 3] * t;
		}
	}
}
