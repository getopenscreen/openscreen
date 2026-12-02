import { execFile } from "node:child_process";
import { copyFile, mkdir, stat } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import { PNG } from "pngjs";
/**
 * Engine gọi trực tiếp oneocr.dll — engine OCR của Windows Snipping Tool —
 * qua FFI (koffi). Năng suất chữ vượt trội cho tiếng Việt (khớp ~100% trên
 * ảnh render). Chỉ dùng nội bộ: DLL + model KHÔNG được ship theo app; engine
 * extract chúng từ bản Snipping Tool đã cài sẵn trên máy lúc runtime
 * (Microsoft.ScreenSketch), và tôn trọng EULA bằng cách không phân phối lại.
 * Máy không có Snipping Tool → engine báo unavailable, chuỗi fallback chạy
 * như thường.
 *
 * API surface đã kiểm chứng (phiên bản 11.2608.41.0):
 *   CreateOcrInitOptions(out ctx)
 *   OcrInitOptionsSetUseModelDelayLoad(ctx, 0)
 *   CreateOcrPipeline(modelPath, modelKey, ctx, out pipeline)
 *   CreateOcrProcessOptions(out options)
 *   OcrProcessOptionsSetMaxRecognitionLineCount(options, n)
 *   RunOcrPipeline(pipeline, img(OpenCV-Mat-like BGRA), options, out instance)
 *   GetOcrLineCount(instance, out n) → GetOcrLine(instance, i, out line)
 *   GetOcrLineContent(line, out char*) — UTF-8
 *   GetOcrLineBoundingBox(line, out Box*->8 floats)
 * Kết quả là handle nội bộ; không gọi Release* (chưa kiểm chứng signature)
 * — mỗi lần nhận diện tạo instance mới, bộ nhớ được OS thu hồi khi app thoát
 * (mức rò rỉ chấp nhận được cho phiên screenshot, giống DesktopCapture).
 */

export interface SnippingToolOcrBlock {
	text: string;
	confidence: number;
	box: { x: number; y: number; width: number; height: number };
}

export interface SnippingToolOcrPayload {
	blocks: SnippingToolOcrBlock[];
}

export type OneocrNativeApi = {
	run: (image: { width: number; height: number; bgra: Buffer }) => Promise<SnippingToolOcrPayload>;
};

export interface SnippingToolOcrEngineOptions {
	resolvePackageLocation?: () => Promise<string | null>;
	stageRuntime?: (installLocation: string, runtimeDir: string) => Promise<void>;
	createNative?: (runtimeDir: string) => Promise<OneocrNativeApi>;
	runtimeDir?: string;
	/** Directory holding a bundled runtime (internal builds). Checked first. */
	bundledRuntimeDir?: string | null;
}

export class SnippingToolOcrUnavailableError extends Error {}

const OCR_MODEL_KEY = 'kj)TGtrK>f]b[Piow.gU+nC@s""""""4';
const RUNTIME_FILES = [
	"oneocr.dll",
	"oneocr.onemodel",
	"onnxruntime.dll",
	"libpng16.dll",
	"zlib1.dll",
];

/** Tìm thư mục cài Snipping Tool qua PowerShell (WindowsApps bị ACL chặn glob). */
export async function resolveSnippingToolLocation(): Promise<string | null> {
	const execFileAsync = promisify(execFile);
	try {
		const { stdout } = await execFileAsync(
			"powershell.exe",
			[
				"-NoProfile",
				"-NonInteractive",
				"-Command",
				"(Get-AppxPackage -Name Microsoft.ScreenSketch).InstallLocation",
			],
			{ timeout: 30_000, windowsHide: true, maxBuffer: 1024 * 1024 },
		);
		const location = stdout.trim().split(/\r?\n/).filter(Boolean).pop();
		if (!location) return null;
		await stat(path.join(location, "SnippingTool", "oneocr.dll"));
		return location;
	} catch {
		return null;
	}
}

