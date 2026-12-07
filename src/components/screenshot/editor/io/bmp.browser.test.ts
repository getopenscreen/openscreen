import { describe, expect, it } from "vitest";
import { base64OfBytes, encodeBmpBytes } from "./bmp";

function canvas(width: number, height: number): HTMLCanvasElement {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = "#ff0000";
	context.fillRect(0, 0, width, height);
	// A green pixel at the top-left to tell the row order by.
	context.fillStyle = "#00ff00";
	context.fillRect(0, 0, 1, 1);
	return canvas;
}

describe("the BMP encoder", () => {
	it("writes the header, the bottom-up rows and the blue-green-red order", () => {
		const bytes = new Uint8Array(encodeBmpBytes(canvas(2, 2)));

		// The file starts BM, carries the 40-byte info header, and is 32-bit.
		expect(bytes[0]).toBe(0x42);
		expect(bytes[1]).toBe(0x4d);
		const view = new DataView(bytes.buffer);
		expect(view.getUint32(14, true)).toBe(40);
		expect(view.getUint32(28, true)).toBe(32);
		expect(view.getInt32(18, true)).toBe(2);
		expect(view.getInt32(22, true)).toBe(2);
		expect(view.getUint32(2, true)).toBe(bytes.length);
		expect(bytes.length).toBe(54 + 2 * 2 * 4);

		// The first stored row is the image's bottom row: red, red.
		const row0 = 54;
		expect([bytes[row0], bytes[row0 + 1], bytes[row0 + 2]]).toEqual([0, 0, 255]);
		// The last stored row is the image's top row: its first pixel is green.
		// A stored row is a full image row, two pixels of four bytes.
		const lastRow = 54 + 8;
		expect([bytes[lastRow], bytes[lastRow + 1], bytes[lastRow + 2]]).toEqual([0, 255, 0]);
	});

	it("round-trips through base64 unchanged", () => {
		const bytes = encodeBmpBytes(canvas(2, 2));
		const decoded = atob(base64OfBytes(bytes));
		const raw = new Uint8Array(bytes);
		expect(decoded.length).toBe(raw.length);
		expect(decoded.charCodeAt(0)).toBe(raw[0]);
		expect(decoded.charCodeAt(raw.length - 1)).toBe(raw[raw.length - 1]);
	});
});
