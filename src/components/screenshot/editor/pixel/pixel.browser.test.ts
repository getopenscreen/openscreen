import { describe, expect, it } from "vitest";
import { bitmapOf, canvasOf, createCanvas, pixelsOf } from "./canvas";
import type { Pixels } from "./pixels";
import { resizeCanvas } from "./resize";
import { flipCanvas, rotateCanvas } from "./rotate";
import {
	copyMasked,
	type Mask,
	maskBounds,
	rasterizeSelection,
	type SelectionShape,
} from "./selection";
import { makeTransparent } from "./transparent";

const RED = [255, 0, 0, 255];
const BLACK = [0, 0, 0, 255];

function pixelAt(pixels: Pixels, x: number, y: number): number[] {
	const offset = (y * pixels.width + x) * 4;
	return Array.from(pixels.data.slice(offset, offset + 4));
}

/** The pixels of one row of an image. */
function row(pixels: Pixels, y: number): number[][] {
	return Array.from({ length: pixels.width }, (_value, x) => pixelAt(pixels, x, y));
}

const coverageAt = (mask: Mask, x: number, y: number) => mask.data[y * mask.width + x];

/** Which quadrant a pixel sits in by its strongest channel: red, green, blue, or all three. */
function quadrantOf(pixel: number[]): number {
	const [red, green, blue] = pixel;
	if (red > 100 && green > 100 && blue > 100) return 3;
	return [red, green, blue].indexOf(Math.max(red, green, blue));
}

function paint(
	canvas: OffscreenCanvas,
	colour: string,
	x: number,
	y: number,
	width: number,
	height: number,
): void {
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = colour;
	context.fillRect(x, y, width, height);
}

function solid(width: number, height: number, colour: string): OffscreenCanvas {
	const canvas = createCanvas(width, height).canvas;
	paint(canvas, colour, 0, 0, width, height);
	return canvas;
}

/** A black image with a single red pixel in its top-right corner. */
function marked(width: number, height: number): OffscreenCanvas {
	const canvas = solid(width, height, "#000000");
	paint(canvas, "#ff0000", width - 1, 0, 1, 1);
	return canvas;
}

/** Four equal quadrants: red, green, blue and white, clockwise from the top left. */
function quadrants(size: number): OffscreenCanvas {
	const half = size / 2;
	const canvas = solid(size, size, "#ff0000");
	paint(canvas, "#00ff00", half, 0, half, half);
	paint(canvas, "#ffffff", half, half, half, half);
	paint(canvas, "#0000ff", 0, half, half, half);
	return canvas;
}

describe("selection masks", () => {
	it("fills a rectangle to the pixel", () => {
		const inner = { kind: "rectangle", x: 1, y: 1, width: 2, height: 2 } as const;
		const mask = rasterizeSelection([inner], 4, 3);

		expect(maskBounds(mask)).toEqual({ x: 1, y: 1, width: 2, height: 2 });
		expect(coverageAt(mask, 1, 1)).toBe(255);
		expect(coverageAt(mask, 2, 2)).toBe(255);
		expect(coverageAt(mask, 0, 0)).toBe(0);
		expect(coverageAt(mask, 3, 2)).toBe(0);
	});

	it("anti-aliases the edge of an ellipse", () => {
		const circle = { kind: "ellipse", x: 0, y: 0, width: 10, height: 10 } as const;
		const mask = rasterizeSelection([circle], 10, 10);
		const edge = mask.data.filter((value) => value > 0 && value < 255);

		expect(coverageAt(mask, 5, 5)).toBe(255);
		expect(coverageAt(mask, 0, 0)).toBe(0);
		expect(edge.length).toBeGreaterThan(0);
	});

	it("fills a freehand outline and unions it with another shape", () => {
		const triangle: SelectionShape = { kind: "polygon", points: [0, 0, 6, 0, 0, 6] };
		const apart = { kind: "rectangle", x: 5, y: 5, width: 1, height: 1 } as const;
		const mask = rasterizeSelection([triangle, apart], 6, 6);

		expect(coverageAt(mask, 1, 1)).toBe(255);
		expect(coverageAt(mask, 5, 5)).toBe(255);
		expect(coverageAt(mask, 4, 4)).toBe(0);
	});

	it("carries the anti-aliased edge into the pixels it copies out", () => {
		const circle = { kind: "ellipse", x: 0, y: 0, width: 10, height: 10 } as const;
		const mask = rasterizeSelection([circle], 10, 10);
		const copied = copyMasked(pixelsOf(solid(10, 10, "#ff0000")), mask);
		if (!copied) throw new Error("Nothing was selected.");
		const alphas = copied.pixels.data.filter((_value, index) => index % 4 === 3);

		expect(alphas).toContain(255);
		expect(alphas.some((alpha) => alpha > 0 && alpha < 255)).toBe(true);
	});
});

