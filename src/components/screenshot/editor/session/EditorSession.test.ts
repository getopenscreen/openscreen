import { describe, expect, it, vi } from "vitest";
import type { ArrowObject, TextObject } from "../model/types";
import type { ToolSettings } from "../tools/toolSettings";
import { EditorSession } from "./EditorSession";

function bitmap(width: number, height: number): ImageBitmap {
	return { width, height, close: vi.fn() } as unknown as ImageBitmap;
}

const open = () => new EditorSession({ bitmap: bitmap(640, 360), name: "capture.png" });

const arrow: ArrowObject = {
	id: "arrow-1",
	kind: "arrow",
	x: 180,
	y: 120,
	rotation: 0,
	color: "#ef4444",
	strokeWidth: 4,
	points: [0, 0, 80, 40],
};

const label: TextObject = {
	id: "text-1",
	kind: "text",
	x: 50,
	y: 50,
	rotation: 0,
	color: "#111827",
	strokeWidth: 0,
	text: "Notes",
	fontSize: 24,
	fontFamily: "Arial, sans-serif",
	fontWeight: "normal",
	fontStyle: "normal",
	textDecoration: "none",
	textAlign: "left",
	backgroundColor: "transparent",
	width: 0,
	height: 0,
};

describe("editor session", () => {
	it("opens on the select tool with nothing to undo and nothing unsaved", () => {
		const session = open();

		expect(session.snapshot.tool).toBe("select");
		expect(session.snapshot.history.past).toEqual([]);
		expect(session.document.objects).toEqual([]);
		expect([session.document.width, session.document.height]).toEqual([640, 360]);
		expect(session.dirty).toBe(false);
		expect(session.canUndo).toBe(false);
		expect(session.canRedo).toBe(false);
	});

	it("adds an object as one undo step, picks it and marks the image unsaved", () => {
		const session = open();
		session.addObject(arrow);

		expect(session.document.objects).toEqual([arrow]);
		expect(session.snapshot.selectedObjectId).toBe("arrow-1");
		expect(session.dirty).toBe(true);

		session.undo();
		expect(session.document.objects).toEqual([]);
		// Back at the saved state, there is nothing unsaved any more.
		expect(session.dirty).toBe(false);
		expect(session.canRedo).toBe(true);

		session.redo();
		expect(session.document.objects).toEqual([arrow]);
		expect(session.dirty).toBe(true);
	});

	it("records each object edit as one step, and no step when nothing changes", () => {
		const session = open();
		session.addObject(arrow);
		session.nudgeObject("arrow-1", 5, -5);
		session.placeObject("arrow-1", { x: 10, y: 20, rotation: 45 });

		expect(session.snapshot.history.past).toHaveLength(3);

		// A zero nudge, an unknown object and a placement where it already was are not edits.
		session.nudgeObject("arrow-1", 0, 0);
		session.nudgeObject("missing", 1, 1);
		session.placeObject("arrow-1", { x: 10, y: 20, rotation: 45 });

		expect(session.snapshot.history.past).toHaveLength(3);
		expect(session.snapshot.selectedObjectId).toBe("arrow-1");
	});

	it("drops the pick with the object and keeps it through other edits", () => {
		const session = open();
		session.addObject(arrow);
		session.addObject(label);
		expect(session.snapshot.selectedObjectId).toBe("text-1");

		session.nudgeObject("text-1", 1, 0);
		expect(session.snapshot.selectedObjectId).toBe("text-1");

		session.deleteObject("text-1");
		expect(session.document.objects).toEqual([arrow]);
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	it("selects the copy when an object is duplicated", () => {
		const session = open();
		session.addObject(arrow);

		session.duplicateObject("arrow-1");

		const [source, copy] = session.document.objects;
		expect(session.document.objects).toHaveLength(2);
		expect(source).toEqual(arrow);
		expect(copy.id).not.toBe("arrow-1");
		expect(copy).toMatchObject({ kind: "arrow", x: arrow.x + 12, y: arrow.y + 12 });
		expect(session.snapshot.selectedObjectId).toBe(copy.id);
	});

	it("clears the pick when the tool changes", () => {
		const session = open();
		session.addObject(arrow);

		session.setTool("pen");

		expect(session.snapshot.tool).toBe("pen");
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	it("lets React follow every change through the store", () => {
		const session = open();
		const listener = vi.fn();
		const stop = session.subscribe(listener);

		session.addObject(arrow);
		expect(listener).toHaveBeenCalled();

		stop();
		listener.mockClear();
		session.addObject(label);
		expect(listener).not.toHaveBeenCalled();
	});

	it("keeps the point in the middle of the viewport still while zooming", () => {
		const session = open();
		session.setViewport(400, 200);
		session.setPan(100, 50);
		const centre = () => {
			const { zoom, panX, panY } = session.snapshot;
			return [panX + 200 / zoom, panY + 100 / zoom];
		};
		expect(centre()).toEqual([300, 150]);

		session.setZoom(2);

		expect(session.snapshot.zoom).toBe(2);
		expect(centre()).toEqual([300, 150]);
	});

	it("keeps the corner still before there is a viewport and keeps the zoom within bounds", () => {
		const session = open();

		session.setZoom(4);
		const { zoom, panX, panY } = session.snapshot;
		expect([zoom, panX, panY]).toEqual([4, 0, 0]);

		session.setZoom(0);
		expect(session.snapshot.zoom).toBe(0.01);
		session.setZoom(1000);
		expect(session.snapshot.zoom).toBe(32);
		session.setZoom(Number.NaN);
		expect(session.snapshot.zoom).toBe(32);
	});

	it("steps the zoom in and out by a fixed factor", () => {
		const session = open();

		session.zoomIn();
		expect(session.snapshot.zoom).toBe(1.25);
		session.zoomOut();
		expect(session.snapshot.zoom).toBe(1);
	});

	it("shows the whole image inside the viewport, once there is one", () => {
		const session = open();
		session.setPan(30, 30);

		session.fitTo();
		const { zoom, panX, panY } = session.snapshot;
		expect([zoom, panX, panY]).toEqual([1, 30, 30]);

		session.setViewport(320, 180);
		session.fitTo();
		const fitted = session.snapshot;
		expect([fitted.zoom, fitted.panX, fitted.panY]).toEqual([0.5, 0, 0]);

		// The smaller ratio wins, so that no side is cut off.
		session.setViewport(1280, 360);
		session.fitTo();
		expect(session.snapshot.zoom).toBe(1);
	});

	it("gives up the pick and the tool on escape, and deletes the picked object", () => {
		const session = open();
		session.addObject(arrow);
		session.setTool("pen");

		session.escape();
		expect(session.snapshot.tool).toBe("select");
		expect(session.snapshot.selectedObjectId).toBeNull();

		session.selectObject("arrow-1");
		session.deleteSelected();
		expect(session.document.objects).toEqual([]);
	});

	it("marks the image saved, also under the name of a new file", () => {
		const session = open();
		session.addObject(arrow);
		expect(session.dirty).toBe(true);

		session.markSaved("C:\\pictures\\notes.png");
		expect(session.dirty).toBe(false);
		expect(session.snapshot.name).toBe("notes.png");
		expect(session.snapshot.filePath).toBe("C:\\pictures\\notes.png");

		session.nudgeObject("arrow-1", 1, 0);
		session.markSaved("/home/me/shot.png");
		expect(session.snapshot.name).toBe("shot.png");
		expect(session.dirty).toBe(false);
	});
});

describe("editor session settings and selection", () => {
	it("opens with settings that follow the image, outside the undo history", () => {
		const session = open();
		expect(session.snapshot.settings).toMatchObject({
			color: "#ef4444",
			strokeWidth: 4,
			fontSize: 24,
		});
		const before = session.document;

		session.setSettings({ color: "#2563eb", strokeWidth: 9 });

		expect(session.snapshot.settings).toMatchObject({
			color: "#2563eb",
			strokeWidth: 9,
			fontSize: 24,
		});
		expect(session.document).toBe(before);
		expect(session.dirty).toBe(false);
	});

	it("adds a finished stroke without picking it", () => {
		const session = open();

		session.addObject(arrow, { select: false });

		expect(session.document.objects).toEqual([arrow]);
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	it("gives an edited object's look to what is drawn next", () => {
		const session = open();
		session.addObject(arrow);

		expect(session.applyObject("arrow-1", { color: "#2563eb", strokeWidth: 9 })).toBe(true);

		expect(session.document.objects[0]).toMatchObject({ color: "#2563eb", strokeWidth: 9 });
		expect(session.snapshot.settings).toMatchObject({ color: "#2563eb", strokeWidth: 9 });

		// Nothing changed, or the object is gone: no undo step.
		expect(session.applyObject("arrow-1", { strokeWidth: 9 })).toBe(false);
		expect(session.applyObject("missing", { color: "#000000" })).toBe(false);
		expect(session.snapshot.history.past).toHaveLength(2);
	});

	it("edits a text and keeps its text and background for the next one", () => {
		const session = open();
		session.addObject(label);

		session.applyObject("text-1", { text: "Changed", fontSize: 40, backgroundColor: "#ffff00" });

		expect(session.document.objects[0]).toMatchObject({
			text: "Changed",
			fontSize: 40,
			backgroundColor: "#ffff00",
		});
		expect(session.snapshot.settings).toMatchObject({
			text: "Changed",
			fontSize: 40,
			textBackground: "#ffff00",
		});
	});

	it("holds the chosen rectangle outside the history, and gives it up on escape and on undo", () => {
		const session = open();
		const rect = { x: 10, y: 20, width: 100, height: 50 };

		session.setSelection(rect);

		expect(session.snapshot.selection).toEqual(rect);
		expect(session.snapshot.history.past).toEqual([]);

		// An edit to the objects leaves the chosen rectangle standing.
		session.addObject(arrow);
		expect(session.snapshot.selection).toEqual(rect);

		session.undo();
		expect(session.snapshot.selection).toBeNull();

		session.setSelection(rect);
		session.escape();
		expect(session.snapshot.selection).toBeNull();
	});

	it("folds edits made under one key into a single undo step", () => {
		const session = open();
		session.addObject(label);

		session.applyObject("text-1", { text: "a" }, "typing");
		session.applyObject("text-1", { text: "ab" }, "typing");
		session.applyObject("text-1", { text: "abc" }, "typing");

		// Adding the text, then its typing as one step.
		expect(session.snapshot.history.past).toHaveLength(2);

		// An edit from elsewhere starts a new step, and so does typing after it.
		session.applyObject("text-1", { fontSize: 40 });
		session.applyObject("text-1", { text: "abcd" }, "typing");
		expect(session.snapshot.history.past).toHaveLength(4);
	});

	it("replaces a picked object with the one a gesture left", () => {
		const session = open();
		session.addObject(arrow);
		const turned: ArrowObject = { ...arrow, rotation: 90, points: [0, 0, 20, 20] };

		expect(session.replaceObject("arrow-1", turned)).toBe(true);
		expect(session.replaceObject("missing", turned)).toBe(true);
		expect(session.document.objects).toEqual([turned]);
	});

	it("keeps a setting's value when a patch leaves it out or names something else", () => {
		const session = open();

		session.setSettings({
			color: "#2563eb",
			blurMode: undefined,
			background: "#ffff00",
		} as Partial<ToolSettings>);

		expect(session.snapshot.settings).toMatchObject({
			color: "#2563eb",
			blurMode: "mosaic",
			textBackground: "transparent",
		});
		expect("background" in session.snapshot.settings).toBe(false);
	});

	it("leaves the image alone when asked to crop without a chosen rectangle", () => {
		const session = open();
		const before = session.document;

		session.cropToSelection();

		expect(session.document).toBe(before);
		expect(session.snapshot.history.past).toEqual([]);
	});

	it("centres the fitted image in a viewport wider than it", () => {
		const session = open();

		session.setViewport(1280, 360);
		session.fitTo();

		const { zoom, panX, panY } = session.snapshot;
		// The 640 px image sits 320 px in from each side of the 1280 px viewport.
		expect([zoom, panX, panY]).toEqual([1, -320, 0]);
	});

	it("fills the window with a rectangle of the image, centred", () => {
		const session = open();
		session.setViewport(400, 200);

		session.zoomTo({ x: 100, y: 50, width: 100, height: 50 });

		// Either side of the rectangle fits the window exactly at 400%.
		expect(session.snapshot.zoom).toBe(4);
		expect([session.snapshot.panX, session.snapshot.panY]).toEqual([100, 50]);

		// A rectangle far smaller than the window is capped, not zoomed to infinity.
		session.zoomTo({ x: 0, y: 0, width: 1, height: 1 });
		expect(session.snapshot.zoom).toBe(32);
	});

	it("keeps the image point under a screen point while that point sets the zoom", () => {
		const session = open();

		session.setZoomAt(100, 50, 2);

		expect(session.snapshot.zoom).toBe(2);
		// The image point that sat under (100, 50) still sits there.
		expect([session.snapshot.panX, session.snapshot.panY]).toEqual([50, 25]);

		// Zooming back out at the same point returns the view to where it began.
		session.setZoomAt(100, 50, 1);
		expect([session.snapshot.panX, session.snapshot.panY]).toEqual([0, 0]);
	});
});
