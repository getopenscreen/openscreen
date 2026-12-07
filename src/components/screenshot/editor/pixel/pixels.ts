/**
 * Straight-alpha RGBA pixels: the part of ImageData that the per-pixel
 * functions read and write. A plain object of the same shape stands in for it,
 * which is what lets those functions run under Node in unit tests.
 */
export interface Pixels {
	data: Uint8ClampedArray<ArrayBuffer>;
	width: number;
	height: number;
}

/** A colour with one 0 to 255 value per channel. */
export interface Rgb {
	red: number;
	green: number;
	blue: number;
}