describe("resizing", () => {
	it("shrinks four quadrants to four pixels that keep their own colour", () => {
		const small = pixelsOf(resizeCanvas(quadrants(4), 2, 2));
		// Resampling lets a little of each neighbouring quadrant through, so each
		// pixel is placed by its strongest channel rather than matched exactly.
		const found = [0, 1].flatMap((y) => row(small, y)).map(quadrantOf);

		expect([small.width, small.height]).toEqual([2, 2]);
		expect(found).toEqual([0, 1, 2, 3]);
	});

	it("enlarges without moving the quadrants", () => {
		const large = pixelsOf(resizeCanvas(quadrants(2), 4, 4));
		const found = [0, 3].flatMap((y) => row(large, y)).map(quadrantOf);

		expect([large.width, large.height]).toEqual([4, 4]);
		expect(found).toEqual([0, 0, 1, 1, 2, 2, 3, 3]);
	});

	it("averages a fine checkerboard into grey instead of picking pixels from it", () => {
		const checker = createCanvas(16, 16);
		for (let y = 0; y < 16; y++) {
			for (let x = 0; x < 16; x++) {
				paint(checker.canvas, (x + y) % 2 ? "#ffffff" : "#000000", x, y, 1, 1);
			}
		}
		const grey = pixelsOf(resizeCanvas(checker.canvas, 4, 4));
		const colours = grey.data.filter((_value, index) => index % 4 !== 3);

		for (const value of colours) {
			expect(Math.abs(value - 128)).toBeLessThanOrEqual(8);
		}
	});

	it("keeps a one-pixel line through a fourfold shrink, at the weight of the area it covers", () => {
		const lined = solid(16, 16, "#000000");
		paint(lined, "#ffffff", 3, 0, 1, 16);
		const [first, ...rest] = row(pixelsOf(resizeCanvas(lined, 4, 4)), 0).map(([red]) => red);

		// The line is a quarter of the first column: 255 / 4.
		expect(first).toBeGreaterThanOrEqual(55);
		expect(first).toBeLessThanOrEqual(72);
		expect(rest).toEqual([0, 0, 0]);
	});
});

describe("turning and mirroring", () => {
	it("turns a quarter clockwise and moves every pixel exactly", () => {
		const turned = pixelsOf(rotateCanvas(marked(3, 2), 90));

		expect([turned.width, turned.height]).toEqual([2, 3]);
		expect(pixelAt(turned, 1, 2)).toEqual(RED);
		expect(pixelAt(turned, 0, 0)).toEqual(BLACK);
	});

	it("turns three quarters, half, and a negative angle, each exactly", () => {
		const counter = pixelsOf(rotateCanvas(marked(3, 2), 270));
		expect([counter.width, counter.height]).toEqual([2, 3]);
		expect(pixelAt(counter, 0, 0)).toEqual(RED);

		const half = pixelsOf(rotateCanvas(marked(3, 2), 180));
		expect([half.width, half.height]).toEqual([3, 2]);
		expect(pixelAt(half, 0, 1)).toEqual(RED);

		const negative = pixelsOf(rotateCanvas(marked(3, 2), -90));
		expect(pixelAt(negative, 0, 0)).toEqual(RED);
	});

	it("grows to keep every corner on any other angle", () => {
		const turned = rotateCanvas(solid(40, 40, "#ff0000"), 45);
		const pixels = pixelsOf(turned);

		expect([turned.width, turned.height]).toEqual([57, 57]);
		expect(pixelAt(pixels, 28, 28)).toEqual(RED);
		expect(pixelAt(pixels, 0, 0)[3]).toBe(0);
	});

	it("mirrors horizontally and vertically", () => {
		const mirrored = pixelsOf(flipCanvas(marked(3, 2), "horizontal"));
		expect([mirrored.width, mirrored.height]).toEqual([3, 2]);
		expect(pixelAt(mirrored, 0, 0)).toEqual(RED);

		const flipped = pixelsOf(flipCanvas(marked(3, 2), "vertical"));
		expect(pixelAt(flipped, 2, 1)).toEqual(RED);
	});
});

describe("pixels on and off a canvas", () => {
	it("reads back the same pixels after a bitmap round trip", () => {
		const pixels: Pixels = {
			width: 2,
			height: 1,
			data: new Uint8ClampedArray([255, 0, 0, 255, 10, 20, 30, 128]),
		};
		const round = pixelsOf(bitmapOf(canvasOf(pixels)));

		expect(pixelAt(round, 0, 0)).toEqual(RED);
		// Storage is premultiplied, so a semi-transparent pixel moves by a level at most.
		pixelAt(round, 1, 0).forEach((value, index) => {
			expect(Math.abs(value - pixels.data[4 + index])).toBeLessThanOrEqual(1);
		});
	});

	it("makes a drawn background transparent and leaves a dot opaque", () => {
		const white = solid(6, 4, "#ffffff");
		paint(white, "#000000", 2, 1, 2, 2);
		const cleared = makeTransparent(pixelsOf(white), {
			background: { red: 255, green: 255, blue: 255 },
			tolerance: 0,
			antiAlias: false,
		});
		const result = pixelsOf(canvasOf(cleared));

		expect(pixelAt(result, 2, 1)).toEqual(BLACK);
		expect(pixelAt(result, 0, 0)[3]).toBe(0);
		expect(pixelAt(result, 5, 3)[3]).toBe(0);
	});
});
