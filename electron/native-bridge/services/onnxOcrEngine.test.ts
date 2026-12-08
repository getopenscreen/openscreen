import path from "node:path";
import { PNG } from "pngjs";
import { describe, expect, it, vi } from "vitest";
import {
	cropRegion,
	ctcDecode,
	detRegions,
	LocalOnnxOcrEngine,
	type OnnxSessionLike,
	type OnnxTensorLike,
	resizeBilinear,
	rotate180,
	sortReadingOrder,
} from "./onnxOcrEngine";

function tensor(dims: number[], data: number[]): OnnxTensorLike {
	return { dims, data: new Float32Array(data) };
}

function fakeSession(output: OnnxTensorLike): OnnxSessionLike {
	return {
		inputNames: ["x"],
		outputNames: ["y"],
		run: vi.fn(async () => ({ y: output })),
		release: vi.fn(async () => undefined),
	};
}

describe("ctcDecode", () => {
	it("decodes the space class as a character and re-emits after non-blank frames", () => {
		// classes = [blank, "O", "K", "?", " "] → dictionary + blank + space
		const dict = ["O", "K", "?"];
		const classes = dict.length + 2;
		const frame = (index: number, value: number) => {
			const out = new Array<number>(classes).fill(0.01);
			out[index] = value;
			return out;
		};
		const probs = new Float32Array([
			...frame(1, 0.9), // O
			...frame(2, 0.8), // K
			...frame(4, 0.7), // space decodes as a real character
			...frame(2, 0.85), // K after a non-blank frame decodes again
		]);
		expect(ctcDecode(probs, dict).text).toBe("OK K");
	});

	it("collapses consecutive repeated frames into one character", () => {
		const dict = ["O", "K", "?"];
		const classes = dict.length + 2;
		const frame = (index: number, value: number) => {
			const out = new Array<number>(classes).fill(0.01);
			out[index] = value;
			return out;
		};
		// Two K frames with no blank between them decode as a single K; a blank
		// between repeats is what emits the character twice.
		const probs = new Float32Array([
			...frame(1, 0.9), // O
			...frame(2, 0.8), // K
			...frame(2, 0.85), // K again, no blank → collapsed
		]);
		expect(ctcDecode(probs, dict).text).toBe("OK");
	});

	it("returns empty text and zero confidence for blank-only output", () => {
		const probs = new Float32Array([1, 0.01, 0.01, 1, 0.01, 0.01]);
		const result = ctcDecode(probs, ["A"]);
		expect(result.text).toBe("");
		expect(result.confidence).toBe(0);
	});
});

describe("detRegions", () => {
	it("dilates the map, finds regions, and expands them by the unclip ratio", () => {
		const width = 64;
		const height = 32;
		const prob = new Float32Array(width * height);
		for (let y = 10; y < 20; y++) {
			for (let x = 20; x < 50; x++) prob[y * width + x] = 0.9;
		}

		const regions = detRegions(prob, width, height, {
			thresh: 0.3,
			boxThresh: 0.5,
			unclipRatio: 1.6,
		});
		expect(regions.length).toBe(1);
		const [region] = regions;
		// 3×3 dilation grows the 30×10 region to 32×12; then each side grows by
		// (w*h*(r-1))/(2*(w+h)) = (32*12*0.6)/88 = 2.618181…
		expect(region.x0).toBeCloseTo(16.381818181818183, 10);
		expect(region.y0).toBeCloseTo(6.381818181818182, 10);
		expect(region.x1).toBeCloseTo(53.61818181818182, 10);
		expect(region.y1).toBeCloseTo(23.618181818181817, 10);
	});

	it("supports disabling dilation", () => {
		const width = 64;
		const height = 32;
		const prob = new Float32Array(width * height);
		for (let y = 10; y < 20; y++) {
			for (let x = 20; x < 50; x++) prob[y * width + x] = 0.9;
		}

		const regions = detRegions(prob, width, height, {
			thresh: 0.3,
			boxThresh: 0.5,
			unclipRatio: 1.6,
			useDilation: false,
		});
		expect(regions.length).toBe(1);
		const [region] = regions;
		// Without dilation the raw 30×10 region drives the unclip: offset 2.25.
		expect(region.x0).toBeCloseTo(17.75, 5);
		expect(region.y0).toBeCloseTo(7.75, 5);
		expect(region.x1).toBeCloseTo(52.25, 5);
		expect(region.y1).toBeCloseTo(22.25, 5);
	});

	it("ignores specks smaller than four pixels", () => {
		const prob = new Float32Array(8 * 8);
		prob[0] = 0.99;
		prob[9] = 0.99;
		const regions = detRegions(prob, 8, 8, {
			thresh: 0.3,
			boxThresh: 0.5,
			unclipRatio: 1.6,
			useDilation: false,
		});
		expect(regions).toEqual([]);
	});
});

