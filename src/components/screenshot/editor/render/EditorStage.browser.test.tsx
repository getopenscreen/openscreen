import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@vitest/browser/context";
import Konva from "konva";
import { createRef } from "react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { I18nProvider } from "@/contexts/I18nContext";
import { encodeImage } from "../io/codecs";
import type { DrawObject } from "../model/types";
import { EditorSession } from "../session/EditorSession";
import { EditorSessionProvider } from "../session/sessionStore";
import { EditorShell } from "../ui/EditorShell";
import { EditorStage, type EditorStageHandle } from "./EditorStage";
import { OBJECT_NAME } from "./ObjectShape";

afterEach(cleanup);

// Konva captures the pointer when a drag starts. A synthetic pointerId is not a
// real pointer, so the browser rejects the capture and the drag never begins.
beforeAll(() => {
	Element.prototype.setPointerCapture = () => undefined;
	Element.prototype.releasePointerCapture = () => undefined;
	Element.prototype.hasPointerCapture = () => true;
});

function blankImage(width: number, height: number) {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = "#ffffff";
	context.fillRect(0, 0, width, height);
	return canvas.toDataURL("image/png");
}

interface Point {
	x: number;
	y: number;
}

async function mount(
	onSave?: (stage: EditorStageHandle) => Promise<boolean>,
	image = blankImage(400, 240),
	wheelMode: "zoom" | "scroll" = "zoom",
) {
	const session = await EditorSession.open(image, "test.png");
	const stageRef = createRef<EditorStageHandle>();
	render(
		<I18nProvider>
			<TooltipProvider>
				<EditorSessionProvider session={session}>
					<EditorShell
						onSave={onSave ? () => onSave(stageRef.current as EditorStageHandle) : undefined}
					>
						<EditorStage ref={stageRef} wheelMode={wheelMode} />
					</EditorShell>
				</EditorSessionProvider>
			</TooltipProvider>
		</I18nProvider>,
	);
	// The stage measures its viewport a tick after mounting, and fits the image to it then.
	const stage = await vi.waitFor(
		() => {
			const found = Konva.stages.filter((candidate) =>
				document.body.contains(candidate.container()),
			);
			expect(found.length).toBeGreaterThan(0);
			expect(session.snapshot.viewport).not.toBeNull();
			return found[found.length - 1];
		},
		{ timeout: 5_000 },
	);
	return { session, stage };
}

/** A point of the image, in the stage's own pixels. */
function onStage(session: EditorSession, point: Point): Point {
	const { zoom, panX, panY } = session.snapshot;
	return { x: (point.x - panX) * zoom, y: (point.y - panY) * zoom };
}

/**
 * Konva reads hit targets from pointer events on its content div but runs drags
 * from mouse events, so a realistic gesture has to emit both, the way a real
 * pointer does.
 */
function fireAt(
	stage: Konva.Stage,
	phase: "down" | "move" | "up",
	at: Point,
	extra: MouseEventInit = {},
) {
	const rect = stage.content.getBoundingClientRect();
	const shared = {
		clientX: rect.left + at.x,
		clientY: rect.top + at.y,
		bubbles: true,
		cancelable: true,
		button: 0,
		buttons: phase === "up" ? 0 : 1,
		...extra,
	};
	stage.content.dispatchEvent(
		new PointerEvent(`pointer${phase}`, { ...shared, pointerId: 1, isPrimary: true }),
	);
	stage.content.dispatchEvent(new MouseEvent(`mouse${phase}`, shared));
}

function fire(
	session: EditorSession,
	stage: Konva.Stage,
	phase: "down" | "move" | "up",
	point: Point,
	extra: MouseEventInit = {},
) {
	fireAt(stage, phase, onStage(session, point), extra);
}

function click(testId: string) {
	const element = document.querySelector<HTMLElement>(`[data-testid="${testId}"]`);
	if (!element) throw new Error(`"${testId}" did not render.`);
	element.click();
}

async function chooseTool(name: RegExp) {
	await userEvent.click(screen.getByRole("button", { name: "Draw" }));
	await userEvent.click(await screen.findByRole("menuitem", { name }));
}

function key(key: string, modifiers: KeyboardEventInit = {}) {
	window.dispatchEvent(
		new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...modifiers }),
	);
}

/** A text placed on the image with the text tool, which leaves it picked. */
async function addSelectedText(
	session: EditorSession,
	stage: Konva.Stage,
	at: Point,
	text = "Label",
) {
	await chooseTool(/^Text$/);
	const field = screen.getByTestId("editor-option-text");
	await userEvent.clear(field);
	await userEvent.type(field, text);
	fire(session, stage, "down", at);
	fire(session, stage, "up", at);
	await vi.waitFor(() => expect(stage.find(`.${OBJECT_NAME}`)).toHaveLength(1), { timeout: 5_000 });
	return stage.findOne(`.${OBJECT_NAME}`) as Konva.Group;
}

const objects = (session: EditorSession) => session.document.objects;

/** The filtered image a blur or a mosaic object is drawn with. */
function filteredImageOf(stage: Konva.Stage, selector: string): Konva.Image | undefined {
	return (stage.findOne(selector) as Konva.Group | undefined)?.findOne("Image") as
		| Konva.Image
		| undefined;
}