async function defaultStageRuntime(installLocation: string, runtimeDir: string): Promise<void> {
	await mkdir(runtimeDir, { recursive: true });
	const source = path.join(installLocation, "SnippingTool");
	for (const file of RUNTIME_FILES) {
		const destination = path.join(runtimeDir, file);
		try {
			await stat(destination);
			continue;
		} catch {
			// Not staged yet — copy below.
		}
		await copyFile(path.join(source, file), destination);
	}
}

interface KoffiLike {
	load: (path: string) => {
		func: (name: string, retType: string, argTypes: string[]) => (...args: unknown[]) => unknown;
	};
	struct: (name: string, fields: Record<string, string>) => unknown;
}

/**
 * Khởi tạo native API từ runtime dir: SetDllDirectory → load oneocr.dll →
 * tạo pipeline dùng chung (model nạp 1 lần). Trả về hàm run nhận BGRA.
 */
async function defaultCreateNative(runtimeDir: string): Promise<OneocrNativeApi> {
	const require = createRequire(import.meta.url);
	let koffi: KoffiLike;
	try {
		koffi = require("koffi");
	} catch (error) {
		const message = "koffi is not installed.";
		const unavailable = new SnippingToolOcrUnavailableError(message);
		(unavailable as Error & { cause?: unknown }).cause = error;
		throw unavailable;
	}

	const kernel32 = koffi.load("kernel32.dll");
	kernel32.func("SetDllDirectoryW", "bool", ["str16"])(runtimeDir);
	const oneocr = koffi.load(path.join(runtimeDir, "oneocr.dll"));

	// koffi registers types per-process; a second engine instance reuses it.
	try {
		koffi.struct("OneocrImg", {
			t: "int",
			col: "int",
			row: "int",
			unk: "int",
			step: "int64",
			data: "void *",
		});
	} catch {
		// Already registered by an earlier engine instance in this process.
	}

	const check = (ret: unknown, what: string) => {
		if (Number(ret) !== 0)
			throw new SnippingToolOcrUnavailableError(`${what} failed: ${String(ret)}`);
	};

	const CreateOcrInitOptions = oneocr.func("CreateOcrInitOptions", "int64", ["int64 *"]);
	const OcrInitOptionsSetUseModelDelayLoad = oneocr.func(
		"OcrInitOptionsSetUseModelDelayLoad",
		"int64",
		["int64", "int8"],
	);
	const CreateOcrPipeline = oneocr.func("CreateOcrPipeline", "int64", [
		"str",
		"str",
		"int64",
		"int64 *",
	]);
	const CreateOcrProcessOptions = oneocr.func("CreateOcrProcessOptions", "int64", ["int64 *"]);
	const OcrProcessOptionsSetMaxRecognitionLineCount = oneocr.func(
		"OcrProcessOptionsSetMaxRecognitionLineCount",
		"int64",
		["int64", "int64"],
	);
	const RunOcrPipeline = oneocr.func("RunOcrPipeline", "int64", [
		"int64",
		"OneocrImg *",
		"int64",
		"int64 *",
	]);
	const GetOcrLineCount = oneocr.func("GetOcrLineCount", "int64", ["int64", "int64 *"]);
	const GetOcrLine = oneocr.func("GetOcrLine", "int64", ["int64", "int64", "int64 *"]);
	const GetOcrLineContent = oneocr.func("GetOcrLineContent", "int64", ["int64", "void *"]);
	const GetOcrLineBoundingBox = oneocr.func("GetOcrLineBoundingBox", "int64", ["int64", "float *"]);
	const ucrt = koffi.load("ucrtbase.dll");
	const strlen = ucrt.func("strlen", "uint64", ["void *"]);
	const memcpy = ucrt.func("memcpy", "void *", ["void *", "void *", "uint64"]);

	const handle = (buf: Buffer) => buf.readBigInt64LE(0);
	const ctxBuf = Buffer.alloc(8);
	check(CreateOcrInitOptions(ctxBuf), "CreateOcrInitOptions");
	const ctx = handle(ctxBuf);
	check(OcrInitOptionsSetUseModelDelayLoad(ctx, 0), "OcrInitOptionsSetUseModelDelayLoad");
	const pipelineBuf = Buffer.alloc(8);
	check(
		CreateOcrPipeline(path.join(runtimeDir, "oneocr.onemodel"), OCR_MODEL_KEY, ctx, pipelineBuf),
		"CreateOcrPipeline",
	);
	const pipeline = handle(pipelineBuf);
	const optionsBuf = Buffer.alloc(8);
	check(CreateOcrProcessOptions(optionsBuf), "CreateOcrProcessOptions");
	const options = handle(optionsBuf);
	check(OcrProcessOptionsSetMaxRecognitionLineCount(options, 1000n), "SetMaxRecognitionLineCount");

	return {
		async run({ width, height, bgra }) {
			const img = { t: 3, col: width, row: height, unk: 0, step: BigInt(4 * width), data: bgra };
			const instanceBuf = Buffer.alloc(8);
			check(RunOcrPipeline(pipeline, img, options, instanceBuf), "RunOcrPipeline");
			const instance = handle(instanceBuf);

			const countBuf = Buffer.alloc(8);
			check(GetOcrLineCount(instance, countBuf), "GetOcrLineCount");
			const count = Number(handle(countBuf));

			const blocks: SnippingToolOcrBlock[] = [];
			for (let i = 0n; i < BigInt(count); i++) {
				const lineBuf = Buffer.alloc(8);
				check(GetOcrLine(instance, i, lineBuf), `GetOcrLine(${i})`);
				const line = handle(lineBuf);

				const contentPtrBuf = Buffer.alloc(8);
				check(GetOcrLineContent(line, contentPtrBuf), "GetOcrLineContent");
				const charPtr = contentPtrBuf.readBigUInt64LE(0);
				let text = "";
				if (charPtr !== 0n) {
					const len = Number(strlen(charPtr));
					if (len > 0) {
						const out = Buffer.alloc(len);
						memcpy(out, charPtr, BigInt(len));
						text = out.toString("utf-8");
					}
				}

				const boxPtrBuf = Buffer.alloc(8);
				check(GetOcrLineBoundingBox(line, boxPtrBuf), "GetOcrLineBoundingBox");
				const boxPtr = boxPtrBuf.readBigUInt64LE(0);
				const floats = Buffer.alloc(32);
				memcpy(floats, boxPtr, 32);
				const f = new Float32Array(floats.buffer);
				const xs = [f[0], f[2], f[4], f[6]];
				const ys = [f[1], f[3], f[5], f[7]];
				const minX = Math.max(Math.min(...xs), 0);
				const minY = Math.max(Math.min(...ys), 0);
				const maxX = Math.min(...xs);
				const maxY = Math.min(...ys);

				if (text.trim()) {
					blocks.push({
						text: text.trim(),
						confidence: 1,
						box: {
							x: Math.round(minX),
							y: Math.round(minY),
							width: Math.max(Math.round(maxX - minX), 1),
							height: Math.max(Math.round(maxY - minY), 1),
						},
					});
				}
			}
			return { blocks };
		},
	};
}

