import { describe, expect, it } from "vitest";
import { fadePixels, framePixels, tornPixels } from "./edge";
import type { Pixels } from "./pixels";

function flat(width: number, height: number, gray = 200): Pixels {
	const data = new Uint8ClampedArray(width * height * 4);
	for (let index = 0; index < data.length; index += 4) {
		data.set([gray, gray, gray, 255], index);
	}
	return { data, width, height };
}

function pixelAt(pixels: Pixels, x: number, y: number): number[] {
	const offset = (y * pixels.width + x) * 4;
	return Array.from(pixels.data.slice(offset, offset + 4));
}

describe("edge effects", () => {
	it("paints the frame band inside every edge", () => {
		const pixels = flat(6, 6);
		framePixels(pixels, 2, { red: 10, green: 20, blue: 30 });

		expect(pixelAt(pixels, 0, 0)).toEqual([10, 20, 30, 255]);
		expect(pixelAt(pixels, 5, 5)).toEqual([10, 20, 30, 255]);
		// Just past the band, the picture is itself again.
		expect(pixelAt(pixels, 2, 2)).toEqual([200, 200, 200, 255]);
	});

	it("tears the outer band away at random, denser at the very edge", () => {
		const pixels = flat(10, 10);
		tornPixels(pixels, 3);

		let missingAtEdge = 0;
		let missingInside = 0;
		for (let index = 0; index < 10; index++) {
			if (pixelAt(pixels, index, 0)[3] === 0) missingAtEdge++;
			if (pixelAt(pixels, index, 2)[3] === 0) missingInside++;
		}
		expect(missingAtEdge).toBeGreaterThan(missingInside);
		// The middle never tears.
		expect(pixelAt(pixels, 5, 5)[3]).toBe(255);
	});

	it("fades the edges into the colour, or out to clear", () => {
		const coloured = flat(8, 8);
		fadePixels(coloured, 3, { red: 0, green: 0, blue: 0 });
		// The very corner is fully the fade colour; the centre is untouched.
		expect(pixelAt(coloured, 0, 0)).toEqual([0, 0, 0, 255]);
		expect(pixelAt(coloured, 4, 4)).toEqual([200, 200, 200, 255]);

		const cleared = flat(8, 8);
		fadePixels(cleared, 3, null);
		expect(pixelAt(cleared, 0, 0)[3]).toBe(0);
		expect(pixelAt(cleared, 4, 4)[3]).toBe(255);
	});
});
