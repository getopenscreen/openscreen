import { simplifyFreehand } from "../model/selection";
import type { DrawObject, EditorTool, ImageObject, Point, TextObject } from "../model/types";
import type { ToolSettings } from "./toolSettings";

/** The tools that draw by dragging on the image. The eraser is a drag that takes objects back off. */
export const DRAG_TOOLS = [
	"pen",
	"rectangle",
	"arrow",
	"blur",
	"redact",
	"ellipse",
	"polygon",
	"polyline",
	"elbow",
	"bracket",
	"arcText",
	"curve",
	"highlightBox",
	"highlightLine",
	"stamp",
] as const;

export type DragTool = (typeof DRAG_TOOLS)[number];

export function isDragTool(tool: EditorTool): tool is DragTool {
	return (DRAG_TOOLS as readonly EditorTool[]).includes(tool);
}

/** The smallest a dragged object may be and still be kept. */
const MIN_SIZE = 1;

/**
 * The object a drag leaves behind, before the drag has given it any size.
 * A drag keeps its origin fixed and grows towards the pointer.
 */
export function startDraft(
	tool: DragTool,
	at: Point,
	settings: ToolSettings,
	id: string,
): DrawObject {
	const common = {
		id,
		x: at.x,
		y: at.y,
		rotation: 0,
		color: settings.color,
		strokeWidth: settings.strokeWidth,
		fill: settings.fill,
		shadow: settings.shadow,
	};
	switch (tool) {
		case "pen":
			return { kind: "pen", ...common, fill: null, points: [0, 0] };
		case "ellipse":
			return { kind: "ellipse", ...common, width: 0, height: 0 };
		case "polygon":
			return { kind: "polygon", ...common, points: [0, 0] };
		case "polyline":
			return { kind: "polyline", ...common, fill: null, points: [0, 0] };
		case "elbow":
			return { kind: "elbow", ...common, fill: null, points: [0, 0, 0, 0, 0, 0] };
		case "bracket":
			return { kind: "bracket", ...common, width: 0, height: 0 };
		case "curve":
			return {
				kind: "curve",
				...common,
				fill: null,
				points: [0, 0, 0, 0, 0, 0],
				arrowhead: settings.arrowhead === "none" ? undefined : settings.arrowhead,
			};
		case "highlightBox":
			return {
				kind: "highlightBox",
				...common,
				color: settings.highlightColor,
				width: 0,
				height: 0,
			};
		case "highlightLine":
			return {
				kind: "highlightLine",
				...common,
				color: settings.highlightColor,
				fill: null,
				points: [0, 0],
			};
		case "stamp":
			return {
				kind: "stamp",
				...common,
				fill: null,
				text: settings.stampText,
				width: 0,
				height: 0,
			};
		case "arcText":
			return {
				kind: "arcText",
				...common,
				fill: null,
				text: settings.text,
				fontSize: settings.fontSize,
				fontFamily: settings.fontFamily,
				fontWeight: settings.fontWeight,
				fontStyle: settings.fontStyle,
				points: [0, 0, 0, 0],
			};
		case "arrow":
			return {
				kind: "arrow",
				...common,
				fill: null,
				points: [0, 0, 0, 0],
				arrowhead: settings.arrowhead,
			};
		case "blur":
			return {
				kind: "blur",
				...common,
				fill: null,
				width: 0,
				height: 0,
				mode: settings.blurMode,
				strength: settings.blurStrength,
			};
		case "redact":
			return { kind: "redact", ...common, fill: null, width: 0, height: 0 };
		case "rectangle":
			return {
				kind: "rectangle",
				...common,
				width: 0,
				height: 0,
				cornerRadius: settings.cornerRadius,
			};
	}
}

/** Follows the pointer while a drag lasts. `from` is where on the image the drag began. */
export function resizeDraft(draft: DrawObject, from: Point, to: Point): DrawObject {
	const dx = to.x - from.x;
	const dy = to.y - from.y;
	if (draft.kind === "pen") return { ...draft, points: [...draft.points, dx, dy] };
	if (draft.kind === "arrow") return { ...draft, points: [0, 0, dx, dy] };
	// An elbow is the L the two points make: along, then across.
	if (draft.kind === "elbow") return { ...draft, points: [0, 0, dx, 0, dx, dy] };
	if (draft.kind === "polygon" || draft.kind === "polyline") {
		return { ...draft, points: [...draft.points, dx, dy] };
	}
	// The arc text's curve is the drag itself: start, then end.
	if (draft.kind === "arcText") return { ...draft, points: [0, 0, dx, dy] };
	// The control point rides the chord's middle until a handle bends it away.
	if (draft.kind === "curve") return { ...draft, points: [0, 0, dx / 2, dy / 2, dx, dy] };
	// The highlighter's run collects its points like a pen does.
	if (draft.kind === "highlightLine") return { ...draft, points: [...draft.points, dx, dy] };
	if (!("width" in draft)) return draft;
	return {
		...draft,
		x: Math.min(from.x, to.x),
		y: Math.min(from.y, to.y),
		width: Math.abs(dx),
		height: Math.abs(dy),
	};
}

