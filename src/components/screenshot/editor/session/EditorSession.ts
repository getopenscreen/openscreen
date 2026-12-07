import { createStore, type StoreApi } from "zustand/vanilla";
import {
	cropObjects,
	duplicateObject,
	flipObjects,
	normalizeRotation,
	nudgeObject,
	type ObjectTransform,
	patchObject,
	placeObject,
	reorderObject,
	rotateObjects,
	rotateObjectsAny,
	scaleObjects,
	transformObject,
} from "../model/geometry";
import { commit, createHistory, type History, redo, undo } from "../model/history";
import {
	closePolygon,
	moveShape,
	resizeShapeEdge,
	type SelectionMode,
	selectionsContain,
	unionBounds,
} from "../model/selection";
import {
	type BlurMode,
	type CropRect,
	type DrawObject,
	type EditorState,
	type EditorTool,
	type ObjectOrder,
	type ObjectPatch,
	type Point,
	type SelectionShape,
} from "../model/types";
import { bitmapOf, canvasOf, createCanvas, pixelsOf } from "../pixel/canvas";
import { adjustPixels, type ColorAdjustments, countColors, posterizePixels } from "../pixel/color";
import { fadePixels, framePixels, shadowCanvas, tornPixels } from "../pixel/edge";
import { applyEffectPixels, type EffectName } from "../pixel/effect";
import { eraseAt, floodFill, stampBrush } from "../pixel/paint";
import type { Pixels, Rgb } from "../pixel/pixels";
import { dimOutside, softenRegion, transparentBackground } from "../pixel/region";
import { rotateCanvas } from "../pixel/rotate";
import {
	clearMasked,
	copyMasked,
	fillMasked,
	hexToRgb,
	type Mask,
	moveMasked,
	rasterizeSelection,
} from "../pixel/selection";
import { flipCanvas, reframeCanvas, rotateAnyCanvas, scaleCanvas } from "../pixel/transform";
import { createImage, createText } from "../tools/draft";
import { defaultSettings, settingsOf, type ToolSettings } from "../tools/toolSettings";

const MIN_ZOOM = 0.01;
const MAX_ZOOM = 32;
/** What one step of the zoom buttons changes the zoom by. */
const ZOOM_STEP = 1.25;

/**
 * The editor between undo steps: the tool in hand, the view and what is
 * picked. The image itself lives in `history`.
 */
export interface EditorSnapshot {
	tool: EditorTool;
	history: History<EditorState>;
	/** The draw object being edited, if any. */
	selectedObjectId: string | null;
	/** Screen pixels per image pixel: 1 shows the image at its own size. */
	zoom: number;
	/** The image point shown in the corner of the viewport. */
	panX: number;
	panY: number;
	/** Size of the area the image is shown in, once the stage has measured it. */
	viewport: { width: number; height: number } | null;
	name: string;
	/** Where the image came from, and where it was last saved; null for a new image. */
	filePath: string | null;
	/** The state the file on disk last holds. The image is unsaved while the present state is another one. */
	savedState: EditorState;
	/** What the option bar shows for the tool in hand, and what the next object takes with it. */
	settings: ToolSettings;
	/** The chosen regions of the image. A view concern, so undo does not restore them. */
	selections: SelectionShape[];
	/** The outline the Select tool draws next. */
	selectionShape: SelectionMode;
	/** The vertices clicked so far for a polygon still being outlined, flat x/y pairs. */
	polygonDraft: number[] | null;
	/** Set while an export runs, when the image must not change. */
	busy: boolean;
	/** The last thing that went right, and the last that went wrong, for the status bar. */
	message: string;
	error: string;
}

/**
 * One open image and everything the editor does to it. The undo history and
 * the base bitmaps it refers to live here; React reads the state through
 * `store`, a plain zustand store.
 */
export class EditorSession {
	/** The store React reads the editor's state through. */
	readonly store: StoreApi<EditorSnapshot>;
	private readonly bitmaps = new Map<number, ImageBitmap>();
	private nextBitmapId = 1;

