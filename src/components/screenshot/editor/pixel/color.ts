import type { Pixels } from "./pixels";
import type { Mask } from "./selection";

/** The four colour turns the colour menu offers, each -100 to 100. */
export interface ColorAdjustments {
	/** Shifts every channel up or down. */
	brightness: number;
	/** Stretches or squeezes the difference around the middle. */
	contrast: number;
	/** Multiplies the light the way an exposure turn does. */
	exposure: number;
	/** Pulls the colours towards grey or pushes them apart. */
	saturation: number;
}

/** Turns one pixel's channels through the curve, then through saturation. */
function turnPixel(
	red: number,
	green: number,
	blue: number,
	curve: number[],
	saturation: number,
): [number, number, number] {
	let r = curve[Math.max(0, Math.min(255, Math.round(red)))];
	let g = curve[Math.max(0, Math.min(255, Math.round(green)))];
	let b = curve[Math.max(0, Math.min(255, Math.round(blue)))];
	const grey = 0.299 * r + 0.587 * g + 0.114 * b;
	r = grey + (r - grey) * saturation;
	g = grey + (g - grey) * saturation;
	b = grey + (b - grey) * saturation;
	return [
		Math.max(0, Math.min(255, Math.round(r))),
		Math.max(0, Math.min(255, Math.round(g))),
		Math.max(0, Math.min(255, Math.round(b))),
	];
}

/**
 * Turns the pixels through the colour adjustments, in place. With a mask, only
 * the covered pixels turn, blended by the coverage so an anti-aliased edge
 * keeps its step.
 */
export function adjustPixels(pixels: Pixels, params: ColorAdjustments, mask?: Mask): void {
	const curve: number[] = [];
	const brightness = (params.brightness / 100) * 255;
	const contrast = (259 * (params.contrast * 2.55 + 255)) / (255 * (259 - params.contrast * 2.55));
	const exposure = Math.pow(2, params.exposure / 50);
	const saturation = 1 + params.saturation / 100;
	for (let value = 0; value < 256; value++) {
		const turned = (contrast * (value - 128) + 128) * exposure + brightness;
		curve.push(turned);
	}
	for (let index = 0; index < pixels.data.length; index += 4) {
		const coverage = mask ? mask.data[index / 4] / 255 : 1;
		if (coverage === 0) continue;
		const [r, g, b] = turnPixel(
			pixels.data[index],
			pixels.data[index + 1],
			pixels.data[index + 2],
			curve,
			saturation,
		);
		pixels.data[index] = pixels.data[index] * (1 - coverage) + r * coverage;
		pixels.data[index + 1] = pixels.data[index + 1] * (1 - coverage) + g * coverage;
		pixels.data[index + 2] = pixels.data[index + 2] * (1 - coverage) + b * coverage;
	}
}

/** Snaps every channel to the nearest of `levels` evenly spaced values, in place. */
export function posterizePixels(pixels: Pixels, levels: number, mask?: Mask): void {
	const steps = Math.max(2, Math.min(256, Math.round(levels)));
	const snap: number[] = [];
	for (let value = 0; value < 256; value++) {
		snap.push(Math.round((Math.round((value / 255) * (steps - 1)) / (steps - 1)) * 255));
	}
	for (let index = 0; index < pixels.data.length; index += 4) {
		const coverage = mask ? mask.data[index / 4] / 255 : 1;
		if (coverage === 0) continue;
		for (let channel = 0; channel < 3; channel++) {
			const snapped = snap[pixels.data[index + channel]];
			pixels.data[index + channel] =
				pixels.data[index + channel] * (1 - coverage) + snapped * coverage;
		}
	}
}

/** How many distinct colours the image — or the pixels the mask covers — holds. */
export function countColors(pixels: Pixels, mask?: Mask): number {
	const seen = new Set<number>();
	for (let index = 0; index < pixels.data.length; index += 4) {
		if (mask && mask.data[index / 4] === 0) continue;
		const key = (pixels.data[index] << 16) | (pixels.data[index + 1] << 8) | pixels.data[index + 2];
		seen.add(key);
	}
	return seen.size;
}
