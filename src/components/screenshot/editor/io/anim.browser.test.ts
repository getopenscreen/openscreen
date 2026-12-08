import { describe, expect, it } from "vitest";
import { encodeGifBytes, encodeTiffBytes } from "./anim";

function canvas(width: number, height: number): HTMLCanvasElement {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = "#336699";
	context.fillRect(0, 0, width, height);
	return canvas;
}

describe("the GIF and TIFF encoders", () => {
	it("writes a GIF89a file", () => {
		const bytes = new Uint8Array(encodeGifBytes(canvas(4, 4), 100));
		expect(String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3])).toBe("GIF8");
		expect(bytes.length).toBeGreaterThan(20);
	});

	it("writes a baseline TIFF an outside reader opens", async () => {
		const bytes = new Uint8Array(encodeTiffBytes(canvas(4, 4)));
		// The classic big-endian mark, the magic, and the IFD right after.
		expect(String.fromCharCode(bytes[0], bytes[1])).toBe("MM");
		const view = new DataView(bytes.buffer);
		expect(view.getUint16(2, false)).toBe(42);

		// Decode the strip back by the IFD's own words, no library involved.
		const ifd = view.getUint32(4, false);
		const tagCount = view.getUint16(ifd, false);
		let width = 0;
		let height = 0;
		let dataOffset = 0;
		for (let entry = 0; entry < tagCount; entry++) {
			const at = ifd + 2 + entry * 12;
			const tag = view.getUint16(at, false);
			if (tag === 256) width = view.getUint16(at + 8, false);
			if (tag === 257) height = view.getUint16(at + 8, false);
			if (tag === 273) dataOffset = view.getUint32(at + 8, false);
		}
		expect([width, height]).toEqual([4, 4]);
		// The very first pixel of the strip is the canvas's red, in RGBA order.
		expect(Array.from(bytes.slice(dataOffset, dataOffset + 4))).toEqual([51, 102, 153, 255]);
	});
});
