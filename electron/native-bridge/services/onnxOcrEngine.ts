import { readFile, stat } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { PNG } from "pngjs";

/**
 * In-process ONNX OCR engine modeled after Windows Snipping Tool's text
 * recognizer: one warm pipeline (detection → orientation → recognition) that
 * runs entirely inside the app with bundled models, returning line boxes with
 * per-line confidence. Mirrors the oneocr.dll pipeline shape:
 *
 *   CreateOcrPipeline      → ensureReady() (session + dictionary load)
 *   OcrProcessOptions      → engine options (resize resolution, max line count)
 *   RunOcrPipeline         → recognize(png)
 *   GetOcrLine / GetOcrWord  → returned blocks (text, confidence, pixel box)
 *
 * Models (PP-OCR ONNX) live in a single directory: det.onnx, cls.onnx,
 * rec.onnx, dict.txt. Detection is PP-OCRv4 DBNet; recognition is a CTC
 * model — by default the Vietnamese PP-OCRv6 conversion, whose dictionary
 * covers the full NFC Vietnamese alphabet (stock PP-OCR latin dicts drop
 * two-tier diacritics like ế/ộ/ậ, mangling Vietnamese text).
 */

export interface OnnxOcrBlock {
	text: string;
	confidence: number;
	box: { x: number; y: number; width: number; height: number };
}

export interface OnnxOcrPayload {
	blocks: OnnxOcrBlock[];
}

export interface OnnxTensorLike {
	dims: readonly number[];
	data: Float32Array | Int32Array | Uint8Array;
}

export interface OnnxSessionLike {
	inputNames: readonly string[];
	outputNames: readonly string[];
	run(feeds: Record<string, OnnxTensorLike>): Promise<Record<string, OnnxTensorLike>>;
	release?(): Promise<unknown>;
}

export type OnnxSessionFactory = (modelPath: string) => Promise<OnnxSessionLike>;

export interface LocalOnnxOcrEngineOptions {
	resolveModelDirectory?: () => Promise<string | null>;
	createSession?: OnnxSessionFactory;
	loadDictionary?: (file: string) => Promise<string[]>;
	/** Minimum image side fed to the detector; small crops are upscaled to it. */
	detLimitSideLen?: number;
	/** Detector output map binarization threshold. */
	detThresh?: number;
	/** Minimum mean probability inside a candidate text region. */
	detBoxThresh?: number;
	/** Region expansion factor before cropping (DB unclip ratio). */
	detUnclipRatio?: number;
	/** Hard cap on recognized lines, mirroring MaxRecognitionLineCount. */
	maxLineCount?: number;
	/** Probability above which the 180° classifier rotates a crop. */
	clsFlipThreshold?: number;
}

const MODEL_FILES = {
	det: "det.onnx",
	cls: "cls.onnx",
	rec: "rec.onnx",
	dict: "dict.txt",
} as const;

export const ONNX_OCR_MODEL_ENV = "OPENSCREEN_ONNX_OCR_MODELS";

export async function resolveOnnxModelDirectory(): Promise<string | null> {
	const { app } = await import("electron");
	const candidates = [
		process.env[ONNX_OCR_MODEL_ENV],
		app?.isPackaged ? path.join(process.resourcesPath, "onnx-ocr-models") : null,
		path.resolve(process.cwd(), "onnx-ocr-assets"),
	].filter(
		(candidate): candidate is string => typeof candidate === "string" && candidate.length > 0,
	);

	for (const candidate of candidates) {
		if (await looksLikeModelDirectory(candidate)) return candidate;
	}
	return null;
}

async function looksLikeModelDirectory(directory: string): Promise<boolean> {
	for (const file of Object.values(MODEL_FILES)) {
		try {
			const info = await stat(path.join(directory, file));
			if (!info.isFile() || info.size === 0) return false;
		} catch {
			return false;
		}
	}
	return true;
}

