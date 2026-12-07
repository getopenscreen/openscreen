import { GifWriter } from "omggif";

/**
 * A fixed web palette: six steps of red, green and blue each. GIF carries at
 * most 256 colours, and every pixel lands on its nearest of these by rounding,
 * which needs no search.
 */
const PALETTE: [number, number, number][] = [];
for (let red = 0; red < 6; red++) {
	for (let green = 0; green < 6; green++) {
		for (let blue = 0; blue < 6; blue++) {
			PALETTE.push([red * 51, green * 51, blue * 51]);
		}
	}
}
// The GIF format reads a palette whose length is a power of two.
while (PALETTE.length < 256) PALETTE.push([0, 0, 0]);

/** Rewrites the RGBA pixels as indexes into the fixed palette. */
function indexPixels(rgba: Uint8Array | Uint8ClampedArray): Uint8Array {
	const indexed = new Uint8Array(rgba.length / 4);
	for (let pixel = 0; pixel < indexed.length; pixel++) {
		const offset = pixel * 4;
		const red = Math.round(rgba[offset] / 51);
		const green = Math.round(rgba[offset + 1] / 51);
		const blue = Math.round(rgba[offset + 2] / 51);
		indexed[pixel] = red * 36 + green * 6 + blue;
	}
	return indexed;
}

/** The canvas as an animated GIF's first frame; the delay is in milliseconds. */
export function encodeGifBytes(canvas: HTMLCanvasElement, delayMs: number): ArrayBuffer {
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	const { width, height } = canvas;
	const source = context.getImageData(0, 0, width, height);
	const indexed = indexPixels(source.data);
	// The writer fills a caller-sized buffer; two frames' worth of raw pixels
	// covers every LZW answer, and shrinking a JPEG-grade stream is never needed.
	let size = width * height * 2 + 2048;
	let stream;
	for (;;) {
		try {
			const buffer = new Uint8Array(size);
			const writer = new GifWriter(buffer, width, height, { loop: 0 });
			writer.addFrame(0, 0, width, height, indexed, {
				palette: PALETTE,
				delay: Math.max(2, Math.round(delayMs / 10)),
			});
			const written = writer.end();
			stream = buffer.subarray(0, written);
			break;
		} catch (error) {
			if (size > width * height * 64) throw error;
			size *= 2;
		}
	}
	const out = new ArrayBuffer(stream.length);
	new Uint8Array(out).set(stream);
	return out;
}

/**
 * The canvas as a baseline TIFF: one uncompressed RGBA strip, big-endian, the
 * way the format's oldest readers expect it. Ten tags say what the strip is.
 */
export function encodeTiffBytes(canvas: HTMLCanvasElement): ArrayBuffer {
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	const { width, height } = canvas;
	const source = new Uint8Array(context.getImageData(0, 0, width, height).data);

	const headerSize = 8;
	const ifdOffset = headerSize;
	const tagCount = 10;
	const ifdSize = 2 + tagCount * 12 + 4;
	const extraOffset = ifdOffset + ifdSize;
	const extraSize = 8;
	const dataOffset = extraOffset + extraSize;
	const dataSize = source.length;

	const buffer = new ArrayBuffer(dataOffset + dataSize);
	const view = new DataView(buffer);
	const bytes = new Uint8Array(buffer);

	// Header: the big-endian mark, the magic, and where the IFD starts.
	bytes.set([0x4d, 0x4d], 0);
	view.setUint16(2, 42, false);
	view.setUint32(4, ifdOffset, false);

	const entry = (at: number, tag: number, type: number, count: number, value: number) => {
		view.setUint16(at, tag, false);
		view.setUint16(at + 2, type, false);
		view.setUint32(at + 4, count, false);
		if (type === 3 && count === 1) {
			view.setUint16(at + 8, value, false);
			view.setUint16(at + 10, 0, false);
		} else {
			view.setUint32(at + 8, value, false);
		}
	};

	// The two values that do not fit their tag slots: the four bits-per-sample
	// shorts, and the resolution unit.
	const bitsOffset = extraOffset + 4;
	const unitOffset = extraOffset;
	view.setUint16(unitOffset, 2, false);
	view.setUint16(bitsOffset, 8, false);
	view.setUint16(bitsOffset + 2, 8, false);
	view.setUint16(bitsOffset + 4, 8, false);
	view.setUint16(bitsOffset + 6, 8, false);

	let at = ifdOffset;
	view.setUint16(at, tagCount, false);
	at += 2;
	entry(at, 256, 3, 1, width);
	at += 12;
	entry(at, 257, 3, 1, height);
	at += 12;
	entry(at, 258, 3, 4, bitsOffset);
	at += 12;
	entry(at, 259, 3, 1, 1);
	at += 12;
	entry(at, 262, 3, 1, 2);
	at += 12;
	entry(at, 273, 4, 1, dataOffset);
	at += 12;
	entry(at, 277, 3, 1, 4);
	at += 12;
	entry(at, 278, 3, 1, height);
	at += 12;
	entry(at, 279, 4, 1, dataSize);
	at += 12;
	entry(at, 296, 3, 1, 2);
	at += 12;
	// No next IFD.
	view.setUint32(at, 0, false);

	// The strip itself: the pixels just as the canvas holds them.
	bytes.set(source, dataOffset);
	return buffer;
}
