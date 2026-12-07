import type { BlurMode, DrawObject } from "../model/types";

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
	blurMode: BlurMode;
	blurStrength: number;
}

/** Shared so a rendered text and its measured width cannot drift apart. */
export const DEFAULT_FONT_FAMILY = "Arial, sans-serif";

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
		blurMode: "mosaic",
		blurStrength: 12,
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
		case "arrow":
		case "rectangle":
			return { color: object.color, strokeWidth: object.strokeWidth };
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
			};
		case "blur":
			return { blurMode: object.mode, blurStrength: object.strength };
		default:
			return null;
	}
}
