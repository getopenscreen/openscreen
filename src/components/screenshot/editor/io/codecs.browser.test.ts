import Konva from "konva";
import { afterEach, describe, expect, it } from "vitest";
import { encodeImage, exportImageCanvas } from "./codecs";

const stages: Konva.Stage[] = [];
afterEach(() => {
	for (const stage of stages.splice(0)) stage.destroy();
});

async function decode(dataUrl: string) {
	const image = new Image();
	image.src = dataUrl;
	await image.decode();
	const canvas = document.createElement("canvas");
	canvas.width = image.naturalWidth;
	canvas.height = image.naturalHeight;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.drawImage(image, 0, 0);
	return context;
}

function pixel(context: CanvasRenderingContext2D, x: number, y: number) {
	return Array.from(context.getImageData(x, y, 1, 1).data);
}

describe("image export", () => {
	it("exports the image's own pixels from a scaled preview, without anything drawn on top", () => {
		const stage = new Konva.Stage({
			container: document.createElement("div"),
			width: 160,
			height: 90,
			scaleX: 0.25,
			scaleY: 0.25,
		});
		stages.push(stage);
		const content = new Konva.Layer();
		content.add(new Konva.Rect({ width: 640, height: 360, fill: "white" }));
		content.add(new Konva.Rect({ x: 200, y: 100, width: 100, height: 80, fill: "red" }));
		const overlay = new Konva.Layer();
		overlay.add(new Konva.Rect({ width: 640, height: 360, fill: "blue" }));
		stage.add(content, overlay);
		stage.draw();

		const canvas = exportImageCanvas(content, 640, 360);
		const context = canvas.getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");

		expect([canvas.width, canvas.height]).toEqual([640, 360]);
		expect(pixel(context, 0, 0)).toEqual([255, 255, 255, 255]);
		expect(pixel(context, 250, 120)).toEqual([255, 0, 0, 255]);
		// Exporting does not move the layer out of the editor it belongs to.
		expect(content.getStage()).toBe(stage);
	});

	it("draws a rotated object where its rotation puts it, not where its box was", () => {
		const stage = new Konva.Stage({
			container: document.createElement("div"),
			width: 640,
			height: 360,
		});
		stages.push(stage);
		const content = new Konva.Layer();
		content.add(new Konva.Rect({ width: 640, height: 360, fill: "white" }));
		// A wide, short bar: after a quarter turn it covers only pixels the
		// unrotated bar never reaches, so the assertions cannot pass by luck.
		const bar = new Konva.Rect({ x: 200, y: 100, width: 120, height: 20, fill: "red" });
		content.add(bar);
		stage.add(content);
		bar.rotation(90);
		stage.draw();

		const context = exportImageCanvas(content, 640, 360).getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");
		// Konva turns clockwise about the node's origin, so the bar now spans x 180-200, y 100-220
		// and has left the pixels to its right.
		expect(pixel(context, 190, 200)).toEqual([255, 0, 0, 255]);
		expect(pixel(context, 300, 110)).toEqual([255, 255, 255, 255]);
	});

	it("drops the preview's zoom and pan, which the content layer carries", () => {
		const stage = new Konva.Stage({
			container: document.createElement("div"),
			width: 400,
			height: 300,
		});
		stages.push(stage);
		const content = new Konva.Layer({ x: -80, y: -40, scaleX: 2, scaleY: 2 });
		content.add(new Konva.Rect({ width: 200, height: 100, fill: "white" }));
		content.add(new Konva.Rect({ x: 50, y: 25, width: 20, height: 10, fill: "red" }));
		stage.add(content);
		stage.draw();

		const context = exportImageCanvas(content, 200, 100).getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");

		// At 200% with the image's corner at (-80, -40), the red box covers image pixels 50-70 by 25-35.
		expect(pixel(context, 60, 30)).toEqual([255, 0, 0, 255]);
		expect(pixel(context, 0, 0)).toEqual([255, 255, 255, 255]);
		// The preview is left as it was.
		expect([content.x(), content.y(), content.scaleX()]).toEqual([-80, -40, 2]);
	});

	it("flattens transparency onto white when encoding JPEG", async () => {
		const canvas = document.createElement("canvas");
		canvas.width = 20;
		canvas.height = 10;

		const context = await decode(encodeImage(canvas, "jpeg"));

		expect(pixel(context, 0, 0)).toEqual([255, 255, 255, 255]);
		expect([context.canvas.width, context.canvas.height]).toEqual([20, 10]);
	});

	it("preserves transparency when encoding PNG", async () => {
		const canvas = document.createElement("canvas");
		canvas.width = 20;
		canvas.height = 10;

		const context = await decode(encodeImage(canvas, "png"));

		expect(pixel(context, 0, 0)).toEqual([0, 0, 0, 0]);
	});
});
