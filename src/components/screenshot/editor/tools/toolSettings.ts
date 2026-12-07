import { DEFAULT_TEXT_FONT_FAMILY } from "@/lib/textFonts";
import type { ArrowHead, BlurMode, DrawObject, TextShape } from "../model/types";

/**
 * The values the option bar shows for the tool in hand. They are the user's
 * working settings rather than part of the image: changing one draws nothing
 * and takes no undo step, and the next object of that kind takes them along.
 */
export interface ToolSettings {
	color: string;
	strokeWidth: number;
	/** The text the next text object is given. */
	text: string;
	fontSize: number;
	fontFamily: string;
	fontWeight: "normal" | "bold";
	fontStyle: "normal" | "italic";
	textDecoration: "none" | "underline";
	textAlign: "left" | "center" | "right";
	textBackground: string;
	/** The box behind the next text: sharp, rounded, oval, or a balloon with a tail. */
	textShape: TextShape;
	blurMode: BlurMode;
	blurStrength: number;
	/** Colour the next filled shape is painted with, or null for an outline. */
	fill: string | null;
	/** Whether the next shape carries a drop shadow. */
	shadow: boolean;
	/** How round the next drawn box's corners are. */
	cornerRadius: number;
	/** Which ends of the next arrow grow a head. */
	arrowhead: ArrowHead;
	/** The tint the next highlighter lays over the blur. */
	highlightColor: string;
	/** The number the next badge takes; it grows by one with every badge placed. */
	stampNext: number;
	/** The label the next stamp carries. */
	stampText: string;
	/** The emoji the emoji tool places. */
	emoji: string;
	/** How faint the next watermark is, 0 to 1. */
	watermarkOpacity: number;
	/** How much light the spotlight leaves outside the choice, 0 to 1. */
	spotlightLevel: number;
}

/** Shared so a rendered text and its measured width cannot drift apart. */
export const DEFAULT_FONT_FAMILY = DEFAULT_TEXT_FONT_FAMILY;

/** Defaults that follow the image's width, so a stroke or a label reads well on any capture. */
export function defaultSettings(imageWidth: number): ToolSettings {
	return {
		color: "#ef4444",
		strokeWidth: Math.max(4, Math.round(imageWidth / 500)),
		text: "",
		fontSize: Math.max(24, Math.round(imageWidth / 60)),
		fontFamily: DEFAULT_FONT_FAMILY,
		fontWeight: "bold",
		fontStyle: "normal",
		textDecoration: "none",
		textAlign: "left",
		textBackground: "transparent",
		textShape: "square",
		blurMode: "mosaic",
		blurStrength: 12,
		fill: null,
		shadow: false,
		cornerRadius: 0,
		arrowhead: "tip",
		highlightColor: "#facc15",
		stampNext: 1,
		stampText: "DRAFT",
		emoji: "😀",
		watermarkOpacity: 0.3,
		spotlightLevel: 0.6,
	};
}

/**
 * The settings an object leaves behind, which the next object of its kind
 * takes. Editing a picked object therefore changes what is drawn next. Kinds
 * with nothing to carry over, such as a redaction box, return null.
 */
export function settingsOf(object: DrawObject): Partial<ToolSettings> | null {
	switch (object.kind) {
		case "pen":
			return {
				color: object.color,
				strokeWidth: object.strokeWidth,
				shadow: object.shadow ?? false,
			};
		case "arrow":
			return {
				color: object.color,
				strokeWidth: object.strokeWidth,
				shadow: object.shadow ?? false,
				arrowhead: object.arrowhead ?? "tip",
			};
		case "rectangle":
			return {
				color: object.color,
				strokeWidth: object.strokeWidth,
				fill: object.fill ?? null,
				shadow: object.shadow ?? false,
				cornerRadius: object.cornerRadius ?? 0,
			};
		case "text":
			return {
				color: object.color,
				text: object.text,
				fontSize: object.fontSize,
				fontFamily: object.fontFamily,
				fontWeight: object.fontWeight,
				fontStyle: object.fontStyle,
				textDecoration: object.textDecoration,
				textAlign: object.textAlign,
				textBackground: object.backgroundColor,
				textShape: object.shape ?? "square",
			};
		case "arcText":
			return {
				color: object.color,
				text: object.text,
				fontSize: object.fontSize,
				fontFamily: object.fontFamily,
				fontWeight: object.fontWeight,
				fontStyle: object.fontStyle,
			};
		case "highlightBox":
		case "highlightLine":
			return { color: object.color, strokeWidth: object.strokeWidth };
		case "stamp":
			return { color: object.color, strokeWidth: object.strokeWidth, text: object.text };
		case "emoji":
			return { emoji: object.char, fontSize: object.strokeWidth };
		case "badge":
			return { fontSize: object.strokeWidth };
		case "magnifier":
			return { fontSize: object.strokeWidth * 2 };
		case "blur":
			return { blurMode: object.mode, blurStrength: object.strength };
		default:
			return null;
	}
}
