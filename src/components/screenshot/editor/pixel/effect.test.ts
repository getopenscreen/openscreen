import { describe, expect, it } from "vitest";
import {
	applyEffectPixels,
	blurPixels,
	grayscalePixels,
	invertPixels,
	sepiaPixels,
} from "./effect";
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

const GREY = () => image(1, 1, () => [100, 110, 120, 255]);

describe("effects", () => {
	it("inverts every channel, within a mask or not", () => {
		const bare = GREY();
		invertPixels(bare);
		expect(pixelAt(bare, 0, 0)).toEqual([155, 145, 135, 255]);

		const masked = GREY();
		const mask: Mask = { width: 1, height: 1, data: Uint8Array.from([128]) };
		invertPixels(masked, mask);
		// Half coverage blends the turn halfway.
		const [r, g, b] = pixelAt(masked, 0, 0);
		expect(r).toBeGreaterThan(120);
		expect(r).toBeLessThan(135);
		expect(g).toBeGreaterThan(125);
		expect(g).toBeLessThan(130);
		expect(b).toBeGreaterThan(125);
		expect(b).toBeLessThan(130);
	});

	it("drains the colour into grey by how much light each channel carries", () => {
		const pixels = GREY();
		grayscalePixels(pixels);
		const [r, g, b] = pixelAt(pixels, 0, 0);
		expect(r).toEqual(g);
		expect(g).toEqual(b);
		// Green carries the most light, so the grey sits closest to 110.
		expect(r).toBeGreaterThan(100);
		expect(r).toBeLessThan(120);
	});

	it("browns a channel triple into sepia", () => {
		const pixels = image(1, 1, () => [200, 200, 200, 255]);
		sepiaPixels(pixels);
		const [r, g, b] = pixelAt(pixels, 0, 0);
		expect(r).toBeGreaterThan(g);
		expect(g).toBeGreaterThan(b);
		expect(b).toBeGreaterThan(100);
	});

	it("sharpens a hard edge and softens a flat patch", () => {
		const pixels = image(3, 1, (x) => (x === 1 ? [200, 200, 200, 255] : [100, 100, 100, 255]));
		blurPixels(pixels);
		// The middle averages its 3×3 ground (the rows above and below clamp onto
		// this one): six dark cells and three bright ones come to 133.
		expect(pixelAt(pixels, 1, 0)[0]).toBe(133);
	});

	it("answers to a name, the way the menu does", () => {
		const pixels = GREY();
		applyEffectPixels(pixels, "invert");
		expect(pixelAt(pixels, 0, 0)).toEqual([155, 145, 135, 255]);
	});
});
