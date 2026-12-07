import {
	AlignCenter,
	AlignLeft,
	AlignRight,
	Bold,
	ChevronDown,
	ChevronsDown,
	ChevronsUp,
	ChevronUp,
	Cloudy,
	Copy,
	ImagePlus,
	Italic,
	PaintBucket,
	Trash2,
	Underline,
} from "lucide-react";
import { type ComponentType, type ReactNode, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Toggle } from "@/components/ui/toggle";
import { Tooltip } from "@/components/ui/tooltip";
import { useScopedT } from "@/contexts/I18nContext";
import { TEXT_FONT_FAMILIES } from "@/lib/textFonts";
import { isBoxObject } from "../model/geometry";
import type {
	ArrowHead,
	BlurMode,
	DrawObject,
	EditorTool,
	FontStyle,
	FontWeight,
	ObjectOrder,
	ObjectPatch,
	TextAlign,
	TextDecoration,
	TextShape,
} from "../model/types";
import { useEditor, useEditorSession } from "../session/sessionStore";
import { DRAW_TOOLS } from "../tools/drawTools";
import type { ToolSettings } from "../tools/toolSettings";
import styles from "./EditorShell.module.css";

/** Id of the field the text tool types into, which the stage focuses when a click on the image finds it empty. */
export const TEXT_INPUT_ID = "image-editor-text-input";

const ICON_TOGGLE = "h-7 w-7 p-0";
const ICON_BUTTON = "h-7 w-7";
const SWATCH = "h-7 w-7 shrink-0 cursor-pointer rounded-md border border-input bg-transparent p-0";
const TEXT_INPUT =
	"h-7 w-44 resize-none rounded-md border border-input bg-background px-2 py-1 text-sm text-foreground";

function Field({
	label,
	children,
	htmlFor,
}: {
	label: string;
	children: ReactNode;
	htmlFor?: string;
}) {
	return (
		<label className={styles.field} htmlFor={htmlFor}>
			<span className={styles.fieldLabel}>{label}</span>
			{children}
		</label>
	);
}

/**
 * A number the user may type. What is half typed stays out of the image until
 * the field is left, or Enter is pressed.
 */
function NumberField({
	label,
	value,
	onCommit,
	testId,
	min,
}: {
	label: string;
	value: number;
	onCommit: (value: number) => void;
	testId: string;
	min?: number;
}) {
	const shown = Math.round(value * 100) / 100;
	const [draft, setDraft] = useState(String(shown));
	// Follow the object when a drag or another control moved it.
	useEffect(() => setDraft(String(shown)), [shown]);
	const commit = () => {
		const next = Number(draft);
		if (draft.trim() !== "" && Number.isFinite(next) && next !== shown) onCommit(next);
		else setDraft(String(shown));
	};

	return (
		<Field label={label} htmlFor={testId}>
			<Input
				id={testId}
				data-testid={testId}
				className="h-7 w-16 px-2"
				inputMode="numeric"
				value={draft}
				min={min}
				onChange={(event) => setDraft(event.target.value)}
				onBlur={commit}
				onKeyDown={(event) => {
					if (event.key !== "Enter") return;
					event.preventDefault();
					commit();
					event.currentTarget.blur();
				}}
			/>
		</Field>
	);
}

function ColorField({
	label,
	value,
	onCommit,
	testId,
}: {
	label: string;
	value: string;
	onCommit: (color: string) => void;
	testId: string;
}) {
	return (
		<Field label={label} htmlFor={testId}>
			<input
				id={testId}
				data-testid={testId}
				className={SWATCH}
				type="color"
				value={value}
				onChange={(event) => onCommit(event.target.value)}
			/>
		</Field>
	);
}

