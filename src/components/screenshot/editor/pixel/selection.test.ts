import { describe, expect, it } from "vitest";
import type { Pixels } from "./pixels";
import {
	clearMasked,
	compositePixels,
	copyMasked,
	fillMasked,
	hexToRgb,
	type Mask,
	maskBounds,
	moveMasked,
} from "./selection";

/** An image whose every pixel is given by a function of its position. */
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

/** A one-pixel image of an RGBA colour. */
const dot = (...rgba: number[]): Pixels => image(1, 1, () => rgba);

/** A mask whose coverage, 0 to 255, is given by a function of the pixel position. */
function coverage(width: number, height: number, at: (x: number, y: number) => number): Mask {
	const data = new Uint8Array(width * height);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			data[y * width + x] = at(x, y);
		}
	}
	return { width, height, data };
}

function pixelAt(pixels: Pixels, x: number, y: number): number[] {
	const offset = (y * pixels.width + x) * 4;
	return Array.from(pixels.data.slice(offset, offset + 4));
}

/** The copied pixels, or a failure: every other assertion needs something to have been selected. */
function copy(pixels: Pixels, mask: Mask) {
	const copied = copyMasked(pixels, mask);
	if (!copied) throw new Error("Nothing was selected.");
	return copied;
}

const RED = [255, 0, 0, 255];
const BLUE = [0, 0, 255, 255];
/** The red pixel after a selection cleared it: its colour stays, its alpha is gone. */
const CLEARED_RED = [255, 0, 0, 0];
const CLEARED_BLUE = [0, 0, 255, 0];
const redRow = () => image(3, 1, () => RED);

describe("selection mask bounds", () => {
	it("spans every covered pixel, from the first to the last", () => {
		const patchy = coverage(4, 3, (x, y) =>
			(x === 1 && y === 1) || (x === 3 && y === 2) ? 255 : 0,
		);

		expect(maskBounds(patchy)).toEqual({ x: 1, y: 1, width: 3, height: 2 });
	});

	it("counts a faint anti-aliased edge pixel as covered", () => {
		const faint = coverage(3, 1, (x) => (x === 2 ? 1 : 0));

		expect(maskBounds(faint)).toEqual({ x: 2, y: 0, width: 1, height: 1 });
	});

	it("is the whole image for a full mask and nothing for an empty one", () => {
		expect(maskBounds(coverage(4, 3, () => 255))).toEqual({ x: 0, y: 0, width: 4, height: 3 });
		expect(maskBounds(coverage(4, 3, () => 0))).toBeNull();
	});
});

describe("copying a selection", () => {
	const source = image(3, 2, (x, y) => ((x + y) % 2 ? BLUE : RED));
	const rightColumn = coverage(3, 2, (x) => (x === 2 ? 255 : 0));

	it("copies the selected pixels out, cropped to their bounds", () => {
		const copied = copy(source, rightColumn);

		expect(copied.bounds).toEqual({ x: 2, y: 0, width: 1, height: 2 });
		expect([copied.pixels.width, copied.pixels.height]).toEqual([1, 2]);
		expect(pixelAt(copied.pixels, 0, 0)).toEqual(RED);
		expect(pixelAt(copied.pixels, 0, 1)).toEqual(BLUE);
	});

	it("leaves uncovered pixels transparent and fades a partially covered one", () => {
		const faded = coverage(3, 1, (x) => [0, 128, 255][x]);
		const copied = copy(redRow(), faded);

		expect(copied.bounds).toEqual({ x: 1, y: 0, width: 2, height: 1 });
		expect(pixelAt(copied.pixels, 0, 0)).toEqual([255, 0, 0, 128]);
		expect(pixelAt(copied.pixels, 1, 0)).toEqual(RED);
	});

	it("scales the alpha a pixel already has by the coverage", () => {
		const half = coverage(1, 1, () => 128);
		const copied = copy(dot(255, 0, 0, 200), half);

		expect(pixelAt(copied.pixels, 0, 0)).toEqual([255, 0, 0, 100]);
	});

	it("returns null for an empty selection and never writes to the source", () => {
		const original = source.data.slice();
		const empty = coverage(3, 2, () => 0);

		expect(copyMasked(source, empty)).toBeNull();
		copy(source, rightColumn);
		expect(source.data).toEqual(original);
	});
});

describe("clearing a selection", () => {
	it("turns the selected pixels transparent in place and leaves the rest alone", () => {
		const pixels = redRow();
		const middle = coverage(3, 1, (x) => (x === 1 ? 255 : 0));
		clearMasked(pixels, middle);

		expect([pixelAt(pixels, 0, 0), pixelAt(pixels, 1, 0), pixelAt(pixels, 2, 0)]).toEqual([
			RED,
			CLEARED_RED,
			RED,
		]);
	});

	it("fades a partially covered pixel instead of removing it", () => {
		const pixels = dot(255, 0, 0, 200);
		const half = coverage(1, 1, () => 128);
		clearMasked(pixels, half);

		expect(pixelAt(pixels, 0, 0)).toEqual([255, 0, 0, 100]);
	});
});

