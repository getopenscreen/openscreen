import type Konva from "konva";
import {
	forwardRef,
	type ReactNode,
	useEffect,
	useImperativeHandle,
	useRef,
	useState,
} from "react";
import { Image as CanvasImage, Circle, Layer, Line, Rect, Stage, Transformer } from "react-konva";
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
	isPathObject,
	objectHandles,
	resizeObject,
	transformObject,
} from "../model/geometry";
import type { CropRect, DrawObject, Point, TextObject } from "../model/types";
import { useEditor, useEditorSession } from "../session/sessionStore";
import { createText, draftIsVisible, isDragTool, resizeDraft, startDraft } from "../tools/draft";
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

/** A chosen rectangle smaller than this both ways was only a click. */
const MIN_CHOICE = 2;

/** How far one notch of the mouse wheel zooms. */
const WHEEL_ZOOM_STEP = 1.1;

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

/** Everything outside the chosen rectangle is dimmed, so the rectangle itself stands out. */
function SelectionChrome({
	rect,
	width,
	height,
	zoom,
}: {
	rect: CropRect;
	width: number;
	height: number;
	zoom: number;
}) {
	const shade = "rgba(0, 0, 0, 0.55)";
	const bottom = rect.y + rect.height;
	const right = rect.x + rect.width;

	return (
		<>
			<Rect x={0} y={0} width={width} height={rect.y} fill={shade} listening={false} />
			<Rect
				x={0}
				y={bottom}
				width={width}
				height={height - bottom}
				fill={shade}
				listening={false}
			/>
			<Rect x={0} y={rect.y} width={rect.x} height={rect.height} fill={shade} listening={false} />
			<Rect
				x={right}
				y={rect.y}
				width={width - right}
				height={rect.height}
				fill={shade}
				listening={false}
			/>
			<Rect
				x={rect.x}
				y={rect.y}
				width={rect.width}
				height={rect.height}
				stroke="#ffffff"
				strokeWidth={1.5 / zoom}
				dash={[6 / zoom, 4 / zoom]}
				listening={false}
			/>
		</>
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
	const selection = useEditor((snapshot) => snapshot.selection);
	const busy = useEditor((snapshot) => snapshot.busy);
	const { width, height, objects } = state;
	const bitmap = session.bitmap(state);

	const [viewport, setViewport] = useState<{ width: number; height: number } | null>(null);
	/** The object a drag is drawing. */
	const [draft, setDraft] = useState<DrawObject | null>(null);
	/** The rectangle a drag is choosing. */
	const [choosing, setChoosing] = useState<CropRect | null>(null);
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
	// biome-ignore lint/correctness/useExhaustiveDependencies: resetting on the tool change is the point; the body only clears state
	useEffect(() => {
		originRef.current = null;
		draftRef.current = null;
		setDraft(null);
		setChoosing(null);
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
			session.selectObject(null);
			session.setSelection(null);
			originRef.current = point;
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
		if (isDragTool(tool)) {
			const next = startDraft(tool, point, settings, crypto.randomUUID());
			originRef.current = point;
			draftRef.current = next;
			setDraft(next);
		}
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
		const origin = originRef.current;
		const point = pointerOnImage();
		if (!origin || !point) return;
		const drawing = draftRef.current;
		if (drawing) {
			const next = resizeDraft(drawing, origin, point);
			draftRef.current = next;
			setDraft(next);
		} else {
			setChoosing(clampCrop(origin, point, width, height));
		}
	}

	function endGesture() {
		const origin = originRef.current;
		const drawn = draftRef.current;
		const panning = panDragRef.current;
		originRef.current = null;
		draftRef.current = null;
		panDragRef.current = null;
		setDraft(null);
		setChoosing(null);
		if (panning || !origin) return;
		if (drawn) {
			if (draftIsVisible(drawn)) session.addObject(drawn, { select: false });
			return;
		}
		const chosen = clampCrop(origin, pointerOnImage() ?? origin, width, height);
		if (chosen.width >= MIN_CHOICE && chosen.height >= MIN_CHOICE) session.setSelection(chosen);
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
	const chosen = choosing ?? selection;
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
						<CanvasImage image={bitmap} width={width} height={height} />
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
							anchorCornerRadius={2 / zoom}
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
								{(["start", "end"] as const).map((handle) => (
									<Circle
										key={handle}
										name="edit-handle"
										x={handles[handle].x}
										y={handles[handle].y}
										radius={8 / zoom}
										fill="#ffffff"
										stroke={HANDLE_COLOR}
										strokeWidth={2 / zoom}
										hitStrokeWidth={16 / zoom}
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
						{chosen && <SelectionChrome rect={chosen} width={width} height={height} zoom={zoom} />}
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