describe("image editor objects", () => {
	it("snaps a dragged text to the image centre, clears the guides, and undoes the snapped move", async () => {
		const { session, stage } = await mount();
		const node = await addSelectedText(session, stage, { x: 60, y: 60 });
		await new Promise((resolve) => requestAnimationFrame(resolve));
		const geometry = {
			relativeTo: node.getLayer() as Konva.Layer,
			skipStroke: true,
			skipShadow: true,
		};
		const before = node.getClientRect(geometry);
		const centre = { x: before.x + before.width / 2, y: before.y + before.height / 2 };
		fire(session, stage, "down", centre);
		fire(session, stage, "move", { x: 203, y: 116 });
		await new Promise((resolve) => requestAnimationFrame(resolve));
		fire(session, stage, "move", { x: 203, y: 116 });
		await vi.waitFor(() => expect(stage.find(".canvas-snap-guide")).toHaveLength(2));
		let bounds = node.getClientRect(geometry);
		expect(bounds.x + bounds.width / 2).toBeCloseTo(200);
		expect(bounds.y + bounds.height / 2).toBeCloseTo(120);
		fire(session, stage, "up", { x: 203, y: 116 });
		await vi.waitFor(() => expect(stage.find(".canvas-snap-guide")).toHaveLength(0));
		bounds = node.getClientRect(geometry);
		expect(bounds.x + bounds.width / 2).toBeCloseTo(200);
		expect(bounds.y + bounds.height / 2).toBeCloseTo(120);
		expect(objects(session)[0]).toMatchObject({ x: bounds.x, y: bounds.y });

		key("z", { ctrlKey: true });
		await vi.waitFor(() => expect(node.x()).toBeCloseTo(60));
		expect(node.y()).toBeCloseTo(60);
	});

	it("lets Alt drag an object freely near the guides", async () => {
		const { session, stage } = await mount();
		const node = await addSelectedText(session, stage, { x: 60, y: 60 });
		await new Promise((resolve) => requestAnimationFrame(resolve));
		const geometry = {
			relativeTo: node.getLayer() as Konva.Layer,
			skipStroke: true,
			skipShadow: true,
		};
		const before = node.getClientRect(geometry);
		const centre = { x: before.x + before.width / 2, y: before.y + before.height / 2 };
		fire(session, stage, "down", centre);
		for (const phase of ["move", "up"] as const) {
			fire(session, stage, phase, { x: 203, y: 116 }, { altKey: true });
		}
		await vi.waitFor(() => {
			const bounds = node.getClientRect(geometry);
			expect(bounds.x + bounds.width / 2).toBeCloseTo(203, 0);
			expect(bounds.y + bounds.height / 2).toBeCloseTo(116, 0);
		});
		expect(stage.find(".canvas-snap-guide")).toHaveLength(0);
	});

	it("gives a text resize anchors and a rotation handle, and keeps the two-end handles for strokes", async () => {
		const { session, stage } = await mount();
		await addSelectedText(session, stage, { x: 60, y: 60 });

		const transformer = stage.findOne("Transformer") as Konva.Transformer;
		await vi.waitFor(() => expect(transformer.nodes()).toHaveLength(1), { timeout: 5_000 });
		for (const name of ["top-left", "top-right", "bottom-left", "bottom-right", "rotater"]) {
			const handle = transformer.findOne(`.${name}`);
			expect(handle, `${name} handle`).toBeTruthy();
			expect(handle?.isListening()).toBe(true);
		}
		// Text has conventional controls: a text is never stretched along its own length.
		expect(transformer.findOne(".top-center")?.visible()).toBe(false);
		expect(stage.find("Circle.edit-handle")).toHaveLength(0);
	});

	it("bakes a resize by the anchors into the text's font size and leaves no scale behind", async () => {
		const { session, stage } = await mount();
		const node = await addSelectedText(session, stage, { x: 60, y: 60 });
		const initialFontSize = (objects(session)[0] as { fontSize: number }).fontSize;
		const transformer = stage.findOne("Transformer") as Konva.Transformer;
		await vi.waitFor(() => expect(transformer.nodes()).toHaveLength(1), { timeout: 5_000 });
		const resizeHandle = transformer.findOne(".bottom-right");
		if (!resizeHandle) throw new Error("The bottom-right resize handle did not render.");
		const bounds = resizeHandle.getClientRect({ relativeTo: stage });
		const origin = { x: bounds.x + bounds.width / 2, y: bounds.y + bounds.height / 2 };
		await vi.waitFor(() => expect(stage.getIntersection(origin)).toBe(resizeHandle), {
			timeout: 5_000,
		});
		fireAt(stage, "down", origin);
		fireAt(stage, "move", { x: origin.x + 45, y: origin.y + 30 });
		fireAt(stage, "up", { x: origin.x + 45, y: origin.y + 30 });

		await vi.waitFor(
			() =>
				expect((objects(session)[0] as { fontSize: number }).fontSize).toBeGreaterThan(
					initialFontSize,
				),
			{ timeout: 5_000 },
		);
		expect(node.scaleX()).toBe(1);
		expect(node.scaleY()).toBe(1);
		expect(node.rotation()).toBeCloseTo(0, 5);
	});

	it("moves a turned text from anywhere inside its selection without resizing it", async () => {
		const { session, stage } = await mount();
		const node = await addSelectedText(session, stage, { x: 60, y: 60 });
		const transformer = stage.findOne("Transformer") as Konva.Transformer;
		await vi.waitFor(() => expect(transformer.nodes()).toHaveLength(1), { timeout: 5_000 });
		const rotater = transformer.findOne(".rotater");
		const back = transformer.findOne(".back");
		if (!rotater || !back) throw new Error("The selection controls did not render.");
		const rotaterBounds = rotater.getClientRect({ relativeTo: stage });
		const rotateFrom = {
			x: rotaterBounds.x + rotaterBounds.width / 2,
			y: rotaterBounds.y + rotaterBounds.height / 2,
		};
		const backBounds = back.getClientRect({ relativeTo: stage });
		const centre = {
			x: backBounds.x + backBounds.width / 2,
			y: backBounds.y + backBounds.height / 2,
		};
		const radius = Math.hypot(rotateFrom.x - centre.x, rotateFrom.y - centre.y);
		await vi.waitFor(() => expect(stage.getIntersection(rotateFrom)).toBe(rotater), {
			timeout: 5_000,
		});
		fireAt(stage, "down", rotateFrom);
		fireAt(stage, "move", { x: centre.x + radius, y: centre.y });
		fireAt(stage, "up", { x: centre.x + radius, y: centre.y });
		await vi.waitFor(() => expect(Math.abs(node.rotation())).toBeGreaterThan(45), {
			timeout: 5_000,
		});

		const before = {
			x: node.x(),
			y: node.y(),
			rotation: node.rotation(),
			fontSize: (objects(session)[0] as { fontSize: number }).fontSize,
		};
		const origin = back
			.getAbsoluteTransform(stage)
			.point({ x: back.width() / 2, y: back.height() / 2 });
		await vi.waitFor(() => expect(stage.getIntersection(origin)).toBe(back), { timeout: 5_000 });
		const { zoom } = session.snapshot;
		const target = { x: origin.x + 45, y: origin.y + 30 };
		// Alt keeps the drag from snapping to a guide, which would move it a little further.
		fireAt(stage, "down", origin);
		fireAt(stage, "move", target, { altKey: true });
		fireAt(stage, "up", target, { altKey: true });

		await vi.waitFor(() => expect(Math.abs(node.x() - (before.x + 45 / zoom))).toBeLessThan(1), {
			timeout: 5_000,
		});
		expect(Math.abs(node.y() - (before.y + 30 / zoom))).toBeLessThan(1);
		expect(node.rotation()).toBeCloseTo(before.rotation, 5);

		key("z", { ctrlKey: true });
		await vi.waitFor(() => expect(node.x()).toBeCloseTo(before.x, 0), { timeout: 5_000 });
		expect(node.y()).toBeCloseTo(before.y, 0);
		key("y", { ctrlKey: true });
		await vi.waitFor(() => expect(Math.abs(node.x() - (before.x + 45 / zoom))).toBeLessThan(1), {
			timeout: 5_000,
		});
		expect(Math.abs(node.y() - (before.y + 30 / zoom))).toBeLessThan(1);
	});

	it("edits multiline text on the image without moving it", async () => {
		const { session, stage } = await mount();
		const node = await addSelectedText(session, stage, { x: 60, y: 60 });
		const before = { x: node.x(), y: node.y(), rotation: node.rotation() };
		const centre = { x: before.x + 20, y: before.y + 10 };
		for (let tap = 0; tap < 2; tap++) {
			fire(session, stage, "down", centre);
			fire(session, stage, "up", centre);
		}
		const editor = await vi.waitFor(() => {
			const found = document.querySelector<HTMLTextAreaElement>(
				'[data-testid="editor-inline-text"]',
			);
			expect(found).not.toBeNull();
			return found as HTMLTextAreaElement;
		});
		await userEvent.clear(editor);
		await userEvent.type(editor, "First line{Shift>}{Enter}{/Shift}Second line");
		editor.dispatchEvent(
			new KeyboardEvent("keydown", {
				key: "Enter",
				ctrlKey: true,
				bubbles: true,
				cancelable: true,
			}),
		);

		await vi.waitFor(
			() => expect(objects(session)[0]).toMatchObject({ text: "First line\nSecond line" }),
			{
				timeout: 5_000,
			},
		);
		expect(node.x()).toBeCloseTo(before.x, 5);
		expect(node.y()).toBeCloseTo(before.y, 5);
		expect(node.rotation()).toBeCloseTo(before.rotation, 5);
		expect(document.querySelector('[data-testid="editor-inline-text"]')).toBeNull();
	});

	it("exports what is on screen, at the image's own size, including a text still being edited", async () => {
		let konvaStage: Konva.Stage | undefined;
		let textSeenBySave = "";
		const onSave = vi.fn(async (handle: EditorStageHandle) => {
			const canvas = handle.exportCanvas();
			expect([canvas.width, canvas.height]).toEqual([400, 240]);
			textSeenBySave = (konvaStage?.findOne(".draw-text") as Konva.Text).text();
			expect(encodeImage(canvas, "png")).toMatch(/^data:image\/png;base64,/);
			return true;
		});
		const { session, stage } = await mount(onSave);
		konvaStage = stage;
		await addSelectedText(session, stage, { x: 140, y: 100 });
		// Zoomed in three times over, the file still has the image's own pixels.
		session.setZoom(3);
		// The stage needs a frame to show the image at the new zoom before it can be clicked.
		await new Promise((resolve) => requestAnimationFrame(resolve));
		await new Promise((resolve) => requestAnimationFrame(resolve));
		fire(session, stage, "down", { x: 160, y: 110 });
		fire(session, stage, "up", { x: 160, y: 110 });
		fire(session, stage, "down", { x: 160, y: 110 });
		fire(session, stage, "up", { x: 160, y: 110 });
		const editor = await vi.waitFor(() => {
			const found = document.querySelector<HTMLTextAreaElement>(
				'[data-testid="editor-inline-text"]',
			);
			expect(found).not.toBeNull();
			return found as HTMLTextAreaElement;
		});
		await userEvent.clear(editor);
		await userEvent.type(editor, "Saved while typing");

		await userEvent.click(screen.getByRole("button", { name: "Save" }));
		await vi.waitFor(() => expect(onSave).toHaveBeenCalledOnce(), { timeout: 5_000 });
		expect(textSeenBySave).toBe("Saved while typing");
		await vi.waitFor(() =>
			expect(document.querySelector('[data-testid="editor-inline-text"]')).toBeNull(),
		);
		expect(objects(session)[0]).toMatchObject({ text: "Saved while typing" });
	});

	it("takes a changed property onto the picked object and into what is drawn next", async () => {
		const { session, stage } = await mount();
		await addSelectedText(session, stage, { x: 60, y: 60 });
		const originalX = objects(session)[0].x;

		// A number half typed, then abandoned, changes nothing.
		const xInput = screen.getByTestId("editor-object-x");
		await userEvent.clear(xInput);
		xInput.blur();
		expect(objects(session)[0].x).toBe(originalX);

		const rotationInput = screen.getByTestId("editor-object-rotation");
		await userEvent.clear(rotationInput);
		await userEvent.type(rotationInput, "45{Enter}");
		expect(objects(session)[0]).toMatchObject({ x: originalX, rotation: 45 });

		const textField = screen.getByTestId("editor-object-text");
		await userEvent.clear(textField);
		await userEvent.type(textField, "Inspector text");
		expect(objects(session)[0]).toMatchObject({ text: "Inspector text" });
		// The whole typed text is one undo step.
		expect(session.snapshot.history.past).toHaveLength(3);
		// The next text takes the picked one's words along.
		expect(session.snapshot.settings.text).toBe("Inspector text");
	});

	it("duplicates the picked object, moves it with the arrow keys, and changes its paint order", async () => {
		const { session, stage } = await mount();
		const source = await addSelectedText(session, stage, { x: 60, y: 60 });
		const before = { x: source.x(), y: source.y() };
		const transformer = stage.findOne("Transformer") as Konva.Transformer;

		click("editor-object-duplicate");
		await vi.waitFor(() => expect(objects(session)).toHaveLength(2), { timeout: 5_000 });
		const copy = objects(session)[1];
		expect(copy).toMatchObject({ x: before.x + 12, y: before.y + 12 });
		expect(session.snapshot.selectedObjectId).toBe(copy.id);
		await vi.waitFor(() => expect(transformer.nodes()[0]).toBe(stage.findOne(`#${copy.id}`)), {
			timeout: 5_000,
		});
		expect(screen.getByTestId("editor-object-back").hasAttribute("disabled")).toBe(false);

		click("editor-object-back");
		await vi.waitFor(() => expect(objects(session)[0].id).toBe(copy.id));
		// At the very back there is no further back to send it.
		expect(screen.getByTestId("editor-object-back").hasAttribute("disabled")).toBe(true);

		key("ArrowRight");
		key("ArrowDown", { shiftKey: true });
		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({ x: before.x + 13, y: before.y + 22 }),
		);
		// One undo takes back the last key press only.
		key("z", { ctrlKey: true });
		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({ x: before.x + 13, y: before.y + 12 }),
		);
	});

	it("deletes the picked object with Delete", async () => {
		const { session, stage } = await mount();
		await addSelectedText(session, stage, { x: 60, y: 60 });

		key("Delete");

		await vi.waitFor(() => expect(objects(session)).toHaveLength(0));
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	it("draws a rectangle by dragging, and drops a click", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Rectangle$/);
		fire(session, stage, "down", { x: 50, y: 40 });
		fire(session, stage, "move", { x: 150, y: 120 });
		fire(session, stage, "up", { x: 150, y: 120 });

		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({
				kind: "rectangle",
				x: 50,
				y: 40,
				width: 100,
				height: 80,
				color: "#ef4444",
			}),
		);
		// A drawn stroke is left unpicked, and the tool stays for the next one.
		expect(session.snapshot.selectedObjectId).toBeNull();
		expect(session.snapshot.tool).toBe("rectangle");

		fire(session, stage, "down", { x: 200, y: 40 });
		fire(session, stage, "up", { x: 200, y: 40 });
		await new Promise((resolve) => requestAnimationFrame(resolve));
		expect(objects(session)).toHaveLength(1);
	});

	it("follows a freehand stroke and keeps its points relative to where it began", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Pencil$/);
		fire(session, stage, "down", { x: 100, y: 100 });
		fire(session, stage, "move", { x: 130, y: 110 });
		fire(session, stage, "move", { x: 160, y: 140 });
		// Dragging past the edge keeps the stroke inside the image.
		fire(session, stage, "move", { x: 900, y: 900 });
		fire(session, stage, "up", { x: 900, y: 900 });

		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({
				kind: "pen",
				x: 100,
				y: 100,
				points: [0, 0, 30, 10, 60, 40, 300, 140],
			}),
		);
	});

	it("places the typed text where the image is clicked", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Text$/);
		// With nothing typed, a click sends the user to the text field instead.
		fire(session, stage, "down", { x: 40, y: 30 });
		fire(session, stage, "up", { x: 40, y: 30 });
		expect(objects(session)).toHaveLength(0);
		expect(document.activeElement).toBe(screen.getByTestId("editor-option-text"));

		await userEvent.type(document.activeElement as HTMLElement, "Hello");
		fire(session, stage, "down", { x: 40, y: 30 });
		fire(session, stage, "up", { x: 40, y: 30 });

		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({ kind: "text", text: "Hello", x: 40, y: 30 }),
		);
		// Placing the text returns to the select tool and picks what was placed.
		expect(session.snapshot.tool).toBe("select");
		expect(session.snapshot.selectedObjectId).toBe(objects(session)[0].id);
	});

	it("creates a real mosaic and a blur from the image under them", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Blur \/ mosaic$/);
		fire(session, stage, "down", { x: 80, y: 70 });
		fire(session, stage, "move", { x: 190, y: 135 });
		fire(session, stage, "up", { x: 190, y: 135 });

		const mosaic = await vi.waitFor(() => {
			const found = filteredImageOf(stage, `.${OBJECT_NAME}`);
			expect(found).toBeTruthy();
			return found as Konva.Image;
		});
		expect(mosaic.filters()).toContain(Konva.Filters.Pixelate);
		await vi.waitFor(() => expect(mosaic.isCached()).toBe(true), { timeout: 5_000 });

		// The mode is a setting: the next one is a blur.
		await userEvent.click(screen.getByRole("button", { name: "Blur" }));
		fire(session, stage, "down", { x: 20, y: 20 });
		fire(session, stage, "move", { x: 60, y: 60 });
		fire(session, stage, "up", { x: 60, y: 60 });
		await vi.waitFor(() => expect(objects(session)).toHaveLength(2));
		expect(objects(session)[1]).toMatchObject({ kind: "blur", mode: "blur", x: 20, y: 20 });
		const blur = filteredImageOf(stage, `#${objects(session)[1].id}`) as Konva.Image;
		expect(blur.filters()).toContain(Konva.Filters.Blur);
		await vi.waitFor(() => expect(blur.isCached()).toBe(true), { timeout: 5_000 });
	});

	it("inserts an uploaded picture as a picked object in the middle of the image", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Image$/);
		const input = screen.getByTestId("editor-image-input") as HTMLInputElement;
		const bytes = await (await fetch(blankImage(80, 50))).arrayBuffer();
		const transfer = new DataTransfer();
		transfer.items.add(new File([bytes], "insert.png", { type: "image/png" }));
		Object.defineProperty(input, "files", { configurable: true, value: transfer.files });
		input.dispatchEvent(new Event("change", { bubbles: true }));

		await vi.waitFor(() =>
			expect(objects(session)[0]).toMatchObject({
				kind: "image",
				x: 160,
				y: 95,
				width: 80,
				height: 50,
			}),
		);
		expect(session.snapshot.tool).toBe("select");
		const transformer = stage.findOne("Transformer") as Konva.Transformer;
		await vi.waitFor(
			() => expect(transformer.nodes()[0]).toBe(stage.findOne(`#${objects(session)[0].id}`)),
			{ timeout: 5_000 },
		);
	});
});

