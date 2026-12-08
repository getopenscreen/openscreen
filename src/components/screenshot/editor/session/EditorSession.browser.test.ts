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

	it("resizes the image and its objects together", async () => {
		const { session } = await open();
		session.addObject(arrow);

		session.resizeDocument(200, 120);

		const pixel = pixelOf(session);
		expect([session.document.width, session.document.height]).toEqual([200, 120]);
		// The red block (100-150 by 50-90) halves with the image.
		expect(pixel(60, 30)).toEqual([255, 0, 0, 255]);
		expect(pixel(40, 20)).toEqual([255, 255, 255, 255]);
		expect(session.document.objects[0]).toMatchObject({ x: 20, y: 15 });
		session.undo();
		expect([session.document.width, session.document.height]).toEqual([400, 240]);
	});

	it("mirrors the image and its objects across the middle", async () => {
		const { session } = await open();

		session.flipDocument("horizontal");

		const pixel = pixelOf(session);
		// The red block (100-150 by 50-90) reappears mirrored at the far side:
		// x' = width - 1 - x puts it at 249-299.
		expect(pixel(260, 60)).toEqual([255, 0, 0, 255]);
		expect(pixel(120, 60)).toEqual([255, 255, 255, 255]);
		session.undo();
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("turns the image by an arbitrary angle on a growing canvas", async () => {
		const { session } = await open();

		session.rotateDocument(30);

		// 400*cos30 + 240*sin30, and the other way round, rounded.
		expect([session.document.width, session.document.height]).toEqual([466, 408]);
		// A corner of the turned canvas shows through: nothing was ever drawn there.
		expect(pixelOf(session)(465, 407)[3]).toBe(0);
		session.undo();
		expect([session.document.width, session.document.height]).toEqual([400, 240]);
	});

	it("puts the image on a larger canvas, laid by its anchor", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		session.setCanvasSize(600, 300, { horizontal: "left", vertical: "top" }, null);

		expect([session.document.width, session.document.height]).toEqual([600, 300]);
		const pixel = pixelOf(session);
		// The image sits at the top-left, its red block untouched.
		expect(pixel(120, 60)).toEqual([255, 0, 0, 255]);
		// The new ground is clear.
		expect(pixel(590, 290)).toEqual([0, 0, 0, 0]);
		// The chosen region moves with the image, which the anchor did not move at all.
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 },
		]);
	});

	it("turns colours over the whole image or only the chosen pixels, and counts", async () => {
		const { session } = await open();

		// Over everything: the white ground brightens past its cap and stays white.
		session.adjustColors({ brightness: 20, contrast: 0, exposure: 0, saturation: 0 }, "image");
		expect(pixelOf(session)(90, 40)).toEqual([255, 255, 255, 255]);
		session.undo();

		// Over the choice only: the red block turns, the ground next to it does not.
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);
		session.reduceColors(2, "selection");
		const pixel = pixelOf(session);
		// 255 snaps to the top step, and stays 255; the value only shows on the mid block.
		expect(pixel(120, 60)).toEqual([255, 0, 0, 255]);
		expect(pixel(90, 40)).toEqual([255, 255, 255, 255]);
		session.undo();

		expect(session.countColors("image")).toBeGreaterThan(1);
		expect(session.countColors("selection")).toBeGreaterThan(0);
	});

	it("lays an effect over the chosen pixels only", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		session.applyEffect("invert", "selection");

		const pixel = pixelOf(session);
		// The red block turns cyan-ish; the white ground beside it stays white.
		expect(pixel(120, 60)).toEqual([0, 255, 255, 255]);
		expect(pixel(90, 40)).toEqual([255, 255, 255, 255]);
		session.undo();
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("softens, spots the light on and clears the background of a choice", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		// The spotlight: outside dims, the block stays.
		session.spotlightSelection(0.6);
		const pixel = pixelOf(session);
		expect(pixel(120, 60)).toEqual([255, 0, 0, 255]);
		expect(pixel(90, 40)[0]).toBeLessThan(255);
		session.undo();

		// The blur spreads the block's red into its ground.
		session.softenSelection("blur", 8);
		expect(pixelOf(session)(120, 60)[0]).toBeGreaterThan(0);
		session.undo();

		// The white ground vanishes; the block keeps its pixels.
		session.makeBackgroundTransparent({ red: 255, green: 255, blue: 255 }, 10, false);
		expect(pixelOf(session)(90, 40)).toEqual([0, 0, 0, 0]);
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("lays a caption where its anchor puts it, with its border", async () => {
		const { session } = await open();

		session.addCaption({
			text: "Bottom line",
			anchor: { horizontal: "center", vertical: "bottom" },
			border: "#111315",
			fontFamily: "Inter",
			fontSize: 28,
			align: "center",
		});

		const caption = session.document.objects[0] as {
			id: string;
			x: number;
			y: number;
			height: number;
		};
		expect(caption).toMatchObject({ kind: "text", border: "#111315", textAlign: "center" });
		// The box sits at the bottom, clear of the edge by eight pixels.
		expect(caption.y + caption.height).toBeLessThanOrEqual(240);
		expect(caption.y).toBeGreaterThan(100);
		expect(session.snapshot.selectedObjectId).toBe(caption.id);
	});

	it("paints a stroke of stamps as one undo step", async () => {
		const { session } = await open();
		const key = "paint:stroke-1";

		session.stampPixels({ x: 10, y: 10 }, 2, { red: 255, green: 0, blue: 0 }, "brush", key);
		session.stampPixels({ x: 14, y: 10 }, 2, { red: 255, green: 0, blue: 0 }, "brush", key);
		session.stampPixels({ x: 18, y: 10 }, 2, { red: 255, green: 0, blue: 0 }, "brush", key);

		const pixel = pixelOf(session);
		expect(pixel(10, 10)).toEqual([255, 0, 0, 255]);
		expect(pixel(18, 10)).toEqual([255, 0, 0, 255]);
		// Three stamps, one undo.
		session.undo();
		expect(pixelOf(session)(10, 10)).toEqual([255, 255, 255, 255]);
	});

	it("floods the run under a point", async () => {
		const { session } = await open();

		session.floodFillAt({ x: 10, y: 10 }, { red: 0, green: 128, blue: 0 }, 10);

		expect(pixelOf(session)(10, 10)).toEqual([0, 128, 0, 255]);
		expect(pixelOf(session)(300, 200)).toEqual([0, 128, 0, 255]);
	});

	it("combines two sessions side by side on a fresh canvas", async () => {
		const first = await open();
		const second = await open();
		second.session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		const combined = EditorSession.combine([first.session, second.session], "horizontal");

		if (!combined) throw new Error("Nothing to combine.");
		expect([combined.document.width, combined.document.height]).toEqual([800, 240]);
		const canvas = document.createElement("canvas");
		const bitmap = combined.bitmap();
		if (!bitmap) throw new Error("The combined image has no bitmap.");
		canvas.width = bitmap.width;
		canvas.height = bitmap.height;
		const context = canvas.getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");
		context.drawImage(bitmap, 0, 0);
		// The first picture's block sits where it always was.
		expect(Array.from(context.getImageData(120, 60, 1, 1).data)).toEqual([255, 0, 0, 255]);
		// The second copy's block rides 400 pixels over.
		expect(Array.from(context.getImageData(520, 60, 1, 1).data)).toEqual([255, 0, 0, 255]);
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

	it("pastes a data URL as a new picture and chooses its rectangle", async () => {
		const { session } = await open();

		await session.insertImageFromDataUrl(picture(80, 50), { choose: true });

		const added = session.document.objects[0];
		expect(added).toMatchObject({ kind: "image", x: 160, y: 95, width: 80, height: 50 });
		expect(session.snapshot.selectedObjectId).toBe(added.id);
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 160, y: 95, width: 80, height: 50 },
		]);
	});
});

