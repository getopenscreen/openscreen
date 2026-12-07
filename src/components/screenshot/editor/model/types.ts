/**
 * Data model of the image editor. Positions and sizes are image pixels, never
 * screen or preview pixels, so one set of values serves the preview and the
 * exported file.
 */

/** Which ends of an arrow grow a head; "none" leaves the shaft bare. */
export type ArrowHead = "none" | "tip" | "both";

/** Fields every draw object shares. */
interface DrawBase {
	id: string;
	/** Origin of the object. */
	x: number;
	y: number;
	/** Degrees clockwise around the origin, kept within [0, 360). */
	rotation: number;
	/** Stroke colour, or the fill of a filled object. Any CSS colour. */
	color: string;
	strokeWidth: number;
	/** Colour the shape is painted with behind its stroke, or null for an outline only. */
	fill?: string | null;
	/** Whether a drop shadow is drawn under the shape. */
	shadow?: boolean;
	/** How round the corners of a drawn box are, in image pixels. */
	cornerRadius?: number;
	/** Which ends of an arrow grow a head. */
	arrowhead?: ArrowHead;
	/** How strongly the whole object shows through, 1 by default. A watermark is fainter. */
	opacity?: number;
}

/** A circular lens that magnifies the pixels under it. */
export interface MagnifierObject extends DrawBase {
	kind: "magnifier";
}

/** Freehand stroke through its points, each an x/y pair relative to the origin. */
export interface PenObject extends DrawBase {
	kind: "pen";
	points: number[];
}

/** Straight arrow from its first point to its second, relative to the origin. */
export interface ArrowObject extends DrawBase {
	kind: "arrow";
	points: number[];
}

export interface RectangleObject extends DrawBase {
	kind: "rectangle";
	width: number;
	height: number;
}

/** Opaque box that hides whatever lies under it. */
export interface RedactObject extends DrawBase {
	kind: "redact";
	width: number;
	height: number;
}

export type BlurMode = "blur" | "mosaic";

/** Blurs or pixelates the rectangle of the bitmap that lies under it. */
export interface BlurObject extends DrawBase {
	kind: "blur";
	width: number;
	height: number;
	mode: BlurMode;
	strength: number;
}

/** Picture inserted from a file. */
export interface ImageObject extends DrawBase {
	kind: "image";
	width: number;
	height: number;
	/** Data URL of the picture at the resolution it was inserted. */
	imageDataUrl: string;
}

/** The box behind a text: sharp corners, rounded ones, an oval, or a balloon with a tail. */
export type TextShape = "square" | "rounded" | "oval" | "callout";

export type FontWeight = "normal" | "bold";
export type FontStyle = "normal" | "italic";
export type TextDecoration = "none" | "underline";
export type TextAlign = "left" | "center" | "right";

export interface TextObject extends DrawBase {
	kind: "text";
	text: string;
	fontSize: number;
	fontFamily: string;
	fontWeight: FontWeight;
	fontStyle: FontStyle;
	textDecoration: TextDecoration;
	textAlign: TextAlign;
	/** Colour of the box behind the text; "transparent" draws no box. */
	backgroundColor: string;
	/** The box behind the text, whatever outline it takes. */
	shape?: TextShape;
	/** Colour of the box's outline, or null for none. */
	border?: string | null;
	/** Box the text is laid out in. A zero side lets the text size itself. */
	width: number;
	height: number;
}

/** A translucent box that blurs and tints the pixels underneath it. */
export interface HighlightBoxObject extends DrawBase {
	kind: "highlightBox";
	width: number;
	height: number;
}

/** A wide translucent stroke that blurs the pixels under its run. */
export interface HighlightLineObject extends DrawBase {
	kind: "highlightLine";
	points: number[];
}

/** A numbered badge; the editor hands out the numbers in drawing order. */
export interface BadgeObject extends DrawBase {
	kind: "badge";
	value: number;
}

/** A rubber stamp: a bordered label in one colour, like APPROVED. */
export interface StampObject extends DrawBase {
	kind: "stamp";
	text: string;
	width: number;
	height: number;
}

/** One emoji, drawn at the text size. */
export interface EmojiObject extends DrawBase {
	kind: "emoji";
	char: string;
}

/** Text laid along the arc a drag bends: from the first point, through the sag, to the last. */
export interface ArcTextObject extends DrawBase {
	kind: "arcText";
	text: string;
	fontSize: number;
	fontFamily: string;
	fontWeight: FontWeight;
	fontStyle: FontStyle;
	/** The run: start, then end, both relative to the origin. */
	points: number[];
}