/** The parts of a text's look that the font controls change. */
interface TextLook {
	color: string;
	fontSize: number;
	fontWeight: FontWeight;
	fontStyle: FontStyle;
	textDecoration: TextDecoration;
	textAlign: TextAlign;
	/** Colour behind the text; "transparent" draws no box. */
	background: string;
	/** The box behind the text: sharp, rounded, oval, or a balloon with a tail. */
	shape: TextShape;
	/** The face the text is set in, one of the families the app ships. */
	fontFamily: string;
}

const SHAPE_KEYS = {
	square: "optionBar.shapeSquare",
	rounded: "optionBar.shapeRounded",
	oval: "optionBar.shapeOval",
	callout: "optionBar.shapeCallout",
} as const;

/** The face the text is set in, which the picker lists from the families the app ships. */
function FontSelect({
	fontFamily,
	onChange,
}: {
	fontFamily: string;
	onChange: (family: string) => void;
}) {
	const t = useScopedT("imageEditor");
	return (
		<Field label={t("optionBar.font")} htmlFor="editor-option-font">
			<select
				id="editor-option-font"
				data-testid="editor-option-font"
				className="h-7 rounded-md border border-input bg-background px-1 text-sm text-foreground"
				aria-label={t("optionBar.font")}
				value={fontFamily}
				onChange={(event) => onChange(event.target.value)}
			>
				{TEXT_FONT_FAMILIES.map((family) => (
					<option key={family} value={family}>
						{family}
					</option>
				))}
			</select>
		</Field>
	);
}

function FontControls({
	look,
	onChange,
	testIdPrefix,
}: {
	look: TextLook;
	onChange: (patch: Partial<TextLook>) => void;
	testIdPrefix: string;
}) {
	const t = useScopedT("imageEditor");
	const backgroundOn = look.background !== "transparent";

	return (
		<>
			<ColorField
				label={t("optionBar.color")}
				value={look.color}
				onCommit={(color) => onChange({ color })}
				testId={`${testIdPrefix}-color`}
			/>
			<NumberField
				label={t("optionBar.fontSize")}
				value={look.fontSize}
				min={6}
				onCommit={(fontSize) => onChange({ fontSize })}
				testId={`${testIdPrefix}-font-size`}
			/>
			<span className={styles.controlGroup} role="group" aria-label={t("optionBar.style")}>
				<Tooltip content={t("optionBar.bold")}>
					<Toggle
						variant="outline"
						className={ICON_TOGGLE}
						aria-label={t("optionBar.bold")}
						pressed={look.fontWeight === "bold"}
						onPressedChange={(pressed) => onChange({ fontWeight: pressed ? "bold" : "normal" })}
					>
						<Bold />
					</Toggle>
				</Tooltip>
				<Tooltip content={t("optionBar.italic")}>
					<Toggle
						variant="outline"
						className={ICON_TOGGLE}
						aria-label={t("optionBar.italic")}
						pressed={look.fontStyle === "italic"}
						onPressedChange={(pressed) => onChange({ fontStyle: pressed ? "italic" : "normal" })}
					>
						<Italic />
					</Toggle>
				</Tooltip>
				<Tooltip content={t("optionBar.underline")}>
					<Toggle
						variant="outline"
						className={ICON_TOGGLE}
						aria-label={t("optionBar.underline")}
						pressed={look.textDecoration === "underline"}
						onPressedChange={(pressed) =>
							onChange({ textDecoration: pressed ? "underline" : "none" })
						}
					>
						<Underline />
					</Toggle>
				</Tooltip>
			</span>
			<span className={styles.controlGroup} role="group" aria-label={t("optionBar.align")}>
				{(
					[
						["left", AlignLeft, t("optionBar.alignLeft")],
						["center", AlignCenter, t("optionBar.alignCenter")],
						["right", AlignRight, t("optionBar.alignRight")],
					] as const
				).map(([align, Icon, label]) => (
					<Tooltip key={align} content={label}>
						<Toggle
							variant="outline"
							className={ICON_TOGGLE}
							aria-label={label}
							pressed={look.textAlign === align}
							onPressedChange={(pressed) => pressed && onChange({ textAlign: align })}
						>
							<Icon />
						</Toggle>
					</Tooltip>
				))}
			</span>
			<span className={styles.controlGroup} role="group" aria-label={t("optionBar.background")}>
				<Tooltip content={t("optionBar.background")}>
					<Toggle
						variant="outline"
						className={ICON_TOGGLE}
						aria-label={t("optionBar.background")}
						pressed={backgroundOn}
						onPressedChange={(pressed) =>
							onChange({ background: pressed ? "#ffffff" : "transparent" })
						}
					>
						<PaintBucket />
					</Toggle>
				</Tooltip>
				{backgroundOn && (
					<input
						aria-label={t("optionBar.backgroundColor")}
						className={SWATCH}
						type="color"
						value={look.background}
						onChange={(event) => onChange({ background: event.target.value })}
					/>
				)}
			</span>
			{backgroundOn && (
				<span className={styles.controlGroup} role="group" aria-label={t("optionBar.textBox")}>
					{(["square", "rounded", "oval", "callout"] as const).map((shape) => (
						<Toggle
							key={shape}
							variant="outline"
							size="sm"
							className="h-7"
							aria-label={t(SHAPE_KEYS[shape])}
							data-testid={`editor-text-shape-${shape}`}
							pressed={look.shape === shape}
							onPressedChange={(pressed) => pressed && onChange({ shape })}
						>
							{t(SHAPE_KEYS[shape])}
						</Toggle>
					))}
				</span>
			)}
			<FontSelect
				fontFamily={look.fontFamily}
				onChange={(fontFamily) => onChange({ fontFamily })}
			/>
		</>
	);
}

