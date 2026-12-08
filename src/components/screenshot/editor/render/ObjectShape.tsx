import Konva from "konva";
import { Fragment, useEffect, useRef, useState } from "react";
import {
	Arrow,
	Image as CanvasImage,
	Circle,
	Group,
	Ellipse as KonvaEllipse,
	Line,
	Path,
	Rect,
	Text,
} from "react-konva";
import type {
	ArcTextObject,
	BlurObject,
	CurveObject,
	DrawObject,
	ImageObject,
	TextObject,
} from "../model/types";
import { DEFAULT_FONT_FAMILY } from "../tools/toolSettings";

/** Konva node name shared by every draw object, whatever its kind. */
export const OBJECT_NAME = "draw-object";

export interface ObjectShapeProps {
	object: DrawObject;
	/** The image as drawn underneath, which a blur or a mosaic reads from. */
	baseBitmap: ImageBitmap | undefined;
	/** Whether the object takes the pointer. Only the select tool picks and drags. */
	interactive: boolean;
	onSelect: (id: string) => void;
	onPlace: (id: string, x: number, y: number, rotation: number) => void;
	/** The object followed the pointer; the stage snaps it into place here. */
	onDragMove?: (event: Konva.KonvaEventObject<DragEvent>) => void;
	onDragEnd?: () => void;
	onEdit?: (id: string) => void;
}

/** The roundness a text box takes for its shape, in image pixels. */
const TEXT_BOX_RADIUS = 10;

/** The tail of a callout, drawn from the box's lower-left corner, as points of that box. */
const CALLOUT_TAIL = [6, 0, -14, 22, 24, 0] as const;

/**
 * Text laid along the arc its drag bent. The arc runs through the drag's two
 * ends and sags by a quarter of their distance; each character sits at its own
 * place on it, turned to follow the curve.
 */
function ArcTextShape({ object }: { object: ArcTextObject }) {
	const [x0, y0, x1, y1] = object.points;
	const chars = Array.from(object.text);
	if (chars.length === 0) return null;
	const measureCanvas = document.createElement("canvas");
	const context = measureCanvas.getContext("2d");
	if (!context) return null;
	context.font = `${object.fontStyle} ${object.fontWeight} ${object.fontSize}px ${object.fontFamily || DEFAULT_FONT_FAMILY}`;
	const widths = chars.map((char) => context.measureText(char).width);
	const total = widths.reduce((sum, width) => sum + width, 0);
	if (total === 0) return null;

	const chord = Math.max(1, Math.hypot(x1 - x0, y1 - y0));
	const bend = chord / 4;
	// The circle whose arc passes `bend` above the chord's middle: a standard
	// sagitta gives its radius, and the centre sits on the chord's normal there.
	const radius = (chord * chord) / (8 * bend) + bend / 2;
	const midX = (x0 + x1) / 2;
	const midY = (y0 + y1) / 2;
	const length = Math.max(1, chord);
	// The arc bulges to the drag's left, so a left-to-right drag curves it up.
	const centreX = midX + ((y1 - y0) / length) * (radius - bend);
	const centreY = midY - ((x1 - x0) / length) * (radius - bend);
	const startAngle = Math.atan2(y0 - centreY, x0 - centreX);
	const endAngle = Math.atan2(y1 - centreY, x1 - centreX);
	// Sweep the short way round from the first end to the second.
	let sweep = endAngle - startAngle;
	while (sweep > Math.PI) sweep -= 2 * Math.PI;
	while (sweep < -Math.PI) sweep += 2 * Math.PI;
	const arcLength = Math.abs(sweep) * radius;
	// Characters that would run past the arc shrink to fit it.
	const fit = Math.min(1, arcLength / total);
	let travelled = (arcLength - total * fit) / 2;
	const nodes = chars.map((char, index) => {
		travelled += (widths[index] * fit) / 2;
		const angle = startAngle + sweep * (travelled / arcLength);
		travelled += (widths[index] * fit) / 2;
		const tangent = angle + (sweep >= 0 ? Math.PI / 2 : -Math.PI / 2);
		return (
			<Text
				key={index}
				x={centreX + Math.cos(angle) * radius}
				y={centreY + Math.sin(angle) * radius}
				rotation={(tangent * 180) / Math.PI}
				offsetY={-object.fontSize * fit * 0.15}
				text={char}
				fontSize={object.fontSize * fit}
				fontFamily={object.fontFamily || DEFAULT_FONT_FAMILY}
				fontStyle={`${object.fontWeight} ${object.fontStyle}`}
				fill={object.color}
			/>
		);
	});
	return <Group>{nodes}</Group>;
}

