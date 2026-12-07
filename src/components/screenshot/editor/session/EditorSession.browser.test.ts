import { describe, expect, it, vi } from "vitest";
import type { ArrowObject } from "../model/types";
import { EditorSession } from "./EditorSession";

/** A white picture with a red block on it, wide enough to tell a turn by. */
function picture(width: number, height: number): string {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = "#ffffff";
	context.fillRect(0, 0, width, height);
	context.fillStyle = "#ff0000";
	context.fillRect(100, 50, 50, 40);
	return canvas.toDataURL("image/png");
}

async function open(dataUrl = picture(400, 240)) {
	const image = new Image();
	image.src = dataUrl;
	await image.decode();
	const bitmap = await createImageBitmap(image);
	return { session: new EditorSession({ bitmap, name: "test.png" }), bitmap };
}

/** The image as it now stands, read back from its bitmap. */
function pixelOf(session: EditorSession) {
	const canvas = document.createElement("canvas");
	const bitmap = session.bitmap();
	if (!bitmap) throw new Error("The image has no bitmap.");
	canvas.width = bitmap.width;
	canvas.height = bitmap.height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.drawImage(bitmap, 0, 0);
	return (x: number, y: number) => Array.from(context.getImageData(x, y, 1, 1).data);
}

const arrow: ArrowObject = {
	id: "arrow-1",
	kind: "arrow",
	x: 40,
	y: 30,
	rotation: 0,
	color: "#ef4444",
	strokeWidth: 4,
	points: [0, 0, 80, 40],
};

describe("editor session with a real image", () => {
	it("crops to the rectangle pixel for pixel and moves the objects with it", async () => {
		const { session } = await open();
		session.addObject(arrow);

		session.crop({ x: 90, y: 40, width: 80, height: 60 });

		const pixel = pixelOf(session);
		// The red block began at (100, 50), which is ten pixels into the cut.
		expect([session.document.width, session.document.height]).toEqual([80, 60]);
		expect(pixel(15, 15)).toEqual([255, 0, 0, 255]);
		expect(pixel(5, 5)).toEqual([255, 255, 255, 255]);
		expect(session.document.objects[0]).toMatchObject({ x: -50, y: -10 });
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	it("crops to the smallest rectangle holding every chosen region", async () => {
		const { session } = await open();
		session.setSelections([
			{ kind: "rectangle", x: 90, y: 40, width: 80, height: 60 },
			{ kind: "ellipse", x: 200, y: 100, width: 50, height: 40 },
		]);

		session.cropToSelection();

		expect([session.document.width, session.document.height]).toEqual([160, 100]);
		expect(session.snapshot.selections).toEqual([]);
		// The cut is one undo step, and the regions do not survive it.
		session.undo();
		expect([session.document.width, session.document.height]).toEqual([400, 240]);
	});

	it("turns the image and its objects a quarter turn clockwise", async () => {
		const { session } = await open();
		session.addObject(arrow);

		session.rotate(90);

		const pixel = pixelOf(session);
		// The block (100-150 by 50-90) has its left edge turned into its top edge:
		// 240 - 90 = 150 pixels in from the left, and 100 to 150 pixels down.
		expect([session.document.width, session.document.height]).toEqual([240, 400]);
		expect(pixel(160, 105)).toEqual([255, 0, 0, 255]);
		expect(pixel(180, 145)).toEqual([255, 0, 0, 255]);
		expect(pixel(160, 95)).toEqual([255, 255, 255, 255]);
		expect(pixel(140, 120)).toEqual([255, 255, 255, 255]);
		expect(session.document.objects[0]).toMatchObject({ x: 210, y: 40, rotation: 90 });

		// Four turns put everything back where it was.
		session.rotate(270);
		expect([session.document.width, session.document.height]).toEqual([400, 240]);
		const turned = pixelOf(session);
		expect(turned(120, 60)).toEqual([255, 0, 0, 255]);
		expect(turned(20, 20)).toEqual([255, 255, 255, 255]);
		expect(session.document.objects[0]).toMatchObject({ x: 40, y: 30, rotation: 0 });
	});

	it("closes a bitmap once no undo state shows it any more", async () => {
		const { session, bitmap } = await open();
		const close = vi.spyOn(bitmap, "close");
		session.crop({ x: 0, y: 0, width: 200, height: 120 });
		const cropped = session.bitmap();
		if (!cropped) throw new Error("The cut image has no bitmap.");
		const closeCropped = vi.spyOn(cropped, "close");

		// The first image is still one undo step away.
		expect(close).not.toHaveBeenCalled();

		session.undo();
		expect(session.bitmap()).toBe(bitmap);
		// The cut image is one redo step away.
		expect(closeCropped).not.toHaveBeenCalled();

		session.addObject(arrow);
		expect(closeCropped).toHaveBeenCalledOnce();
		expect(close).not.toHaveBeenCalled();
	});

	it("inserts a picture file in the middle of the image and picks it", async () => {
		const { session } = await open();
		const bytes = await (await fetch(picture(80, 50))).arrayBuffer();

		await session.insertImage(new File([bytes], "insert.png", { type: "image/png" }));

		expect(session.document.objects[0]).toMatchObject({
			kind: "image",
			x: 160,
			y: 95,
			width: 80,
			height: 50,
		});
		expect(session.snapshot.tool).toBe("select");
		expect(session.snapshot.selectedObjectId).toBe(session.document.objects[0].id);
	});

	it("ignores a file that is not a picture, and reports one that will not decode", async () => {
		const { session } = await open();

		await session.insertImage(new File(["notes"], "notes.txt", { type: "text/plain" }));

		expect(session.document.objects).toEqual([]);

		await expect(
			session.insertImage(new File(["not a picture"], "fake.png", { type: "image/png" })),
		).rejects.toThrow();
		expect(session.document.objects).toEqual([]);
	});
});