/**
 * The look a stroked shape shares: its colour and stroke, the paint behind it,
 * a drop shadow, the roundness of a drawn box's corners, and which ends of an
 * arrow grow a head. Whatever the object lacks, the bar does not show.
 */
function StrokeControls({
	color,
	strokeWidth,
	fill,
	shadow,
	cornerRadius,
	arrowhead,
	onChange,
	testIdPrefix,
}: {
	color: string;
	strokeWidth: number;
	fill?: string | null;
	shadow?: boolean;
	/** A drawn box may round its corners; a stroke or an arrow has none. */
	cornerRadius?: number;
	arrowhead?: ArrowHead;
	onChange: (patch: ObjectPatch) => void;
	testIdPrefix: string;
}) {
	const t = useScopedT("imageEditor");
	const filled = (fill ?? null) !== null;

	return (
		<span className={styles.controlGroup}>
			<ColorField
				label={t("optionBar.color")}
				value={color}
				onCommit={(color) => onChange({ color })}
				testId={`${testIdPrefix}-color`}
			/>
			<NumberField
				label={t("optionBar.strokeWidth")}
				value={strokeWidth}
				min={1}
				onCommit={(strokeWidth) => onChange({ strokeWidth })}
				testId={`${testIdPrefix}-stroke-width`}
			/>
			{fill !== undefined && (
				<span className={styles.controlGroup} role="group" aria-label={t("optionBar.fill")}>
					<Tooltip content={t("optionBar.fill")}>
						<Toggle
							variant="outline"
							className={ICON_TOGGLE}
							aria-label={t("optionBar.fill")}
							data-testid={`${testIdPrefix}-fill`}
							pressed={filled}
							onPressedChange={(pressed) => onChange({ fill: pressed ? "#ffffff" : null })}
						>
							<PaintBucket />
						</Toggle>
					</Tooltip>
					{filled && (
						<input
							aria-label={t("optionBar.fill")}
							className={SWATCH}
							type="color"
							value={fill ?? "#ffffff"}
							onChange={(event) => onChange({ fill: event.target.value })}
						/>
					)}
				</span>
			)}
			{shadow !== undefined && (
				<Tooltip content={t("optionBar.shadow")}>
					<Toggle
						variant="outline"
						className={ICON_TOGGLE}
						aria-label={t("optionBar.shadow")}
						data-testid={`${testIdPrefix}-shadow`}
						pressed={shadow}
						onPressedChange={(pressed) => onChange({ shadow: pressed })}
					>
						<Cloudy />
					</Toggle>
				</Tooltip>
			)}
			{cornerRadius !== undefined && (
				<NumberField
					label={t("optionBar.cornerRadius")}
					value={cornerRadius}
					min={0}
					onCommit={(cornerRadius) => onChange({ cornerRadius })}
					testId={`${testIdPrefix}-corner-radius`}
				/>
			)}
			{arrowhead !== undefined && (
				<span className={styles.controlGroup} role="group" aria-label={t("optionBar.arrowhead")}>
					{(["none", "tip", "both"] as const).map((value) => (
						<Toggle
							key={value}
							variant="outline"
							size="sm"
							className="h-7"
							aria-label={t(`optionBar.arrow${value[0].toUpperCase()}${value.slice(1)}`)}
							data-testid={`${testIdPrefix}-arrowhead-${value}`}
							pressed={arrowhead === value}
							onPressedChange={(pressed) => pressed && onChange({ arrowhead: value })}
						>
							{t(`optionBar.arrow${value[0].toUpperCase()}${value.slice(1)}`)}
						</Toggle>
					))}
				</span>
			)}
		</span>
	);
}

