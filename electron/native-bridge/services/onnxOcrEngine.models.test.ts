// @vitest-environment node
// The jsdom realm's typed arrays fail onnxruntime-node's instanceof checks,
// so this integration test runs in the plain Node environment.

import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { PNG } from "pngjs";
import { describe, expect, it } from "vitest";
import { LocalOnnxOcrEngine } from "./onnxOcrEngine";

// Integration test against the real PP-OCR ONNX models. Skipped unless
// `onnx-ocr-assets/` has been populated (npm run ocr:onnx:fetch).
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const MODELS_DIR = path.join(ROOT, "onnx-ocr-assets");
const FIXTURE = path.join(
	path.dirname(fileURLToPath(import.meta.url)),
	"fixtures/vi-screenshot.png",
);
const modelsAvailable = ["det.onnx", "cls.onnx", "rec.onnx", "dict.txt"].every((file) =>
	existsSync(path.join(MODELS_DIR, file)),
);

function blankPng(width: number, height: number): Buffer {
	const png = new PNG({ width, height });
	for (let i = 0; i < width * height; i++) {
		png.data[i * 4] = 255;
		png.data[i * 4 + 1] = 255;
		png.data[i * 4 + 2] = 255;
		png.data[i * 4 + 3] = 255;
	}
	return PNG.sync.write(png);
}

describe.skipIf(!modelsAvailable)("LocalOnnxOcrEngine with bundled models", () => {
	it("loads all three sessions and reports ready", async () => {
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => MODELS_DIR,
		});
		try {
			await engine.prewarm();
			expect(await engine.isReady()).toBe(true);
		} finally {
			await engine.dispose();
		}
	});

	it("returns an empty block list for a blank image", async () => {
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => MODELS_DIR,
		});
		try {
			const payload = await engine.recognize(blankPng(400, 200));
			expect(payload.blocks).toEqual([]);
		} finally {
			await engine.dispose();
		}
	});

	it("recognizes Vietnamese text from the checked-in fixture screenshot", async () => {
		const png = readFileSync(FIXTURE);
		const image = PNG.sync.read(png);
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => MODELS_DIR,
		});
		try {
			const payload = await engine.recognize(png);
			expect(payload.blocks.length).toBeGreaterThan(0);
			for (const block of payload.blocks) {
				expect(block.text.length).toBeGreaterThan(0);
				expect(block.confidence).toBeGreaterThan(0.3);
				expect(block.box.width).toBeLessThanOrEqual(image.width);
				expect(block.box.height).toBeLessThanOrEqual(image.height);
			}
			const joined = payload.blocks.map((block) => block.text).join("\n");
			expect(joined).toContain("Việt");
		} finally {
			await engine.dispose();
		}
	}, 60_000);
});