describe("image editor crop and rotation", () => {
	it("chooses a rectangle with the select tool and crops to it with X", async () => {
		const { session, stage } = await mount();
		// A press on empty image with the select tool starts a choice, not a drawing.
		fire(session, stage, "down", { x: 40.4, y: 30.6 });
		fire(session, stage, "move", { x: 200, y: 150 });
		expect(session.snapshot.selections).toEqual([]);

		fire(session, stage, "up", { x: 200, y: 150 });
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 40, y: 31, width: 160, height: 119 },
		]);
		// A plain click on the image is no choice at all.
		fire(session, stage, "down", { x: 10, y: 10 });
		fire(session, stage, "up", { x: 11, y: 10 });
		expect(session.snapshot.selections).toEqual([]);

		fire(session, stage, "down", { x: 40, y: 30 });
		fire(session, stage, "up", { x: 200, y: 150 });
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 40, y: 30, width: 160, height: 120 },
		]);
		key("x");

		await vi.waitFor(() =>
			expect([session.document.width, session.document.height]).toEqual([160, 120]),
		);
		expect(session.snapshot.selections).toEqual([]);
		expect(session.dirty).toBe(true);

		// The cut is one undo step, and gives the image back whole.
		key("z", { ctrlKey: true });
		await vi.waitFor(() =>
			expect([session.document.width, session.document.height]).toEqual([400, 240]),
		);
	});

	it("chooses an ellipse with the select tool", async () => {
		const { session, stage } = await mount();
		session.setSelectionShape("ellipse");

		fire(session, stage, "down", { x: 50, y: 40 });
		fire(session, stage, "up", { x: 150, y: 120 });

		expect(session.snapshot.selections).toEqual([
			{ kind: "ellipse", x: 50, y: 40, width: 100, height: 80 },
		]);
		expect(session.selectionBounds()).toEqual({ x: 50, y: 40, width: 100, height: 80 });
	});

	it("adds a second chosen region with Shift and crops to both with X", async () => {
		const { session, stage } = await mount();
		fire(session, stage, "down", { x: 20, y: 20 });
		fire(session, stage, "up", { x: 100, y: 80 });
		// Shift keeps the first region and adds the new one.
		fire(session, stage, "down", { x: 200, y: 100 }, { shiftKey: true, buttons: 1 });
		fire(session, stage, "up", { x: 300, y: 200 }, { shiftKey: true });

		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 20, y: 20, width: 80, height: 60 },
			{ kind: "rectangle", x: 200, y: 100, width: 100, height: 100 },
		]);
		expect(session.selectionBounds()).toEqual({ x: 20, y: 20, width: 280, height: 180 });

		key("x");
		await vi.waitFor(() =>
			expect([session.document.width, session.document.height]).toEqual([280, 180]),
		);
		// The regions chosen on the old image mean nothing on the cropped one.
		expect(session.snapshot.selections).toEqual([]);
	});

	it("chooses a polygon by clicks and closes it with a double click", async () => {
		const { session, stage } = await mount();
		session.setSelectionShape("polygon");

		fire(session, stage, "down", { x: 50, y: 40 });
		fire(session, stage, "up", { x: 50, y: 40 });
		fire(session, stage, "down", { x: 150, y: 40 });
		fire(session, stage, "up", { x: 150, y: 40 });
		// Nothing is chosen while the outline is open.
		expect(session.snapshot.selections, "open outline is not a choice yet").toEqual([]);

		fire(session, stage, "down", { x: 100, y: 160 });
		fire(session, stage, "up", { x: 100, y: 160 });
		// The double click adds its point twice; the closed outline drops the repeat.
		fire(session, stage, "down", { x: 100, y: 160 });
		fire(session, stage, "up", { x: 100, y: 160 });
		fire(session, stage, "down", { x: 100, y: 160 });
		fire(session, stage, "up", { x: 100, y: 160 });

		expect(session.snapshot.selections, "after the double click").toEqual([
			{ kind: "polygon", points: [50, 40, 150, 40, 100, 160] },
		]);
		// Escape gives an open outline up instead of leaving it hanging.
		session.setSelectionShape("polygon");
		fire(session, stage, "down", { x: 10, y: 10 });
		fire(session, stage, "up", { x: 10, y: 10 });
		key("Escape");
		expect(session.snapshot.selections, "after escaping the open outline").toEqual([
			{ kind: "polygon", points: [50, 40, 150, 40, 100, 160] },
		]);
	});

	it("chooses a freehand outline by dragging", async () => {
		const { session, stage } = await mount();
		session.setSelectionShape("freehand");

		fire(session, stage, "down", { x: 50, y: 50 });
		fire(session, stage, "move", { x: 150, y: 50 });
		fire(session, stage, "move", { x: 150, y: 150 });
		fire(session, stage, "move", { x: 50, y: 150 });
		fire(session, stage, "up", { x: 50, y: 150 });

		expect(session.snapshot.selections).toEqual([
			{ kind: "polygon", points: [50, 50, 150, 50, 150, 150, 50, 150] },
		]);
	});

	it("moves the chosen regions with the arrow keys and grows them with Shift", async () => {
		const { session, stage } = await mount();
		fire(session, stage, "down", { x: 100, y: 60 });
		fire(session, stage, "up", { x: 200, y: 160 });

		key("ArrowRight");
		key("ArrowDown");
		expect(session.snapshot.selections[0]).toMatchObject({ x: 101, y: 61 });

		// Shift grows the region out of the pressed direction, one pixel.
		key("ArrowRight", { shiftKey: true });
		expect(session.snapshot.selections[0]).toMatchObject({ x: 101, y: 61, width: 101 });
		key("ArrowLeft", { shiftKey: true });
		expect(session.snapshot.selections[0]).toMatchObject({ x: 100, width: 102 });
		// Without a chosen region the keys do nothing to the image.
		key("d", { ctrlKey: true });
		const before = session.document.objects.length;
		key("ArrowRight");
		expect(session.document.objects).toHaveLength(before);
		expect(session.snapshot.selections).toEqual([]);
	});

	it("crops to the chosen rectangle with Enter, and gives the rectangle up with Ctrl+D", async () => {
		const { session, stage } = await mount();
		fire(session, stage, "down", { x: 100, y: 60 });
		fire(session, stage, "up", { x: 300, y: 180 });

		key("d", { ctrlKey: true });
		expect(session.snapshot.selections).toEqual([]);
		expect([session.document.width, session.document.height]).toEqual([400, 240]);

		fire(session, stage, "down", { x: 100, y: 60 });
		fire(session, stage, "up", { x: 300, y: 180 });
		key("Enter");
		await vi.waitFor(() =>
			expect([session.document.width, session.document.height]).toEqual([200, 120]),
		);
	});

	it("pans the view with the right button, leaving nothing drawn or chosen behind", async () => {
		const { session, stage } = await mount();
		const before = {
			zoom: session.snapshot.zoom,
			panX: session.snapshot.panX,
			panY: session.snapshot.panY,
		};

		// A right press, a drag, and the button released; the context menu never shows.
		fire(session, stage, "down", { x: 200, y: 100 }, { button: 2, buttons: 2 });
		fire(session, stage, "move", { x: 150, y: 80 }, { button: 2, buttons: 2 });
		fire(session, stage, "up", { x: 150, y: 80 }, { button: 2, buttons: 0 });

		const { zoom, panX, panY } = session.snapshot;
		expect(zoom).toBe(before.zoom);
		// The image follows the pointer: dragging it 50 px left scrolls the view 50 px right.
		expect(panX).toBeCloseTo(before.panX + 50, 5);
		expect(panY).toBeCloseTo(before.panY + 20, 5);
		expect(objects(session)).toHaveLength(0);
		expect(session.snapshot.selections).toEqual([]);
		expect(session.snapshot.history.past).toHaveLength(0);

		const contextMenu = new MouseEvent("contextmenu", {
			bubbles: true,
			cancelable: true,
			button: 2,
		});
		stage.content.dispatchEvent(contextMenu);
		expect(contextMenu.defaultPrevented).toBe(true);
	});

	it("zooms with the wheel around the pointer, and scrolls when that is the setting", async () => {
		const { session, stage } = await mount();
		const { zoom: firstZoom } = session.snapshot;
		const rect = stage.content.getBoundingClientRect();
		const at = { x: rect.left + 100, y: rect.top + 60 };
		// The image point under the cursor before the wheel.
		const under = {
			x: session.snapshot.panX + 100 / firstZoom,
			y: session.snapshot.panY + 60 / firstZoom,
		};

		stage.content.dispatchEvent(
			new WheelEvent("wheel", {
				bubbles: true,
				cancelable: true,
				clientX: at.x,
				clientY: at.y,
				deltaY: -100,
			}),
		);

		const zoomed = session.snapshot;
		expect(zoomed.zoom).toBeGreaterThan(firstZoom);
		// The wheel zooms around the cursor: the point under it stays under it.
		expect(zoomed.panX + 100 / zoomed.zoom).toBeCloseTo(under.x, 5);
		expect(zoomed.panY + 60 / zoomed.zoom).toBeCloseTo(under.y, 5);

		// In scroll mode the plain wheel pans instead, and Ctrl still zooms.
		const scrolled = await mount(undefined, undefined, "scroll");
		const panBefore = {
			panX: scrolled.session.snapshot.panX,
			panY: scrolled.session.snapshot.panY,
		};
		scrolled.stage.content.dispatchEvent(
			new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY: 120 }),
		);
		expect(scrolled.session.snapshot.zoom).toBe(firstZoom);
		expect(scrolled.session.snapshot.panX).toBeCloseTo(panBefore.panX, 5);
		expect(scrolled.session.snapshot.panY).toBeCloseTo(panBefore.panY + 120 / firstZoom, 5);

		scrolled.stage.content.dispatchEvent(
			new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY: -120, ctrlKey: true }),
		);
		expect(scrolled.session.snapshot.zoom).toBeGreaterThan(firstZoom);
	});

	it("fills the window with the chosen rectangle on Z", async () => {
		const { session, stage } = await mount();
		fire(session, stage, "down", { x: 200, y: 60 });
		fire(session, stage, "up", { x: 300, y: 180 });
		session.setViewport(400, 200);

		key("z");

		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 200, y: 60, width: 100, height: 120 },
		]);
		// The rectangle's limiting side is its 120 px height in the 200 px viewport.
		const { zoom, panX, panY } = session.snapshot;
		expect(zoom).toBeCloseTo(200 / 120, 5);
		expect(panX).toBeCloseTo(250 - 400 / (2 * zoom), 5);
		expect(panY).toBeCloseTo(120 - 200 / (2 * zoom), 5);

		// Without a chosen rectangle, Z does nothing.
		key("Escape");
		const before = { zoom: session.snapshot.zoom, panX: session.snapshot.panX };
		key("z");
		expect(session.snapshot.zoom).toBe(before.zoom);
		expect(session.snapshot.panX).toBe(before.panX);
	});

	it("turns the image and its objects a quarter turn clockwise from the Edit menu", async () => {
		const { session, stage } = await mount();
		await addSelectedText(session, stage, { x: 40, y: 30 });
		session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 50, height: 50 }]);

		await userEvent.click(screen.getByRole("button", { name: "Edit" }));
		await userEvent.click(await screen.findByRole("menuitem", { name: "Rotate 90° clockwise" }));

		await vi.waitFor(() =>
			expect([session.document.width, session.document.height]).toEqual([240, 400]),
		);
		// 240 px of height minus the text's 30 px from the top is its distance from the left.
		expect(objects(session)[0]).toMatchObject({ x: 210, y: 40, rotation: 90 });
		expect(session.snapshot.selections).toEqual([]);
		expect(session.snapshot.selectedObjectId).toBeNull();
	});

	/** A white picture with one red block on it, to drag around by its pixels. */
	function redBlockImage() {
		const canvas = document.createElement("canvas");
		canvas.width = 400;
		canvas.height = 240;
		const context = canvas.getContext("2d");
		if (!context) throw new Error("Canvas is unavailable.");
		context.fillStyle = "#ffffff";
		context.fillRect(0, 0, 400, 240);
		context.fillStyle = "#ff0000";
		context.fillRect(20, 20, 40, 40);
		return canvas.toDataURL("image/png");
	}

	/** A pixel of the image as it now stands, read back from its bitmap. */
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

	describe("dragging the chosen pixels", () => {
		it("lifts them and drops them where the drag ends, as one undo step", async () => {
			const { session, stage } = await mount(undefined, redBlockImage());
			session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

			fire(session, stage, "down", { x: 30, y: 30 });
			fire(session, stage, "move", { x: 50, y: 40 });
			fire(session, stage, "up", { x: 50, y: 40 });

			const pixel = pixelOf(session);
			// The old place is transparent, the red block sits twenty pixels over.
			expect(pixel(30, 30)).toEqual([0, 0, 0, 0]);
			expect(pixel(50, 40)).toEqual([255, 0, 0, 255]);
			expect(session.snapshot.selections).toEqual([
				{ kind: "rectangle", x: 30, y: 20, width: 60, height: 60 },
			]);
			expect(session.canUndo).toBe(true);
			key("z", { ctrlKey: true });
			expect(pixelOf(session)(30, 30)).toEqual([255, 0, 0, 255]);
		});

		it("leaves the original behind when Ctrl drags a copy", async () => {
			const { session, stage } = await mount(undefined, redBlockImage());
			session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

			fire(session, stage, "down", { x: 30, y: 30 }, { ctrlKey: true });
			fire(session, stage, "move", { x: 50, y: 40 }, { ctrlKey: true });
			fire(session, stage, "up", { x: 50, y: 40 }, { ctrlKey: true });

			const pixel = pixelOf(session);
			expect(pixel(30, 30)).toEqual([255, 0, 0, 255]);
			// The block is sixty pixels wide, so the copy only reaches to (80, 70).
			expect(pixel(60, 50)).toEqual([255, 0, 0, 255]);
			expect(pixel(90, 60)).toEqual([255, 255, 255, 255]);
			session.undo();
			expect(pixelOf(session)(60, 50)).toEqual([255, 255, 255, 255]);
		});

		it("moves only the outline when Alt drags, and takes no undo step", async () => {
			const { session, stage } = await mount(undefined, redBlockImage());
			session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

			fire(session, stage, "down", { x: 30, y: 30 }, { altKey: true });
			fire(session, stage, "move", { x: 50, y: 40 }, { altKey: true });
			fire(session, stage, "up", { x: 50, y: 40 }, { altKey: true });

			const pixel = pixelOf(session);
			expect(pixel(30, 30)).toEqual([255, 0, 0, 255]);
			expect(pixel(70, 50)).toEqual([255, 255, 255, 255]);
			expect(session.snapshot.selections).toEqual([
				{ kind: "rectangle", x: 30, y: 20, width: 60, height: 60 },
			]);
			expect(session.canUndo).toBe(false);
		});

		it("treats a plain click inside the choice as no drag at all", async () => {
			const { session, stage } = await mount(undefined, redBlockImage());
			session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

			fire(session, stage, "down", { x: 30, y: 30 });
			fire(session, stage, "up", { x: 30, y: 30 });

			expect(pixelOf(session)(30, 30)).toEqual([255, 0, 0, 255]);
			expect(session.snapshot.selections).toEqual([
				{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 },
			]);
			expect(session.canUndo).toBe(false);
		});
	});

	it("clears the chosen pixels with Delete and keeps the regions chosen", async () => {
		const { session } = await mount(undefined, redBlockImage());
		session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

		key("Delete");

		const pixel = pixelOf(session);
		expect(pixel(30, 30)).toEqual([0, 0, 0, 0]);
		expect(pixel(5, 5)).toEqual([255, 255, 255, 255]);
		expect(session.snapshot.selections).toEqual([
			{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 },
		]);
		session.undo();
		expect(pixelOf(session)(30, 30)).toEqual([255, 0, 0, 255]);
	});

	it("still deletes the picked object first when one is picked", async () => {
		const { session, stage } = await mount(undefined, redBlockImage());
		await addSelectedText(session, stage, { x: 200, y: 100 });
		session.setSelections([{ kind: "rectangle", x: 10, y: 10, width: 60, height: 60 }]);

		key("Delete");

		expect(objects(session)).toHaveLength(0);
		// The chosen pixels are not the Delete of a picked object.
		expect(pixelOf(session)(30, 30)).toEqual([255, 0, 0, 255]);
	});

	it("fills the chosen pixels with the working colour from the Edit menu", async () => {
		const { session } = await mount(undefined, redBlockImage());
		session.setSelections([{ kind: "rectangle", x: 100, y: 100, width: 60, height: 60 }]);

		await userEvent.click(screen.getByRole("button", { name: "Edit" }));
		await userEvent.click(await screen.findByRole("menuitem", { name: "Fill with colour" }));

		const pixel = pixelOf(session);
		// The default working colour is #ef4444.
		expect(pixel(130, 130)).toEqual([239, 68, 68, 255]);
		expect(pixel(90, 90)).toEqual([255, 255, 255, 255]);
		session.undo();
		expect(pixelOf(session)(130, 130)).toEqual([255, 255, 255, 255]);
	});

	it("chooses the whole image with Ctrl+A", async () => {
		const { session } = await mount();

		key("a", { ctrlKey: true });

		expect(session.selectionBounds()).toEqual({ x: 0, y: 0, width: 400, height: 240 });
	});
});