import { createRequire } from "node:module";

function defaultBundledRuntimeDir(): string | null {
	if (process.env.OPENSCREEN_ONEOCR_RUNTIME) return process.env.OPENSCREEN_ONEOCR_RUNTIME;
	try {
		const { app } = require("electron") as typeof import("electron");
		if (app?.isPackaged) return path.join(process.resourcesPath, "ocr-runtime");
	} catch {
		// Non-Electron context (tests): no bundled runtime unless injected.
	}
	const devDir = path.resolve(process.cwd(), "resources", "oneocr-runtime");
	return devDir;
}

/**
 * Engine chính dùng model Snipping Tool. Pipeline + model giữ ấm suốt tiến
 * trình (prewarm), nhận diện tuần tự trong hàng đợi như các engine khác.
 */
export class LocalSnippingToolOcrEngine {
	readonly providerId = "snipping-tool-local";

	private readonly resolvePackageLocation: () => Promise<string | null>;
	private readonly stageRuntime: (installLocation: string, runtimeDir: string) => Promise<void>;
	private readonly createNative: (runtimeDir: string) => Promise<OneocrNativeApi>;
	private readonly runtimeDir: string;
	private readonly bundledRuntimeDir: string | null;

	private readyPromise: Promise<OneocrNativeApi> | null = null;
	private recognitionQueue: Promise<unknown> = Promise.resolve();
	private disposed = false;

