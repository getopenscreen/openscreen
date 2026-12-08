import { describe, expect, it } from "vitest";
import type { Pixels } from "./pixels";
import { dimOutside, softenRegion, transparentBackground } from "./region";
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

const row = () => image(4, 1, () => [100, 100, 100, 255]);
const leftMask = (): Mask => ({ width: 4, height: 1, data: Uint8Array.from([255, 255, 0, 0]) });

describe("region effects", () => {
	it("softens the covered run and leaves the rest where it was", () => {
		const pixels = image(4, 1, (x) => [20 + x * 90, 0, 0, 255]);
		softenRegion(pixels, leftMask(), "blur", 4);

		// The covered pair mixes with its ground, rising from the dark start.
		const first = pixelAt(pixels, 0, 0)[0];
		const second = pixelAt(pixels, 1, 0)[0];
		expect(first).toBeGreaterThan(20);
		expect(second).toBeGreaterThan(first);
		// The uncovered cells stay where they were.
		expect(pixelAt(pixels, 2, 0)).toEqual([200, 0, 0, 255]);
		expect(pixelAt(pixels, 3, 0)).toEqual([255, 0, 0, 255]);
	});

	it("pixelates the covered run into one flat block", () => {
		const pixels = image(4, 1, (x) => [x * 60, 0, 0, 255]);
		softenRegion(pixels, leftMask(), "mosaic", 4);
		expect(pixelAt(pixels, 0, 0)).toEqual(pixelAt(pixels, 1, 0));
		expect(pixelAt(pixels, 2, 0)).toEqual([120, 0, 0, 255]);
	});

	it("dims everything outside the choice to the level left visible", () => {
		const pixels = row();
		dimOutside(pixels, leftMask(), 0.6);
		// Outside: 60% dimmed.
		expect(pixelAt(pixels, 3, 0)[0]).toBe(40);
		// Inside: untouched.
		expect(pixelAt(pixels, 0, 0)).toEqual([100, 100, 100, 255]);
	});

	it("clears the background colour past the tolerance, feathered when asked", () => {
		const pixels = row();
		transparentBackground(pixels, { red: 100, green: 100, blue: 100 }, 20, false);
		expect(pixelAt(pixels, 0, 0)).toEqual([100, 100, 100, 0]);

		const feathered = image(1, 1, () => [110, 110, 110, 255]);
		transparentBackground(feathered, { red: 100, green: 100, blue: 100 }, 10, true);
		// Distance 17.3 sits inside the tolerance-plus-feather ring, so it goes
		// partly clear instead of staying put.
		const alpha = pixelAt(feathered, 0, 0)[3];
		expect(alpha).toBeGreaterThan(0);
		expect(alpha).toBeLessThan(255);
	});
});
