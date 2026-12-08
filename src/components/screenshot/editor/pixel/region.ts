import type { BlurMode } from "../model/types";
import type { Pixels, Rgb } from "./pixels";
import type { Mask } from "./selection";

const clamp = (value: number) => Math.max(0, Math.min(255, Math.round(value)));

/** Mixes `to` into `from` by the coverage, 0 to 1. */
function blend(from: number, to: number, coverage: number): number {
	return from * (1 - coverage) + to * coverage;
}

/**
 * Blurs or pixelates the pixels the mask covers, in place. The whole picture
 * is turned on a copy and only the covered pixels take it, blended by the
 * coverage so an anti-aliased edge keeps its step.
 */
export function softenRegion(pixels: Pixels, mask: Mask, mode: BlurMode, strength: number): void {
	const turned = new Uint8ClampedArray(pixels.data);
	const size = Math.max(2, Math.round(strength));
	if (mode === "blur") {
		// Three box passes read as one smooth blur.
		for (let pass = 0; pass < 3; pass++) boxPass(turned, pixels.width, pixels.height, size);
	} else {
		pixelatePass(turned, pixels.width, pixels.height, size);
	}
	for (let index = 0; index < mask.data.length; index++) {
		const coverage = mask.data[index] / 255;
		if (coverage === 0) continue;
		pixels.data[index * 4] = blend(pixels.data[index * 4], turned[index * 4], coverage);
		pixels.data[index * 4 + 1] = blend(pixels.data[index * 4 + 1], turned[index * 4 + 1], coverage);
		pixels.data[index * 4 + 2] = blend(pixels.data[index * 4 + 2], turned[index * 4 + 2], coverage);
	}
}

/** One horizontal-then-vertical box average, in place. */
function boxPass(data: Uint8ClampedArray, width: number, height: number, size: number): void {
	const half = Math.max(1, Math.floor(size / 2));
	const horizontal = new Uint8ClampedArray(data);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			for (let channel = 0; channel < 3; channel++) {
				let sum = 0;
				let count = 0;
				for (let dx = -half; dx <= half; dx++) {
					const cx = Math.max(0, Math.min(width - 1, x + dx));
					sum += horizontal[(y * width + cx) * 4 + channel];
					count++;
				}
				data[(y * width + x) * 4 + channel] = clamp(sum / count);
			}
		}
	}
	const vertical = new Uint8ClampedArray(data);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			for (let channel = 0; channel < 3; channel++) {
				let sum = 0;
				let count = 0;
				for (let dy = -half; dy <= half; dy++) {
					const cy = Math.max(0, Math.min(height - 1, y + dy));
					sum += vertical[(cy * width + x) * 4 + channel];
					count++;
				}
				data[(y * width + x) * 4 + channel] = clamp(sum / count);
			}
		}
	}
}

/** Replaces every size×size block with its average colour, in place. */
function pixelatePass(data: Uint8ClampedArray, width: number, height: number, size: number): void {
	for (let by = 0; by < height; by += size) {
		for (let bx = 0; bx < width; bx += size) {
			let sums = [0, 0, 0];
			let count = 0;
			for (let y = by; y < Math.min(height, by + size); y++) {
				for (let x = bx; x < Math.min(width, bx + size); x++) {
					const offset = (y * width + x) * 4;
					sums = [sums[0] + data[offset], sums[1] + data[offset + 1], sums[2] + data[offset + 2]];
					count++;
				}
			}
			const average = sums.map((sum) => clamp(sum / count));
			for (let y = by; y < Math.min(height, by + size); y++) {
				for (let x = bx; x < Math.min(width, bx + size); x++) {
					const offset = (y * width + x) * 4;
					data[offset] = average[0];
					data[offset + 1] = average[1];
					data[offset + 2] = average[2];
				}
			}
		}
	}
}

/**
 * The spotlight: the pixels outside the mask dim to the level they are left
 * with, in place. A level of 0.6 leaves the outside at 40% of its light.
 */
export function dimOutside(pixels: Pixels, mask: Mask, level: number): void {
	const keep = Math.max(0, Math.min(1, 1 - level));
	for (let index = 0; index < mask.data.length; index++) {
		const coverage = mask.data[index] / 255;
		// Inside keeps everything; outside keeps only the level; the edge blends.
		const factor = keep * (1 - coverage) + coverage;
		if (factor === 1) continue;
		pixels.data[index * 4] = clamp(pixels.data[index * 4] * factor);
		pixels.data[index * 4 + 1] = clamp(pixels.data[index * 4 + 1] * factor);
		pixels.data[index * 4 + 2] = clamp(pixels.data[index * 4 + 2] * factor);
	}
}

/**
 * The background colour's pixels turn transparent, in place. A pixel within
 * the tolerance of the colour goes fully clear; with anti-aliasing on, the
 * ring just past the tolerance fades out instead of stepping.
 */
export function transparentBackground(
	pixels: Pixels,
	base: Rgb,
	tolerance: number,
	antiAlias: boolean,
): void {
	const feather = antiAlias ? Math.max(1, tolerance) : 0;
	for (let index = 0; index < pixels.data.length; index += 4) {
		const red = pixels.data[index] - base.red;
		const green = pixels.data[index + 1] - base.green;
		const blue = pixels.data[index + 2] - base.blue;
		const distance = Math.sqrt(red * red + green * green + blue * blue);
		let clear = 0;
		if (distance <= tolerance) clear = 1;
		else if (feather > 0 && distance <= tolerance + feather) {
			clear = 1 - (distance - tolerance) / feather;
		}
		if (clear === 0) continue;
		pixels.data[index + 3] = pixels.data[index + 3] * (1 - clear);
	}
}