/**
 * What a finished drag keeps. A polygon or a polyline drops the wobble of the
 * drag and stays as its corners, the way the freehand selection does.
 */
export function finalizeDraft(draft: DrawObject): DrawObject {
	if (draft.kind !== "polygon" && draft.kind !== "polyline") return draft;
	const points: Point[] = [];
	for (let index = 0; index < draft.points.length; index += 2) {
		points.push({ x: draft.points[index], y: draft.points[index + 1] });
	}
	const simplified = simplifyFreehand(points);
	return {
		...draft,
		points: simplified.flatMap((point) => [point.x, point.y]),
	};
}

/** Whether a finished drag left anything worth an undo step, or was only a click. */
export function draftIsVisible(draft: DrawObject): boolean {
	if (draft.kind === "pen" || draft.kind === "arrow" || draft.kind === "elbow") {
		const { points } = draft;
		return (
			Math.hypot(points[points.length - 2] - points[0], points[points.length - 1] - points[1]) >=
			MIN_SIZE
		);
	}
	if (draft.kind === "polygon" || draft.kind === "polyline") {
		// Two corners a pixel apart at least: the drag went somewhere.
		const { points } = draft;
		if (points.length < 4) return false;
		return (
			Math.hypot(points[points.length - 2] - points[0], points[points.length - 1] - points[1]) >=
			MIN_SIZE
		);
	}
	if (draft.kind === "arcText") {
		const { points } = draft;
		return (
			points.length >= 4 && Math.hypot(points[2] - points[0], points[3] - points[1]) >= MIN_SIZE
		);
	}
	if (draft.kind === "curve") {
		const { points } = draft;
		return (
			points.length >= 6 && Math.hypot(points[4] - points[0], points[5] - points[1]) >= MIN_SIZE
		);
	}
	if (draft.kind === "highlightLine") {
		const { points } = draft;
		if (points.length < 4) return false;
		return (
			Math.hypot(points[points.length - 2] - points[0], points[points.length - 1] - points[1]) >=
			MIN_SIZE
		);
	}
	return "width" in draft && draft.width >= MIN_SIZE && draft.height >= MIN_SIZE;
}

/** A text object placed on the image. Its box fits the text until the user stretches it. */
export function createText(
	at: Point,
	text: string,
	settings: ToolSettings,
	imageWidth: number,
	id: string,
): TextObject {
	const lines = Math.max(1, text.split("\n").length);
	return {
		kind: "text",
		id,
		x: at.x,
		y: at.y,
		rotation: 0,
		color: settings.color,
		strokeWidth: 0,
		text,
		fontSize: settings.fontSize,
		fontFamily: settings.fontFamily,
		fontWeight: settings.fontWeight,
		fontStyle: settings.fontStyle,
		textDecoration: settings.textDecoration,
		textAlign: settings.textAlign,
		backgroundColor: settings.textBackground,
		shape: settings.textShape,
		width: Math.min(imageWidth - at.x, Math.max(settings.fontSize * 5, imageWidth * 0.25)),
		height: Math.max(settings.fontSize * 1.5, lines * settings.fontSize * 1.2 + 8),
	};
}

/**
 * An inserted picture, centred on the image and shown at its own size, unless
 * that would cover close to half the image either way.
 */
export function createImage(
	imageDataUrl: string,
	natural: { width: number; height: number },
	image: { width: number; height: number },
	settings: ToolSettings,
	id: string,
): ImageObject {
	const scale = Math.min(
		1,
		(image.width * 0.45) / Math.max(1, natural.width),
		(image.height * 0.45) / Math.max(1, natural.height),
	);
	const width = Math.max(24, natural.width * scale);
	const height = Math.max(24, natural.height * scale);
	return {
		kind: "image",
		id,
		x: (image.width - width) / 2,
		y: (image.height - height) / 2,
		rotation: 0,
		color: settings.color,
		strokeWidth: settings.strokeWidth,
		shadow: settings.shadow,
		width,
		height,
		imageDataUrl,
	};
}
