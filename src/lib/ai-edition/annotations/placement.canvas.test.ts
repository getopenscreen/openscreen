import { afterAll, describe, expect, it, vi } from "vitest";
import type { AxcutAnnotationRegion } from "@/lib/ai-edition/schema";
import { fitTextBox, measureTextBlock } from "./placement";

const style = {
	fontSize: 100,
	fontFamily: "Inter",
	fontWeight: "bold",
	fontStyle: "normal",
} as AxcutAnnotationRegion["style"];

// Reproduce the discrepancy between the advance and ink bounds of a shaped run.
const context = {
	font: "",
	textAlign: "start",
	measureText(text: string) {
		const arabic = this.font.includes("Vazirmatn");
		return {
			width: text ? (arabic ? 525 : 550) : 0,
			fontBoundingBoxAscent: arabic ? 103 : 97,
			fontBoundingBoxDescent: arabic ? 54 : 24,
			actualBoundingBoxAscent: text ? 118 : 0,
			actualBoundingBoxDescent: text ? 60 : 0,
			actualBoundingBoxLeft: text ? 7 : 0,
			actualBoundingBoxRight: text ? 530 : 0,
		};
	},
};

vi.stubGlobal(
	"OffscreenCanvas",
	class {
		getContext() {
			return context;
		}
	},
);
afterAll(() => vi.unstubAllGlobals());

describe("canvas annotation measurement", () => {
	it("measures Arabic and mixed runs in Vazirmatn and reserves space for overhang, marks and blank lines", () => {
		const text = "مَرْحَبًا OpenScreen!\r\n\r\nالسلام";
		const block = measureTextBlock(text, style);
		expect(context.font).toBe('bold 100px "Vazirmatn"');
		expect(block).toEqual({ width: 537, height: 516 });
		const region = {
			content: text,
			style,
			position: { x: 50, y: 50 },
			size: { width: 0, height: 0 },
		} as AxcutAnnotationRegion;
		const box = fitTextBox(region, 16 / 9);
		expect((box.size.width * 1920) / 100).toBeCloseTo(602);
		expect((box.size.height * 1080) / 100).toBeCloseTo(548.5);
	});

	it("measures Arabic auto-captions with their selected family", () => {
		expect(measureTextBlock("?????", style, "auto-caption")).toEqual({ width: 550, height: 121 });
		expect(context.font).toBe('bold 100px "Inter"');
	});

	it("keeps the previous English font, advance and font line height", () => {
		expect(measureTextBlock("Hello world", style)).toEqual({ width: 550, height: 121 });
		expect(context.font).toBe('bold 100px "Inter"');
	});
});