	constructor(options: SnippingToolOcrEngineOptions = {}) {
		this.resolvePackageLocation = options.resolvePackageLocation ?? resolveSnippingToolLocation;
		this.stageRuntime = options.stageRuntime ?? defaultStageRuntime;
		this.createNative = options.createNative ?? defaultCreateNative;
		this.runtimeDir = options.runtimeDir ?? path.join(process.cwd(), "ocr-runtime-local");
		this.bundledRuntimeDir =
			options.bundledRuntimeDir !== undefined
				? options.bundledRuntimeDir
				: defaultBundledRuntimeDir();
	}

	async prewarm(): Promise<void> {
		await this.enqueue(async () => {
			await this.getNative();
		});
	}

	async recognize(image: Buffer): Promise<SnippingToolOcrPayload> {
		return this.enqueue(async () => {
			const native = await this.getNative();
			const png = PNG.sync.read(image);
			const bgra = rgbaToBgra(png.data, png.width * png.height);
			return native.run({ width: png.width, height: png.height, bgra });
		}) as Promise<SnippingToolOcrPayload>;
	}

	async dispose(): Promise<void> {
		this.disposed = true;
		this.readyPromise = null;
	}

	private enqueue<T>(task: () => Promise<T>): Promise<T> {
		const run = this.recognitionQueue.then(task, task);
		this.recognitionQueue = run.catch(() => undefined);
		return run;
	}

	private async getNative(): Promise<OneocrNativeApi> {
		if (this.disposed) throw new SnippingToolOcrUnavailableError("Engine has been disposed.");
		if (!this.readyPromise) {
			this.readyPromise = (async () => {
				// 1) Runtime bundled with this build (resources/ocr-runtime, staged
				//    by scripts/stage-oneocr-runtime.mjs — internal builds only).
				//    The bundled layout is flat (files at the dir root).
				if (this.bundledRuntimeDir) {
					try {
						await mkdir(this.runtimeDir, { recursive: true });
						for (const file of RUNTIME_FILES) {
							const destination = path.join(this.runtimeDir, file);
							try {
								await stat(destination);
								continue;
							} catch {
								// Not staged yet — copy below.
							}
							await copyFile(path.join(this.bundledRuntimeDir, file), destination);
						}
						return await this.createNative(this.runtimeDir);
					} catch (error) {
						console.warn("[snipping-ocr] bundled runtime unusable:", error);
					}
				}

				// 2) Extract from the locally installed Snipping Tool.
				const installLocation = await this.resolvePackageLocation();
				if (!installLocation) {
					throw new SnippingToolOcrUnavailableError(
						"No bundled oneocr runtime and Snipping Tool (Microsoft.ScreenSketch) is not installed.",
					);
				}
				await this.stageRuntime(installLocation, this.runtimeDir);
				return this.createNative(this.runtimeDir);
			})().catch((error) => {
				this.readyPromise = null;
				throw error;
			});
		}
		return this.readyPromise;
	}
}

function rgbaToBgra(rgba: Buffer, pixelCount: number): Buffer {
	const bgra = Buffer.alloc(pixelCount * 4);
	for (let i = 0; i < pixelCount; i++) {
		bgra[i * 4] = rgba[i * 4 + 2];
		bgra[i * 4 + 1] = rgba[i * 4 + 1];
		bgra[i * 4 + 2] = rgba[i * 4];
		bgra[i * 4 + 3] = rgba[i * 4 + 3];
	}
	return bgra;
}