/** Loads ort lazily so a missing native module degrades to the next engine. */
async function defaultSessionFactory(modelPath: string): Promise<OnnxSessionLike> {
	const require = createRequire(import.meta.url);
	let ort: typeof import("onnxruntime-node");
	try {
		ort = require("onnxruntime-node");
	} catch (error) {
		const message = "onnxruntime-node is not installed.";
		const unavailable = new OnnxOcrUnavailableError(message);
		(unavailable as Error & { cause?: unknown }).cause = error;
		throw unavailable;
	}
	const session = await ort.InferenceSession.create(modelPath, { executionProviders: ["cpu"] });
	return {
		inputNames: session.inputNames,
		outputNames: session.outputNames,
		// The engine passes plain {dims, data} tensors; wrap them into real
		// ort.Tensor instances here so tests can inject plain-object sessions.
		run: async (feeds) => {
			const wrapped: Record<string, import("onnxruntime-node").Tensor> = {};
			for (const [name, tensor] of Object.entries(feeds)) {
				wrapped[name] = new ort.Tensor("float32", tensor.data as Float32Array, [...tensor.dims]);
			}
			return (await session.run(wrapped)) as unknown as Record<string, OnnxTensorLike>;
		},
		release: () => session.release(),
	};
}

export class OnnxOcrUnavailableError extends Error {}

/**
 * Cached, serialized ONNX OCR pipeline. Recognition requests are queued the
 * same way the Tesseract engine serializes its worker, so concurrent OCR
 * requests never run two inference sessions in parallel.
 */
export class LocalOnnxOcrEngine {
	private readonly createSession: OnnxSessionFactory;
	private readonly resolveModelDirectory: () => Promise<string | null>;
	private readonly loadDictionary: (file: string) => Promise<string[]>;
	private readonly detLimitSideLen: number;
	private readonly detThresh: number;
	private readonly detBoxThresh: number;
	private readonly detUnclipRatio: number;
	private readonly maxLineCount: number;
	private readonly clsFlipThreshold: number;

	private readyPromise: Promise<EngineRuntime> | null = null;
	private recognitionQueue: Promise<unknown> = Promise.resolve();
	private disposed = false;

	constructor(options: LocalOnnxOcrEngineOptions = {}) {
		this.createSession = options.createSession ?? defaultSessionFactory;
		this.resolveModelDirectory = options.resolveModelDirectory ?? resolveOnnxModelDirectory;
		this.loadDictionary = options.loadDictionary ?? readDictionary;
		this.detLimitSideLen = options.detLimitSideLen ?? 736;
		this.detThresh = options.detThresh ?? 0.3;
		this.detBoxThresh = options.detBoxThresh ?? 0.5;
		this.detUnclipRatio = options.detUnclipRatio ?? 1.6;
		this.maxLineCount = options.maxLineCount ?? 0;
		this.clsFlipThreshold = options.clsFlipThreshold ?? 0.9;
	}

	/** Loads models once; mirrors Snipping Tool's PreWarmAsync. */
	async prewarm(): Promise<void> {
		await this.enqueue(async () => {
			await this.getRuntime();
		});
	}

	async isReady(): Promise<boolean> {
		return this.readyPromise !== null;
	}

	async recognize(image: Buffer): Promise<OnnxOcrPayload> {
		return this.enqueue(async () => {
			const runtime = await this.getRuntime();
			const png = PNG.sync.read(image);
			const blocks = await this.runPipeline(runtime, png);
			return { blocks };
		}) as Promise<OnnxOcrPayload>;
	}

	async dispose(): Promise<void> {
		this.disposed = true;
		const pending = this.readyPromise;
		this.readyPromise = null;
		if (!pending) return;
		try {
			const runtime = await pending;
			await Promise.all(
				[runtime.det, runtime.cls, runtime.rec].map((session) => session.release?.()),
			);
		} catch {
			// Nothing to release if startup failed.
		}
	}

	private enqueue<T>(task: () => Promise<T>): Promise<T> {
		const run = this.recognitionQueue.then(task, task);
		this.recognitionQueue = run.catch(() => undefined);
		return run;
	}