/** The drop shadow a shape carries, as the Konva props that draw it. */
const SHADOW_PROPS = {
	shadowColor: "#000000",
	shadowOpacity: 0.45,
	shadowBlur: 8,
	shadowOffsetX: 6,
	shadowOffsetY: 6,
} as const;

/**
 * An arrow's shaft, with a head on each end the object asks for. Konva's Arrow
 * always points at the last point of its list, so a second head is the same
 * arrow with its points turned around.
 */
function ArrowShape({
	object,
	className,
}: {
	object: Extract<DrawObject, { kind: "arrow" }>;
	className: Record<string, unknown>;
}) {
	const heads =
		object.arrowhead === "both" ? ["tip", "tail"] : object.arrowhead === "none" ? [] : ["tip"];
	return (
		<>
			{heads.length === 0 && <Line {...className} />}
			{heads.map((head) => (
				<Fragment key={head}>
					<Arrow
						{...className}
						points={head === "tip" ? object.points : [...object.points].reverse()}
						fill={object.color}
						pointerLength={object.strokeWidth * 4}
						pointerWidth={object.strokeWidth * 4}
					/>
				</Fragment>
			))}
		</>
	);
}

/**
 * A curved arrow's head: a small triangle at one end of the shaft, pointing
 * the way the shaft leaves that end. `at` is the tip; `from` the control the
 * tangent reads through.
 */
function CurveArrowHead({
	at,
	from,
	color,
	strokeWidth,
}: {
	at: { x: number; y: number };
	from: { x: number; y: number };
	color: string;
	strokeWidth: number;
}) {
	const angle = Math.atan2(at.y - from.y, at.x - from.x);
	const size = Math.max(strokeWidth * 4, strokeWidth + 6);
	const spread = 0.45;
	const points = [
		at.x,
		at.y,
		at.x - size * Math.cos(angle - spread),
		at.y - size * Math.sin(angle - spread),
		at.x - size * Math.cos(angle + spread),
		at.y - size * Math.sin(angle + spread),
	];
	return <Line points={points} closed fill={color} stroke={color} strokeWidth={1} />;
}

/** A quadratic shaft with a head on each end the object asks for. */
function CurveShape({ object }: { object: CurveObject }) {
	const [x0, y0, cx, cy, x1, y1] = object.points;
	const className = {
		stroke: object.color,
		strokeWidth: object.strokeWidth,
		lineCap: "round" as const,
		hitStrokeWidth: Math.max(16, object.strokeWidth),
	};
	const heads =
		object.arrowhead === "none" ? [] : object.arrowhead === "both" ? ["start", "end"] : ["end"];
	return (
		<>
			<Path {...className} data={`M ${x0} ${y0} Q ${cx} ${cy} ${x1} ${y1}`} />
			{heads.includes("end") && (
				<CurveArrowHead
					at={{ x: x1, y: y1 }}
					from={{ x: cx, y: cy }}
					color={object.color}
					strokeWidth={object.strokeWidth}
				/>
			)}
			{heads.includes("start") && (
				<CurveArrowHead
					at={{ x: x0, y: y0 }}
					from={{ x: cx, y: cy }}
					color={object.color}
					strokeWidth={object.strokeWidth}
				/>
			)}
		</>
	);
}

/** The box a text needs: its own box, or the text's length and its lines, whichever is larger. */
function textBoxOf(object: TextObject) {
	const lines = object.text.split("\n");
	return {
		width: Math.max(
			object.width,
			...lines.map((line) => line.length * object.fontSize * 0.62 + 12),
			object.fontSize,
		),
		height: Math.max(object.height, lines.length * object.fontSize * 1.2 + 8),
	};
}

/** A blur filters a copy of the pixels that lie under it, so the result is the image, blurred, and nothing else. */
function BlurShape({
	object,
	baseBitmap,
}: {
	object: BlurObject;
	baseBitmap: ImageBitmap | undefined;
}) {
	const imageRef = useRef<Konva.Image>(null);
	const mosaic = object.mode === "mosaic";
	const strength = Math.max(2, object.strength);
	// The copy is cut out of the image by the object's place on it.
	const crop = {
		x: Math.max(0, object.x),
		y: Math.max(0, object.y),
		width: Math.max(1, object.width),
		height: Math.max(1, object.height),
	};
	// biome-ignore lint/correctness/useExhaustiveDependencies: the cache must also rebuild when the covered pixels or the filter change, which the body reads only through it
	useEffect(() => {
		const image = imageRef.current;
		if (!image || !baseBitmap) return;
		// Konva draws a filter only from a cache, and a cache holds the pixels the
		// object covered when it was built, so any change to what should show rebuilds it.
		image.clearCache();
		image.cache({ pixelRatio: 1 });
		image.getLayer()?.batchDraw();
	}, [baseBitmap, object.x, object.y, crop.width, crop.height, mosaic, strength]);

	return (
		<CanvasImage
			ref={imageRef}
			image={baseBitmap}
			width={crop.width}
			height={crop.height}
			crop={crop}
			filters={[mosaic ? Konva.Filters.Pixelate : Konva.Filters.Blur]}
			blurRadius={strength}
			pixelSize={strength}
		/>
	);
}