/**
 * The properties the option bar may change on a picked object. Which ones
 * apply depends on the object's kind; an id and a kind are never changed.
 */
export interface ObjectPatch {
	x?: number;
	y?: number;
	rotation?: number;
	color?: string;
	strokeWidth?: number;
	fill?: string | null;
	value?: number;
	char?: string;
	opacity?: number;
	shadow?: boolean;
	cornerRadius?: number;
	arrowhead?: ArrowHead;
	/** Box kinds only. */
	width?: number;
	height?: number;
	text?: string;
	fontSize?: number;
	fontFamily?: string;
	shape?: TextShape;
	border?: string | null;
	fontWeight?: FontWeight;
	fontStyle?: FontStyle;
	textDecoration?: TextDecoration;
	textAlign?: TextAlign;
	backgroundColor?: string;
	mode?: BlurMode;
	strength?: number;
}

/** Objects sized by a width and a height; they all transform the same way. */
export type BoxObject =
	| RectangleObject
	| RedactObject
	| BlurObject
	| ImageObject
	| EllipseObject
	| BracketObject
	| HighlightBoxObject
	| StampObject;

/** A closed outline drawn through click points, filled behind its stroke. */
export interface PolygonObject extends DrawBase {
	kind: "polygon";
	points: number[];
}

/** An open path through points, simplified to its corners. */
export interface PolylineObject extends DrawBase {
	kind: "polyline";
	points: number[];
}

/** A right-angle run: origin, the corner, the end. */
export interface ElbowObject extends DrawBase {
	kind: "elbow";
	points: number[];
}

/** A quadratic curve: origin, the control point a handle bends, the end. */
export interface CurveObject extends DrawBase {
	kind: "curve";
	points: number[];
}

/** An oval inside its axis-aligned box. */
export interface EllipseObject extends DrawBase {
	kind: "ellipse";
	width: number;
	height: number;
}

/** A square bracket drawn along the edges of its box, opening left. */
export interface BracketObject extends DrawBase {
	kind: "bracket";
	width: number;
	height: number;
}

/** Objects drawn through a point list. */
export type PathObject =
	| PenObject
	| ArrowObject
	| PolylineObject
	| ElbowObject
	| ArcTextObject
	| CurveObject;

export type DrawObject =
	| PathObject
	| BoxObject
	| TextObject
	| PolygonObject
	| EllipseObject
	| BracketObject
	| HighlightBoxObject
	| HighlightLineObject
	| BadgeObject
	| StampObject
	| EmojiObject
	| MagnifierObject;

/** What a press on the image does. Every object kind is a tool that draws that object; the eraser takes objects back off. */
export type EditorTool =
	| "select"
	| DrawObject["kind"]
	| "eraser"
	/** Places a numbered badge without being one itself. */
	| "number"
	/** Lays the typed words over the image faintly, as text objects. */
	| "watermarkText"
	/** Inserts a picture faintly, as a watermark. */
	| "watermarkImage"
	/** Paints straight onto the pixels. */
	| "brush"
	/** Wipes pixels clear. */
	| "pixelEraser"
	/** Floods a run of colour. */
	| "fill";

/** Paint-order change of one object relative to the others. */
export type ObjectOrder = "backward" | "forward" | "back" | "front";

export interface Point {
	x: number;
	y: number;
}

/** A rectangle of the image, in image pixels. */
export interface CropRect {
	x: number;
	y: number;
	width: number;
	height: number;
}

/** A rectangular selection. */
export interface RectangleShape {
	kind: "rectangle";
	x: number;
	y: number;
	width: number;
	height: number;
}

/** An elliptical selection inside its axis-aligned box. */
export interface EllipseShape {
	kind: "ellipse";
	x: number;
	y: number;
	width: number;
	height: number;
}

/** A closed outline through x/y pairs; a freehand selection is one too. */
export interface PolygonShape {
	kind: "polygon";
	points: number[];
}

/** One chosen region of the image, whatever its outline. */
export type SelectionShape = RectangleShape | EllipseShape | PolygonShape;

/**
 * Everything an exported file contains, and so everything undo restores. View
 * state such as the selection or the zoom level lives in the session instead.
 */
export interface EditorState {
	/**
	 * Base bitmap, looked up in the session's bitmap store. A destructive edit
	 * mints a new id; editing a draw object keeps the one it started with.
	 */
	bitmapId: number;
	width: number;
	height: number;
	/** Draw objects, back to front. */
	objects: DrawObject[];
}
