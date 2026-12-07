import { bitmapOf, createCanvas, type Drawable } from "./canvas";

/** The source drawn to a new width and height, smoothing as it goes. */
export function scaleCanvas(source: Drawable, width: number, height: number): ImageBitmap {
	const context = createCanvas(width, height);
	context.drawImage(source, 0, 0, width, height);
	return bitmapOf(context.canvas);
}

/** The source mirrored across its vertical middle or its horizontal one. */
export function flipCanvas(source: Drawable, axis: "horizontal" | "vertical"): ImageBitmap {
	const width = source.width;
	const height = source.height;
	const context = createCanvas(width, height);
	context.translate(axis === "horizontal" ? width : 0, axis === "vertical" ? height : 0);
	context.scale(axis === "horizontal" ? -1 : 1, axis === "vertical" ? -1 : 1);
	context.drawImage(source, 0, 0);
	return bitmapOf(context.canvas);
}

/**
 * The source turned by any angle. The canvas grows to the turn's bounding box
 * and the corners it does not cover stay transparent.
 */
export function rotateAnyCanvas(source: Drawable, degrees: number): ImageBitmap {
	const radians = (degrees * Math.PI) / 180;
	const cos = Math.abs(Math.cos(radians));
	const sin = Math.abs(Math.sin(radians));
	const width = Math.round(source.width * cos + source.height * sin);
	const height = Math.round(source.width * sin + source.height * cos);
	const context = createCanvas(width, height);
	context.translate(width / 2, height / 2);
	context.rotate(radians);
	context.drawImage(source, -source.width / 2, -source.height / 2);
	return bitmapOf(context.canvas);
}

/**
 * The source on a new canvas of the given size, laid by its anchor and backed
 * with the fill colour, which "transparent" leaves blank.
 */
export function reframeCanvas(
	source: Drawable,
	width: number,
	height: number,
	anchor: {
		horizontal: "left" | "center" | "right";
		vertical: "top" | "center" | "bottom";
	},
	fill: string | null,
): ImageBitmap {
	const context = createCanvas(width, height);
	if (fill && fill !== "transparent") {
		context.fillStyle = fill;
		context.fillRect(0, 0, width, height);
	}
	const x =
		anchor.horizontal === "left"
			? 0
			: anchor.horizontal === "right"
				? width - source.width
				: (width - source.width) / 2;
	const y =
		anchor.vertical === "top"
			? 0
			: anchor.vertical === "bottom"
				? height - source.height
				: (height - source.height) / 2;
	context.drawImage(source, Math.round(x), Math.round(y));
	return bitmapOf(context.canvas);
}