/**
 * A highlighter: the pixels under the shape blurred, then tinted with the
 * highlighter's colour. `crop` bounds the blur; `tint` is the translucent
 * shape the pen lays over it.
 */
function HighlightShape({
	baseBitmap,
	crop,
	tint,
}: {
	baseBitmap: ImageBitmap | undefined;
	crop: { x: number; y: number; width: number; height: number };
	tint: React.ReactNode;
}) {
	const imageRef = useRef<Konva.Image>(null);
	// biome-ignore lint/correctness/useExhaustiveDependencies: the cache must also rebuild when the covered pixels or the filter change, which the body reads only through it
	useEffect(() => {
		const image = imageRef.current;
		if (!image || !baseBitmap) return;
		image.clearCache();
		image.cache({ pixelRatio: 1 });
		image.getLayer()?.batchDraw();
	}, [baseBitmap, crop.x, crop.y, crop.width, crop.height]);
	if (!baseBitmap) return tint;
	return (
		<>
			<CanvasImage
				ref={imageRef}
				image={baseBitmap}
				width={crop.width}
				height={crop.height}
				crop={crop}
				filters={[Konva.Filters.Blur]}
				blurRadius={6}
			/>
			{tint}
		</>
	);
}

/** The tint the highlighter lays: the colour at less than half strength. */
const HIGHLIGHT_TINT = { fillOpacity: 0.4 } as const;

/** An inserted picture, decoded from its data URL. */
function InsertedImage({ object }: { object: ImageObject }) {
	const [bitmap, setBitmap] = useState<ImageBitmap | null>(null);
	useEffect(() => {
		let cancelled = false;
		let decoded: ImageBitmap | undefined;
		setBitmap(null);
		fetch(object.imageDataUrl)
			.then((response) => response.blob())
			.then((blob) => createImageBitmap(blob))
			.then((created) => {
				if (cancelled) created.close();
				else {
					decoded = created;
					setBitmap(created);
				}
			})
			.catch(() => {
				// A picture that no longer decodes draws nothing. Its place on the image remains.
			});
		return () => {
			cancelled = true;
			decoded?.close();
		};
	}, [object.imageDataUrl]);

	return <CanvasImage image={bitmap ?? undefined} width={object.width} height={object.height} />;
}

/**
 * One draw object on the image. Its node sits at the object's origin and turns
 * by its rotation, so what Konva reports after a drag is what the document
 * stores.
 */