describe("sortReadingOrder", () => {
	it("orders top-to-bottom, left-to-right within a visual band", () => {
		const box = (x: number, y: number) => ({ x, y, width: 10, height: 10 });
		const ordered = sortReadingOrder([box(200, 0), box(0, 2), box(100, 30), box(0, 28)]);
		expect(ordered.map((b) => `${b.x},${b.y}`)).toEqual(["0,2", "200,0", "0,28", "100,30"]);
	});
});

describe("image helpers", () => {
	it("crops a region and rotates it 180 degrees", () => {
		const width = 4;
		const data = new Uint8Array(width * 4 * 4);
		for (let i = 0; i < width * 4; i++) data[i * 4] = i; // R channel varies per pixel
		const image = { data, width, height: 4 };
		const crop = cropRegion(image, { x: 1, y: 1, width: 2, height: 2 });
		expect(crop.width).toBe(2);
		expect(crop.height).toBe(2);
		expect(crop.data[0]).toBe(data[(4 * 1 + 1) * 4]);

		const rotated = rotate180(crop);
		expect(rotated.data[0]).toBe(crop.data[(2 * 1 + 1) * 4]);
	});

	it("resizes bilinearly without changing single-pixel scale", () => {
		const image = {
			data: new Uint8Array([10, 20, 30, 255, 40, 60, 80, 255]),
			width: 2,
			height: 1,
		};
		expect(resizeBilinear(image, 2, 1)).toBe(image);
		const up = resizeBilinear(image, 4, 1);
		expect(up.width).toBe(4);
		expect(up.data[0]).toBe(10);
		expect(up.data[12]).toBe(40);
		// Midpoint between the 10 and 40 on the R channel.
		expect(up.data[4]).toBeGreaterThanOrEqual(20);
		expect(up.data[4]).toBeLessThanOrEqual(30);
	});
});

function solidPng(width: number, height: number): Buffer {
	const png = new PNG({ width, height });
	for (let i = 0; i < width * height; i++) {
		png.data[i * 4] = 255;
		png.data[i * 4 + 1] = 255;
		png.data[i * 4 + 2] = 255;
		png.data[i * 4 + 3] = 255;
	}
	return PNG.sync.write(png);
}

// classes = [blank, "O", "K", "?", " "]
const REC_DICT = ["O", "K", "?"];
const REC_CLASSES = REC_DICT.length + 2;

function recFrame(index: number, value: number): number[] {
	const out = new Array<number>(REC_CLASSES).fill(0.01);
	out[index] = value;
	return out;
}

function pipelineEngine(detOutput: OnnxTensorLike, recOutput: OnnxTensorLike) {
	const sessions: Record<string, OnnxSessionLike> = {
		"det.onnx": fakeSession(detOutput),
		"cls.onnx": fakeSession(tensor([1, 2], [0.9, 0.1])),
		"rec.onnx": fakeSession(recOutput),
	};
	return new LocalOnnxOcrEngine({
		resolveModelDirectory: async () => "/fake-models",
		createSession: async (modelPath) => {
			const session = sessions[path.basename(modelPath)];
			if (!session) throw new Error(`unexpected model ${modelPath}`);
			return session;
		},
		loadDictionary: async () => REC_DICT,
		detLimitSideLen: 64,
	});
}

