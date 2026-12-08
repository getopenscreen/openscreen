import type { Pixels } from "./pixels";
import type { Mask } from "./selection";

/** The five effects the effect menu turns the pixels through. */
export type EffectName = "sharpen" | "blur" | "invert" | "grayscale" | "sepia";

/** Turns one pixel's channels; the per-effect colour arithmetic. */
type PixelTurn = (red: number, green: number, blue: number) => [number, number, number];

/** Applies a turn to every covered pixel, in place, blended by the mask's coverage. */
function turnPixels(pixels: Pixels, turn: PixelTurn, mask?: Mask): void {
	for (let index = 0; index < pixels.data.length; index += 4) {
		const coverage = mask ? mask.data[index / 4] / 255 : 1;
		if (coverage === 0) continue;
		const [r, g, b] = turn(pixels.data[index], pixels.data[index + 1], pixels.data[index + 2]);
		pixels.data[index] = pixels.data[index] * (1 - coverage) + r * coverage;
		pixels.data[index + 1] = pixels.data[index + 1] * (1 - coverage) + g * coverage;
		pixels.data[index + 2] = pixels.data[index + 2] * (1 - coverage) + b * coverage;
	}
}

const clamp = (value: number) => Math.max(0, Math.min(255, Math.round(value)));

/** The negative of the pixels. */
export function invertPixels(pixels: Pixels, mask?: Mask): void {
	turnPixels(pixels, (r, g, b) => [255 - r, 255 - g, 255 - b], mask);
}

/** The pixels in shades of grey, by how much light each colour carries. */
export function grayscalePixels(pixels: Pixels, mask?: Mask): void {
	turnPixels(
		pixels,
		(r, g, b) => {
			const grey = clamp(0.299 * r + 0.587 * g + 0.114 * b);
			return [grey, grey, grey];
		},
		mask,
	);
}

/** The pixels in the brown of old photographs. */
export function sepiaPixels(pixels: Pixels, mask?: Mask): void {
	turnPixels(
		pixels,
		(r, g, b) => [
			clamp(0.393 * r + 0.769 * g + 0.189 * b),
			clamp(0.349 * r + 0.686 * g + 0.168 * b),
			clamp(0.272 * r + 0.534 * g + 0.131 * b),
		],
		mask,
	);
}

/**
 * The pixels through a 3×3 kernel. Every pixel reads its neighbours, clamped at
 * the edges; the covered pixels take the kernel's mix, blended by the coverage.
 */
function convolvePixels(pixels: Pixels, kernel: number[], divisor: number, mask?: Mask): void {
	const { width, height, data } = pixels;
	const original = new Uint8ClampedArray(data);
	const at = (x: number, y: number) => {
		const cx = Math.max(0, Math.min(width - 1, x));
		const cy = Math.max(0, Math.min(height - 1, y));
		return (cy * width + cx) * 4;
	};
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			const index = (y * width + x) * 4;
			const coverage = mask ? mask.data[y * width + x] / 255 : 1;
			if (coverage === 0) continue;
			let sum = [0, 0, 0];
			let cell = 0;
			for (let ky = -1; ky <= 1; ky++) {
				for (let kx = -1; kx <= 1; kx++) {
					const weight = kernel[cell++];
					const source = at(x + kx, y + ky);
					sum = [
						sum[0] + original[source] * weight,
						sum[1] + original[source + 1] * weight,
						sum[2] + original[source + 2] * weight,
					];
				}
			}
			const [r, g, b] = [clamp(sum[0] / divisor), clamp(sum[1] / divisor), clamp(sum[2] / divisor)];
			data[index] = data[index] * (1 - coverage) + r * coverage;
			data[index + 1] = data[index + 1] * (1 - coverage) + g * coverage;
			data[index + 2] = data[index + 2] * (1 - coverage) + b * coverage;
		}
	}
}

/** The edges come out: a light unsharp box over the neighbourhood. */
export function sharpenPixels(pixels: Pixels, mask?: Mask): void {
	convolvePixels(pixels, [0, -1, 0, -1, 5, -1, 0, -1, 0], 1, mask);
}

/** One pass of a 3×3 box average, which softens the picture the way a blur does. */
export function blurPixels(pixels: Pixels, mask?: Mask): void {
	convolvePixels(pixels, [1, 1, 1, 1, 1, 1, 1, 1, 1], 9, mask);
}

/** The one effect a name asks for. */
export function applyEffectPixels(pixels: Pixels, name: EffectName, mask?: Mask): void {
	switch (name) {
		case "sharpen":
			sharpenPixels(pixels, mask);
			return;
		case "blur":
			blurPixels(pixels, mask);
			return;
		case "invert":
			invertPixels(pixels, mask);
			return;
		case "grayscale":
			grayscalePixels(pixels, mask);
			return;
		case "sepia":
			sepiaPixels(pixels, mask);
			return;
	}
}
