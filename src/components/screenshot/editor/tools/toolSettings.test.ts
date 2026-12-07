import { describe, expect, it } from "vitest";
import type { ArrowObject, BlurObject, RectangleObject, TextObject } from "../model/types";
import { defaultSettings, settingsOf } from "./toolSettings";

const base = { id: "object", x: 10, y: 20, rotation: 0, color: "#ef4444", strokeWidth: 4 };

const text: TextObject = {
	...base,
	kind: "text",
	text: "Hello",
	fontSize: 32,
	fontFamily: "Lora, serif",
	fontWeight: "normal",
	fontStyle: "italic",
	textDecoration: "underline",
	textAlign: "center",
	backgroundColor: "#ffff00",
	width: 0,
	height: 0,
};

describe("tool settings", () => {
	it("scales the default stroke and label to the image", () => {
		const small = defaultSettings(400);
		const large = defaultSettings(3000);

		expect([small.strokeWidth, small.fontSize]).toEqual([4, 24]);
		expect([large.strokeWidth, large.fontSize]).toEqual([6, 50]);
		expect(small.fontFamily).toBe("Inter");
		expect(small.blurMode).toBe("mosaic");
	});

	it("leaves behind the stroke of a line and the box of a blur", () => {
		const arrow: ArrowObject = {
			...base,
			kind: "arrow",
			color: "#2563eb",
			strokeWidth: 9,
			points: [0, 0, 5, 5],
		};
		const box: RectangleObject = {
			...base,
			kind: "rectangle",
			strokeWidth: 2,
			width: 5,
			height: 5,
		};
		const blur: BlurObject = {
			...base,
			kind: "blur",
			width: 5,
			height: 5,
			mode: "blur",
			strength: 20,
		};

		expect(settingsOf(arrow)).toEqual({
			color: "#2563eb",
			strokeWidth: 9,
			shadow: false,
			arrowhead: "tip",
		});
		expect(settingsOf(box)).toEqual({
			color: "#ef4444",
			strokeWidth: 2,
			fill: null,
			shadow: false,
			cornerRadius: 0,
		});
		expect(settingsOf(blur)).toEqual({ blurMode: "blur", blurStrength: 20 });
	});

	it("leaves behind the whole look of a text, its background included", () => {
		expect(settingsOf(text)).toEqual({
			color: "#ef4444",
			text: "Hello",
			fontSize: 32,
			fontFamily: "Lora, serif",
			fontWeight: "normal",
			fontStyle: "italic",
			textDecoration: "underline",
			textAlign: "center",
			textBackground: "#ffff00",
			textShape: "square",
		});
	});

	it("carries a curved text's words and face, and an oval box's shape", () => {
		const curved = settingsOf({
			id: "c",
			kind: "arcText",
			x: 0,
			y: 0,
			rotation: 0,
			color: "#111827",
			strokeWidth: 0,
			text: "Bent",
			fontSize: 28,
			fontFamily: "Oswald",
			fontWeight: "bold",
			fontStyle: "normal",
			points: [0, 0, 120, 40],
		});
		expect(curved).toEqual({
			color: "#111827",
			text: "Bent",
			fontSize: 28,
			fontFamily: "Oswald",
			fontWeight: "bold",
			fontStyle: "normal",
		});

		const oval = { ...text, shape: "oval" as const };
		expect(settingsOf(oval)).toMatchObject({ textShape: "oval" });
	});

	it("carries a filled shape's paint, shadow and corner roundness, and an arrow's heads", () => {
		const filled = settingsOf({
			id: "r",
			kind: "rectangle",
			x: 0,
			y: 0,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			fill: "#22d3ee",
			shadow: true,
			cornerRadius: 12,
			width: 40,
			height: 20,
		});
		expect(filled).toEqual({
			color: "#ef4444",
			strokeWidth: 4,
			fill: "#22d3ee",
			shadow: true,
			cornerRadius: 12,
		});

		const arrow = settingsOf({
			id: "a",
			kind: "arrow",
			x: 0,
			y: 0,
			rotation: 0,
			color: "#ef4444",
			strokeWidth: 4,
			shadow: true,
			arrowhead: "both",
			points: [0, 0, 10, 10],
		});
		expect(arrow).toMatchObject({ arrowhead: "both", shadow: true });

		// An outline-only object carries no paint to fill with.
		expect(
			settingsOf({
				id: "p",
				kind: "pen",
				x: 0,
				y: 0,
				rotation: 0,
				color: "#000000",
				strokeWidth: 2,
				points: [0, 0],
			}),
		).not.toHaveProperty("fill");
	});

	it("has nothing to carry over from a redaction or an inserted picture", () => {
		expect(settingsOf({ ...base, kind: "redact", width: 5, height: 5 })).toBeNull();
		expect(
			settingsOf({ ...base, kind: "image", width: 5, height: 5, imageDataUrl: "x" }),
		).toBeNull();
	});
});