describe("LocalOnnxOcrEngine", () => {
	it("runs detection, orientation, and recognition into pixel-space blocks", async () => {
		// Detector probability map: one text line on a 128x64 det plane.
		const detWidth = 128;
		const detHeight = 64;
		const prob = new Float32Array(detWidth * detHeight);
		for (let y = 20; y < 40; y++) {
			for (let x = 30; x < 90; x++) prob[y * detWidth + x] = 0.9;
		}
		const recProbs = new Float32Array([
			...recFrame(1, 0.9), // O
			...recFrame(2, 0.8), // K
			...recFrame(0, 0.99), // blank
			...recFrame(4, 0.7), // trailing space
		]);

		const engine = pipelineEngine(
			tensor([1, 1, detHeight, detWidth], Array.from(prob)),
			tensor([4, 1, REC_CLASSES], Array.from(recProbs)),
		);

		const payload = await engine.recognize(solidPng(128, 64));
		expect(payload.blocks.length).toBe(1);
		const [block] = payload.blocks;
		expect(block.text).toBe("OK");
		expect(block.confidence).toBeGreaterThan(0.7);
		// The det plane matches the source 1:1 here; dilation grows the region
		// to 62×22 and the unclip offset adds ≈4.87px per side.
		expect(block.box).toEqual({ x: 24, y: 14, width: 72, height: 32 });
	});

	it("caps the number of recognized lines with maxLineCount", async () => {
		const detWidth = 128;
		const detHeight = 64;
		const prob = new Float32Array(detWidth * detHeight);
		for (let x = 30; x < 90; x++) {
			for (let y = 6; y < 14; y++) prob[y * detWidth + x] = 0.9;
			for (let y = 44; y < 52; y++) prob[y * detWidth + x] = 0.9;
		}
		const sessions: Record<string, OnnxSessionLike> = {
			"det.onnx": fakeSession(tensor([1, 1, detHeight, detWidth], Array.from(prob))),
			"cls.onnx": fakeSession(tensor([1, 2], [0.9, 0.1])),
			"rec.onnx": fakeSession(tensor([1, 1, REC_CLASSES], recFrame(1, 0.9))),
		};
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => "/fake-models",
			createSession: async (modelPath) => {
				const session = sessions[path.basename(modelPath)];
				if (!session) throw new Error(`unexpected model ${modelPath}`);
				return session;
			},
			loadDictionary: async () => REC_DICT,
			detLimitSideLen: 64,
			maxLineCount: 1,
		});

		await expect(engine.recognize(solidPng(128, 64))).resolves.toEqual({
			blocks: [expect.objectContaining({ text: "O" })],
		});
	});

	it("prewarms sessions once and releases them on dispose", async () => {
		const released: OnnxSessionLike[] = [];
		const createSession = vi.fn(async (modelPath: string) => {
			const name = path.basename(modelPath);
			const session =
				name === "det.onnx"
					? fakeSession(tensor([1, 1, 8, 8], new Array(64).fill(0)))
					: name === "cls.onnx"
						? fakeSession(tensor([1, 2], [0.9, 0.1]))
						: fakeSession(tensor([1, 3], [1, 0.01, 0.01]));
			released.push(session);
			return session;
		});
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => "/fake-models",
			createSession,
			loadDictionary: async () => REC_DICT,
		});

		await engine.prewarm();
		await engine.prewarm();
		expect(createSession).toHaveBeenCalledTimes(3); // cached across prewarm calls

		await engine.dispose();
		expect(released.map((session) => session.release)).toHaveLength(3);
		expect(released.every((session) => vi.mocked(session.release!).mock.calls.length === 1)).toBe(
			true,
		);
	});

	it("throws a typed unavailable error when models are missing", async () => {
		const engine = new LocalOnnxOcrEngine({
			resolveModelDirectory: async () => null,
			createSession: async () => {
				throw new Error("sessions are not expected here");
			},
		});
		await expect(engine.recognize(solidPng(32, 32))).rejects.toThrow(/not present/);
	});
});