function BlurControls({
	mode,
	strength,
	onChange,
}: {
	mode: BlurMode;
	strength: number;
	onChange: (patch: { mode?: BlurMode; strength?: number }) => void;
}) {
	const t = useScopedT("imageEditor");

	return (
		<span className={styles.controlGroup}>
			<span className={styles.controlGroup} role="group" aria-label={t("optionBar.blurMode")}>
				{(["blur", "mosaic"] as const).map((value) => (
					<Toggle
						key={value}
						variant="outline"
						size="sm"
						className="h-7"
						pressed={mode === value}
						onPressedChange={(pressed) => pressed && onChange({ mode: value })}
					>
						{t(`optionBar.${value}`)}
					</Toggle>
				))}
			</span>
			<NumberField
				label={t("optionBar.strength")}
				value={strength}
				min={2}
				onCommit={(strength) => onChange({ strength })}
				testId="editor-option-strength"
			/>
		</span>
	);
}

/** The image tool: choosing it opens the picker at once, and the button brings the picker back. */
function ImageOption({ watermarkOpacity }: { watermarkOpacity?: number } = {}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const inputRef = useRef<HTMLInputElement>(null);
	useEffect(() => inputRef.current?.click(), []);

	const insert = async (input: HTMLInputElement) => {
		const [file] = input.files ?? [];
		// Cleared so that picking the same picture a second time is still a change.
		input.value = "";
		if (!file) return;
		try {
			await session.insertImage(
				file,
				watermarkOpacity !== undefined ? { opacity: watermarkOpacity } : {},
			);
		} catch {
			session.setError(t("error.image"));
		}
	};

	return (
		<span className={styles.controlGroup}>
			<input
				ref={inputRef}
				type="file"
				accept="image/*"
				hidden
				data-testid={
					watermarkOpacity === undefined ? "editor-image-input" : "editor-watermark-input"
				}
				onChange={(event) => void insert(event.currentTarget)}
			/>
			<Button variant="outline" size="sm" onClick={() => inputRef.current?.click()}>
				<ImagePlus />
				{watermarkOpacity === undefined
					? t("optionBar.chooseImage")
					: t("optionBar.chooseWatermark")}
			</Button>
			<OpacityControl
				value={watermarkOpacity ?? 1}
				onChange={(opacity) => setSettingsOpacity(session, opacity)}
			/>
		</span>
	);
}

/** Writes the watermark opacity the next picture takes, as a whole percent. */
function setSettingsOpacity(session: ReturnType<typeof useEditorSession>, percent: number): void {
	session.setSettings({ watermarkOpacity: Math.max(0, Math.min(1, percent / 100)) });
}

