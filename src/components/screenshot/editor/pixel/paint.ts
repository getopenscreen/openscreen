import type { Pixels, Rgb } from "./pixels";

/** Paints one filled square of the colour over the point, in place. */
export function stampBrush(pixels: Pixels, x: number, y: number, radius: number, color: Rgb): void {
	for (let dy = -radius; dy <= radius; dy++) {
		for (let dx = -radius; dx <= radius; dx++) {
			const px = x + dx;
			const py = y + dy;
			if (px < 0 || py < 0 || px >= pixels.width || py >= pixels.height) continue;
			const offset = (py * pixels.width + px) * 4;
			pixels.data[offset] = color.red;
			pixels.data[offset + 1] = color.green;
			pixels.data[offset + 2] = color.blue;
			pixels.data[offset + 3] = 255;
		}
	}
}

/** Clears one filled square of pixels to transparency, in place. */
export function eraseAt(pixels: Pixels, x: number, y: number, radius: number): void {
	for (let dy = -radius; dy <= radius; dy++) {
		for (let dx = -radius; dx <= radius; dx++) {
			const px = x + dx;
			const py = y + dy;
			if (px < 0 || py < 0 || px >= pixels.width || py >= pixels.height) continue;
			pixels.data[(py * pixels.width + px) * 4 + 3] = 0;
		}
	}
}

/**
 * Floods the run of pixels that match the colour at the point — within the
 * tolerance of it — with the new colour, in place. Alpha takes no part: a
 * translucent region fills like an opaque one of the same colours.
 */
export function floodFill(
	pixels: Pixels,
	x: number,
	y: number,
	color: Rgb,
	tolerance: number,
): void {
	const start = (y * pixels.width + x) * 4;
	const from = [pixels.data[start], pixels.data[start + 1], pixels.data[start + 2]];
	const matches = (offset: number) => {
		const dr = pixels.data[offset] - from[0];
		const dg = pixels.data[offset + 1] - from[1];
		const db = pixels.data[offset + 2] - from[2];
		return Math.sqrt(dr * dr + dg * dg + db * db) <= tolerance;
	};
	const seen = new Uint8Array(pixels.width * pixels.height);
	const stack: number[] = [x, y];
	while (stack.length > 0) {
		const py = stack.pop() as number;
		const px = stack.pop() as number;
		if (px < 0 || py < 0 || px >= pixels.width || py >= pixels.height) continue;
		const cell = py * pixels.width + px;
		if (seen[cell]) continue;
		const offset = cell * 4;
		if (!matches(offset)) continue;
		seen[cell] = 1;
		pixels.data[offset] = color.red;
		pixels.data[offset + 1] = color.green;
		pixels.data[offset + 2] = color.blue;
		pixels.data[offset + 3] = 255;
		stack.push(px + 1, py, px - 1, py, px, py + 1, px, py - 1);
	}
}
