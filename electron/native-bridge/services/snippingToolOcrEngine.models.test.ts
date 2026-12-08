// @vitest-environment node
// End-to-end test against the locally installed Snipping Tool (oneocr.dll).
// Skipped when Snipping Tool is absent.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { PNG } from "pngjs";
import { describe, expect, it, vi } from "vitest";
import { LocalSnippingToolOcrEngine } from "./snippingToolOcrEngine";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const FIXTURE = path.join(
	path.dirname(fileURLToPath(import.meta.url)),
	"fixtures/vi-screenshot.png",
);

function snippingToolInstalled(): boolean {
	try {
		const out = execFileSync(
			"powershell.exe",
			["-NoProfile", "-Command", "(Get-AppxPackage -Name Microsoft.ScreenSketch) -ne $null"],
			{ timeout: 30_000, windowsHide: true },
		);
		return out.toString("utf8").trim().toLowerCase().endsWith("true");
	} catch {
		return false;
	}
}

const available = process.platform === "win32" && snippingToolInstalled();

describe("LocalSnippingToolOcrEngine with bundled runtime", () => {
	const bundledDir = path.join(ROOT, "resources", "oneocr-runtime");
	const bundledAvailable =
		process.platform === "win32" &&
		["oneocr.dll", "oneocr.onemodel"].every((file) => existsSync(path.join(bundledDir, file)));

	it.skipIf(!bundledAvailable)(
		"uses the bundled runtime without contacting Snipping Tool",
		async () => {
			const resolvePackageLocation = vi.fn(async () => {
				throw new Error("package discovery must not run when bundled");
			});
			const engine = new LocalSnippingToolOcrEngine({
				resolvePackageLocation,
				bundledRuntimeDir: bundledDir,
				runtimeDir: path.join(os.tmpdir(), "openscreen-snipping-ocr-bundled-test"),
			});
			try {
				const payload = await engine.recognize(readFileSync(FIXTURE));
				const joined = payload.blocks.map((block) => block.text).join("\n");
				expect(joined).toContain("Việt");
				expect(resolvePackageLocation).not.toHaveBeenCalled();
			} finally {
				await engine.dispose();
			}
		},
		60_000,
	);
});

describe.skipIf(!available)("LocalSnippingToolOcrEngine with installed Snipping Tool", () => {
	it("extracts the runtime and recognizes Vietnamese text from the fixture", async () => {
		const engine = new LocalSnippingToolOcrEngine({
			runtimeDir: path.join(os.tmpdir(), "openscreen-snipping-ocr-test"),
		});
		try {
			const payload = await engine.recognize(readFileSync(FIXTURE));
			expect(payload.blocks.length).toBeGreaterThan(0);
			const joined = payload.blocks.map((block) => block.text).join("\n");
			expect(joined).toContain("Việt");
			expect(joined).toContain("1.250.000");
			for (const block of payload.blocks) {
				expect(block.box.width).toBeGreaterThan(0);
				expect(block.box.height).toBeGreaterThan(0);
			}
		} finally {
			await engine.dispose();
		}
	}, 60_000);

	it("returns an empty block list for a blank capture", async () => {
		const width = 400;
		const height = 200;
		const png = new PNG({ width, height });
		for (let i = 0; i < width * height; i++) {
			png.data[i * 4] = 255;
			png.data[i * 4 + 1] = 255;
			png.data[i * 4 + 2] = 255;
			png.data[i * 4 + 3] = 255;
		}
		const engine = new LocalSnippingToolOcrEngine({
			runtimeDir: path.join(os.tmpdir(), "openscreen-snipping-ocr-test"),
		});
		try {
			const payload = await engine.recognize(PNG.sync.write(png));
			expect(payload.blocks).toEqual([]);
		} finally {
			await engine.dispose();
		}
	}, 60_000);
});
