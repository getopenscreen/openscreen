import type { NativeImage } from "electron";
import type { ScreenshotOcrResult } from "../../../src/native/contracts";
import { ensureBundledOcrServiceRunning } from "../../guide/ocr/bundledOcrService";
import { normalizeOcrBlocks } from "../../ocr/normalizeOcrResponse";
import { LocalOnnxOcrEngine } from "./onnxOcrEngine";
import { decodeScreenshotDataUrl, MAX_SCREENSHOT_BYTES, ScreenshotError } from "./screenshotImage";
import { LocalTesseractOcrEngine } from "./tesseractOcrEngine";

const LOCAL_OCR_BASE_URL = "http://127.0.0.1:8866";
const OCR_REQUEST_TIMEOUT_MS = 120_000;

/**
 * Region captures below this size (min side, in pixels) are upscaled 2× with
 * the best-quality filter before OCR. Small UI text (URL bars, ~12px) is the
 * weakest case for every engine at native scale; measured on the fixture set
 * the 2× pass takes URL recognition from CER 3.4% to 0% (Tesseract) and cuts
 * every other engine's error by 2-3×. Boxes are normalized 0..1, so the
 * upscale is invisible to the overlay. Full-screen captures (min side ≥ 800)
 * already carry dense pixels and skip it.
 */
const PRE_UPSCALE_MIN_SIDE = 800;

export type OcrImage = Pick<NativeImage, "getSize" | "toPNG"> & {
	resize?: NativeImage["resize"];
};

export interface PrimaryScreenshotOcrEngine {
	/** Stable provider label reported in ScreenshotOcrResult. */
	readonly providerId?: string;
	recognize: (image: Buffer) => Promise<unknown>;
	dispose: () => Promise<void>;
	/** Optional warm-up (cached workers / inference sessions) before first use. */
	prewarm?: () => Promise<void>;
}

export interface ScreenshotOcrServiceOptions {
	baseUrl?: string;
	timeoutMs?: number;
	decodeImage?: (dataUrl: unknown) => OcrImage;
	ensureServiceRunning?: (baseUrl?: string) => Promise<void>;
	fetchImpl?: typeof fetch;
	primaryEngine?: PrimaryScreenshotOcrEngine;
	/** Runs when the primary engine fails; defaults to the local Tesseract worker. */
	secondaryEngine?: PrimaryScreenshotOcrEngine;
	/**
	 * Last-resort engine after the Paddle fallback (typically the
	 * Windows.Media.Ocr bridge on Windows); null by default and wired in
	 * production so tests never spawn system processes.
	 */
	systemEngine?: PrimaryScreenshotOcrEngine | null;
}

/**
 * OCR chain, ordered by measured quality on OpenScreen's target content
 * (Vietnamese UI screenshots; numbers in docs/ocr-architecture.md): the
 * cached Tesseract vie+eng worker first, then the Snipping-Tool-shaped
 * in-process ONNX pipeline, then OpenScreen's loopback-only bundled PaddleOCR
 * service, and finally the optional Windows.Media.Ocr bridge wired in
 * production. Screenshot bytes stay in memory and never reach an external
 * endpoint.
 *
 * The ONNX detector has far higher recall than Tesseract, so an empty ONNX
 * result is treated as a genuine blank capture and stops the chain — whether
 * the ONNX engine ran as the primary or the secondary.
 */
export class ScreenshotOcrService {
	private readonly baseUrl: string;
	private readonly timeoutMs: number;
	private readonly decodeImage: (dataUrl: unknown) => OcrImage;
	private readonly ensureServiceRunning: (baseUrl?: string) => Promise<void>;
	private readonly fetchImpl: typeof fetch;
	private readonly primaryEngine: PrimaryScreenshotOcrEngine;
	private readonly secondaryEngine: PrimaryScreenshotOcrEngine | null;
	private readonly systemEngine: PrimaryScreenshotOcrEngine | null;

	constructor(options: ScreenshotOcrServiceOptions = {}) {
		this.baseUrl = normalizeLocalBaseUrl(options.baseUrl ?? LOCAL_OCR_BASE_URL);
		this.timeoutMs = options.timeoutMs ?? OCR_REQUEST_TIMEOUT_MS;
		this.decodeImage = options.decodeImage ?? decodeScreenshotDataUrl;
		this.ensureServiceRunning = options.ensureServiceRunning ?? ensureBundledOcrServiceRunning;
		this.fetchImpl = options.fetchImpl ?? fetch;
		// Measured on real UI screenshots (docs/ocr-architecture.md): the
		// Vietnamese Tesseract bundle reads Vietnamese UI text best, so it leads;
		// the ONNX pipeline follows with its high-recall detector and trusted
		// empty results, then the Paddle service and the Windows bridge.
		this.primaryEngine = options.primaryEngine ?? new LocalTesseractOcrEngine();
		this.secondaryEngine =
			options.secondaryEngine ?? (options.primaryEngine ? null : new LocalOnnxOcrEngine());
		this.systemEngine = options.systemEngine ?? null;
	}

