/**
 * The canvas as a 32-bit uncompressed BMP. BMP carries no alpha anyone honours,
 * so the picture is laid on white first, like the JPEG's export is.
 */
export function encodeBmpBytes(canvas: HTMLCanvasElement): ArrayBuffer {
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	const { width, height } = canvas;
	const flat = document.createElement("canvas");
	flat.width = width;
	flat.height = height;
	const painter = flat.getContext("2d");
	if (!painter) throw new Error("Canvas is unavailable.");
	painter.fillStyle = "#ffffff";
	painter.fillRect(0, 0, width, height);
	painter.drawImage(canvas, 0, 0);

	const source = new Uint8ClampedArray(painter.getImageData(0, 0, width, height).data);
	const pixelBytes = width * height * 4;
	const fileSize = 54 + pixelBytes;
	const bytes = new ArrayBuffer(fileSize);
	const view = new DataView(bytes);
	const write = new Uint8Array(bytes);

	// BITMAPFILEHEADER
	write[0] = 0x42; // B
	write[1] = 0x4d; // M
	view.setUint32(2, fileSize, true);
	view.setUint32(10, 54, true);
	// BITMAPINFOHEADER
	view.setUint32(14, 40, true);
	view.setInt32(18, width, true);
	view.setInt32(22, height, true);
	view.setUint16(26, 1, true);
	view.setUint32(28, 32, true);
	view.setUint32(34, pixelBytes, true);
	view.setUint32(38, 2835, true); // 72 dpi, metres scaled
	view.setUint32(42, 2835, true);

	// The rows run bottom-up, and the channels run blue-green-red.
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			const from = ((height - 1 - y) * width + x) * 4;
			const to = 54 + (y * width + x) * 4;
			write[to] = source[from + 2];
			write[to + 1] = source[from + 1];
			write[to + 2] = source[from];
			write[to + 3] = 255;
		}
	}
	return bytes;
}

/** The bytes as the base64 the save action carries over the bridge. */
export function base64OfBytes(bytes: ArrayBuffer): string {
	const view = new Uint8Array(bytes);
	let binary = "";
	const chunk = 0x8000;
	for (let start = 0; start < view.length; start += chunk) {
		binary += String.fromCharCode(...view.subarray(start, start + chunk));
	}
	return btoa(binary);
}
