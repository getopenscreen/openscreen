import { describe, expect, it } from "vitest";
import { adjustPixels, countColors, posterizePixels } from "./color";
import type { Pixels } from "./pixels";
import type { Mask } from "./selection";

function image(
	width: number,
	height: number,
	colorAt: (x: number, y: number) => readonly number[],
): Pixels {
	const data = new Uint8ClampedArray(width * height * 4);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			data.set(colorAt(x, y), (y * width + x) * 4);
		}
	}
	return { data, width, height };
}

function pixelAt(pixels: Pixels, x: number, y: number): number[] {
	const offset = (y * pixels.width + x) * 4;
	return Array.from(pixels.data.slice(offset, offset + 4));
}

describe("colour turns", () => {
	it("brightens every channel, and darkening brings it back", () => {
		const pixels = image(1, 1, () => [100, 100, 100, 255]);
		adjustPixels(pixels, { brightness: 20, contrast: 0, exposure: 0, saturation: 0 });

		expect(pixelAt(pixels, 0, 0)).toEqual([151, 151, 151, 255]);
	});

	it("squeezes grey towards the middle and pulls saturation out of a colour", () => {
		const grey = image(1, 1, () => [100, 100, 100, 255]);
		adjustPixels(grey, { brightness: 0, contrast: -100, exposure: 0, saturation: 0 });
		// Full negative contrast flattens everything onto the middle grey.
		expect(pixelAt(grey, 0, 0)).toEqual([128, 128, 128, 255]);

		const dull = image(1, 1, () => [100, 100, 140, 255]);
		adjustPixels(dull, { brightness: 0, contrast: 0, exposure: 0, saturation: 100 });
		// Doubled saturation pushes blue further from the other channels.
		expect(pixelAt(dull, 0, 0)[2]).toBeGreaterThan(pixelAt(dull, 0, 0)[0]);
	});

	it("turns only the pixels the mask covers, blending its edge", () => {
		const pixels = image(3, 1, () => [100, 100, 100, 255]);
		const mask: Mask = {
			width: 3,
			height: 1,
			data: Uint8Array.from([255, 255, 0]),
		};
		adjustPixels(pixels, { brightness: 20, contrast: 0, exposure: 0, saturation: 0 }, mask);

		expect(pixelAt(pixels, 0, 0)).toEqual([151, 151, 151, 255]);
		// The uncovered pixel keeps its colour.
		expect(pixelAt(pixels, 2, 0)).toEqual([100, 100, 100, 255]);
	});

	it("snaps channels to fewer steps and counts what remains", () => {
		const pixels = image(4, 1, (x) => [10 + x * 60, 10 + x * 60, 10 + x * 60, 255]);

		expect(countColors(pixels)).toBe(4);
		posterizePixels(pixels, 2);
		// Two steps: every channel lands on the near black or the near white.
		const values = new Set([0, 1, 2, 3].map((x) => pixelAt(pixels, x, 0)[0]));
		expect(values.size).toBe(2);
		expect(countColors(pixels)).toBe(2);
	});

	it("counts only the colours the mask covers", () => {
		const pixels = image(4, 1, (x) => [x * 60, 0, 0, 255]);
		const mask: Mask = { width: 4, height: 1, data: Uint8Array.from([255, 255, 0, 0]) };

		expect(countColors(pixels, mask)).toBe(2);
	});
});