export function ObjectShape({
	object,
	baseBitmap,
	interactive,
	onSelect,
	onPlace,
	onDragMove,
	onDragEnd,
	onEdit,
}: ObjectShapeProps) {
	const { id, color, strokeWidth } = object;
	const edit = () => {
		if (object.kind === "text") onEdit?.(id);
	};
	// Shadows need a filled or stroked shape underneath; a blur or a redaction carries none.
	const shadowed =
		object.shadow === true &&
		object.kind !== "blur" &&
		object.kind !== "redact" &&
		object.kind !== "text";

	let shape;
	if (object.kind === "text") {
		const box = textBoxOf(object);
		const boxed = object.backgroundColor !== "transparent";
		shape = (
			<>
				{boxed &&
					(object.shape === "oval" ? (
						<KonvaEllipse
							x={box.width / 2}
							y={box.height / 2}
							radiusX={box.width / 2}
							radiusY={box.height / 2}
							fill={object.backgroundColor}
						/>
					) : (
						<Rect
							width={box.width}
							height={box.height}
							fill={object.backgroundColor}
							cornerRadius={object.shape === "rounded" ? TEXT_BOX_RADIUS : 0}
						/>
					))}
				{boxed && object.border && object.shape !== "oval" && (
					<Rect
						width={box.width}
						height={box.height}
						stroke={object.border}
						strokeWidth={2}
						cornerRadius={object.shape === "rounded" ? TEXT_BOX_RADIUS : 0}
					/>
				)}
				{boxed && object.border && object.shape === "oval" && (
					<KonvaEllipse
						x={box.width / 2}
						y={box.height / 2}
						radiusX={box.width / 2}
						radiusY={box.height / 2}
						stroke={object.border}
						strokeWidth={2}
					/>
				)}
				{boxed && object.shape === "callout" && (
					// The balloon's tail: a filled triangle hanging off the lower-left corner.
					<Line
						points={[...CALLOUT_TAIL]}
						closed
						fill={object.backgroundColor}
						stroke={object.backgroundColor}
						strokeWidth={1}
					/>
				)}
				<Text
					name="draw-text"
					text={object.text}
					fontSize={object.fontSize}
					fontFamily={object.fontFamily || DEFAULT_FONT_FAMILY}
					fontStyle={`${object.fontWeight} ${object.fontStyle}`}
					textDecoration={object.textDecoration}
					align={object.textAlign}
					width={box.width}
					height={box.height}
					padding={boxed ? 4 : 0}
					fill={color}
					lineHeight={1.2}
				/>
			</>
		);
	} else if (object.kind === "arcText") {
		shape = <ArcTextShape object={object} />;
	} else if (object.kind === "curve") {
		shape = <CurveShape object={object} />;
	} else if (object.kind === "highlightBox") {
		shape = (
			<HighlightShape
				baseBitmap={baseBitmap}
				crop={{
					x: Math.max(0, object.x),
					y: Math.max(0, object.y),
					width: Math.max(1, object.width),
					height: Math.max(1, object.height),
				}}
				tint={
					<Rect
						width={object.width}
						height={object.height}
						fill={object.color}
						{...HIGHLIGHT_TINT}
					/>
				}
			/>
		);
	} else if (object.kind === "highlightLine") {
		// The blur runs under the stroke's whole bounding box; the tint only on the stroke.
		const left = Math.min(...object.points.filter((_, index) => index % 2 === 0));
		const right = Math.max(...object.points.filter((_, index) => index % 2 === 0));
		const top = Math.min(...object.points.filter((_, index) => index % 2 === 1));
		const bottom = Math.max(...object.points.filter((_, index) => index % 2 === 1));
		shape = (
			<HighlightShape
				baseBitmap={baseBitmap}
				crop={{
					x: Math.max(0, object.x + left - strokeWidth * 2),
					y: Math.max(0, object.y + top - strokeWidth * 2),
					width: right - left + strokeWidth * 4,
					height: bottom - top + strokeWidth * 4,
				}}
				tint={
					<Line
						points={object.points}
						stroke={object.color}
						strokeWidth={strokeWidth * 3}
						lineCap="round"
						lineJoin="round"
						opacity={0.4}
					/>
				}
			/>
		);
	} else if (object.kind === "badge") {
		shape = (
			<>
				<Circle radius={strokeWidth * 2} fill={object.color} />
				<Text
					text={String(object.value)}
					fontSize={strokeWidth * 2}
					fontStyle="bold"
					fontFamily={DEFAULT_FONT_FAMILY}
					fill="#ffffff"
					align="center"
					width={strokeWidth * 4}
					height={strokeWidth * 4}
					x={-strokeWidth * 2}
					y={-strokeWidth}
				/>
			</>
		);
	} else if (object.kind === "stamp") {
		shape = (
			<>
				<Rect
					width={object.width}
					height={object.height}
					stroke={color}
					strokeWidth={Math.max(2, strokeWidth)}
					cornerRadius={6}
				/>
				<Text
					text={object.text}
					fontSize={Math.max(12, object.height * 0.5)}
					fontStyle="bold"
					fontFamily={DEFAULT_FONT_FAMILY}
					fill={color}
					align="center"
					width={object.width}
					height={object.height}
					verticalAlign="middle"
				/>
			</>
		);
	} else if (object.kind === "emoji") {
		shape = (
			<Text
				text={object.char}
				fontSize={strokeWidth}
				fontFamily={DEFAULT_FONT_FAMILY}
				y={-strokeWidth / 2}
			/>
		);
	} else if (object.kind === "magnifier") {
		// The lens: the pixels under it at twice their size, cut to a circle with a rim.
		const radius = strokeWidth * 2;
		const scale = 2;
		shape = (
			<>
				<Group
					clipFunc={(context) => {
						context.arc(0, 0, radius, 0, 2 * Math.PI);
					}}
				>
					<CanvasImage
						image={baseBitmap}
						x={-object.x * scale}
						y={-object.y * scale}
						width={(baseBitmap?.width ?? 0) * scale}
						height={(baseBitmap?.height ?? 0) * scale}
					/>
				</Group>
				<Circle radius={radius} stroke={color} strokeWidth={Math.max(2, strokeWidth / 6)} />
			</>
		);
	} else if (object.kind === "image") {
		shape = <InsertedImage object={object} />;
	} else if (object.kind === "blur") {
		shape = <BlurShape object={object} baseBitmap={baseBitmap} />;
	} else if (object.kind === "redact") {
		shape = <Rect width={object.width} height={object.height} fill="#000000" />;
	} else if (object.kind === "rectangle") {
		shape = (
			<Rect
				width={object.width}
				height={object.height}
				stroke={color}
				strokeWidth={strokeWidth}
				fill={object.fill ?? undefined}
				cornerRadius={object.cornerRadius ?? 0}
				hitStrokeWidth={Math.max(16, strokeWidth)}
			/>
		);
	} else if (object.kind === "ellipse") {
		shape = (
			<KonvaEllipse
				x={object.width / 2}
				y={object.height / 2}
				radiusX={Math.abs(object.width / 2)}
				radiusY={Math.abs(object.height / 2)}
				stroke={color}
				strokeWidth={strokeWidth}
				fill={object.fill ?? undefined}
				hitStrokeWidth={Math.max(16, strokeWidth)}
			/>
		);
	} else if (object.kind === "bracket") {
		// A square bracket: in along the top, down the spine, and back out along the bottom.
		shape = (
			<Line
				points={[object.width, 0, 0, 0, 0, object.height, object.width, object.height]}
				stroke={color}
				strokeWidth={strokeWidth}
				lineCap="round"
				lineJoin="round"
				hitStrokeWidth={Math.max(16, strokeWidth)}
			/>
		);
	} else if (object.kind === "polygon" || object.kind === "polyline") {
		shape = (
			<Line
				points={object.points}
				closed={object.kind === "polygon"}
				stroke={color}
				strokeWidth={strokeWidth}
				fill={object.kind === "polygon" ? (object.fill ?? undefined) : undefined}
				lineCap="round"
				lineJoin="round"
				hitStrokeWidth={Math.max(16, strokeWidth)}
			/>
		);
	} else if (object.kind === "elbow") {
		shape =
			object.arrowhead === "both" ? (
				<>
					<Arrow
						points={object.points}
						stroke={color}
						strokeWidth={strokeWidth}
						lineCap="round"
						lineJoin="round"
						fill={color}
						pointerLength={strokeWidth * 4}
						pointerWidth={strokeWidth * 4}
						hitStrokeWidth={Math.max(16, strokeWidth)}
					/>
					<Arrow
						points={[...object.points].reverse()}
						stroke={color}
						strokeWidth={strokeWidth}
						lineCap="round"
						lineJoin="round"
						fill={color}
						pointerLength={strokeWidth * 4}
						pointerWidth={strokeWidth * 4}
						hitStrokeWidth={Math.max(16, strokeWidth)}
					/>
				</>
			) : (
				<Line
					points={object.points}
					stroke={color}
					strokeWidth={strokeWidth}
					lineCap="round"
					lineJoin="round"
					hitStrokeWidth={Math.max(16, strokeWidth)}
				/>
			);
	} else {
		const line = {
			points: object.points,
			stroke: color,
			strokeWidth,
			lineCap: "round" as const,
			lineJoin: "round" as const,
			hitStrokeWidth: Math.max(16, strokeWidth),
		};
		shape =
			object.kind === "arrow" ? (
				<ArrowShape object={object} className={line} />
			) : (
				<Line {...line} />
			);
	}

	return (
		<Group
			id={id}
			name={OBJECT_NAME}
			x={object.x}
			y={object.y}
			rotation={object.rotation}
			{...(shadowed ? SHADOW_PROPS : {})}
			{...(object.opacity !== undefined && object.opacity < 1 ? { opacity: object.opacity } : {})}
			listening={interactive}
			draggable={interactive}
			onClick={() => onSelect(id)}
			onTap={() => onSelect(id)}
			onDragStart={() => onSelect(id)}
			onDragMove={onDragMove}
			onDragEnd={(event) => {
				onDragMove?.(event);
				onPlace(id, event.target.x(), event.target.y(), object.rotation);
				onDragEnd?.();
			}}
			onDblClick={edit}
			onDblTap={edit}
		>
			{shape}
		</Group>
	);
}