	private async getRuntime(): Promise<EngineRuntime> {
		if (this.disposed) throw new OnnxOcrUnavailableError("The ONNX OCR engine has been disposed.");
		if (!this.readyPromise) {
			this.readyPromise = this.loadRuntime().catch((error) => {
				this.readyPromise = null;
				throw error;
			});
		}
		return this.readyPromise;
	}

	private async loadRuntime(): Promise<EngineRuntime> {
		const directory = await this.resolveModelDirectory();
		if (!directory) {
			throw new OnnxOcrUnavailableError("ONNX OCR models are not present on this machine.");
		}
		const [det, cls, rec, dict] = await Promise.all([
			this.createSession(path.join(directory, MODEL_FILES.det)),
			this.createSession(path.join(directory, MODEL_FILES.cls)),
			this.createSession(path.join(directory, MODEL_FILES.rec)),
			this.loadDictionary(path.join(directory, MODEL_FILES.dict)),
		]);
		return { det, cls, rec, dict };
	}

	private async runPipeline(runtime: EngineRuntime, png: PNG): Promise<OnnxOcrBlock[]> {
		const { scale, prob, width, height } = await this.runDetection(runtime, png);
		const regions = detRegions(prob, width, height, {
			thresh: this.detThresh,
			boxThresh: this.detBoxThresh,
			unclipRatio: this.detUnclipRatio,
		});

		const source = { data: png.data, width: png.width, height: png.height };
		let boxes = regions
			.map((region) => toSourceBox(region, scale))
			.filter(
				(box) =>
					box.width >= 8 &&
					box.height >= 8 &&
					box.width <= source.width &&
					box.height <= source.height,
			);
		boxes = sortReadingOrder(boxes);
		if (this.maxLineCount > 0) boxes = boxes.slice(0, this.maxLineCount);

		const blocks: OnnxOcrBlock[] = [];
		for (const box of boxes) {
			const crop = cropRegionWithMargin(source, box);
			const oriented = (await this.isUpsideDown(runtime, crop)) ? rotate180(crop) : crop;
			const line = await this.recognizeLine(runtime, oriented);
			if (line.text) {
				blocks.push({ text: line.text, confidence: line.confidence, box });
			}
		}
		return blocks;
	}

	private async runDetection(
		runtime: EngineRuntime,
		png: PNG,
	): Promise<{ scale: number; prob: Float32Array; width: number; height: number }> {
		const minSide = Math.min(png.width, png.height);
		let scale = this.detLimitSideLen / minSide;
		if (scale < 1) scale = 1;
		if (Math.max(png.width, png.height) * scale > 2000) {
			scale = 2000 / Math.max(png.width, png.height);
		}
		let detWidth = Math.max(Math.round(png.width * scale), 32);
		let detHeight = Math.max(Math.round(png.height * scale), 32);
		detWidth += (32 - (detWidth % 32)) % 32;
		detHeight += (32 - (detHeight % 32)) % 32;

		const resized = resizeBilinear(png, detWidth, detHeight);
		const input = packNchwBgrNormalized(resized);
		const output = await runSession(runtime.det, input, [1, 3, detHeight, detWidth]);
		const { prob, width: probWidth, height: probHeight } = unpackProbMap(output);
		return { scale, prob, width: probWidth, height: probHeight };
	}

	private async isUpsideDown(runtime: EngineRuntime, crop: RgbaImage): Promise<boolean> {
		const height = 48;
		const width = Math.max(Math.min(Math.round((crop.width * height) / crop.height), 192), 1);
		const resized = resizeBilinear(crop, width, height);
		const input = packNchwBgrNormalized(resized);
		const output = await runSession(runtime.cls, input, [1, 3, height, width]);
		const logits = flatten(output);
		// Single (1, 2) frame: [upright, flipped] logits → softmax over the pair.
		const a = logits[logits.length - 2];
		const b = logits[logits.length - 1];
		const max = Math.max(a, b);
		const flipScore = Math.exp(b - max) / (Math.exp(a - max) + Math.exp(b - max));
		return flipScore > this.clsFlipThreshold;
	}

