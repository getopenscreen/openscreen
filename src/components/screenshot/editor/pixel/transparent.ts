import { type Pixels, type Rgb } from "./pixels";

export interface TransparentOptions {
	/** The colour treated as background. */
	background: Rgb;
	/** How far any channel of a pixel may differ from it and still count as background, 0 to 255. */
	tolerance: number;
	/** Fade pixels out as they near the background colour instead of cutting at the tolerance. */
	antiAlias: boolean;
}

/**
 * Makes every pixel that counts as background transparent, so that a PNG
 * saved afterwards keeps the background see-through. Only alpha changes: a
 * pixel keeps its colour while it fades.
 */
export function makeTransparent(pixels: Pixels, options: TransparentOptions): Pixels {
	const { background, antiAlias } = options;
	const tolerance = Math.max(0, Math.min(255, options.tolerance));
	const data = new Uint8ClampedArray(pixels.data);
	for (let offset = 0; offset < data.length; offset += 4) {
		const difference = Math.max(
			Math.abs(data[offset] - background.red),
			Math.abs(data[offset + 1] - background.green),
			Math.abs(data[offset + 2] - background.blue),
		);
		let kept = difference > tolerance ? 1 : 0;
		if (antiAlias && tolerance > 0) kept = Math.min(1, difference / tolerance);
		data[offset + 3] = data[offset + 3] * kept;
	}
	return { data, width: pixels.width, height: pixels.height };
}
