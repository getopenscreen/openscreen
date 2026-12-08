import { describe, expect, it } from "vitest";
import type { Pixels } from "./pixels";
import { makeTransparent } from "./transparent";

const WHITE = { red: 255, green: 255, blue: 255 };

function image(...pixels: readonly number[][]): Pixels {
	const data = new Uint8ClampedArray(pixels.length * 4);
	pixels.forEach((pixel, index) => data.set(pixel, index * 4));
	return { data, width: pixels.length, height: 1 };
}

const alphaOf = (pixels: Pixels) =>
	Array.from(pixels.data.filter((_value, index) => index % 4 === 3));

describe("making the background transparent", () => {
	it("removes exactly the background colour at zero tolerance", () => {
		const source = image([255, 255, 255, 255], [255, 254, 255, 255], [255, 0, 0, 255]);
		const result = makeTransparent(source, { background: WHITE, tolerance: 0, antiAlias: false });

		expect(Array.from(result.data)).toEqual([255, 255, 255, 0, 255, 254, 255, 255, 255, 0, 0, 255]);
	});

	it("treats every colour within the tolerance as background", () => {
		// 15, 25 and 20 levels off the background on its widest channel.
		const source = image([240, 250, 255, 255], [230, 255, 255, 255], [235, 245, 250, 255]);
		const result = makeTransparent(source, { background: WHITE, tolerance: 20, antiAlias: false });

		expect(alphaOf(result)).toEqual([0, 255, 0]);
	});

	it("fades a pixel towards the tolerance instead of cutting it when anti-aliasing is on", () => {
		// 0, 10, 20 and 30 levels off the background.
		const source = image(
			[255, 255, 255, 255],
			[245, 255, 255, 255],
			[235, 255, 255, 255],
			[225, 255, 255, 255],
		);
		const result = makeTransparent(source, { background: WHITE, tolerance: 20, antiAlias: true });

		expect(alphaOf(result)).toEqual([0, 128, 255, 255]);
	});

	it("matches the colour only, scaling whatever alpha the pixel already has", () => {
		const source = image([255, 255, 255, 100], [245, 255, 255, 100], [245, 255, 255, 255]);
		const result = makeTransparent(source, { background: WHITE, tolerance: 20, antiAlias: true });

		expect(alphaOf(result)).toEqual([0, 50, 128]);
	});

	it("keeps a different background colour and leaves the original untouched", () => {
		const source = image([0, 0, 255, 255], [255, 255, 255, 255]);
		const original = source.data.slice();
		const result = makeTransparent(source, {
			background: { red: 0, green: 0, blue: 255 },
			tolerance: 0,
			antiAlias: false,
		});

		expect(alphaOf(result)).toEqual([0, 255]);
		expect(result.data).not.toBe(source.data);
		expect(source.data).toEqual(original);
	});
});