	private async recognizeLine(
		runtime: EngineRuntime,
		crop: RgbaImage,
	): Promise<{ text: string; confidence: number }> {
		const height = 48;
		const ratio = height / crop.height;
		const width = Math.min(Math.max(Math.round(crop.width * ratio), 16), 3200);
		const resized = resizeBilinear(crop, width, height);
		const input = packNchwBgrNormalized(resized);
		const output = await runSession(runtime.rec, input, [1, 3, height, width]);
		return ctcDecode(flatten(output), runtime.dict);
	}
}

interface EngineRuntime {
	det: OnnxSessionLike;
	cls: OnnxSessionLike;
	rec: OnnxSessionLike;
	dict: string[];
}

interface RgbaImage {
	data: Uint8Array; // RGBA
	width: number;
	height: number;
}

async function runSession(
	session: OnnxSessionLike,
	data: Float32Array,
	dims: number[],
): Promise<OnnxTensorLike> {
	const inputName = session.inputNames[0];
	if (!inputName) throw new OnnxOcrUnavailableError("OCR model has no input.");
	const results = await session.run({ [inputName]: { dims, data } as OnnxTensorLike });
	const outputName = session.outputNames[0];
	if (!outputName) throw new OnnxOcrUnavailableError("OCR model has no output.");
	return results[outputName];
}

function flatten(tensor: OnnxTensorLike): Float32Array {
	return tensor.data instanceof Float32Array ? tensor.data : Float32Array.from(tensor.data);
}

/** BGR planes, scaled to [−1, 1], channel-first — the PP-OCR input format. */
function packNchwBgrNormalized(image: RgbaImage): Float32Array {
	const { width, height, data } = image;
	const plane = width * height;
	const out = new Float32Array(plane * 3);
	for (let i = 0, px = 0; px < plane; px++, i += 4) {
		out[px] = data[i + 2] / 127.5 - 1; // B
		out[plane + px] = data[i + 1] / 127.5 - 1; // G
		out[plane * 2 + px] = data[i] / 127.5 - 1; // R
	}
	return out;
}

function unpackProbMap(output: OnnxTensorLike): {
	prob: Float32Array;
	width: number;
	height: number;
} {
	const [dim0, dim1, height, width] = output.dims;
	const data = flatten(output);
	if (dim0 !== 1 || dim1 !== 1) {
		// (1, H, W) layouts appear on some exports; normalize by total size.
		const size = width * height;
		if (data.length === size) return { prob: data, width, height };
	}
	return { prob: data, width, height };
}

export interface DetRegion {
	x0: number;
	y0: number;
	x1: number;
	y1: number;
	score: number;
}

/** Binarizes the probability map and extracts expanded rectangles (DB postprocess). */
export function detRegions(
	prob: Float32Array,
	width: number,
	height: number,
	options: { thresh: number; boxThresh: number; unclipRatio: number; useDilation?: boolean },
	maxCandidates = 1000,
): DetRegion[] {
	const map = options.useDilation === false ? prob : dilate3x3(prob, width, height);
	const visited = new Uint8Array(width * height);
	const regions: DetRegion[] = [];
	const stack: number[] = [];

	for (let start = 0; start < map.length; start++) {
		if (visited[start] || map[start] <= options.thresh) continue;
		visited[start] = 1;
		stack.length = 0;
		stack.push(start);
		let count = 0;
		let sum = 0;
		let minX = width;
		let minY = height;
		let maxX = 0;
		let maxY = 0;

		while (stack.length > 0) {
			const index = stack.pop() as number;
			const x = index % width;
			const y = (index - x) / width;
			const value = map[index];
			count += 1;
			sum += value;
			if (x < minX) minX = x;
			if (y < minY) minY = y;
			if (x > maxX) maxX = x;
			if (y > maxY) maxY = y;

			if (x > 0 && !visited[index - 1] && map[index - 1] > options.thresh) {
				visited[index - 1] = 1;
				stack.push(index - 1);
			}
			if (x < width - 1 && !visited[index + 1] && map[index + 1] > options.thresh) {
				visited[index + 1] = 1;
				stack.push(index + 1);
			}
			if (y > 0 && !visited[index - width] && map[index - width] > options.thresh) {
				visited[index - width] = 1;
				stack.push(index - width);
			}
			if (y < height - 1 && !visited[index + width] && map[index + width] > options.thresh) {
				visited[index + width] = 1;
				stack.push(index + width);
			}
			if (stack.length > width * height) break; // defensive; maps are bounded
		}

		const score = count > 0 ? sum / count : 0;
		if (score < options.boxThresh || count < 4) continue;
		const boxWidth = maxX - minX + 1;
		const boxHeight = maxY - minY + 1;
		if (boxWidth < 2 || boxHeight < 2) continue;
		regions.push({ x0: minX, y0: minY, x1: maxX + 1, y1: maxY + 1, score });
		if (regions.length >= maxCandidates) break;
	}

	return regions.map((region) => unclip(region, options.unclipRatio, width, height));
}