	constructor(options: { bitmap: ImageBitmap; name: string; filePath?: string }) {
		const { bitmap } = options;
		const state: EditorState = {
			bitmapId: this.keep(bitmap),
			width: bitmap.width,
			height: bitmap.height,
			objects: [],
		};
		this.store = createStore<EditorSnapshot>(() => ({
			tool: "select",
			history: createHistory(state, { bytesOf: (states) => this.bytesOf(states) }),
			selectedObjectId: null,
			zoom: 1,
			panX: 0,
			panY: 0,
			viewport: null,
			name: options.name,
			filePath: options.filePath ?? null,
			savedState: state,
			settings: defaultSettings(bitmap.width),
			selections: [],
			selectionShape: "rectangle",
			polygonDraft: null,
			busy: false,
			message: "",
			error: "",
		}));
	}

	/**
	 * Lays the sessions' pictures side by side or one under the other on a new
	 * canvas, as one picture. Null when none of them still shows an image.
	 */
	static combine(
		sources: EditorSession[],
		direction: "horizontal" | "vertical",
	): EditorSession | null {
		const bitmaps = sources
			.map((session) => session.bitmap())
			.filter((bitmap): bitmap is ImageBitmap => bitmap !== undefined);
		if (bitmaps.length === 0) return null;
		const width =
			direction === "horizontal"
				? bitmaps.reduce((sum, bitmap) => sum + bitmap.width, 0)
				: Math.max(...bitmaps.map((bitmap) => bitmap.width));
		const height =
			direction === "horizontal"
				? Math.max(...bitmaps.map((bitmap) => bitmap.height))
				: bitmaps.reduce((sum, bitmap) => sum + bitmap.height, 0);
		const context = createCanvas(width, height);
		let x = 0;
		let y = 0;
		for (const bitmap of bitmaps) {
			context.drawImage(bitmap, x, y);
			if (direction === "horizontal") x += bitmap.width;
			else y += bitmap.height;
		}
		return new EditorSession({ bitmap: bitmapOf(context.canvas), name: "combined.png" });
	}

	static async open(dataUrl: string, name: string, filePath?: string): Promise<EditorSession> {
		const image = new Image();
		image.src = dataUrl;
		await image.decode();
		return new EditorSession({ bitmap: await createImageBitmap(image), name, filePath });
	}

	get snapshot(): EditorSnapshot {
		return this.store.getState();
	}

	get document(): EditorState {
		return this.snapshot.history.present;
	}

	/** True while the image differs from what was last saved. */
	get dirty(): boolean {
		return this.document !== this.snapshot.savedState;
	}

	get canUndo(): boolean {
		return this.snapshot.history.past.length > 0;
	}

	get canRedo(): boolean {
		return this.snapshot.history.future.length > 0;
	}

	/** The base bitmap an undo state shows, the present one by default. */
	bitmap(state: EditorState = this.document): ImageBitmap | undefined {
		return this.bitmaps.get(state.bitmapId);
	}

	subscribe = (listener: () => void): (() => void) => this.store.subscribe(listener);

	undo(): void {
		this.setHistory(undo(this.snapshot.history));
	}

	redo(): void {
		this.setHistory(redo(this.snapshot.history));
	}

	setTool(tool: EditorTool): void {
		// The open polygon belongs to the select tool's gesture, and the pick to the old one.
		this.store.setState({ tool, selectedObjectId: null, polygonDraft: null });
	}

	selectObject(id: string | null): void {
		this.store.setState({ selectedObjectId: id });
	}

	/** Adds an object as one undo step. A stroke drawn on the image is not picked afterwards. */
	addObject(object: DrawObject, options: { select?: boolean } = {}): void {
		const { select = true } = options;
		const { objects, ...document } = this.document;
		this.commit({ ...document, objects: [...objects, object] }, select ? object.id : null);
	}

	/**
	 * Changes the draw objects as one undo step. The function returns the new
	 * list, or null when nothing changed and no step is wanted. Changes made
	 * under the same key, such as the keystrokes of one typed text, share a step.
	 */
	updateObjects(
		change: (objects: DrawObject[]) => DrawObject[] | null,
		coalesceKey?: string,
	): boolean {
		const { objects, ...document } = this.document;
		const next = change(objects);
		if (!next || next === objects) return false;
		this.commit({ ...document, objects: next }, undefined, coalesceKey);
		return true;
	}

	placeObject(id: string, placement: { x: number; y: number; rotation: number }): void {
		this.updateObjects((objects) => placeObject(objects, id, placement));
	}

	nudgeObject(id: string, dx: number, dy: number): void {
		this.updateObjects((objects) => nudgeObject(objects, id, dx, dy));
	}