/** The watermark's strength, shown and set as whole percent. */
function OpacityControl({
	value,
	onChange,
	testId = "editor-option-opacity",
}: {
	value: number;
	onChange: (percent: number) => void;
	testId?: string;
}) {
	const t = useScopedT("imageEditor");
	return (
		<NumberField
			label={t("optionBar.opacity")}
			value={Math.round(value * 100)}
			onCommit={(percent) => onChange(percent)}
			testId={testId}
		/>
	);
}

/** What the next object drawn with the tool takes with it. The eraser has nothing to draw with. */
function ToolOptions({
	tool,
	settings,
}: {
	tool: Exclude<EditorTool, "select">;
	settings: ToolSettings;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const set = (patch: Partial<ToolSettings>) => session.setSettings(patch);

	switch (tool) {
		case "pen":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					shadow={settings.shadow}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "rectangle":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					fill={settings.fill}
					shadow={settings.shadow}
					cornerRadius={settings.cornerRadius}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "arrow":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					shadow={settings.shadow}
					arrowhead={settings.arrowhead}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "ellipse":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					fill={settings.fill}
					shadow={settings.shadow}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "polygon":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					fill={settings.fill}
					shadow={settings.shadow}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "polyline":
		case "bracket":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					shadow={settings.shadow}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "curve":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					shadow={settings.shadow}
					arrowhead={settings.arrowhead}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "highlightBox":
		case "highlightLine":
			return (
				<span className={styles.controlGroup}>
					<ColorField
						label={t("optionBar.highlight")}
						value={settings.highlightColor}
						onCommit={(highlightColor) => set({ highlightColor })}
						testId="editor-option-highlight-color"
					/>
					{tool === "highlightLine" && (
						<NumberField
							label={t("optionBar.strokeWidth")}
							value={settings.strokeWidth}
							min={1}
							onCommit={(strokeWidth) => set({ strokeWidth })}
							testId="editor-option-stroke-width"
						/>
					)}
				</span>
			);
		case "number":
			return (
				<span className={styles.controlGroup}>
					<ColorField
						label={t("optionBar.color")}
						value={settings.color}
						onCommit={(color) => set({ color })}
						testId="editor-option-color"
					/>
					<NumberField
						label={t("optionBar.nextNumber")}
						value={settings.stampNext}
						min={1}
						onCommit={(stampNext) => set({ stampNext })}
						testId="editor-option-next-number"
					/>
				</span>
			);
		case "stamp":
			return (
				<span className={styles.controlGroup}>
					<ColorField
						label={t("optionBar.color")}
						value={settings.color}
						onCommit={(color) => set({ color })}
						testId="editor-option-color"
					/>
					<textarea
						data-testid="editor-option-stamp-text"
						className={TEXT_INPUT}
						rows={1}
						aria-label={t("optionBar.stampText")}
						value={settings.stampText}
						onChange={(event) => set({ stampText: event.target.value })}
					/>
				</span>
			);
		case "emoji":
			return (
				<span className={styles.controlGroup}>
					<textarea
						data-testid="editor-option-emoji"
						className={TEXT_INPUT}
						rows={1}
						maxLength={8}
						aria-label={t("optionBar.emoji")}
						value={settings.emoji}
						onChange={(event) => set({ emoji: event.target.value })}
					/>
					<NumberField
						label={t("optionBar.fontSize")}
						value={settings.fontSize}
						min={8}
						onCommit={(fontSize) => set({ fontSize })}
						testId="editor-option-font-size"
					/>
				</span>
			);
		case "watermarkText":
			return (
				<span className={styles.controlGroup}>
					<textarea
						data-testid="editor-option-watermark-text"
						className={TEXT_INPUT}
						rows={1}
						aria-label={t("optionBar.text")}
						value={settings.text}
						onChange={(event) => set({ text: event.target.value })}
					/>
					<OpacityControl
						value={settings.watermarkOpacity}
						onChange={(percent) => setSettingsOpacity(session, percent)}
					/>
				</span>
			);
		case "watermarkImage":
			return <ImageOption watermarkOpacity={settings.watermarkOpacity} />;
		case "magnifier":
			return (
				<span className={styles.controlGroup}>
					<ColorField
						label={t("optionBar.color")}
						value={settings.color}
						onCommit={(color) => set({ color })}
						testId="editor-option-color"
					/>
					<NumberField
						label={t("optionBar.fontSize")}
						value={settings.fontSize}
						min={16}
						onCommit={(fontSize) => set({ fontSize })}
						testId="editor-option-font-size"
					/>
				</span>
			);
		case "elbow":
			return (
				<StrokeControls
					color={settings.color}
					strokeWidth={settings.strokeWidth}
					shadow={settings.shadow}
					arrowhead={settings.arrowhead}
					onChange={set}
					testIdPrefix="editor-option"
				/>
			);
		case "text":
			return (
				<>
					<textarea
						id={TEXT_INPUT_ID}
						data-testid="editor-option-text"
						className={TEXT_INPUT}
						rows={1}
						aria-label={t("optionBar.text")}
						value={settings.text}
						onChange={(event) => set({ text: event.target.value })}
					/>
					<FontControls
						look={{
							color: settings.color,
							fontSize: settings.fontSize,
							fontWeight: settings.fontWeight,
							fontStyle: settings.fontStyle,
							textDecoration: settings.textDecoration,
							textAlign: settings.textAlign,
							background: settings.textBackground,
							shape: settings.textShape,
							fontFamily: settings.fontFamily,
						}}
						onChange={(patch) => {
							const { background, shape, fontFamily, ...rest } = patch;
							set({
								...rest,
								...(background === undefined ? {} : { textBackground: background }),
								...(shape === undefined ? {} : { textShape: shape }),
								...(fontFamily === undefined ? {} : { fontFamily }),
							});
						}}
						testIdPrefix="editor-option"
					/>
				</>
			);
		case "image":
			return <ImageOption />;
		case "blur":
			return (
				<BlurControls
					mode={settings.blurMode}
					strength={settings.blurStrength}
					onChange={(patch) => set({ blurMode: patch.mode, blurStrength: patch.strength })}
				/>
			);
		default:
			return null;
	}
}

const ORDER_ICONS: Record<ObjectOrder, ComponentType> = {
	back: ChevronsDown,
	backward: ChevronDown,
	forward: ChevronUp,
	front: ChevronsUp,
};

const ORDER_LABELS: Record<ObjectOrder, string> = {
	back: "optionBar.toBack",
	backward: "optionBar.backward",
	forward: "optionBar.forward",
	front: "optionBar.toFront",
};

/** The picked object's own properties. A change lands on the object at once, and becomes what is drawn next. */
function ObjectOptions({
	object,
	index,
	count,
}: {
	object: DrawObject;
	/** Its place in the paint order, which starts at the back. */
	index: number;
	count: number;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const apply = (patch: ObjectPatch, coalesceKey?: string) =>
		session.applyObject(object.id, patch, coalesceKey);
	const sized = isBoxObject(object) && object.kind !== "image";

	let look: ReactNode = null;
	if (object.kind === "text") {
		look = (
			<>
				<textarea
					data-testid="editor-object-text"
					className={TEXT_INPUT}
					rows={1}
					aria-label={t("optionBar.text")}
					value={object.text}
					onChange={(event) => apply({ text: event.target.value }, `text:${object.id}`)}
				/>
				<FontControls
					look={{
						color: object.color,
						fontSize: object.fontSize,
						fontWeight: object.fontWeight,
						fontStyle: object.fontStyle,
						textDecoration: object.textDecoration,
						textAlign: object.textAlign,
						background: object.backgroundColor,
						shape: object.shape ?? "square",
						fontFamily: object.fontFamily,
					}}
					onChange={(patch) => {
						const { background, shape, fontFamily, ...rest } = patch;
						apply({
							...rest,
							...(background === undefined ? {} : { backgroundColor: background }),
							...(shape === undefined ? {} : { shape }),
							...(fontFamily === undefined ? {} : { fontFamily }),
						});
					}}
					testIdPrefix="editor-object"
				/>
			</>
		);
	} else if (object.kind === "pen" || object.kind === "arrow" || object.kind === "rectangle") {
		look = (
			<StrokeControls
				color={object.color}
				strokeWidth={object.strokeWidth}
				fill={object.kind === "rectangle" ? (object.fill ?? null) : undefined}
				shadow={object.shadow ?? false}
				cornerRadius={object.kind === "rectangle" ? (object.cornerRadius ?? 0) : undefined}
				arrowhead={object.kind === "arrow" ? (object.arrowhead ?? "tip") : undefined}
				onChange={(patch) => apply(patch)}
				testIdPrefix="editor-object"
			/>
		);
	} else if (object.kind === "ellipse" || object.kind === "polygon") {
		look = (
			<StrokeControls
				color={object.color}
				strokeWidth={object.strokeWidth}
				fill={object.fill ?? null}
				shadow={object.shadow ?? false}
				onChange={(patch) => apply(patch)}
				testIdPrefix="editor-object"
			/>
		);
	} else if (object.kind === "polyline" || object.kind === "elbow" || object.kind === "bracket") {
		look = (
			<StrokeControls
				color={object.color}
				strokeWidth={object.strokeWidth}
				shadow={object.shadow ?? false}
				arrowhead={object.kind === "elbow" ? (object.arrowhead ?? "tip") : undefined}
				onChange={(patch) => apply(patch)}
				testIdPrefix="editor-object"
			/>
		);
	} else if (object.kind === "curve") {
		look = (
			<StrokeControls
				color={object.color}
				strokeWidth={object.strokeWidth}
				shadow={object.shadow ?? false}
				arrowhead={object.arrowhead ?? "none"}
				onChange={(patch) => apply(patch)}
				testIdPrefix="editor-object"
			/>
		);
	} else if (object.kind === "highlightBox" || object.kind === "highlightLine") {
		look = (
			<ColorField
				label={t("optionBar.highlight")}
				value={object.color}
				onCommit={(color) => apply({ color })}
				testId="editor-object-highlight-color"
			/>
		);
	} else if (object.kind === "badge") {
		look = (
			<>
				<ColorField
					label={t("optionBar.color")}
					value={object.color}
					onCommit={(color) => apply({ color })}
					testId="editor-object-color"
				/>
				<NumberField
					label={t("optionBar.number")}
					value={object.value}
					min={1}
					onCommit={(value) => apply({ value })}
					testId="editor-object-number"
				/>
			</>
		);
	} else if (object.kind === "stamp") {
		look = (
			<>
				<ColorField
					label={t("optionBar.color")}
					value={object.color}
					onCommit={(color) => apply({ color })}
					testId="editor-object-color"
				/>
				<textarea
					data-testid="editor-object-stamp-text"
					className={TEXT_INPUT}
					rows={1}
					aria-label={t("optionBar.stampText")}
					value={object.text}
					onChange={(event) => apply({ text: event.target.value }, `stamp:${object.id}`)}
				/>
			</>
		);
	} else if (object.kind === "emoji") {
		look = (
			<textarea
				data-testid="editor-object-emoji"
				className={TEXT_INPUT}
				rows={1}
				maxLength={8}
				aria-label={t("optionBar.emoji")}
				value={object.char}
				onChange={(event) => apply({ char: event.target.value }, `emoji:${object.id}`)}
			/>
		);
	} else if (object.kind === "blur") {
		look = (
			<BlurControls
				mode={object.mode}
				strength={object.strength}
				onChange={(patch) =>
					apply({ mode: patch.mode, strength: patch.strength }, `blur:${object.id}`)
				}
			/>
		);
	}

	return (
		<>
			<span className={styles.controlGroup}>
				<NumberField
					label={t("optionBar.x")}
					value={object.x}
					onCommit={(x) => apply({ x })}
					testId="editor-object-x"
				/>
				<NumberField
					label={t("optionBar.y")}
					value={object.y}
					onCommit={(y) => apply({ y })}
					testId="editor-object-y"
				/>
				<NumberField
					label={t("optionBar.rotation")}
					value={object.rotation}
					onCommit={(rotation) => apply({ rotation })}
					testId="editor-object-rotation"
				/>
				{sized && (
					<>
						<NumberField
							label={t("optionBar.width")}
							value={object.width}
							min={1}
							onCommit={(width) => apply({ width })}
							testId="editor-object-width"
						/>
						<NumberField
							label={t("optionBar.height")}
							value={object.height}
							min={1}
							onCommit={(height) => apply({ height })}
							testId="editor-object-height"
						/>
					</>
				)}
			</span>
			{look && <span className={styles.controlGroup}>{look}</span>}
			<span className={styles.controlGroup} role="group" aria-label={t("optionBar.actions")}>
				<Tooltip content={t("optionBar.duplicate")}>
					<Button
						variant="ghost"
						size="icon"
						className={ICON_BUTTON}
						aria-label={t("optionBar.duplicate")}
						data-testid="editor-object-duplicate"
						onClick={() => session.duplicateObject(object.id)}
					>
						<Copy />
					</Button>
				</Tooltip>
				{(["back", "backward", "forward", "front"] as const).map((direction) => {
					const label = t(ORDER_LABELS[direction]);
					const Icon = ORDER_ICONS[direction];
					const atEnd =
						direction === "back" || direction === "backward" ? index === 0 : index === count - 1;
					return (
						<Tooltip key={direction} content={label}>
							<Button
								variant="ghost"
								size="icon"
								className={ICON_BUTTON}
								aria-label={label}
								data-testid={`editor-object-${direction}`}
								disabled={atEnd}
								onClick={() => session.reorderObject(object.id, direction)}
							>
								<Icon />
							</Button>
						</Tooltip>
					);
				})}
				<Tooltip content={t("optionBar.delete")}>
					<Button
						variant="ghost"
						size="icon"
						className={ICON_BUTTON}
						aria-label={t("optionBar.delete")}
						data-testid="editor-object-delete"
						onClick={() => session.deleteObject(object.id)}
					>
						<Trash2 />
					</Button>
				</Tooltip>
			</span>
		</>
	);
}

/**
 * The bar under the toolbar: what the tool in hand draws, or, while an object
 * is picked, that object's own properties. At the end it says what to do.
 */
export function OptionBar() {
	const t = useScopedT("imageEditor");
	const tool = useEditor((snapshot) => snapshot.tool);
	const settings = useEditor((snapshot) => snapshot.settings);
	const selected = useEditor((snapshot) =>
		snapshot.tool === "select" && snapshot.selectedObjectId
			? (snapshot.history.present.objects.find(
					(object) => object.id === snapshot.selectedObjectId,
				) ?? null)
			: null,
	);
	const index = useEditor((snapshot) =>
		snapshot.history.present.objects.findIndex((object) => object.id === snapshot.selectedObjectId),
	);
	const count = useEditor((snapshot) => snapshot.history.present.objects.length);
	const current = DRAW_TOOLS.find((entry) => entry.id === tool) ?? DRAW_TOOLS[0];

	return (
		<div
			className={`${styles.bar} ${styles.optionBar}`}
			role="toolbar"
			aria-label={t("optionBar.label")}
		>
			{selected ? (
				<ObjectOptions object={selected} index={index} count={count} />
			) : tool === "select" ? null : (
				<ToolOptions tool={tool} settings={settings} />
			)}
			<p className={styles.hint}>{t(`hint.${current.id}`)}</p>
		</div>
	);
}