describe("compositing pixels", () => {
	it("copies an opaque source over whatever the target held, at the given offset", () => {
		const target = image(4, 3, () => BLUE);
		const column = image(1, 2, () => RED);
		compositePixels(target, column, 2, 1);

		expect(pixelAt(target, 2, 1)).toEqual(RED);
		expect(pixelAt(target, 2, 2)).toEqual(RED);
		expect(pixelAt(target, 2, 0)).toEqual(BLUE);
		expect(pixelAt(target, 3, 1)).toEqual(BLUE);
	});

	it("blends a half-transparent source into an opaque target", () => {
		const target = dot(0, 0, 255, 255);
		compositePixels(target, dot(255, 0, 0, 128), 0, 0);

		expect(pixelAt(target, 0, 0)).toEqual([128, 0, 127, 255]);
	});

	it("lets a transparent source pixel leave the target untouched", () => {
		const target = dot(0, 0, 255, 255);
		compositePixels(target, dot(255, 0, 0, 0), 0, 0);

		expect(pixelAt(target, 0, 0)).toEqual(BLUE);
	});

	it("shows the source as it is where the target is transparent", () => {
		const target = image(2, 1, () => [0, 0, 0, 0]);
		const source = image(2, 1, (x) => (x === 0 ? [10, 20, 30, 128] : RED));
		compositePixels(target, source, 0, 0);

		expect(pixelAt(target, 0, 0)).toEqual([10, 20, 30, 128]);
		expect(pixelAt(target, 1, 0)).toEqual(RED);
	});

	it("keeps only the part of the source that lands inside the target", () => {
		const target = image(2, 2, () => BLUE);
		const block = image(2, 2, () => RED);
		compositePixels(target, block, 1, -1);

		expect(pixelAt(target, 0, 0)).toEqual(BLUE);
		expect(pixelAt(target, 1, 0)).toEqual(RED);
		expect(pixelAt(target, 0, 1)).toEqual(BLUE);
		expect(pixelAt(target, 1, 1)).toEqual(BLUE);
	});
});

describe("moving a selection", () => {
	const checkerboard = () => image(4, 2, (x, y) => ((x + y) % 2 ? BLUE : RED));
	const leftHalf = coverage(4, 2, (x) => (x < 2 ? 255 : 0));

	it("lifts the selected pixels out and drops them further to the right", () => {
		const pixels = checkerboard();
		const landed = moveMasked(pixels, leftHalf, 2, 0, "move");

		expect(landed).toEqual({ x: 2, y: 0, width: 2, height: 2 });
		expect([pixelAt(pixels, 0, 0), pixelAt(pixels, 1, 0)]).toEqual([CLEARED_RED, CLEARED_BLUE]);
		expect([pixelAt(pixels, 2, 0), pixelAt(pixels, 3, 0)]).toEqual([RED, BLUE]);
	});

	it("leaves the original in place when asked for a copy", () => {
		const pixels = checkerboard();
		const landed = moveMasked(pixels, leftHalf, 2, 0, "copy");

		expect(landed).toEqual({ x: 2, y: 0, width: 2, height: 2 });
		expect([pixelAt(pixels, 0, 0), pixelAt(pixels, 1, 0)]).toEqual([RED, BLUE]);
		expect([pixelAt(pixels, 2, 0), pixelAt(pixels, 3, 0)]).toEqual([RED, BLUE]);
	});

	it("returns null for an empty selection", () => {
		const empty = coverage(4, 2, () => 0);

		expect(moveMasked(checkerboard(), empty, 1, 1, "move")).toBeNull();
	});
});

describe("filling a selection", () => {
	it("paints the covered pixels with the colour and leaves the rest alone", () => {
		const pixels = redRow();
		fillMasked(
			pixels,
			coverage(3, 1, (x) => (x === 1 ? 255 : 0)),
			{ red: 0, green: 128, blue: 0 },
		);

		expect([pixelAt(pixels, 0, 0), pixelAt(pixels, 2, 0)]).toEqual([RED, RED]);
		expect(pixelAt(pixels, 1, 0)).toEqual([0, 128, 0, 255]);
	});

	it("blends an anti-aliased edge instead of stepping over it", () => {
		const pixels = redRow();
		// Half coverage: the fill lands at half strength over the red.
		fillMasked(
			pixels,
			coverage(3, 1, (x) => (x === 1 ? 128 : 0)),
			{ red: 0, green: 0, blue: 255 },
		);

		const blended = pixelAt(pixels, 1, 0);
		// 128 of 255 coverage: 127 parts of the red survive, 128 of the blue join.
		expect(blended[0]).toBe(127);
		expect(blended[2]).toBe(128);
		expect(blended[3]).toBe(255);
	});

	it("reads the colour the option bar gives it", () => {
		expect(hexToRgb("#ef4444")).toEqual({ red: 239, green: 68, blue: 68 });
		expect(hexToRgb("#f00")).toEqual({ red: 255, green: 0, blue: 0 });
		expect(hexToRgb("red")).toBeNull();
	});
});