describe("shared object properties", () => {
	it("draws a filled, rounded rectangle with a shadow, and drops the fill from the option bar", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Rectangle$/);
		await userEvent.click(screen.getByTestId("editor-option-fill"));
		await userEvent.click(screen.getByTestId("editor-option-shadow"));
		fire(session, stage, "down", { x: 40, y: 40 });
		fire(session, stage, "move", { x: 140, y: 120 });
		fire(session, stage, "up", { x: 140, y: 120 });

		const rect = objects(session)[0];
		expect(rect).toMatchObject({ kind: "rectangle", fill: "#ffffff", shadow: true });

		// Back to the select tool, then picking it shows the object's own controls;
		// turning the paint off is one undo step.
		await chooseTool(/^Select$/);
		fire(session, stage, "down", { x: 80, y: 80 });
		fire(session, stage, "up", { x: 80, y: 80 });
		await vi.waitFor(() => expect(screen.getByTestId("editor-object-fill")).toBeTruthy());
		await userEvent.click(screen.getByTestId("editor-object-fill"));
		expect(objects(session)[0]).toMatchObject({ fill: null, shadow: true });
		session.undo();
		expect(objects(session)[0]).toMatchObject({ fill: "#ffffff" });
	});

	it("draws a filled ellipse, and the eraser takes objects back off", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Ellipse$/);
		await userEvent.click(screen.getByTestId("editor-option-fill"));
		fire(session, stage, "down", { x: 30, y: 30 });
		fire(session, stage, "move", { x: 130, y: 110 });
		fire(session, stage, "up", { x: 130, y: 110 });
		expect(objects(session)[0]).toMatchObject({ kind: "ellipse", fill: "#ffffff" });

		// An object drawn over: pencil stroke through the ellipse.
		await chooseTool(/^Pencil$/);
		fire(session, stage, "down", { x: 20, y: 40 });
		fire(session, stage, "move", { x: 140, y: 60 });
		fire(session, stage, "up", { x: 140, y: 60 });
		expect(objects(session)).toHaveLength(2);

		// The eraser sweeps over both; one undo step puts them back.
		await chooseTool(/^Eraser$/);
		fire(session, stage, "down", { x: 15, y: 35 });
		fire(session, stage, "move", { x: 145, y: 70 });
		fire(session, stage, "up", { x: 145, y: 70 });
		expect(objects(session)).toHaveLength(0);
		expect(session.canUndo).toBe(true);
		session.undo();
		expect(objects(session)).toHaveLength(2);
	});

	it("puts text in an oval box, and lays typed words along a drag's arc", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Text$/);
		const field = screen.getByTestId("editor-option-text");
		await userEvent.clear(field);
		await userEvent.type(field, "Oval");

		// A background first: the box's shapes ride behind it.
		await userEvent.click(screen.getByRole("button", { name: "Background" }));
		await userEvent.click(screen.getByTestId("editor-text-shape-oval"));
		fire(session, stage, "down", { x: 60, y: 60 });
		fire(session, stage, "up", { x: 60, y: 60 });
		expect(objects(session)[0]).toMatchObject({ kind: "text", shape: "oval" });
		await vi.waitFor(() => {
			const group = stage.findOne(`#${objects(session)[0].id}`) as Konva.Group | null;
			expect(group?.find("Ellipse")).toHaveLength(1);
		});

		// The curved text takes the same words along the arc a drag bends.
		// (The menu lists it; picking a second tool through the Radix menu here is
		// flaky under synthetic clicks, so the session switches directly.)
		session.setTool("arcText");
		await new Promise((resolve) => requestAnimationFrame(resolve));
		fire(session, stage, "down", { x: 60, y: 180 });
		fire(session, stage, "move", { x: 300, y: 180 });
		fire(session, stage, "up", { x: 300, y: 180 });
		const arc = objects(session)[1];
		expect(arc).toMatchObject({ kind: "arcText", text: "Oval" });
		expect((arc as Extract<DrawObject, { points: number[] }>).points).toEqual([0, 0, 240, 0]);
		await vi.waitFor(() => {
			const group = stage.findOne(`#${arc.id}`) as Konva.Group | null;
			expect(group?.find("Text")).toHaveLength(4);
		});
		// Every character is its own node, turned along the curve.
		const chars = (stage.findOne(`#${arc.id}`) as Konva.Group).find("Text");
		expect(Number((chars[0] as Konva.Text).rotation())).not.toBe(0);
	});

	it("draws a curved arrow and bends it by its middle handle", async () => {
		const { session, stage } = await mount();
		session.setTool("curve");
		await new Promise((resolve) => requestAnimationFrame(resolve));
		fire(session, stage, "down", { x: 40, y: 180 });
		fire(session, stage, "move", { x: 320, y: 180 });
		fire(session, stage, "up", { x: 320, y: 180 });

		const curve = objects(session)[0];
		expect(curve).toMatchObject({ kind: "curve", points: [0, 0, 140, 0, 280, 0] });

		// Picking it shows the control handle; dragging it bends the shaft in one step.
		session.setTool("select");
		session.selectObject(curve.id);
		await new Promise((resolve) => requestAnimationFrame(resolve));
		await vi.waitFor(() => {
			// The handles sit on the chrome layer above the objects, not in the group.
			expect(stage.find(".edit-handle")).toHaveLength(3);
		});
		// The control handle is the first of the three in tree order.
		const control = stage.find(".edit-handle")[0] as Konva.Circle;
		control.x(180);
		control.y(80);
		fireAt(stage, "down", onStage(session, { x: 180, y: 80 }));
		control.fire("dragmove");
		control.fire("dragend", { target: control });
		await vi.waitFor(() =>
			expect((objects(session)[0] as Extract<DrawObject, { points: number[] }>).points).toEqual([
				0, 0, 140, -100, 280, 0,
			]),
		);
		expect(session.canUndo).toBe(true);
		session.undo();
		expect((objects(session)[0] as Extract<DrawObject, { points: number[] }>).points).toEqual([
			0, 0, 140, 0, 280, 0,
		]);
	});

	it("highlights, hands out numbers in order, stamps and drops an emoji", async () => {
		const { session, stage } = await mount();
		const nextFrame = () => new Promise((resolve) => requestAnimationFrame(resolve));

		session.setTool("highlightBox");
		await nextFrame();
		fire(session, stage, "down", { x: 20, y: 20 });
		fire(session, stage, "move", { x: 120, y: 80 });
		fire(session, stage, "up", { x: 120, y: 80 });
		expect(objects(session)[0]).toMatchObject({ kind: "highlightBox", color: "#facc15" });

		session.setTool("number");
		await nextFrame();
		fire(session, stage, "down", { x: 200, y: 40 });
		fire(session, stage, "up", { x: 200, y: 40 });
		// A frame passes between real clicks, and the next number rides in with it.
		await nextFrame();
		fire(session, stage, "down", { x: 260, y: 40 });
		fire(session, stage, "up", { x: 260, y: 40 });
		expect(objects(session).filter((object) => object.kind === "badge")).toMatchObject([
			{ value: 1 },
			{ value: 2 },
		]);
		expect(session.snapshot.settings.stampNext).toBe(3);

		session.setTool("stamp");
		await nextFrame();
		fire(session, stage, "down", { x: 200, y: 100 });
		fire(session, stage, "move", { x: 300, y: 140 });
		fire(session, stage, "up", { x: 300, y: 140 });
		expect(objects(session)[3]).toMatchObject({ kind: "stamp", text: "DRAFT" });

		session.setTool("emoji");
		await nextFrame();
		fire(session, stage, "down", { x: 340, y: 180 });
		fire(session, stage, "up", { x: 340, y: 180 });
		expect(objects(session)[4]).toMatchObject({ kind: "emoji", char: "😀" });
		expect(stage).toBeDefined();
	});

	it("lays a faint text watermark and a lens that magnifies the pixels under it", async () => {
		const { session, stage } = await mount();
		const nextFrame = () => new Promise((resolve) => requestAnimationFrame(resolve));

		// Words for the watermark to carry, typed once for both text tools.
		session.setTool("text");
		await nextFrame();
		const field = screen.getByTestId("editor-option-text");
		await userEvent.clear(field);
		await userEvent.type(field, "OpenScreen");

		session.setTool("watermarkText");
		await nextFrame();
		fire(session, stage, "down", { x: 120, y: 60 });
		fire(session, stage, "up", { x: 120, y: 60 });
		expect(objects(session)[0]).toMatchObject({ kind: "text", opacity: 0.3 });

		session.setTool("magnifier");
		await nextFrame();
		fire(session, stage, "down", { x: 200, y: 120 });
		fire(session, stage, "up", { x: 200, y: 120 });
		const lens = objects(session)[1];
		expect(lens).toMatchObject({ kind: "magnifier" });
		// The lens draws a zoomed copy of the bitmap inside its clipped circle.
		await vi.waitFor(() => {
			const group = stage.findOne(`#${lens.id}`) as Konva.Group | null;
			const lensImage = group?.find("Image")[0] as Konva.Image | undefined;
			expect(lensImage?.width()).toBe(800); // 400 * 2
		});
	});

	it("grows a second head on the arrow's tail when both ends ask for one", async () => {
		const { session, stage } = await mount();
		await chooseTool(/^Arrow$/);
		await userEvent.click(screen.getByTestId("editor-option-arrowhead-both"));
		fire(session, stage, "down", { x: 200, y: 40 });
		fire(session, stage, "move", { x: 320, y: 90 });
		fire(session, stage, "up", { x: 320, y: 90 });

		expect(objects(session)[0]).toMatchObject({ kind: "arrow", arrowhead: "both" });
		await vi.waitFor(() => {
			const group = stage.findOne(`#${objects(session)[0].id}`) as Konva.Group | null;
			expect(group?.find("Arrow")).toHaveLength(2);
		});

		// Back to one head through the picked object's own controls.
		await chooseTool(/^Select$/);
		fire(session, stage, "down", { x: 240, y: 60 });
		fire(session, stage, "up", { x: 240, y: 60 });
		await vi.waitFor(() => expect(screen.getByTestId("editor-object-arrowhead-tip")).toBeTruthy());
		await userEvent.click(screen.getByTestId("editor-object-arrowhead-tip"));
		expect(objects(session)[0]).toMatchObject({ arrowhead: "tip" });
		await vi.waitFor(() => {
			const group = stage.findOne(`#${objects(session)[0].id}`) as Konva.Group | null;
			expect(group?.find("Arrow")).toHaveLength(1);
		});
	});
});
