import type Konva from "konva";
import {
	forwardRef,
	type ReactNode,
	useEffect,
	useImperativeHandle,
	useMemo,
	useRef,
	useState,
} from "react";
import {
	Image as CanvasImage,
	Circle,
	Ellipse as KonvaEllipse,
	Layer,
	Line,
	Rect,
	Stage,
	Transformer,
} from "react-konva";
import { useScopedT } from "@/contexts/I18nContext";
import {
	CANVAS_SNAP_COLOR,
	CANVAS_SNAP_DISTANCE,
	type CanvasSnapGuide,
	snapCanvasRect,
} from "@/lib/canvasSnapping";
import { exportImageCanvas } from "../io/codecs";
import {
	clampCrop,
	curveHandles,
	isPathObject,
	moveCurvePoint,
	objectBoundsOf,
	objectHandles,
	resizeObject,
	transformObject,
} from "../model/geometry";
import { closePolygon } from "../model/selection";
import type { CropRect, DrawObject, Point, SelectionShape, TextObject } from "../model/types";
import { hexToRgb } from "../pixel/selection";
import { useEditor, useEditorSession } from "../session/sessionStore";
import {
	createText,
	draftIsVisible,
	finalizeDraft,
	isDragTool,
	resizeDraft,
	startDraft,
} from "../tools/draft";
import { DEFAULT_FONT_FAMILY } from "../tools/toolSettings";
import { TEXT_INPUT_ID } from "../ui/OptionBar";
import styles from "./EditorStage.module.css";
import { OBJECT_NAME, ObjectShape } from "./ObjectShape";

export interface EditorStageHandle {
	/** The image with its objects, at the image's own resolution. */
	exportCanvas(): HTMLCanvasElement;
}

export interface EditorStageProps {
	/** Drawn over the image, inside the viewport: what OCR found, for instance. */
	children?: ReactNode;
	/** What a plain wheel over the image does; Ctrl+wheel always zooms. */
	wheelMode?: "zoom" | "scroll";
}

/** Air kept around the image inside the viewport, in screen pixels. */
const VIEWPORT_MARGIN = 24;

/** How far one notch of the mouse wheel zooms. */
const WHEEL_ZOOM_STEP = 1.1;

/** A chosen box smaller than this both ways was only a click, not a choice. */
const MIN_CHOICE = 2;

const HANDLE_COLOR = "#34b27b";

/** A colour to type in that reads on the text's own colour, when the text has no box of its own. */
function contrastInk(color: string): string {
	const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color);
	if (!match) return "#111315";
	const luminance =
		(0.2126 * Number.parseInt(match[1], 16) +
			0.7152 * Number.parseInt(match[2], 16) +
			0.0722 * Number.parseInt(match[3], 16)) /
		255;
	return luminance < 0.45 ? "#f8fafc" : "#111315";
}

/** One dash of the outline a chosen region shows, in screen pixels of the zoom. */
const OUTLINE_DASH = [6, 4] as const;

/** Replaces the old whole-rect chrome: everything outside the shapes is dimmed by a canvas. */
function SelectionDim({
	shapes,
	width,
	height,
}: {
	shapes: SelectionShape[];
	width: number;
	height: number;
}) {
	const canvas = useMemo(() => {
		if (shapes.length === 0) return null;
		const drawn = document.createElement("canvas");
		drawn.width = Math.max(1, width);
		drawn.height = Math.max(1, height);
		const context = drawn.getContext("2d");
		if (!context) return null;
		context.fillStyle = "rgba(0, 0, 0, 0.55)";
		context.fillRect(0, 0, drawn.width, drawn.height);
		// The chosen areas are punched out of the shade, whatever their outline.
		context.globalCompositeOperation = "destination-out";
		context.fillStyle = "#000000";
		for (const shape of shapes) {
			context.beginPath();
			if (shape.kind === "polygon") {
				context.moveTo(shape.points[0], shape.points[1]);
				for (let index = 2; index < shape.points.length; index += 2) {
					context.lineTo(shape.points[index], shape.points[index + 1]);
				}
				context.closePath();
			} else if (shape.kind === "ellipse") {
				context.ellipse(
					shape.x + shape.width / 2,
					shape.y + shape.height / 2,
					Math.abs(shape.width / 2),
					Math.abs(shape.height / 2),
					0,
					0,
					2 * Math.PI,
				);
			} else {
				context.rect(shape.x, shape.y, shape.width, shape.height);
			}
			context.fill();
		}
		return drawn;
	}, [shapes, width, height]);
	if (!canvas) return null;
	return <CanvasImage image={canvas} width={width} height={height} listening={false} />;
}

