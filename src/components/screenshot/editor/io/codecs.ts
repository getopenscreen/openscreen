import Konva from "konva";

export type ImageFormat = "png" | "jpeg";

/**
 * The content layer at the image's own resolution, whatever zoom and pan the
 * preview shows: the layer carries both, so the copy drops them. Selection
 * chrome sits on another layer and never reaches the file.
 */
export function exportImageCanvas(
	layer: Konva.Layer,
	width: number,
	height: number,
): HTMLCanvasElement {
	const stage = new Konva.Stage({ container: document.createElement("div"), width, height });
	try {
		const exportLayer = layer.clone({ listening: false, x: 0, y: 0, scaleX: 1, scaleY: 1 });
		stage.add(exportLayer);
		// Konva filters only render from a cached node. Runtime caches are not copied
		// by clone(), so rebuild them on the detached full-resolution export layer.
		for (const imageNode of exportLayer.find("Image")) {
			if (imageNode instanceof Konva.Image && (imageNode.filters()?.length ?? 0) > 0) {
				imageNode.cache({ pixelRatio: 1 });
			}
		}
		stage.draw();
		return stage.toCanvas({ x: 0, y: 0, width, height, pixelRatio: 1 });
	} finally {
		stage.destroy();
	}
}

/** The image as a data URL for the main process to write. JPEG has no alpha, so it is laid on white. */
export function encodeImage(canvas: HTMLCanvasElement, format: ImageFormat): string {
	if (format === "png") return canvas.toDataURL("image/png");
	const background = document.createElement("canvas");
	background.width = canvas.width;
	background.height = canvas.height;
	const context = background.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable");
	context.fillStyle = "#ffffff";
	context.fillRect(0, 0, background.width, background.height);
	context.drawImage(canvas, 0, 0);
	return background.toDataURL("image/jpeg", 0.95);
}