	reorderObject(id: string, direction: ObjectOrder): void {
		this.updateObjects((objects) => reorderObject(objects, id, direction));
	}

	transformObject(id: string, transform: ObjectTransform): void {
		this.updateObjects((objects) => {
			const index = objects.findIndex((object) => object.id === id);
			const next = index < 0 ? null : transformObject(objects[index], transform);
			return next ? objects.map((object, at) => (at === index ? next : object)) : null;
		});
	}

	/**
	 * Changes some properties of a picked object as one undo step. The object's
	 * look becomes the settings for what is drawn next, so a colour chosen on a
	 * rectangle is the colour of the following ones. Returns false when nothing
	 * changed. Edits under the same key share one undo step.
	 */
	applyObject(id: string, patch: ObjectPatch, coalesceKey?: string): boolean {
		const source = this.document.objects.find((object) => object.id === id);
		const next = source ? patchObject(source, patch) : null;
		if (!next) return false;
		this.updateObjects(
			(objects) => objects.map((object) => (object.id === id ? next : object)),
			coalesceKey,
		);
		this.setSettings(settingsOf(next) ?? {});
		return true;
	}

	/** Replaces a picked object with the object a gesture left, as one undo step. */
	replaceObject(id: string, next: DrawObject): boolean {
		return this.updateObjects((objects) =>
			objects.map((object) => (object.id === id ? next : object)),
		);
	}

	/** Adds a picture from a file in the middle of the image, picks it and returns to the select tool. */
	async insertImage(file: File, options: { opacity?: number } = {}): Promise<void> {
		if (!file.type.startsWith("image/")) return;
		const dataUrl = await new Promise<string>((resolve, reject) => {
			const reader = new FileReader();
			reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
			reader.onerror = () => reject(reader.error);
			reader.readAsDataURL(file);
		});
		if (!dataUrl) throw new Error("The picture could not be read.");
		await this.insertImageFromDataUrl(dataUrl, options);
	}

	/** Copies an object to sit just above its source and selects the copy. */
	duplicateObject(id: string): void {
		const copyId = crypto.randomUUID();
		if (this.updateObjects((objects) => duplicateObject(objects, id, copyId))) {
			this.selectObject(copyId);
		}
	}

	deleteObject(id: string): void {
		this.updateObjects((objects) => {
			const next = objects.filter((object) => object.id !== id);
			return next.length === objects.length ? null : next;
		});
	}

	deleteSelected(): void {
		const { selectedObjectId } = this.snapshot;
		if (selectedObjectId) this.deleteObject(selectedObjectId);
	}

	/**
	 * Gives up whatever is in hand, one layer at a time: first the polygon being
	 * clicked out, then the chosen regions, and at last the pick and the tool.
	 */
	escape(): void {
		const { polygonDraft, selections } = this.snapshot;
		if (polygonDraft) {
			this.cancelPolygonDraft();
			return;
		}
		if (selections.length > 0) {
			this.store.setState({ selections: [] });
			return;
		}
		this.store.setState({ selectedObjectId: null, polygonDraft: null, tool: "select" });
	}

	/**
	 * Adds a vertex to the polygon being clicked out. The Enter key and the
	 * double click close it through `commitPolygonDraft`; an outline with too
	 * few vertices simply waits for more clicks.
	 */
	addPolygonVertex(point: Point): void {
		this.store.setState({
			polygonDraft: [...(this.snapshot.polygonDraft ?? []), point.x, point.y],
		});
	}

	/**
	 * Closes the polygon being clicked out into a chosen region. False when the
	 * outline does not close yet, which keeps the vertices for the next click.
	 */
	commitPolygonDraft(append: boolean): boolean {
		const draft = this.snapshot.polygonDraft;
		if (!draft) return false;
		const points: Point[] = [];
		for (let index = 0; index < draft.length; index += 2) {
			points.push({ x: draft[index], y: draft[index + 1] });
		}
		const finished = closePolygon(points);
		if (!finished) return false;
		this.store.setState({ polygonDraft: null });
		if (append) this.addSelection(finished);
		else this.setSelections([finished]);
		return true;
	}

	/** Gives an open polygon up without choosing anything. */
	cancelPolygonDraft(): void {
		this.store.setState({ polygonDraft: null });
	}