/** The white dashed outline of one chosen region, drawn at the view's zoom. */
function SelectionOutline({ shape, zoom }: { shape: SelectionShape; zoom: number }) {
	if (shape.kind === "polygon") {
		return (
			<Line
				listening={false}
				points={shape.points}
				closed
				stroke="#ffffff"
				strokeWidth={1.5 / zoom}
				dash={[OUTLINE_DASH[0] / zoom, OUTLINE_DASH[1] / zoom]}
			/>
		);
	}
	if (shape.kind === "ellipse") {
		return (
			<KonvaEllipse
				listening={false}
				x={shape.x + shape.width / 2}
				y={shape.y + shape.height / 2}
				radiusX={Math.abs(shape.width / 2)}
				radiusY={Math.abs(shape.height / 2)}
				stroke="#ffffff"
				strokeWidth={1.5 / zoom}
				dash={[OUTLINE_DASH[0] / zoom, OUTLINE_DASH[1] / zoom]}
			/>
		);
	}
	return (
		<Rect
			listening={false}
			x={shape.x}
			y={shape.y}
			width={shape.width}
			height={shape.height}
			stroke="#ffffff"
			strokeWidth={1.5 / zoom}
			dash={[OUTLINE_DASH[0] / zoom, OUTLINE_DASH[1] / zoom]}
		/>
	);
}

/**
 * The image on screen: the bitmap, the objects drawn on it, and the handles
 * of the one in hand. It shows the image at the session's zoom and pan, and
 * reports every gesture to the session, which owns what is drawn.
 */
