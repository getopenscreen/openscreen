import { describe, expect, it } from "vitest";
import { eraseAt, floodFill, stampBrush } from "./paint";
import type { Pixels } from "./pixels";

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

const RED = { red: 255, green: 0, blue: 0 };

describe("pixel paint", () => {
	it("stamps a square of colour over the point", () => {
		const pixels = image(6, 6, () => [255, 255, 255, 255]);
		stampBrush(pixels, 3, 3, 1, RED);

		expect(pixelAt(pixels, 3, 3)).toEqual([255, 0, 0, 255]);
		expect(pixelAt(pixels, 2, 2)).toEqual([255, 0, 0, 255]);
		// Two pixels out, past the square, stays white.
		expect(pixelAt(pixels, 5, 5)).toEqual([255, 255, 255, 255]);
	});

	it("wipes a square clear", () => {
		const pixels = image(6, 6, () => [255, 0, 0, 255]);
		eraseAt(pixels, 3, 3, 1);
		expect(pixelAt(pixels, 3, 3)[3]).toBe(0);
		expect(pixelAt(pixels, 5, 5)[3]).toBe(255);
	});

	it("floods the run of one colour and stops at its border", () => {
		const pixels = image(4, 1, (x) => (x < 3 ? [255, 255, 255, 255] : [0, 0, 0, 255]));
		floodFill(pixels, 0, 0, RED, 10);

		expect(pixelAt(pixels, 0, 0)).toEqual([255, 0, 0, 255]);
		expect(pixelAt(pixels, 2, 0)).toEqual([255, 0, 0, 255]);
		// The black wall holds.
		expect(pixelAt(pixels, 3, 0)).toEqual([0, 0, 0, 255]);
	});

	it("floods across shades within the tolerance", () => {
		const near = image(3, 1, (x) => [250 + x * 2, 250 + x * 2, 250 + x * 2, 255]);
		floodFill(near, 0, 0, RED, 8);

		expect(pixelAt(near, 2, 0)).toEqual([255, 0, 0, 255]);
	});
});