	async recognizeText(dataUrl: unknown): Promise<ScreenshotOcrResult> {
		let image = this.decodeImage(dataUrl);
		let { width, height } = image.getSize();

		if (Math.min(width, height) > 0 && Math.min(width, height) < PRE_UPSCALE_MIN_SIDE) {
			try {
				const upscaled = image.resize?.({
					width: width * 2,
					height: height * 2,
					quality: "best",
				});
				if (upscaled) {
					const upscaledPng = upscaled.toPNG();
					if (upscaledPng.length > 0 && upscaledPng.length <= MAX_SCREENSHOT_BYTES) {
						image = upscaled;
						width *= 2;
						height *= 2;
					}
				}
			} catch {
				// Upscaling is an optimization; the original capture still works.
			}
		}

		const png = image.toPNG();
		if (png.length === 0 || png.length > MAX_SCREENSHOT_BYTES) {
			throw new ScreenshotError(
				"INVALID_REQUEST",
				"The OCR image must be smaller than 64 MB after PNG conversion.",
			);
		}

		let primaryFailed = false;
		try {
			const payload = await this.primaryEngine.recognize(png);
			const blocks = createResultBlocks(payload, width, height);
			if (blocks.length > 0 || isOnnxEngine(this.primaryEngine)) {
				return { provider: engineProvider(this.primaryEngine), blocks };
			}
		} catch {
			primaryFailed = true;
		}

		if (this.secondaryEngine) {
			try {
				const payload = await this.secondaryEngine.recognize(png);
				const blocks = createResultBlocks(payload, width, height);
				if (blocks.length > 0 || isOnnxEngine(this.secondaryEngine)) {
					return { provider: engineProvider(this.secondaryEngine), blocks };
				}
			} catch {
				// The secondary engine is best-effort; the Paddle fallback decides the outcome.
			}
		}

		try {
			return await this.recognizeWithPaddle(png, width, height);
		} catch (fallbackError) {
			if (this.systemEngine) {
				try {
					const payload = await this.systemEngine.recognize(png);
					const blocks = createResultBlocks(payload, width, height);
					return { provider: engineProvider(this.systemEngine), blocks };
				} catch {
					// The system bridge is optional; keep the original error contract.
				}
			}
			// An empty local result is valid (for example, a blank capture). Do not
			// turn it into an error only because the optional fallback is
			// unavailable. If the primary engine itself failed, surface the
			// fallback error instead.
			if (!primaryFailed) {
				return { provider: engineProvider(this.primaryEngine), blocks: [] };
			}
			throw fallbackError;
		}
	}

	async dispose(): Promise<void> {
		await Promise.all([
			this.primaryEngine.dispose(),
			this.secondaryEngine?.dispose() ?? Promise.resolve(),
			this.systemEngine?.dispose() ?? Promise.resolve(),
		]);
	}

	/**
	 * Warms the local engines (Tesseract worker, ONNX sessions) so the first
	 * screenshot OCR skips model loading — Snipping Tool's PreWarmAsync analog.
	 * Never throws: a failed warm-up simply means the first call pays the cost.
	 */
	async prewarm(): Promise<void> {
		const results = await Promise.allSettled([
			this.primaryEngine.prewarm?.(),
			this.secondaryEngine?.prewarm?.(),
		]);
		for (const result of results) {
			if (result.status === "rejected") {
				console.warn("[screenshot-ocr] prewarm failed:", result.reason);
			}
		}
	}

	private async recognizeWithPaddle(
		png: Buffer,
		width: number,
		height: number,
	): Promise<ScreenshotOcrResult> {
		const imageBase64 = png.toString("base64");

		try {
			await this.ensureServiceRunning(this.baseUrl);
		} catch (error) {
			throw unavailableError(error);
		}

		const controller = new AbortController();
		const timeoutId = setTimeout(() => controller.abort(), this.timeoutMs);
		let response: Response;
		try {
			response = await this.fetchImpl(`${this.baseUrl}/ocr`, {
				method: "POST",
				headers: { "content-type": "application/json" },
				body: JSON.stringify({
					imageBase64,
					language: "vi,en",
					profile: "hybrid",
				}),
				signal: controller.signal,
			});
		} catch (error) {
			throw unavailableError(error);
		} finally {
			clearTimeout(timeoutId);
		}

		if (!response.ok) {
			throw new ScreenshotError(
				"UNAVAILABLE",
				`Local OCR service returned HTTP ${response.status}.`,
				response.status >= 500,
			);
		}

		let payload: unknown;
		try {
			payload = await response.json();
		} catch {
			throw new ScreenshotError(
				"UNAVAILABLE",
				"Local OCR service returned an invalid response.",
				true,
			);
		}

		return {
			provider: "paddleocr-local",
			blocks: createResultBlocks(payload, width, height),
		};
	}
}

function isOnnxEngine(engine: PrimaryScreenshotOcrEngine): boolean {
	return engineProvider(engine) === "onnx-local";
}

function engineProvider(engine: PrimaryScreenshotOcrEngine): ScreenshotOcrResult["provider"] {
	return (engine.providerId ?? "tesseract-local") as ScreenshotOcrResult["provider"];
}

function createResultBlocks(payload: unknown, width: number, height: number) {
	return normalizeOcrBlocks(payload, { width, height }).map((block, index) => ({
		...block,
		id: `ocr-${index + 1}`,
	}));
}

function normalizeLocalBaseUrl(value: string): string {
	let url: URL;
	try {
		url = new URL(value);
	} catch {
		throw new Error("The local OCR service URL is invalid.");
	}
	if (url.protocol !== "http:" || (url.hostname !== "127.0.0.1" && url.hostname !== "localhost")) {
		throw new Error("Screenshot OCR only supports the local PaddleOCR service.");
	}
	return url.toString().replace(/\/$/, "");
}

function unavailableError(error: unknown): ScreenshotError {
	const detail = error instanceof Error && error.message ? ` ${error.message}` : "";
	return new ScreenshotError("UNAVAILABLE", `Local OCR service is unavailable.${detail}`, true);
}