describe("the pixels a chosen region covers", () => {
	it("select all chooses the whole image", async () => {
		const { session } = await open();

		session.selectAll();

		expect(session.selectionBounds()).toEqual({ x: 0, y: 0, width: 400, height: 240 });
	});

	it("cut out, the regions' pixels carry their picture and their bounds", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		const pixels = session.selectionPixels();

		expect(pixels?.bounds).toEqual({ x: 100, y: 50, width: 50, height: 40 });
		if (!pixels) throw new Error("Nothing was chosen.");
		const context = pixels.canvas.getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");
		// The red block began at (100, 50), the very corner of the cut.
		expect(Array.from(context.getImageData(0, 0, 1, 1).data)).toEqual([255, 0, 0, 255]);
		expect(Array.from(context.getImageData(49, 39, 1, 1).data)).toEqual([255, 0, 0, 255]);
	});

	it("delete makes the chosen pixels transparent, keeps the regions and undoes in one step", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 90, y: 40, width: 80, height: 60 }]);

		session.deleteSelection();

		const pixel = pixelOf(session);
		expect(pixel(120, 60)).toEqual([0, 0, 0, 0]);
		expect(pixel(80, 40)).toEqual([255, 255, 255, 255]);
		// The regions stay chosen, so the same command can run again.
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 90, y: 40, width: 80, height: 60 },
		]);
		expect(session.canUndo).toBe(true);
		session.undo();
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("fill paints the chosen pixels with the given colour and undoes in one step", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		session.fillSelection("#00ff00");

		const pixel = pixelOf(session);
		expect(pixel(120, 60)).toEqual([0, 255, 0, 255]);
		expect(pixel(90, 40)).toEqual([255, 255, 255, 255]);
		session.undo();
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("move lifts the chosen pixels and drops them, the regions going along", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		session.moveSelectionPixels(20, 10, "move");

		const pixel = pixelOf(session);
		expect(pixel(120, 60)).toEqual([255, 0, 0, 255]);
		// The old place is transparent, and the region sits over the pixels now.
		expect(pixel(110, 55)).toEqual([0, 0, 0, 0]);
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 120, y: 60, width: 50, height: 40 },
		]);
		session.undo();
		const restored = pixelOf(session);
		expect(restored(110, 55)).toEqual([255, 0, 0, 255]);
		// A point neither block ever reached is white again.
		expect(restored(180, 100)).toEqual([255, 255, 255, 255]);
		expect(session.snapshot.selections).toEqual([]);
	});

	it("copy leaves the original pixels where they were", async () => {
		const { session } = await open();
		session.setSelections([{ kind: "rectangle", x: 100, y: 50, width: 50, height: 40 }]);

		session.moveSelectionPixels(20, 10, "copy");

		const pixel = pixelOf(session);
		expect(pixel(110, 55)).toEqual([255, 0, 0, 255]);
		expect(pixel(120, 60)).toEqual([255, 0, 0, 255]);
		expect(pixel(130, 70)).toEqual([255, 0, 0, 255]);
		session.undo();
		expect(pixelOf(session)(120, 60)).toEqual([255, 0, 0, 255]);
	});

	it("does nothing, not even an undo step, when nothing is chosen", async () => {
		const { session } = await open();

		session.deleteSelection();
		session.fillSelection("#00ff00");
		session.moveSelectionPixels(10, 10, "move");

		expect(session.canUndo).toBe(false);
	});
});
