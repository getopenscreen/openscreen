// Hand declarations for the encoder the editor saves GIF with. omggif ships
// no types, and the @types mirror is years stale.

declare module "omggif" {
	/**
	 * A GIF89a writer filling a caller-supplied buffer one frame at a time.
	 * `end` writes the trailer and reports the number of bytes used.
	 */
	export class GifWriter {
		constructor(
			buffer: Uint8Array,
			width: number,
			height: number,
			options?: { loop?: number; background?: number },
		);
		addFrame(
			x: number,
			y: number,
			width: number,
			height: number,
			indexedPixels: Uint8Array | Uint8ClampedArray,
			options?: {
				palette?: readonly (readonly [number, number, number])[];
				delay?: number;
				dispose?: number;
				transparent?: number;
			},
		): void;
		end(): number;
	}

	/** Reads a GIF's frames back out of a byte stream. */
	export class GifReader {
		constructor(buffer: Uint8Array);
	}
}