/** 3×3 maximum filter over the probability map — merges near glyphs into one region. */
function dilate3x3(prob: Float32Array, width: number, height: number): Float32Array {
	const out = new Float32Array(prob.length);
	for (let y = 0; y < height; y++) {
		const y0 = y > 0 ? y - 1 : 0;
		const y1 = y < height - 1 ? y + 1 : height - 1;
		for (let x = 0; x < width; x++) {
			const x0 = x > 0 ? x - 1 : 0;
			const x1 = x < width - 1 ? x + 1 : width - 1;
			let max = 0;
			for (let yy = y0; yy <= y1; yy++) {
				const row = yy * width;
				for (let xx = x0; xx <= x1; xx++) {
					const value = prob[row + xx];
					if (value > max) max = value;
				}
			}
			out[y * width + x] = max;
		}
	}
	return out;
}

/** Expands a rectangle toward unclipRatio× its area, as DBNet postprocessing does. */
function unclip(region: DetRegion, ratio: number, width: number, height: number): DetRegion {
	const w = region.x1 - region.x0;
	const h = region.y1 - region.y0;
	const offset = (w * h * (ratio - 1)) / (2 * (w + h));
	return {
		x0: Math.max(region.x0 - offset, 0),
		y0: Math.max(region.y0 - offset, 0),
		x1: Math.min(region.x1 + offset, width),
		y1: Math.min(region.y1 + offset, height),
		score: region.score,
	};
}

function toSourceBox(region: DetRegion, scale: number): OnnxOcrBlock["box"] {
	return {
		x: Math.round(region.x0 / scale),
		y: Math.round(region.y0 / scale),
		width: Math.round((region.x1 - region.x0) / scale),
		height: Math.round((region.y1 - region.y0) / scale),
	};
}

/** Top-to-bottom bands; left-to-right inside a band — screenshot reading order. */
export function sortReadingOrder<T extends { x: number; y: number; width: number; height: number }>(
	boxes: T[],
): T[] {
	const sorted = [...boxes].sort((a, b) => a.y + a.height / 2 - (b.y + b.height / 2));
	const bands: T[][] = [];
	for (const box of sorted) {
		const band = bands[bands.length - 1];
		if (band) {
			const previous = band[band.length - 1];
			const previousCenter = previous.y + previous.height / 2;
			const center = box.y + box.height / 2;
			if (Math.abs(center - previousCenter) <= Math.max(previous.height, box.height) * 0.6) {
				band.push(box);
				continue;
			}
		}
		bands.push([box]);
	}
	return bands.flatMap((band) => band.sort((a, b) => a.x - b.x));
}

export function cropRegion(source: RgbaImage, box: OnnxOcrBlock["box"]): RgbaImage {
	const x = Math.max(Math.min(box.x, source.width - 1), 0);
	const y = Math.max(Math.min(box.y, source.height - 1), 0);
	const width = Math.max(Math.min(box.width, source.width - x), 1);
	const height = Math.max(Math.min(box.height, source.height - y), 1);
	const out = new Uint8Array(width * height * 4);
	for (let row = 0; row < height; row++) {
		const from = ((y + row) * source.width + x) * 4;
		out.set(source.data.subarray(from, from + width * 4), row * width * 4);
	}
	return { data: out, width, height };
}

