import type { NativeImage } from "electron";
import { describe, expect, it, vi } from "vitest";
import { ScreenshotError } from "./screenshotImage";
import { ScreenshotOcrService } from "./screenshotOcrService";

vi.mock("electron", () => ({
	app: {},
	nativeImage: {},
}));

function decodedImage(width = 1000, height = 500) {
	return {
		getSize: () => ({ width, height }),
		toPNG: () => Buffer.from("normalized-png"),
	};
}

function response(payload: unknown, status = 200): Response {
	return new Response(JSON.stringify(payload), {
		status,
		headers: { "content-type": "application/json" },
	});
}

function primaryEngine(result: unknown = new Error("primary failed")) {
	return {
		recognize: vi.fn(async (_image: Buffer) => {
			if (result instanceof Error) throw result;
			return result;
		}),
		prewarm: vi.fn(async () => undefined),
		dispose: vi.fn(async () => undefined),
	};
}

function onnxEngine(result: unknown) {
	return {
		providerId: "onnx-local" as const,
		recognize: vi.fn(async (_image: Buffer) => {
			if (result instanceof Error) throw result;
			return result;
		}),
		prewarm: vi.fn(async () => undefined),
		dispose: vi.fn(async () => undefined),
	};
}

describe("ScreenshotOcrService", () => {
	it("uses local Tesseract line boxes without starting the Paddle fallback", async () => {
		const primary = primaryEngine({
			blocks: [
				{
					text: "Chụp màn hình",
					confidence: 94,
					box: { x: 50, y: 25, width: 400, height: 50 },
				},
			],
		});
		const ensureServiceRunning = vi.fn(async () => undefined);
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primary,
			ensureServiceRunning,
			fetchImpl: vi.fn() as unknown as typeof fetch,
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "tesseract-local",
			blocks: [
				{
					id: "ocr-1",
					text: "Chụp màn hình",
					confidence: 0.94,
					box: { x: 0.05, y: 0.05, width: 0.4, height: 0.1 },
				},
			],
		});
		expect(ensureServiceRunning).not.toHaveBeenCalled();
	});

	it("sends normalized PNG bytes to the bundled hybrid OCR profile", async () => {
		const ensureServiceRunning = vi.fn(async () => undefined);
		const fetchImpl = vi.fn(async (_url: string, _init?: RequestInit) =>
			response({
				blocks: [
					{
						text: "Xin chào",
						confidence: 0.96,
						box: { x: 100, y: 50, width: 300, height: 50 },
					},
				],
			}),
		);
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine(),
			ensureServiceRunning,
			fetchImpl: fetchImpl as unknown as typeof fetch,
		});

		await expect(service.recognizeText("data:image/jpeg;base64,ignored")).resolves.toEqual({
			provider: "paddleocr-local",
			blocks: [
				{
					id: "ocr-1",
					text: "Xin chào",
					confidence: 0.96,
					box: { x: 0.1, y: 0.1, width: 0.3, height: 0.1 },
				},
			],
		});

		expect(ensureServiceRunning).toHaveBeenCalledWith("http://127.0.0.1:8866");
		expect(fetchImpl).toHaveBeenCalledOnce();
		const [url, init] = fetchImpl.mock.calls[0] ?? [];
		expect(url).toBe("http://127.0.0.1:8866/ocr");
		expect(JSON.parse(String(init?.body))).toEqual({
			imageBase64: Buffer.from("normalized-png").toString("base64"),
			language: "vi,en",
			profile: "hybrid",
		});
	});

	it("returns an empty local result when no text is detected", async () => {
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine(),
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({ blocks: [] })) as unknown as typeof fetch,
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "paddleocr-local",
			blocks: [],
		});
	});

	it("reports service startup and HTTP failures as retryable native errors", async () => {
		const startupFailure = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine(),
			ensureServiceRunning: async () => {
				throw new Error("service did not start");
			},
			fetchImpl: vi.fn() as unknown as typeof fetch,
		});
		const startupError = await startupFailure.recognizeText("ignored").catch((error) => error);
		expect(startupError).toBeInstanceOf(ScreenshotError);
		expect(startupError).toMatchObject({ code: "UNAVAILABLE", retryable: true });

		const httpFailure = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine(),
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({}, 503)) as unknown as typeof fetch,
		});
		const httpError = await httpFailure.recognizeText("ignored").catch((error) => error);
		expect(httpError).toMatchObject({ code: "UNAVAILABLE", retryable: true });
		expect(httpError.message).toContain("HTTP 503");
	});

	it("validates the screenshot data URL before starting OCR", async () => {
		const ensureServiceRunning = vi.fn(async () => undefined);
		const service = new ScreenshotOcrService({ ensureServiceRunning });

		const error = await service.recognizeText("not-an-image").catch((reason) => reason);
		expect(error).toMatchObject({ code: "INVALID_REQUEST" });
		expect(ensureServiceRunning).not.toHaveBeenCalled();
	});

	it("keeps a valid empty Tesseract result when the fallback is unavailable", async () => {
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine({ blocks: [] }),
			ensureServiceRunning: async () => {
				throw new Error("Paddle is not installed");
			},
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "tesseract-local",
			blocks: [],
		});
	});

	it("disposes the cached primary worker", async () => {
		const primary = primaryEngine({ blocks: [] });
		const service = new ScreenshotOcrService({ primaryEngine: primary });
		await service.dispose();
		expect(primary.dispose).toHaveBeenCalledOnce();
	});

	it("rejects non-loopback OCR endpoints", () => {
		expect(() => new ScreenshotOcrService({ baseUrl: "https://ocr.example.test" })).toThrow(
			/only supports the local/i,
		);
	});

	it("reports the onnx provider and skips Paddle when ONNX finds no text", async () => {
		const onnx = onnxEngine({ blocks: [] });
		const ensureServiceRunning = vi.fn(async () => undefined);
		const fetchImpl = vi.fn() as unknown as typeof fetch;
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: onnx,
			secondaryEngine: primaryEngine({ blocks: [] }),
			ensureServiceRunning,
			fetchImpl,
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "onnx-local",
			blocks: [],
		});
		// The ONNX detector has high recall: an empty result is a blank capture.
		expect(ensureServiceRunning).not.toHaveBeenCalled();
		expect(fetchImpl).not.toHaveBeenCalled();
	});

	it("falls back to the secondary Tesseract engine when ONNX fails", async () => {
		const onnx = onnxEngine(new Error("models missing"));
		const tesseract = primaryEngine({
			blocks: [
				{
					text: "Nội dung",
					confidence: 88,
					box: { x: 10, y: 20, width: 200, height: 40 },
				},
			],
		});
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: onnx,
			secondaryEngine: tesseract,
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn() as unknown as typeof fetch,
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "tesseract-local",
			blocks: [
				{
					id: "ocr-1",
					text: "Nội dung",
					confidence: 0.88,
					box: { x: 0.01, y: 0.04, width: 0.2, height: 0.08 },
				},
			],
		});
		expect(onnx.recognize).toHaveBeenCalledOnce();
		expect(tesseract.recognize).toHaveBeenCalledOnce();
	});

	it("disposes both cached engines", async () => {
		const onnx = onnxEngine({ blocks: [] });
		const tesseract = primaryEngine({ blocks: [] });
		const service = new ScreenshotOcrService({
			primaryEngine: onnx,
			secondaryEngine: tesseract,
		});
		await service.dispose();
		expect(onnx.dispose).toHaveBeenCalledOnce();
		expect(tesseract.dispose).toHaveBeenCalledOnce();
	});

	it("runs the system bridge after the Paddle fallback fails", async () => {
		const onnx = onnxEngine(new Error("models missing"));
		const windows = {
			providerId: "windows-media-ocr" as const,
			recognize: vi.fn(async () => ({
				blocks: [{ text: "Cài đặt", box: { x: 10, y: 10, width: 100, height: 20 } }],
			})),
			dispose: vi.fn(async () => undefined),
		};
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: onnx,
			secondaryEngine: primaryEngine(),
			systemEngine: windows,
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({ blocks: [] }, 503)) as unknown as typeof fetch,
		});

		await expect(service.recognizeText("ignored")).resolves.toMatchObject({
			provider: "windows-media-ocr",
			blocks: [{ id: "ocr-1", text: "Cài đặt", confidence: 0.5 }],
		});
		expect(windows.recognize).toHaveBeenCalledOnce();
	});

	it("keeps the Paddle error when the system bridge is absent", async () => {
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: primaryEngine(),
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({}, 503)) as unknown as typeof fetch,
		});
		const error = await service.recognizeText("ignored").catch((reason) => reason);
		expect(error).toMatchObject({ code: "UNAVAILABLE" });
	});

	it("trusts an empty ONNX secondary result and skips Paddle", async () => {
		const tesseract = primaryEngine({ blocks: [] }); // no providerId → tesseract-local
		const onnx = onnxEngine({ blocks: [] });
		const ensureServiceRunning = vi.fn(async () => undefined);
		const service = new ScreenshotOcrService({
			decodeImage: () => decodedImage(),
			primaryEngine: tesseract,
			secondaryEngine: onnx,
			ensureServiceRunning,
			fetchImpl: vi.fn() as unknown as typeof fetch,
		});

		await expect(service.recognizeText("ignored")).resolves.toEqual({
			provider: "onnx-local",
			blocks: [],
		});
		expect(ensureServiceRunning).not.toHaveBeenCalled();
	});

	it("prewarms both local engines and swallows failures", async () => {
		const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
		try {
			const onnx = onnxEngine({ blocks: [] });
			onnx.prewarm = vi.fn(async () => {
				throw new Error("models missing");
			});
			const tesseract = primaryEngine({ blocks: [] });
			tesseract.prewarm = vi.fn(async () => undefined);
			const service = new ScreenshotOcrService({
				primaryEngine: tesseract,
				secondaryEngine: onnx,
			});

			await expect(service.prewarm()).resolves.toBeUndefined();
			expect(tesseract.prewarm).toHaveBeenCalledOnce();
			expect(onnx.prewarm).toHaveBeenCalledOnce();
			expect(warn).toHaveBeenCalled();
		} finally {
			warn.mockRestore();
		}
	});

	it("upscales small captures 2x before recognition", async () => {
		const upscaledImage = {
			getSize: () => ({ width: 2000, height: 1000 }),
			toPNG: () => Buffer.from("upscaled-png"),
		};
		const decoded = {
			getSize: () => ({ width: 1000, height: 500 }),
			toPNG: () => Buffer.from("original-png"),
			// Cast: the mock only implements the options overload, and its return is a
			// plain image fixture — the service reads getSize/toPNG off the result.
			resize: vi.fn((options: { width: number; height: number; quality: string }) => {
				expect(options).toEqual({ width: 2000, height: 1000, quality: "best" });
				return upscaledImage;
			}) as unknown as NativeImage["resize"],
		};
		const primary = primaryEngine({ blocks: [] });
		const service = new ScreenshotOcrService({
			decodeImage: () => decoded,
			primaryEngine: primary,
			secondaryEngine: undefined,
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({ blocks: [] })) as unknown as typeof fetch,
		});

		await service.recognizeText("ignored");
		const [pngArgument] = primary.recognize.mock.calls[0] ?? [];
		expect(pngArgument).toEqual(Buffer.from("upscaled-png"));
	});

	it("keeps the original capture when the engine region is already large", async () => {
		const decoded = {
			getSize: () => ({ width: 2400, height: 1200 }),
			toPNG: () => Buffer.from("original-png"),
			resize: vi.fn(),
		};
		const primary = primaryEngine({ blocks: [] });
		const service = new ScreenshotOcrService({
			decodeImage: () => decoded,
			primaryEngine: primary,
			secondaryEngine: undefined,
			ensureServiceRunning: async () => undefined,
			fetchImpl: vi.fn(async () => response({ blocks: [] })) as unknown as typeof fetch,
		});

		await service.recognizeText("ignored");
		expect(decoded.resize).not.toHaveBeenCalled();
		const [pngArgument] = primary.recognize.mock.calls[0] ?? [];
		expect(pngArgument).toEqual(Buffer.from("original-png"));
	});
});
