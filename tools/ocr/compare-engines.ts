/**
 * Offline quality comparison between OpenScreen's OCR engines. Run:
 *
 *   npx esbuild tools/ocr/compare-engines.ts --bundle --platform=node \
 *     --format=cjs --outfile=tools/ocr/compare-engines.cjs \
 *     --alias:electron=./tools/ocr/mock-electron.cjs \
 *     --external:onnxruntime-node --external:tesseract.js \
 *   && node tools/ocr/compare-engines.cjs <images-dir>
 *
 * The directory must contain the sample PNGs and their ground truth
 * (`gt_<name>.json` with { file, gt: string[] }); samples without a ground
 * truth file are run qualitatively.
 */

import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { LocalOnnxOcrEngine } from "../../electron/native-bridge/services/onnxOcrEngine";
import { LocalTesseractOcrEngine } from "../../electron/native-bridge/services/tesseractOcrEngine";
import { WindowsMediaOcrEngine } from "../../electron/native-bridge/services/windowsMediaOcrEngine";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

interface Sample {
	name: string;
	file: string;
	gt?: string[];
}

function loadSamples(dir: string): Sample[] {
	return readdirSync(dir)
		.filter((f) => f.endsWith(".png") && !f.startsWith("gt_"))
		.map((file) => {
			const gtPath = path.join(dir, `gt_${path.basename(file, ".png")}.json`);
			const gt = existsSync(gtPath)
				? (JSON.parse(readFileSync(gtPath, "utf8")).gt as string[])
				: undefined;
			return { name: path.basename(file, ".png"), file: path.join(dir, file), gt };
		});
}

function levenshtein(a: string, b: string): number {
	const m = a.length;
	const n = b.length;
	let previous = Array.from({ length: n + 1 }, (_, i) => i);
	for (let i = 1; i <= m; i++) {
		const current = [i];
		for (let j = 1; j <= n; j++) {
			current[j] = Math.min(
				previous[j] + 1,
				current[j - 1] + 1,
				previous[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1),
			);
		}
		previous = current;
	}
	return previous[n];
}

function normalize(text: string): string {
	return text
		.split(/\r?\n/)
		.map((line) => line.replace(/\s+/g, " ").trim())
		.filter(Boolean)
		.join("\n")
		.toLowerCase();
}

function cer(hypothesis: string, truth: string): number | null {
	const h = normalize(hypothesis);
	const t = normalize(truth);
	if (!t) return null;
	const distance = levenshtein(h, t);
	return distance / t.length;
}

async function main(): Promise<void> {
	const dir = process.argv[2] ?? path.join(ROOT, "..", "snip-ocr-analysis");
	const samples = loadSamples(dir);
	if (samples.length === 0) throw new Error(`no PNG samples in ${dir}`);

	const modelsDir = path.join(ROOT, "onnx-ocr-assets");
	// Engine instances are created once: the ONNX sessions and the Tesseract
	// worker are cached for the process lifetime, matching app behavior.
	const onnx = new LocalOnnxOcrEngine({ resolveModelDirectory: async () => modelsDir });
	const wmo = new WindowsMediaOcrEngine();
	const tesseract = new LocalTesseractOcrEngine();
	const engines: Array<{ label: string; run: (image: Buffer) => Promise<unknown> }> = [
		{ label: "onnx-local (PP-OCRv6 vi)", run: (image) => onnx.recognize(image) },
		{ label: "windows-media-ocr (pack en-US)", run: (image) => wmo.recognize(image) },
		{ label: "tesseract vie+eng", run: (image) => tesseract.recognize(image) },
	];

	try {
		for (const sample of samples) {
			const image = readFileSync(sample.file);
			console.log(`\n=== ${sample.name}${sample.gt ? " (có ground truth)" : ""} ===`);
			if (sample.gt) console.log(`GT  : ${sample.gt.join(" | ")}`);

			for (const engine of engines) {
				const started = Date.now();
				try {
					const payload = (await engine.run(image)) as { blocks?: Array<{ text: string }> };
					const lines = (payload.blocks ?? []).map((block) => block.text);
					const elapsed = ((Date.now() - started) / 1000).toFixed(1);
					const score = sample.gt ? cer(lines.join("\n"), sample.gt.join("\n")) : null;
					const label = score !== null ? `CER ${(score * 100).toFixed(1)}%` : "tham khảo";
					console.log(`${engine.label} [${elapsed}s, ${label}]`);
					for (const line of lines) console.log(`  | ${line}`);
					if (lines.length === 0) console.log("  | (không nhận diện được)");
				} catch (error) {
					const elapsed = ((Date.now() - started) / 1000).toFixed(1);
					console.log(`${engine.label} [${elapsed}s] LỖI: ${(error as Error).message}`);
				}
			}
		}
	} finally {
		await Promise.all([onnx.dispose(), wmo.dispose(), tesseract.dispose()]);
	}
}

main().catch((error) => {
	console.error(error);
	process.exit(1);
});
