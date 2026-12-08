import { describe, expect, it, vi } from "vitest";
import {
	extractBlocks,
	WindowsMediaOcrEngine,
	WindowsMediaOcrUnavailableError,
} from "./windowsMediaOcrEngine";

const SAMPLE_PNG = Buffer.from("png-bytes");

function payloadFixture(available = true) {
	return JSON.stringify({
		available,
		language: "en-US",
		width: 900,
		height: 240,
		lines: [
			{ text: "Cài đặt hệ thống", box: { x: 24, y: 16, width: 300, height: 24 } },
			{ text: "Phiên bản: 2.4.1", box: { x: 24, y: 54, width: 240, height: 24 } },
		],
	});
}

describe("WindowsMediaOcrEngine", () => {
	it("writes the image to a temp file and returns normalized line blocks", async () => {
		const runScript = vi.fn(async (_script: string) => ({
			stdout: payloadFixture(),
			stderr: "",
			exitCode: 0,
		}));
		const engine = new WindowsMediaOcrEngine({ runScript });

		const payload = await engine.recognize(SAMPLE_PNG);
		const blocks = payload.blocks as Array<{ text: string; box: { x: number } }>;
		expect(blocks).toHaveLength(2);
		expect(blocks[0].text).toBe("Cài đặt hệ thống");
		expect(blocks[0].box.x).toBe(24);

		const script = runScript.mock.calls[0]?.[0] as string;
		expect(script).toContain("[Windows.Media.Ocr.OcrEngine, Windows.Foundation");
		expect(script).not.toContain("vi-VN");
	});

	it("requests the configured language tag when provided", async () => {
		const runScript = vi.fn(async (_script: string) => ({
			stdout: payloadFixture(),
			stderr: "",
			exitCode: 0,
		}));
		const engine = new WindowsMediaOcrEngine({ runScript, languageTag: "vi-VN" });
		await engine.recognize(SAMPLE_PNG);
		const script = runScript.mock.calls[0]?.[0] as string;
		expect(script).toContain("$tag = 'vi-VN'");
	});

	it("throws a typed unavailable error when no recognizer exists", async () => {
		const engine = new WindowsMediaOcrEngine({
			runScript: async () => ({
				stdout: JSON.stringify({
					available: false,
					error: "no recognizer for the requested language",
				}),
				stderr: "",
				exitCode: 0,
			}),
		});
		await expect(engine.recognize(SAMPLE_PNG)).rejects.toBeInstanceOf(
			WindowsMediaOcrUnavailableError,
		);
	});

	it("surfaces stderr when PowerShell produces no stdout", async () => {
		const engine = new WindowsMediaOcrEngine({
			runScript: async () => ({ stdout: "", stderr: "boom", exitCode: 1 }),
		});
		await expect(engine.recognize(SAMPLE_PNG)).rejects.toThrow(/boom/);
	});
});

describe("extractBlocks", () => {
	it("drops lines without text or numeric boxes", () => {
		const blocks = extractBlocks({
			lines: [
				{ text: "ok", box: { x: 1, y: 2, width: 3, height: 4 } },
				{ text: "", box: { x: 1, y: 2, width: 3, height: 4 } },
				{ text: "no box" },
				{ box: { x: Number.NaN, y: 2, width: 3, height: 4 } },
			],
		});
		expect(blocks).toEqual([{ text: "ok", box: { x: 1, y: 2, width: 3, height: 4 } }]);
	});
});