/**
 * Crops a detected line with breathing room (white margins), matching the
 * padded preprocessing the recognizer models were converted with. Detector
 * boxes hug the glyphs; without margins, ascenders and descenders clip at
 * the crop edge and recognition quality drops measurably.
 */
export function cropRegionWithMargin(
	source: RgbaImage,
	box: OnnxOcrBlock["box"],
	marginX = 3,
	marginY = 2,
): RgbaImage {
	const x = Math.max(Math.round(box.x) - marginX, 0);
	const y = Math.max(Math.round(box.y) - marginY, 0);
	const width = Math.min(Math.round(box.width) + marginX * 2, source.width - x);
	const height = Math.min(Math.round(box.height) + marginY * 2, source.height - y);
	return cropRegion(source, { x, y, width: Math.max(width, 1), height: Math.max(height, 1) });
}

export function rotate180(image: RgbaImage): RgbaImage {
	const { width, height, data } = image;
	const out = new Uint8Array(data.length);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			const from = (y * width + x) * 4;
			const to = ((height - 1 - y) * width + (width - 1 - x)) * 4;
			out[to] = data[from];
			out[to + 1] = data[from + 1];
			out[to + 2] = data[from + 2];
			out[to + 3] = data[from + 3];
		}
	}
	return { data: out, width, height };
}

export function resizeBilinear(image: RgbaImage, outWidth: number, outHeight: number): RgbaImage {
	if (image.width === outWidth && image.height === outHeight) return image;
	const out = new Uint8Array(outWidth * outHeight * 4);
	const xRatio = image.width / outWidth;
	const yRatio = image.height / outHeight;
	for (let y = 0; y < outHeight; y++) {
		const sy = Math.min(y * yRatio, image.height - 1);
		const y0 = Math.floor(sy);
		const y1 = Math.min(y0 + 1, image.height - 1);
		const fy = sy - y0;
		for (let x = 0; x < outWidth; x++) {
			const sx = Math.min(x * xRatio, image.width - 1);
			const x0 = Math.floor(sx);
			const x1 = Math.min(x0 + 1, image.width - 1);
			const fx = sx - x0;
			const to = (y * outWidth + x) * 4;
			for (let c = 0; c < 4; c++) {
				const p00 = image.data[(y0 * image.width + x0) * 4 + c];
				const p01 = image.data[(y0 * image.width + x1) * 4 + c];
				const p10 = image.data[(y1 * image.width + x0) * 4 + c];
				const p11 = image.data[(y1 * image.width + x1) * 4 + c];
				out[to + c] = Math.round(
					p00 * (1 - fx) * (1 - fy) + p01 * fx * (1 - fy) + p10 * (1 - fx) * fy + p11 * fx * fy,
				);
			}
		}
	}
	return { data: out, width: outWidth, height: outHeight };
}

/** CTC greedy decode; probabilities arrive softmaxed from the exported model. */
export function ctcDecode(
	probabilities: Float32Array,
	dictionary: string[],
): { text: string; confidence: number } {
	const classes = dictionary.length + 2; // blank + dict + space
	if (probabilities.length === 0 || probabilities.length % classes !== 0) {
		return { text: "", confidence: 0 };
	}
	const frames = probabilities.length / classes;
	let text = "";
	let logSum = 0;
	let emitted = 0;
	let previous = -1;
	for (let t = 0; t < frames; t++) {
		let best = 0;
		let bestValue = -Infinity;
		for (let c = 0; c < classes; c++) {
			const value = probabilities[t * classes + c];
			if (value > bestValue) {
				bestValue = value;
				best = c;
			}
		}
		if (best !== 0 && best !== previous) {
			const token = best === classes - 1 ? " " : (dictionary[best - 1] ?? "");
			text += token;
			logSum += Math.log(Math.max(bestValue, 1e-6));
			emitted += 1;
		}
		previous = best;
	}
	return { text: text.trim(), confidence: emitted > 0 ? Math.exp(logSum / emitted) : 0 };
}

async function readDictionary(file: string): Promise<string[]> {
	const content = await readFile(file, "utf8");
	return content.split(/\r?\n/).filter((line) => line.length > 0);
}