	/** Cuts the image down to the rectangle chosen on it, which the cut clears. */
	crop(rect: CropRect): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return;
		const context = createCanvas(rect.width, rect.height);
		context.drawImage(source, -rect.x, -rect.y);
		this.replaceBitmap(
			bitmapOf(context.canvas),
			rect.width,
			rect.height,
			cropObjects(document.objects, rect),
		);
	}

	/** Cuts the image down to the smallest rectangle holding the chosen regions, which the cut clears. */
	cropToSelection(): void {
		const bounds = this.selectionBounds();
		if (bounds) this.crop(bounds);
	}

	/** Draws the image at a new size, every object riding the same scale. */
	resizeDocument(width: number, height: number): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source || width < 1 || height < 1) return;
		this.replaceBitmap(
			scaleCanvas(source, Math.round(width), Math.round(height)),
			Math.round(width),
			Math.round(height),
			scaleObjects(
				document.objects,
				Math.round(width) / document.width,
				Math.round(height) / document.height,
			),
		);
	}

	/** Mirrors the image and every object across its middle, one way or the other. */
	flipDocument(axis: "horizontal" | "vertical"): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return;
		this.replaceBitmap(
			flipCanvas(source, axis),
			document.width,
			document.height,
			flipObjects(document.objects, axis, document.width, document.height),
		);
	}

	/** Turns the image by any angle; the canvas grows to the turn and the corners stay clear. */
	rotateDocument(degrees: number): void {
		const document = this.document;
		const source = this.bitmap(document);
		const turn = normalizeRotation(degrees);
		if (!source || turn === 0) return;
		const turned = rotateAnyCanvas(source, turn);
		this.replaceBitmap(
			turned,
			turned.width,
			turned.height,
			rotateObjectsAny(
				document.objects,
				turn,
				document.width,
				document.height,
				turned.width,
				turned.height,
			),
		);
	}

	/** Puts the image on a canvas of the given size, laid by its anchor over the fill. */
	setCanvasSize(
		width: number,
		height: number,
		anchor: { horizontal: "left" | "center" | "right"; vertical: "top" | "center" | "bottom" },
		fill: string | null,
	): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source || width < 1 || height < 1) return;
		const offsetX =
			anchor.horizontal === "left"
				? 0
				: anchor.horizontal === "right"
					? width - document.width
					: Math.round((width - document.width) / 2);
		const offsetY =
			anchor.vertical === "top"
				? 0
				: anchor.vertical === "bottom"
					? height - document.height
					: Math.round((height - document.height) / 2);
		const chosen = this.snapshot.selections;
		this.replaceBitmap(
			reframeCanvas(source, Math.round(width), Math.round(height), anchor, fill),
			Math.round(width),
			Math.round(height),
			document.objects.map((object) => ({
				...object,
				x: object.x + offsetX,
				y: object.y + offsetY,
			})),
			{ keepSelections: true },
		);
		this.store.setState({
			selections: chosen.map((shape) => moveShape(shape, offsetX, offsetY)),
		});
	}

	/** Turns the image clockwise by a multiple of 90 degrees. The objects turn with it. */
	rotate(degrees: number): void {
		const document = this.document;
		const source = this.bitmap(document);
		const turns = Math.round(normalizeRotation(degrees) / 90) % 4;
		if (!source || turns === 0) return;
		let objects = document.objects;
		for (let turn = 0; turn < turns; turn++) {
			objects = rotateObjects(objects, [document.height, document.width, document.height][turn]);
		}
		this.replaceBitmap(
			bitmapOf(rotateCanvas(source, turns * 90)),
			turns % 2 === 0 ? document.width : document.height,
			turns % 2 === 0 ? document.height : document.width,
			objects,
		);
	}

	setZoom(zoom: number): void {
		const { zoom: current, panX, panY, viewport } = this.snapshot;
		const next = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom));
		if (!Number.isFinite(next) || next === current) return;
		// Keep the point in the middle of the viewport, or the corner before there is one, where it was.
		const shift = (size: number) => (size / 2 / current) * (1 - current / next);
		this.store.setState({
			zoom: next,
			panX: panX + shift(viewport?.width ?? 0),
			panY: panY + shift(viewport?.height ?? 0),
		});
	}

	zoomIn(): void {
		this.setZoom(this.snapshot.zoom * ZOOM_STEP);
	}

	zoomOut(): void {
		this.setZoom(this.snapshot.zoom / ZOOM_STEP);
	}

	/** Shows the whole image, centred, inside the viewport the stage last reported. */
	fitTo(): void {
		const { viewport } = this.snapshot;
		const { width, height } = this.document;
		if (!viewport) return;
		const zoom = Math.max(
			MIN_ZOOM,
			Math.min(MAX_ZOOM, Math.min(viewport.width / width, viewport.height / height)),
		);
		this.store.setState({
			zoom,
			panX: (width - viewport.width / zoom) / 2,
			panY: (height - viewport.height / zoom) / 2,
		});
	}

	/**
	 * Zooms so a rectangle of the image fills the viewport, centred — the way
	 * the Z key treats the chosen rectangle.
	 */
	zoomTo(rect: CropRect): void {
		const { viewport } = this.snapshot;
		if (!viewport) return;
		const width = Math.max(1, rect.width);
		const height = Math.max(1, rect.height);
		const zoom = Math.max(
			MIN_ZOOM,
			Math.min(MAX_ZOOM, Math.min(viewport.width / width, viewport.height / height)),
		);
		this.store.setState({
			zoom,
			panX: rect.x + width / 2 - viewport.width / (2 * zoom),
			panY: rect.y + height / 2 - viewport.height / (2 * zoom),
		});
	}

	/**
	 * Sets the zoom keeping the image point under a screen point of the viewport
	 * where it is — how a wheel over the image zooms around the cursor.
	 */
	setZoomAt(screenX: number, screenY: number, zoom: number): void {
		const { zoom: current, panX, panY } = this.snapshot;
		const next = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom));
		if (!Number.isFinite(next) || next === current) return;
		this.store.setState({
			zoom: next,
			panX: panX + screenX / current - screenX / next,
			panY: panY + screenY / current - screenY / next,
		});
	}

	/** Records the size of the area the image is shown in, which fitting and zooming need. */
	setViewport(width: number, height: number): void {
		this.store.setState({ viewport: { width, height } });
	}

	setPan(x: number, y: number): void {
		this.store.setState({ panX: x, panY: y });
	}

	/**
	 * Changes what the option bar shows for the tool in hand. Nothing is drawn
	 * and nothing undone. A property left out, or one the settings have no
	 * place for, keeps its value.
	 */
	setSettings(patch: Partial<ToolSettings>): void {
		const settings = this.snapshot.settings;
		const given = Object.entries(patch).filter(
			([key, value]) => value !== undefined && key in settings,
		);
		this.store.setState({ settings: Object.assign({ ...settings }, Object.fromEntries(given)) });
	}

	/** The smallest rectangle holding every chosen region, or null with no selection. */
	selectionBounds(): CropRect | null {
		return unionBounds(this.snapshot.selections);
	}

	/** Replaces every chosen region — a plain drag chooses one, and nothing else. */
	setSelections(shapes: SelectionShape[]): void {
		this.store.setState({ selections: shapes });
	}

	/** Keeps what is chosen and adds one more region, the way Shift+drag does. */
	addSelection(shape: SelectionShape): void {
		this.store.setState({ selections: [...this.snapshot.selections, shape] });
	}

	/** Changes the outline the Select tool draws next. Nothing is chosen or undone. */
	setSelectionShape(shape: SelectionMode): void {
		this.store.setState({ selectionShape: shape });
	}

	/** Shifts every chosen region by whole image pixels. False when there is nothing to move. */
	moveSelections(dx: number, dy: number): boolean {
		const { selections } = this.snapshot;
		if (selections.length === 0 || (!dx && !dy)) return false;
		this.store.setState({ selections: selections.map((shape) => moveShape(shape, dx, dy)) });
		return true;
	}

	/** Grows every chosen region by a pixel out of one edge. False when a side would collapse. */
	resizeSelections(edge: "left" | "right" | "top" | "bottom", delta: number): boolean {
		const { selections } = this.snapshot;
		if (selections.length === 0) return false;
		const grown = selections.map((shape) => resizeShapeEdge(shape, edge, delta));
		if (grown.some((shape) => shape === null)) return false;
		this.store.setState({ selections: grown as SelectionShape[] });
		return true;
	}

	/** Whether a point of the image lies inside a chosen region. */
	selectionsContain(point: Point): boolean {
		return selectionsContain(this.snapshot.selections, point);
	}

	/** Chooses the whole image, the way Ctrl+A does. */
	selectAll(): void {
		const { width, height } = this.document;
		this.setSelections([{ kind: "rectangle", x: 0, y: 0, width, height }]);
	}

	/**
	 * The pixels the chosen regions cover, cut out of the base image as a canvas
	 * over the rectangle they came from, or null when no region covers anything.
	 */
	selectionPixels(): { canvas: OffscreenCanvas; bounds: CropRect } | null {
		const mask = this.selectionMask();
		const source = this.bitmap(this.document);
		if (!mask || !source) return null;
		const copied = copyMasked(pixelsOf(source), mask);
		if (!copied) return null;
		return { canvas: canvasOf(copied.pixels), bounds: copied.bounds };
	}

	/** Makes the pixels the chosen regions cover transparent, as one undo step. The regions stay chosen. */
	deleteSelection(): void {
		this.editSelectionPixels((pixels, mask) => clearMasked(pixels, mask));
	}

	/** Turns the whole image — or only the chosen pixels — through the colour turns. */
	adjustColors(params: ColorAdjustments, scope: "image" | "selection"): void {
		this.editImagePixels((pixels, mask) => adjustPixels(pixels, params, mask), scope);
	}

	/** Snaps the whole image — or only the chosen pixels — to fewer colour steps. */
	reduceColors(levels: number, scope: "image" | "selection"): void {
		this.editImagePixels((pixels, mask) => posterizePixels(pixels, levels, mask), scope);
	}

	/** Blurs or pixelates the chosen pixels, by the mode and strength in hand. */
	softenSelection(mode: BlurMode, strength: number): void {
		this.editSelectionPixels((pixels, mask) => softenRegion(pixels, mask, mode, strength));
	}

	/** Dims everything outside the chosen regions to the level left visible. */
	spotlightSelection(level: number): void {
		this.editSelectionPixels((pixels, mask) => dimOutside(pixels, mask, level));
	}

	/** Clears the background colour's pixels, past the tolerance and its feather. */
	makeBackgroundTransparent(base: Rgb, tolerance: number, antiAlias: boolean): void {
		this.editImagePixels(
			(pixels) => transparentBackground(pixels, base, tolerance, antiAlias),
			"image",
		);
	}

	/**
	 * Lays a caption down by its dialog's answers: the words, an anchor for
	 * where the box sits, its border, its face and its alignment.
	 */
	addCaption(options: {
		text: string;
		anchor: { horizontal: "left" | "center" | "right"; vertical: "top" | "center" | "bottom" };
		border: string | null;
		fontFamily: string;
		fontSize: number;
		align: "left" | "center" | "right";
	}): void {
		if (!options.text.trim()) return;
		const { width, height } = this.document;
		const captionSettings: ToolSettings = {
			...this.snapshot.settings,
			fontFamily: options.fontFamily,
			fontSize: options.fontSize,
			textAlign: options.align,
			textBackground:
				options.border !== null && this.snapshot.settings.textBackground === "transparent"
					? "#ffffff"
					: this.snapshot.settings.textBackground,
		};
		const placed = createText(
			{ x: 0, y: 0 },
			options.text,
			captionSettings,
			width,
			crypto.randomUUID(),
		);
		const boxed = placed;
		const x =
			options.anchor.horizontal === "left"
				? 8
				: options.anchor.horizontal === "right"
					? width - boxed.width - 8
					: Math.round((width - boxed.width) / 2);
		const y =
			options.anchor.vertical === "top"
				? 8
				: options.anchor.vertical === "bottom"
					? height - boxed.height - 8
					: Math.round((height - boxed.height) / 2);
		this.addObject({ ...boxed, x: Math.max(0, x), y: Math.max(0, y), border: options.border });
	}

	/**
	 * Lays one brush stamp of the colour down, or wipes one out — the pixel
	 * brush and its eraser. Stamps made under one key fold into one undo step,
	 * which a drag uses to stay a single stroke.
	 */
	stampPixels(
		point: Point,
		radius: number,
		color: Rgb,
		mode: "brush" | "eraser",
		coalesceKey: string,
	): void {
		this.paintPixels((pixels) => {
			if (mode === "brush") stampBrush(pixels, point.x, point.y, radius, color);
			else eraseAt(pixels, point.x, point.y, radius);
		}, coalesceKey);
	}

	/** Floods the run under the point with the colour, as one undo step. */
	floodFillAt(point: Point, color: Rgb, tolerance: number): void {
		this.paintPixels((pixels) => floodFill(pixels, point.x, point.y, color, tolerance));
	}

	/** Paints a frame of the colour just inside every edge, as one undo step. */
	frameImage(width: number, color: Rgb): void {
		this.editImagePixels((pixels) => framePixels(pixels, width, color), "image");
	}

	/** Puts the picture in a drop shadow on a canvas one margin larger all round. */
	shadowImage(margin: number, color: Rgb): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return;
		const shadowed = shadowCanvas(source, margin, color);
		const shift = Math.max(2, Math.round(margin));
		this.replaceBitmap(
			shadowed,
			shadowed.width,
			shadowed.height,
			document.objects.map((object) => ({ ...object, x: object.x + shift, y: object.y + shift })),
		);
	}

	/** Tears every edge of the picture, as one undo step. */
	tornEdges(width: number): void {
		this.editImagePixels((pixels) => tornPixels(pixels, width), "image");
	}

	/** Fades every edge into the colour, or out to clear, as one undo step. */
	fadeEdges(width: number, color: Rgb | null): void {
		this.editImagePixels((pixels) => fadePixels(pixels, width, color), "image");
	}

	/** Lays one effect over the whole image, or only over the chosen pixels. */
	applyEffect(name: EffectName, scope: "image" | "selection"): void {
		this.editImagePixels((pixels, mask) => applyEffectPixels(pixels, name, mask), scope);
	}

	/** Counts the distinct colours of the whole image, or of the chosen pixels. */
	countColors(scope: "image" | "selection"): number {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return 0;
		const pixels = pixelsOf(source);
		const mask = scope === "selection" ? (this.selectionMask() ?? undefined) : undefined;
		return countColors(pixels, mask);
	}

	/** Paints the pixels the chosen regions cover with one colour, as one undo step. The regions stay chosen. */
	fillSelection(color: string): void {
		const rgb = hexToRgb(color);
		if (rgb) this.editSelectionPixels((pixels, mask) => fillMasked(pixels, mask, rgb));
	}

	/**
	 * Moves — or, in copy mode, duplicates — the pixels the chosen regions cover,
	 * and moves the regions with them, as one undo step. The offset is in image
	 * pixels, which the drag gesture has already rounded. A drag that is already
	 * showing the outlines at their new place asks to keep them, so they are not
	 * moved a second time.
	 */
	moveSelectionPixels(
		dx: number,
		dy: number,
		mode: "move" | "copy",
		options: { keepSelections?: boolean } = {},
	): void {
		const round = Math.round;
		if (!round(dx) && !round(dy)) return;
		const chosen = this.snapshot.selections;
		this.editSelectionPixels((pixels, mask) => moveMasked(pixels, mask, dx, dy, mode));
		if (!options.keepSelections) {
			this.store.setState({
				selections: chosen.map((shape) => moveShape(shape, round(dx), round(dy))),
			});
		}
	}

	/**
	 * Adds a picture from a data URL in the middle of the image, picks it and
	 * returns to the select tool. With `choose`, the picture's rectangle is also
	 * chosen on the image, which is how a pasted picture lands as a new region.
	 */
	async insertImageFromDataUrl(
		dataUrl: string,
		options: { choose?: boolean; opacity?: number } = {},
	): Promise<void> {
		const image = new Image();
		image.src = dataUrl;
		await image.decode();
		const placed = createImage(
			dataUrl,
			{ width: image.naturalWidth, height: image.naturalHeight },
			this.document,
			this.snapshot.settings,
			crypto.randomUUID(),
		);
		const object =
			options.opacity !== undefined && options.opacity < 1
				? { ...placed, opacity: options.opacity }
				: placed;
		this.addObject(object);
		this.store.setState({ tool: "select" });
		if (options.choose) {
			this.setSelections([
				{ kind: "rectangle", x: object.x, y: object.y, width: object.width, height: object.height },
			]);
		}
	}
	/** Records that a file now holds the present state. */
	markSaved(filePath?: string): void {
		this.store.setState({
			savedState: this.document,
			...(filePath ? { filePath, name: filePath.split(/[\\/]/).pop() ?? filePath } : {}),
		});
	}

	setBusy(busy: boolean): void {
		this.store.setState({ busy });
	}

	setMessage(message: string): void {
		this.store.setState({ message, error: "" });
	}

	setError(error: string): void {
		this.store.setState({ error, message: "" });
	}

	private keep(bitmap: ImageBitmap): number {
		const id = this.nextBitmapId++;
		this.bitmaps.set(id, bitmap);
		return id;
	}

	/** The chosen regions as one coverage mask for the present image, or null when nothing is chosen. */
	private selectionMask(): Mask | null {
		const document = this.document;
		if (this.snapshot.selections.length === 0) return null;
		return rasterizeSelection(this.snapshot.selections, document.width, document.height);
	}

	/**
	 * One destructive change to the selected pixels: rasterizes the regions,
	 * edits the base bitmap and records the result as one undo step. The regions
	 * stay chosen. False when nothing is chosen or the regions cover no pixel.
	 */
	private editSelectionPixels(edit: (pixels: Pixels, mask: Mask) => void): boolean {
		const document = this.document;
		const source = this.bitmap(document);
		const mask = this.selectionMask();
		if (!source || !mask || !mask.data.some((coverage) => coverage > 0)) return false;
		const pixels = pixelsOf(source);
		edit(pixels, mask);
		this.replaceBitmap(
			bitmapOf(canvasOf(pixels)),
			document.width,
			document.height,
			document.objects,
			{ keepSelections: true },
		);
		return true;
	}

	/**
	 * One destructive change painted straight onto the bitmap. Stamps under one
	 * key share an undo step; a keyless edit takes its own.
	 */
	private paintPixels(edit: (pixels: Pixels) => void, coalesceKey?: string): void {
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return;
		const pixels = pixelsOf(source);
		edit(pixels);
		this.commit(
			{
				bitmapId: this.keep(bitmapOf(canvasOf(pixels))),
				width: document.width,
				height: document.height,
				objects: document.objects,
			},
			null,
			coalesceKey,
		);
	}

	/**
	 * One destructive change to the image's pixels, over everything or only over
	 * the chosen regions, as one undo step. The regions stay chosen.
	 */
	private editImagePixels(
		edit: (pixels: Pixels, mask: Mask | undefined) => void,
		scope: "image" | "selection",
	): boolean {
		if (scope === "selection") return this.editSelectionPixels(edit);
		const document = this.document;
		const source = this.bitmap(document);
		if (!source) return false;
		const pixels = pixelsOf(source);
		edit(pixels, undefined);
		this.replaceBitmap(
			bitmapOf(canvasOf(pixels)),
			document.width,
			document.height,
			document.objects,
			{ keepSelections: true },
		);
		return true;
	}

	private bytesOf(states: readonly EditorState[]): number {
		let bytes = 0;
		for (const id of new Set(states.map((state) => state.bitmapId))) {
			const bitmap = this.bitmaps.get(id);
			if (bitmap) bytes += bitmap.width * bitmap.height * 4;
		}
		return bytes;
	}

	/** Records a new state as an undo step. A picked object stays picked only while it still exists. */
	private commit(next: EditorState, selectedObjectId?: string | null, coalesceKey?: string): void {
		const { history, selectedObjectId: current } = this.snapshot;
		const picked = selectedObjectId === undefined ? current : selectedObjectId;
		const stillThere = picked !== null && next.objects.some((object) => object.id === picked);
		this.store.setState({
			history: commit(history, next, coalesceKey),
			selectedObjectId: stillThere ? picked : null,
			message: "",
		});
		this.releaseSpareBitmaps();
	}

	private setHistory(history: History<EditorState>): void {
		if (history === this.snapshot.history) return;
		// Another state may show another image size, so regions chosen on the old one mean nothing.
		this.store.setState({ history, selectedObjectId: null, selections: [], message: "" });
		this.releaseSpareBitmaps();
	}

	private replaceBitmap(
		bitmap: ImageBitmap,
		width: number,
		height: number,
		objects: DrawObject[],
		options: { keepSelections?: boolean } = {},
	): void {
		this.commit({ bitmapId: this.keep(bitmap), width, height, objects }, null);
		if (!options.keepSelections) this.store.setState({ selections: [] });
	}

	/** Closes every bitmap no undo state shows any more. */
	private releaseSpareBitmaps(): void {
		const { past, present, future } = this.snapshot.history;
		const shown = [present, ...past, ...future].map((state) => state.bitmapId);
		const inUse = new Set(shown);
		for (const [id, bitmap] of this.bitmaps) {
			if (inUse.has(id)) continue;
			bitmap.close();
			this.bitmaps.delete(id);
		}
	}
}