export const EditorStage = forwardRef<EditorStageHandle, EditorStageProps>(function EditorStage(
	{ children, wheelMode = "zoom" },
	ref,
) {
	const session = useEditorSession();
	const t = useScopedT("imageEditor");
	const state = useEditor((snapshot) => snapshot.history.present);
	const tool = useEditor((snapshot) => snapshot.tool);
	const selectedId = useEditor((snapshot) => snapshot.selectedObjectId);
	const zoom = useEditor((snapshot) => snapshot.zoom);
	const panX = useEditor((snapshot) => snapshot.panX);
	const panY = useEditor((snapshot) => snapshot.panY);
	const settings = useEditor((snapshot) => snapshot.settings);
	const selections = useEditor((snapshot) => snapshot.selections);
	const polygonDraft = useEditor((snapshot) => snapshot.polygonDraft);
	const busy = useEditor((snapshot) => snapshot.busy);
	const { width, height, objects } = state;
	const bitmap = session.bitmap(state);

	const [viewport, setViewport] = useState<{ width: number; height: number } | null>(null);
	/** The object a drag is drawing. */
	const [draft, setDraft] = useState<DrawObject | null>(null);
	/** The region a drag is choosing, whatever its outline. */
	const [choosing, setChoosing] = useState<SelectionShape | null>(null);
	/** Where an open polygon would close next, for its preview line. */
	const [polyHover, setPolyHover] = useState<Point | null>(null);
	const [editingId, setEditingId] = useState<string | null>(null);
	const [inlineText, setInlineText] = useState("");
	/** The picked object as its endpoint handles drag it, so the shape follows the pointer. */
	const [handlePreview, setHandlePreview] = useState<DrawObject | null>(null);
	const [guides, setGuides] = useState<CanvasSnapGuide[]>([]);

	const viewportRef = useRef<HTMLDivElement>(null);
	const stageRef = useRef<Konva.Stage>(null);
	const layerRef = useRef<Konva.Layer>(null);
	const transformerRef = useRef<Konva.Transformer>(null);
	/** Where on the image the gesture in progress began. */
	const originRef = useRef<Point | null>(null);
	const draftRef = useRef<DrawObject | null>(null);
	// The object as it looked when a handle drag began, and the text width measured
	// then. Both stay fixed for the whole drag, so every move resolves against the
	// original geometry instead of compounding.
	const handleDragRef = useRef<{ object: DrawObject; span: number } | null>(null);
	const measureCanvasRef = useRef<HTMLCanvasElement | null>(null);
	const inlineTextRef = useRef<HTMLTextAreaElement>(null);
	/** A pan in progress: the right button held, with the view as it looked then. */
	const panDragRef = useRef<{ stageX: number; stageY: number; panX: number; panY: number } | null>(
		null,
	);
	/** How the choice in progress commits, and where a freehand drag has got to. */
	const appendRef = useRef(false);
	const freehandRef = useRef<Point[] | null>(null);
	/**
	 * A drag on the chosen pixels: the pixels move, a copy of them moves under
	 * Ctrl, or only the outlines move under Alt. `applied` is the whole-pixel
	 * offset the view already shows, so each pointer move shifts by the delta.
	 */
	const selectionDragRef = useRef<{
		mode: "move" | "copy" | "frame";
		origin: Point;
		pixels: OffscreenCanvas;
		bounds: CropRect;
		applied: Point;
	} | null>(null);
	/** The chosen pixels shown at their drag offset, until the move is committed. */
	const [pixelDrag, setPixelDrag] = useState<{ x: number; y: number } | null>(null);
	/** The undo key a pixel-brush drag folds its stamps under. */
	const paintKeyRef = useRef<string | null>(null);
	/**
	 * An eraser drag: where it last swept, and the objects it has taken off so
	 * far, whose removal folds into one undo step for the whole gesture.
	 */
	const eraseRef = useRef<{ last: Point; erased: Set<string>; key: string } | null>(null);

	const selected = objects.find((object) => object.id === selectedId) ?? null;
	const editing =
		objects.find(
			(object): object is TextObject => object.id === editingId && object.kind === "text",
		) ?? null;
	const interactive = tool === "select" && !busy;
	// While the endpoint handles drag a stroke, it is shown as they have left it so far.
	const shown = handlePreview && handlePreview.id === selectedId ? handlePreview : selected;
	const inline = inlineText.replace(/\r\n/g, "\n");

	useEffect(() => {
		const element = viewportRef.current;
		if (!element) return;
		const measure = () => {
			const bounds = element.getBoundingClientRect();
			const next = {
				width: Math.max(1, bounds.width - VIEWPORT_MARGIN * 2),
				height: Math.max(1, bounds.height - VIEWPORT_MARGIN * 2),
			};
			setViewport((previous) =>
				previous && previous.width === next.width && previous.height === next.height
					? previous
					: next,
			);
		};
		const observer = new ResizeObserver(measure);
		observer.observe(element);
		measure();
		return () => observer.disconnect();
	}, []);

	// The first measurement is when the image can be fitted to the window.
	useEffect(() => {
		if (!viewport) return;
		const first = session.snapshot.viewport === null;
		session.setViewport(viewport.width, viewport.height);
		if (first) session.fitTo();
	}, [viewport, session]);

	// A tool change gives up the gesture the old tool was in the middle of.
	// The session gives up the open polygon with the tool; only view-local state is left here.
	// biome-ignore lint/correctness/useExhaustiveDependencies: resetting on the tool change is the point; the body only clears state
	useEffect(() => {
		originRef.current = null;
		draftRef.current = null;
		freehandRef.current = null;
		appendRef.current = false;
		selectionDragRef.current = null;
		eraseRef.current = null;
		paintKeyRef.current = null;
		setDraft(null);
		setChoosing(null);
		setPolyHover(null);
		setPixelDrag(null);
	}, [tool]);

	useEffect(() => {
		const node = selectedId ? layerRef.current?.findOne(`#${selectedId}`) : undefined;
		const withTransformHandles = selected !== null && !isPathObject(selected);
		transformerRef.current?.nodes(
			node && tool === "select" && withTransformHandles && !editing && !busy ? [node] : [],
		);
		handleDragRef.current = null;
		setHandlePreview(null);
	}, [busy, editing, selected, selectedId, tool]);

	useEffect(() => {
		if (!editing) return;
		const frame = requestAnimationFrame(() => {
			inlineTextRef.current?.focus();
			inlineTextRef.current?.select();
		});
		return () => cancelAnimationFrame(frame);
	}, [editing]);

	/**
	 * Where the pointer is on the image, in whole image pixels: a hand-drawn
	 * stroke lands on the image's grid, which keeps a thin line crisp.
	 */
	function pointerOnImage(): Point | null {
		const point = stageRef.current?.getPointerPosition();
		if (!point) return null;
		return {
			x: Math.max(0, Math.min(width, Math.round(panX + point.x / zoom))),
			y: Math.max(0, Math.min(height, Math.round(panY + point.y / zoom))),
		};
	}

	/** Where an event's pointer is over the stage, in screen pixels of the viewport. */
	function pointerInStage(event: PointerEvent): Point | null {
		const content = stageRef.current?.content;
		if (!content) return null;
		const rect = content.getBoundingClientRect();
		return { x: event.clientX - rect.left, y: event.clientY - rect.top };
	}

	function beginGesture(event: Konva.KonvaEventObject<PointerEvent>) {
		if (busy) return;
		// The right button drags the view, FastStone's way; nothing is drawn or chosen.
		// Konva does not update its cached pointer for the right button, so the pan
		// reads the pointer straight from the event.
		if (event.evt.button === 2) {
			const point = pointerInStage(event.evt);
			if (point) panDragRef.current = { stageX: point.x, stageY: point.y, panX, panY };
			return;
		}
		if (event.evt.button > 0) return;
		const point = pointerOnImage();
		if (!point) return;
		if (tool === "select") {
			// A press on an object picks it, which the object's own handler sees to.
			if (event.target.hasName(OBJECT_NAME)) return;
			const shape = session.snapshot.selectionShape;
			if (shape === "polygon") {
				// Each click adds a vertex; a double click or Enter closes the outline.
				session.selectObject(null);
				session.addPolygonVertex(point);
				return;
			}
			// A press inside the choice drags it — the pixels with it, a copy of them
			// under Ctrl, or only the outlines under Alt. Shift keeps the choice and
			// adds a new region instead, as below.
			if (!event.evt.shiftKey && session.selectionsContain(point)) {
				const pixels = session.selectionPixels();
				if (pixels) {
					selectionDragRef.current = {
						mode: event.evt.altKey ? "frame" : event.evt.ctrlKey ? "copy" : "move",
						origin: point,
						pixels: pixels.canvas,
						bounds: pixels.bounds,
						applied: { x: 0, y: 0 },
					};
					return;
				}
			}
			session.selectObject(null);
			appendRef.current = event.evt.shiftKey;
			// A plain drag replaces the choice; Shift keeps it and adds the new one.
			if (!event.evt.shiftKey) session.setSelections([]);
			originRef.current = point;
			freehandRef.current = shape === "freehand" ? [point] : null;
			return;
		}
		if (tool === "eraser") {
			eraseRef.current = { last: point, erased: new Set(), key: `erase:${crypto.randomUUID()}` };
			return;
		}
		if (tool === "image") return;
		session.selectObject(null);
		if (tool === "text") {
			if (!settings.text.trim()) {
				window.document.getElementById(TEXT_INPUT_ID)?.focus();
				return;
			}
			// Changing tools gives up the pick, so the text is placed once the select tool is in hand.
			session.setTool("select");
			session.addObject(createText(point, settings.text, settings, width, crypto.randomUUID()));
			return;
		}
		// The arc text needs words to lay along its curve, exactly as the text tool does.
		if (tool === "arcText" && !settings.text.trim()) {
			window.document.getElementById(TEXT_INPUT_ID)?.focus();
			return;
		}
		// The pixel brush and its eraser paint straight onto the bitmap; a whole
		// drag folds into one undo step.
		if (tool === "brush" || tool === "pixelEraser") {
			paintKeyRef.current ??= "paint:" + crypto.randomUUID();
			session.stampPixels(
				point,
				Math.max(1, Math.round(settings.strokeWidth / 2)),
				hexToRgb(settings.color) ?? { red: 0, green: 0, blue: 0 },
				tool === "brush" ? "brush" : "eraser",
				paintKeyRef.current,
			);
			return;
		}
		if (tool === "fill") {
			session.floodFillAt(point, hexToRgb(settings.color) ?? { red: 0, green: 0, blue: 0 }, 20);
			return;
		}
		// A badge takes the next number in line, and hands the following one on.
		if (tool === "number") {
			const value = settings.stampNext;
			session.addObject(
				{
					id: crypto.randomUUID(),
					kind: "badge",
					x: point.x,
					y: point.y,
					rotation: 0,
					color: settings.color,
					strokeWidth: Math.max(12, Math.round(settings.fontSize * 0.8)),
					value,
				},
				{ select: false },
			);
			session.setSettings({ stampNext: value + 1 });
			return;
		}
		if (tool === "emoji") {
			session.addObject(
				{
					id: crypto.randomUUID(),
					kind: "emoji",
					x: point.x,
					y: point.y,
					rotation: 0,
					color: settings.color,
					strokeWidth: settings.fontSize,
					char: settings.emoji,
				},
				{ select: false },
			);
			return;
		}
		// The lens takes its size from the working font, and its rim from the colour.
		if (tool === "magnifier") {
			session.addObject(
				{
					id: crypto.randomUUID(),
					kind: "magnifier",
					x: point.x,
					y: point.y,
					rotation: 0,
					color: settings.color,
					strokeWidth: Math.max(24, Math.round(settings.fontSize * 1.5)),
				},
				{ select: false },
			);
			return;
		}
		// The text watermark is the typed words, faint, at three times their size.
		if (tool === "watermarkText") {
			if (!settings.text.trim()) {
				window.document.getElementById(TEXT_INPUT_ID)?.focus();
				return;
			}
			const enlarged = { ...settings, fontSize: Math.round(settings.fontSize * 3) };
			const placed = createText(point, settings.text, enlarged, width, crypto.randomUUID());
			session.addObject({ ...placed, opacity: settings.watermarkOpacity });
			session.setTool("select");
			return;
		}
		// The picture watermark is chosen from a file, so a press does nothing here.
		if (tool === "watermarkImage") return;
		if (isDragTool(tool)) {
			const next = startDraft(tool, point, settings, crypto.randomUUID());
			originRef.current = point;
			draftRef.current = next;
			setDraft(next);
		}
	}

	/** The shape a select-tool drag is building right now, or null while nothing is dragged. */
	function choosingShape(origin: Point, point: Point): SelectionShape | null {
		const shape = session.snapshot.selectionShape;
		if (shape === "freehand") {
			const points = freehandRef.current ?? [];
			freehandRef.current = [...points, point];
			return closePolygon(freehandRef.current);
		}
		const box = clampCrop(origin, point, width, height);
		return shape === "ellipse" ? { kind: "ellipse", ...box } : { kind: "rectangle", ...box };
	}

	function moveGesture(event: Konva.KonvaEventObject<PointerEvent>) {
		const panning = panDragRef.current;
		if (panning) {
			const point = pointerInStage(event.evt);
			if (!point) return;
			// The image follows the pointer: dragging it right scrolls the view left.
			session.setPan(
				panning.panX - (point.x - panning.stageX) / zoom,
				panning.panY - (point.y - panning.stageY) / zoom,
			);
			return;
		}
		const drag = selectionDragRef.current;
		if (drag) {
			const point = pointerOnImage();
			if (!point) return;
			// Whole pixels only: the offset the view already shows is advanced by
			// the rounded delta, so the outline never drifts from the pointer.
			const dx = Math.round(point.x - drag.origin.x);
			const dy = Math.round(point.y - drag.origin.y);
			if (dx === drag.applied.x && dy === drag.applied.y) return;
			session.moveSelections(dx - drag.applied.x, dy - drag.applied.y);
			if (drag.mode !== "frame") {
				setPixelDrag({ x: drag.bounds.x + dx, y: drag.bounds.y + dy });
			}
			drag.applied = { x: dx, y: dy };
			return;
		}
		if (session.snapshot.polygonDraft) {
			// The open polygon shows where it would close next.
			setPolyHover(pointerOnImage());
			return;
		}
		const paintKey = paintKeyRef.current;
		const point = pointerOnImage();
		if (paintKey && point) {
			// The stroke keeps stamping under its drag's key.
			const paintTool = session.snapshot.tool;
			if (paintTool === "brush" || paintTool === "pixelEraser") {
				session.stampPixels(
					point,
					Math.max(1, Math.round(session.snapshot.settings.strokeWidth / 2)),
					hexToRgb(session.snapshot.settings.color) ?? { red: 0, green: 0, blue: 0 },
					paintTool === "brush" ? "brush" : "eraser",
					paintKey,
				);
			}
			return;
		}
		const eraser = eraseRef.current;
		if (eraser) {
			if (!point) return;
			// Everything the sweep ran over goes in one undo step for the gesture.
			const swept = {
				x: Math.min(eraser.last.x, point.x) - 3,
				y: Math.min(eraser.last.y, point.y) - 3,
				width: Math.abs(point.x - eraser.last.x) + 6,
				height: Math.abs(point.y - eraser.last.y) + 6,
			};
			const touched = session.document.objects
				.filter((object) => {
					if (eraser.erased.has(object.id)) return false;
					const bounds = objectBoundsOf(object);
					return (
						bounds.x <= swept.x + swept.width &&
						swept.x <= bounds.x + bounds.width &&
						bounds.y <= swept.y + swept.height &&
						swept.y <= bounds.y + bounds.height
					);
				})
				.map((object) => object.id);
			if (touched.length > 0) {
				for (const id of touched) eraser.erased.add(id);
				session.updateObjects(
					(objects) => objects.filter((object) => !eraser.erased.has(object.id)),
					eraser.key,
				);
			}
			eraser.last = point;
			return;
		}
		const origin = originRef.current;
		if (!origin || !point) return;
		const drawing = draftRef.current;
		if (drawing) {
			const next = resizeDraft(drawing, origin, point);
			draftRef.current = next;
			setDraft(next);
		} else {
			setChoosing(choosingShape(origin, point));
		}
	}

	function endGesture() {
		const origin = originRef.current;
		const drawn = draftRef.current;
		const panning = panDragRef.current;
		const freehand = freehandRef.current;
		const drag = selectionDragRef.current;
		const eraser = eraseRef.current;
		originRef.current = null;
		draftRef.current = null;
		panDragRef.current = null;
		freehandRef.current = null;
		selectionDragRef.current = null;
		eraseRef.current = null;
		setDraft(null);
		setChoosing(null);
		setPixelDrag(null);
		if (panning) return;
		// A drag on the choice commits the pixels it moved; the outlines are
		// already where the drag left them, and a plain click moved nothing.
		if (drag) {
			if (drag.mode !== "frame") {
				session.moveSelectionPixels(drag.applied.x, drag.applied.y, drag.mode, {
					keepSelections: true,
				});
			}
			return;
		}
		if (eraser) return;
		if (!origin) return;
		if (drawn) {
			// A polygon or a polyline keeps only its corners.
			const finished = finalizeDraft(drawn);
			if (draftIsVisible(finished)) session.addObject(finished, { select: false });
			return;
		}
		// A freehand drag closes into a polygon; a plain click gives the choice up.
		const finished = freehand
			? closePolygon(freehand)
			: choosingShape(origin, pointerOnImage() ?? origin);
		// A hairline box was a click, not a choice.
		const tiny =
			finished !== null &&
			finished.kind !== "polygon" &&
			finished.width < MIN_CHOICE &&
			finished.height < MIN_CHOICE;
		if (!finished || tiny) {
			if (!appendRef.current) session.setSelections([]);
			return;
		}
		if (appendRef.current) session.addSelection(finished);
		else session.setSelections([finished]);
	}

	/** What a wheel over the image does: zoom around the cursor, or scroll the view. */
	function handleWheel(event: Konva.KonvaEventObject<WheelEvent>) {
		event.evt.preventDefault();
		if (busy) return;
		const zoomIn = event.evt.deltaY < 0;
		const point = stageRef.current?.getPointerPosition();
		if (event.evt.ctrlKey || wheelMode === "zoom") {
			if (!point) return;
			session.setZoomAt(
				point.x,
				point.y,
				session.snapshot.zoom * (zoomIn ? WHEEL_ZOOM_STEP : 1 / WHEEL_ZOOM_STEP),
			);
			return;
		}
		const { panX: atPanX, panY: atPanY } = session.snapshot;
		// Shift turns a vertical wheel into a horizontal scroll, as in lists.
		const dx = event.evt.shiftKey && !event.evt.deltaX ? event.evt.deltaY : event.evt.deltaX;
		const dy = event.evt.shiftKey ? 0 : event.evt.deltaY;
		session.setPan(atPanX + dx / zoom, atPanY + dy / zoom);
	}

	/** Snaps a dragged object to the image's edges and centre and to the other objects. */
	function snapDrag(event: Konva.KonvaEventObject<DragEvent>) {
		const layer = layerRef.current;
		const node = event.target;
		if (!layer) return;
		const geometry = { relativeTo: layer, skipStroke: true, skipShadow: true };
		const rect = { ...node.getClientRect(geometry), id: node.id() };
		const targets = layer
			.find(`.${OBJECT_NAME}`)
			.filter((target) => target !== node)
			.map((target) => ({ ...target.getClientRect(geometry), id: target.id() }));
		const result = snapCanvasRect({
			rect,
			frame: { x: 0, y: 0, width, height },
			targets,
			threshold: CANVAS_SNAP_DISTANCE / zoom,
			disabled: event.evt?.altKey ?? false,
		});
		node.position({ x: node.x() + result.x - rect.x, y: node.y() + result.y - rect.y });
		setGuides(result.guides);
	}

	/** Bakes a resize or a turn by the transformer's handles into the object's geometry. */
	function endTransform() {
		const node = transformerRef.current?.nodes()[0];
		if (!node || !selected || isPathObject(selected)) return;
		const next = transformObject(selected, {
			x: node.x(),
			y: node.y(),
			rotation: node.rotation(),
			scaleX: node.scaleX(),
			scaleY: node.scaleY(),
		});
		// Konva keeps the scale on the live node. The geometry belongs in the
		// document, or the next render would apply the scale a second time.
		node.scaleX(1);
		node.scaleY(1);
		if (!next) {
			node.position({ x: selected.x, y: selected.y });
			node.rotation(selected.rotation);
			transformerRef.current?.forceUpdate();
			return;
		}
		session.replaceObject(selected.id, next);
	}

	/**
	 * Width of a text, measured the way Konva measures it. Reading the rendered
	 * node instead would lag a render behind the font size and leave the end
	 * handle short of the text after a stretch.
	 */
	function measureTextSpan(object: DrawObject): number {
		if (object.kind !== "text") return 0;
		measureCanvasRef.current ??= window.document.createElement("canvas");
		const context = measureCanvasRef.current.getContext("2d");
		if (!context) return 0;
		context.font = `${object.fontStyle} ${object.fontWeight} ${object.fontSize}px ${object.fontFamily || DEFAULT_FONT_FAMILY}`;
		return object.text
			.split("\n")
			.reduce((widest, line) => Math.max(widest, context.measureText(line).width), 0);
	}

	function beginInlineTextEdit(id: string) {
		const object = objects.find((entry) => entry.id === id);
		if (busy || object?.kind !== "text") return;
		session.selectObject(id);
		setInlineText(object.text);
		setEditingId(id);
	}

	function finishInlineTextEdit(save: boolean) {
		const id = editingId;
		const value = inlineText.replace(/\r\n/g, "\n");
		setEditingId(null);
		if (save && id && value.trim()) session.applyObject(id, { text: value });
	}

	useImperativeHandle(ref, () => ({
		exportCanvas: () => {
			finishInlineTextEdit(true);
			const layer = layerRef.current;
			if (!layer) throw new Error("The image is not on screen.");
			return exportImageCanvas(layer, width, height);
		},
	}));

	const offset = { x: -panX * zoom, y: -panY * zoom };
	const handles =
		shown && isPathObject(shown) && tool === "select" && !busy
			? objectHandles(shown, measureTextSpan(shown))
			: null;
	// The committed choice, plus what a drag is building on top of it.
	// The committed choice, plus what a drag is building on top of it. Memoised
	// so the dim layer only rebuilds when the choice really changes.
	const chosenShapes = useMemo(
		() => (choosing ? [...selections, choosing] : [...selections]),
		[choosing, selections],
	);
	const cursor = panDragRef.current ? "grabbing" : tool === "select" ? "default" : "crosshair";

	return (
		<div
			ref={viewportRef}
			className={styles.viewport}
			style={{ inset: VIEWPORT_MARGIN, cursor }}
			onContextMenu={(event) => event.preventDefault()}
		>
			<div data-testid="editor-canvas">
				<Stage
					ref={stageRef}
					width={viewport?.width ?? 1}
					height={viewport?.height ?? 1}
					style={{ cursor }}
					onPointerDown={beginGesture}
					onPointerMove={moveGesture}
					onPointerUp={endGesture}
					onPointerLeave={endGesture}
					onPointerCancel={endGesture}
					onWheel={handleWheel}
					onDblClick={() => {
						// A double click closes the polygon being clicked out. One also fires
						// after the second click wherever it lands; commitPolygonDraft keeps
						// the vertices until there are enough of them to close an outline.
						if (session.snapshot.polygonDraft) session.commitPolygonDraft(appendRef.current);
					}}
					onDblTap={() => {
						if (session.snapshot.polygonDraft) session.commitPolygonDraft(appendRef.current);
					}}
				>
					<Layer
						ref={layerRef}
						x={offset.x}
						y={offset.y}
						scaleX={zoom}
						scaleY={zoom}
						clipX={0}
						clipY={0}
						clipWidth={width}
						clipHeight={height}
					>
						<CanvasImage
							image={bitmap}
							width={width}
							height={height}
							shadowColor="#000000"
							shadowBlur={28 / zoom}
							shadowOffset={{ x: 0, y: 10 / zoom }}
							shadowOpacity={0.45}
						/>
						{objects.map((object) => {
							const current =
								handlePreview && handlePreview.id === object.id ? handlePreview : object;
							// The text follows the field while it is being edited, so the image on
							// screen is always the image an export would write.
							const drawn =
								editing && current.id === editing.id && inline.trim()
									? { ...editing, text: inline }
									: current;
							return (
								<ObjectShape
									key={object.id}
									object={drawn}
									baseBitmap={bitmap}
									interactive={interactive}
									onSelect={(id) => session.selectObject(id)}
									onPlace={(id, x, y, rotation) => session.placeObject(id, { x, y, rotation })}
									onDragMove={snapDrag}
									onDragEnd={() => setGuides([])}
									onEdit={beginInlineTextEdit}
								/>
							);
						})}
					</Layer>
					{/* Selection chrome stays on its own layer, so an export only receives the image and its objects. */}
					<Layer x={offset.x} y={offset.y} scaleX={zoom} scaleY={zoom}>
						{guides.map((guide) => (
							<Line
								key={guide.axis}
								name="canvas-snap-guide"
								listening={false}
								points={
									guide.axis === "x"
										? [guide.position, guide.start, guide.position, guide.end]
										: [guide.start, guide.position, guide.end, guide.position]
								}
								stroke={CANVAS_SNAP_COLOR}
								strokeWidth={1 / zoom}
								dash={[4 / zoom, 3 / zoom]}
							/>
						))}
						{draft && (
							<ObjectShape
								object={draft}
								baseBitmap={bitmap}
								interactive={false}
								onSelect={() => undefined}
								onPlace={() => undefined}
							/>
						)}
						<Transformer
							ref={transformerRef}
							listening={!busy}
							rotateEnabled={!busy}
							resizeEnabled={!busy}
							enabledAnchors={
								selected?.kind === "text"
									? ["top-left", "top-right", "bottom-left", "bottom-right"]
									: [
											"top-left",
											"top-center",
											"top-right",
											"middle-left",
											"middle-right",
											"bottom-left",
											"bottom-center",
											"bottom-right",
										]
							}
							keepRatio={selected?.kind === "text"}
							flipEnabled={false}
							shouldOverdrawWholeArea
							borderStroke={HANDLE_COLOR}
							borderStrokeWidth={1.5 / zoom}
							borderDash={[5 / zoom, 4 / zoom]}
							padding={5 / zoom}
							anchorSize={10 / zoom}
							anchorCornerRadius={5 / zoom}
							anchorFill="#ffffff"
							anchorStroke={HANDLE_COLOR}
							anchorStrokeWidth={2 / zoom}
							rotateAnchorOffset={28 / zoom}
							boundBoxFunc={(oldBox, nextBox) =>
								Math.abs(nextBox.width) < 8 / zoom || Math.abs(nextBox.height) < 8 / zoom
									? oldBox
									: nextBox
							}
							onPointerDown={(event) => {
								event.cancelBubble = true;
							}}
							onDblClick={() => {
								if (selected?.kind === "text") beginInlineTextEdit(selected.id);
							}}
							onDblTap={() => {
								if (selected?.kind === "text") beginInlineTextEdit(selected.id);
							}}
							onTransformEnd={endTransform}
						/>
						{handles && (
							<>
								<Line
									listening={false}
									points={[handles.start.x, handles.start.y, handles.end.x, handles.end.y]}
									stroke={HANDLE_COLOR}
									strokeWidth={1 / zoom}
									dash={[4 / zoom, 4 / zoom]}
									opacity={0.7}
								/>
								{/* The curve's middle handle bends the shaft without moving an end. */}
								{shown?.kind === "curve" && tool === "select" && !busy && (
									<Circle
										name="edit-handle"
										x={curveHandles(shown).control.x}
										y={curveHandles(shown).control.y}
										radius={7 / zoom}
										fill={HANDLE_COLOR}
										stroke="#ffffff"
										strokeWidth={2 / zoom}
										hitStrokeWidth={16 / zoom}
										shadowColor="#0f172a"
										shadowOpacity={0.3}
										shadowBlur={8 / zoom}
										shadowOffset={{ x: 0, y: 1 / zoom }}
										draggable
										onPointerDown={(event) => {
											event.cancelBubble = true;
										}}
										onDragMove={(event) => {
											setHandlePreview(
												moveCurvePoint(shown, "control", {
													x: event.target.x(),
													y: event.target.y(),
												}),
											);
										}}
										onDragEnd={(event) => {
											const next = moveCurvePoint(shown, "control", {
												x: event.target.x(),
												y: event.target.y(),
											});
											setHandlePreview(null);
											session.replaceObject(next.id, next);
										}}
									/>
								)}
								{(["start", "end"] as const).map((handle) => (
									<Circle
										key={handle}
										name="edit-handle"
										x={handles[handle].x}
										y={handles[handle].y}
										radius={7 / zoom}
										fill="#ffffff"
										stroke={HANDLE_COLOR}
										strokeWidth={2 / zoom}
										hitStrokeWidth={16 / zoom}
										shadowColor="#0f172a"
										shadowOpacity={0.3}
										shadowBlur={8 / zoom}
										shadowOffset={{ x: 0, y: 1 / zoom }}
										draggable
										onPointerDown={(event) => {
											event.cancelBubble = true;
										}}
										onDragStart={() => {
											if (selected)
												handleDragRef.current = {
													object: selected,
													span: measureTextSpan(selected),
												};
										}}
										onDragMove={(event) => {
											const drag = handleDragRef.current;
											if (drag) {
												setHandlePreview(
													resizeObject(
														drag.object,
														handle,
														{ x: event.target.x(), y: event.target.y() },
														drag.span,
													),
												);
											}
										}}
										onDragEnd={(event) => {
											const drag = handleDragRef.current;
											handleDragRef.current = null;
											setHandlePreview(null);
											if (!drag) return;
											const next = resizeObject(
												drag.object,
												handle,
												{ x: event.target.x(), y: event.target.y() },
												drag.span,
											);
											if (next !== drag.object) session.replaceObject(next.id, next);
										}}
									/>
								))}
							</>
						)}
						{chosenShapes.length > 0 && (
							<SelectionDim shapes={chosenShapes} width={width} height={height} />
						)}
						{chosenShapes.map((shape) => (
							<SelectionOutline key={JSON.stringify(shape)} shape={shape} zoom={zoom} />
						))}
						{/* The chosen pixels follow the pointer while a drag lasts; the bitmap itself changes when it commits. */}
						{pixelDrag && selectionDragRef.current && (
							<CanvasImage
								image={selectionDragRef.current.pixels}
								x={pixelDrag.x}
								y={pixelDrag.y}
								listening={false}
							/>
						)}
						{polygonDraft && (
							<Line
								listening={false}
								points={polyHover ? [...polygonDraft, polyHover.x, polyHover.y] : polygonDraft}
								stroke="#ffffff"
								strokeWidth={1.5 / zoom}
								dash={[OUTLINE_DASH[0] / zoom, OUTLINE_DASH[1] / zoom]}
							/>
						)}
					</Layer>
				</Stage>
			</div>
			{editing && (
				<textarea
					ref={inlineTextRef}
					data-testid="editor-inline-text"
					aria-label={t("optionBar.text")}
					className="absolute overflow-hidden rounded bg-transparent p-1 align-top outline-none resize-none"
					value={inlineText}
					maxLength={2000}
					wrap="off"
					spellCheck
					style={{
						left: (editing.x - panX) * zoom,
						top: (editing.y - panY) * zoom,
						width: Math.min(
							Math.max(120, measureTextSpan({ ...editing, text: inlineText }) * zoom + 24),
							Math.max(120, (width - editing.x) * zoom),
						),
						height: Math.max(1, inline.split("\n").length) * editing.fontSize * zoom * 1.2 + 8,
						color: editing.color,
						backgroundColor:
							editing.backgroundColor === "transparent"
								? contrastInk(editing.color)
								: editing.backgroundColor,
						fontFamily: editing.fontFamily || DEFAULT_FONT_FAMILY,
						fontWeight: editing.fontWeight,
						fontStyle: editing.fontStyle,
						textDecoration: editing.textDecoration,
						textAlign: editing.textAlign,
						fontSize: editing.fontSize * zoom,
						lineHeight: 1.2,
						transform: `rotate(${editing.rotation}deg)`,
					}}
					onChange={(event) => setInlineText(event.target.value)}
					onBlur={() => finishInlineTextEdit(true)}
					onKeyDown={(event) => {
						if (event.key === "Escape") {
							event.preventDefault();
							finishInlineTextEdit(false);
						} else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
							event.preventDefault();
							finishInlineTextEdit(true);
						}
					}}
				/>
			)}
			{children}
		</div>
	);
});
