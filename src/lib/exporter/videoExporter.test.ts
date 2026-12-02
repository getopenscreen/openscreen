import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	applyEncoderPreferenceHint,
	buildEncoderConfigCandidates,
	ENCODER_PREFERENCES,
	getEncoderPreferenceOrder,
	getSourceCopyFastPathBlockers,
	isSourceCopyFastPathEligible,
	resolveExportFrameRate,
	VideoExporter,
	type VideoExporterConfig,
} from "./videoExporter";

function createConfig(overrides: Partial<VideoExporterConfig> = {}): VideoExporterConfig {
	return {
		videoUrl: "recording.mp4",
		width: 1920,
		height: 1080,
		frameRate: 60,
		bitrate: 30_000_000,
		wallpaper: "#000000",
		zoomRegions: [],
		trimRegions: [],
		speedRegions: [],
		showShadow: false,
		shadowIntensity: 0,
		showBlur: false,
		cropRegion: { x: 0, y: 0, width: 1, height: 1 },
		...overrides,
	};
}

describe("isSourceCopyFastPathEligible", () => {
	it("allows a no-op MP4 export at source dimensions", () => {
		expect(
			isSourceCopyFastPathEligible(createConfig(), {
				width: 1920,
				height: 1080,
			}),
		).toBe(true);
	});

	it("rejects timeline edits and frame-level effects", () => {
		const videoInfo = { width: 1920, height: 1080 };

		expect(
			isSourceCopyFastPathEligible(
				createConfig({ trimRegions: [{ id: "trim", startMs: 100, endMs: 200 }] }),
				videoInfo,
			),
		).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({
					speedRegions: [{ id: "speed", startMs: 100, endMs: 200, speed: 1.5 }],
				}),
				videoInfo,
			),
		).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({
					zoomRegions: [
						{
							id: "zoom",
							startMs: 100,
							endMs: 200,
							depth: 2,
							focus: { cx: 0.5, cy: 0.5 },
						},
					],
				}),
				videoInfo,
			),
		).toBe(false);
		expect(isSourceCopyFastPathEligible(createConfig({ showBlur: true }), videoInfo)).toBe(false);
	});

	it("rejects resizing and overlays", () => {
		const videoInfo = { width: 1920, height: 1080 };

		expect(isSourceCopyFastPathEligible(createConfig({ width: 1280 }), videoInfo)).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({
					cursorScale: 2,
				}),
				videoInfo,
			),
		).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({
					cursorScale: 2,
					cursorRecordingData: {
						version: 2,
						provider: "native",
						assets: [
							{
								id: "cursor",
								platform: "win32",
								imageDataUrl: "data:image/png;base64,AA==",
								width: 32,
								height: 32,
								hotspotX: 0,
								hotspotY: 0,
							},
						],
						samples: [{ timeMs: 0, cx: 0.5, cy: 0.5, visible: true, assetId: "cursor" }],
					},
				}),
				videoInfo,
			),
		).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({ videoPosition: { cx: 0.25, cy: 0.75 } }),
				videoInfo,
			),
		).toBe(false);
		expect(isSourceCopyFastPathEligible(createConfig({ videoScale: 0.5 }), videoInfo)).toBe(false);
		expect(
			isSourceCopyFastPathEligible(
				createConfig({
					videoTransformKeyframes: [
						{ id: "video-keyframe-1", timeMs: 0, position: null, scale: 0.5 },
					],
				}),
				videoInfo,
			),
		).toBe(false);
	});

	it("rejects source-copy export when an added audio track must be mixed", () => {
		expect(
			getSourceCopyFastPathBlockers(
				createConfig({
					audioRegions: [
						{
							id: "audio-1",
							startMs: 0,
							endMs: 1000,
							sourceUrl: "file:///music/theme.mp3",
							volume: 1,
						},
					],
				}),
				{ width: 1920, height: 1080 },
			),
		).toContain("added audio tracks are present");
	});

	it("rejects source-copy export when added videos must be composed", () => {
		expect(
			getSourceCopyFastPathBlockers(
				createConfig({
					videoRegions: [
						{
							id: "video-component-1",
							startMs: 0,
							endMs: 1000,
							sourcePath: "component.mp4",
							name: "component.mp4",
							sourceDurationMs: 1000,
							position: { x: 10, y: 10 },
							size: { width: 40, height: 40 },
							zIndex: 1,
						},
					],
				}),
				{ width: 1920, height: 1080 },
			),
		).toContain("video components are present");
	});

	it("rejects source-copy export when a blank slide must replace the recording", () => {
		expect(
			getSourceCopyFastPathBlockers(
				createConfig({
					blankSlideRegions: [{ id: "blank-slide-1", startMs: 0, endMs: 1000 }],
				}),
				{ width: 1920, height: 1080 },
			),
		).toContain("blank slides are present");
	});
});

describe("getSourceCopyFastPathBlockers", () => {
	it("reports the source-size mismatch that blocks copy-only export", () => {
		expect(
			getSourceCopyFastPathBlockers(createConfig({ height: 1080 }), {
				width: 1920,
				height: 1032,
			}),
		).toContain("output-size 1920x1080 differs from source 1920x1032");
	});
});

describe("encoder selection", () => {
	// exportWithEncoderPreference drives the real decoder, renderer and encoder;
	// these tests replace it to exercise only the retry policy around it.
	beforeEach(() => {
		// The learned-preference cache is module state; start each test on the
		// default order so assertions stay independent of earlier successes.
		applyEncoderPreferenceHint(undefined);
	});
	type Attempt = (preference: HardwareAcceleration) => Promise<unknown>;
	function exporterWith(attempt: Attempt) {
		const exporter = new VideoExporter(createConfig());
		const internals = exporter as unknown as {
			exportWithEncoderPreference: Attempt;
			cleanup: () => void;
		};
		internals.exportWithEncoderPreference = vi.fn(attempt);
		internals.cleanup = vi.fn();
		return {
			exporter,
			attempts: internals.exportWithEncoderPreference as ReturnType<typeof vi.fn>,
		};
	}

	it("tries the hardware encoder before software on every platform", () => {
		expect(ENCODER_PREFERENCES).toEqual(["prefer-hardware", "prefer-software"]);
	});

	it("uses hardware alone when it succeeds", async () => {
		const { exporter, attempts } = exporterWith(async () => ({ success: true }));
		await expect(exporter.export()).resolves.toEqual({ success: true });
		expect(attempts.mock.calls.map(([preference]) => preference)).toEqual(["prefer-hardware"]);
	});

	it("falls back to software when the hardware encoder fails or stalls", async () => {
		vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const { exporter, attempts } = exporterWith(async (preference) => {
			if (preference === "prefer-hardware") {
				throw new Error("The hardware video encoder stopped responding.");
			}
			return { success: true };
		});
		await expect(exporter.export()).resolves.toEqual({ success: true });
		expect(attempts.mock.calls.map(([preference]) => preference)).toEqual([
			"prefer-hardware",
			"prefer-software",
		]);
	});

	it("reports the last error when neither encoder can export", async () => {
		vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const { exporter } = exporterWith(async (preference) => {
			throw new Error(`${preference} unavailable`);
		});
		await expect(exporter.export()).resolves.toEqual({
			success: false,
			error: "prefer-software unavailable",
		});
	});
});

describe("resolveExportFrameRate", () => {
	it("renders at the source rate when the source is lower", () => {
		expect(resolveExportFrameRate(30, 60)).toBe(30);
		expect(resolveExportFrameRate(29.97, 60)).toBe(30);
		expect(resolveExportFrameRate(23.976, 60)).toBe(24);
	});

	it("keeps the requested rate for high-frame-rate sources", () => {
		expect(resolveExportFrameRate(60, 60)).toBe(60);
		expect(resolveExportFrameRate(120, 60)).toBe(60);
	});

	it("never raises a deliberately low requested rate", () => {
		expect(resolveExportFrameRate(30, 15)).toBe(15);
	});

	it("keeps the requested rate while speed regions are active", () => {
		expect(
			resolveExportFrameRate(30, 60, [{ id: "speed", startMs: 0, endMs: 1000, speed: 2 }]),
		).toBe(60);
	});

	it("falls back to the requested rate on unusable metadata", () => {
		expect(resolveExportFrameRate(Number.NaN, 60)).toBe(60);
		expect(resolveExportFrameRate(0, 60)).toBe(60);
	});
});

describe("buildEncoderConfigCandidates", () => {
	it("orders quantizer mode first, then the bitrate fallback, per codec", () => {
		const candidates = buildEncoderConfigCandidates(
			{
				codecs: ["avc1.640033"],
				width: 1920,
				height: 1080,
				bitrate: 30_000_000,
				frameRate: 60,
				quantizer: 22,
			},
			"prefer-hardware",
		);
		expect(candidates.map((candidate) => candidate.bitrateMode)).toEqual(["quantizer", "variable"]);
		expect(candidates[0]).toMatchObject({
			codec: "avc1.640033",
			width: 1920,
			height: 1080,
			bitrate: 30_000_000,
			framerate: 60,
			latencyMode: "quality",
			hardwareAcceleration: "prefer-hardware",
		});
	});

	it("probes codec-major so the preferred codec's fallbacks come before the next codec", () => {
		const candidates = buildEncoderConfigCandidates(
			{
				codecs: ["hev1.1.6.L120.B0", "avc1.640033"],
				width: 1920,
				height: 1080,
				bitrate: 30_000_000,
				frameRate: 60,
				quantizer: 22,
			},
			"prefer-hardware",
		);
		expect(candidates.map((candidate) => candidate.codec)).toEqual([
			"hev1.1.6.L120.B0",
			"hev1.1.6.L120.B0",
			"avc1.640033",
			"avc1.640033",
		]);
		expect(candidates.map((candidate) => candidate.bitrateMode)).toEqual([
			"quantizer",
			"variable",
			"quantizer",
			"variable",
		]);
	});

	it("only emits the bitrate candidate when no quantizer is requested", () => {
		const candidates = buildEncoderConfigCandidates(
			{
				codecs: [],
				width: 1280,
				height: 720,
				bitrate: 10_000_000,
				frameRate: 30,
			},
			"prefer-software",
		);
		expect(candidates).toHaveLength(1);
		expect(candidates[0]).toMatchObject({
			codec: "avc1.640033",
			bitrateMode: "variable",
			hardwareAcceleration: "prefer-software",
		});
	});
});

describe("encoder preference cache", () => {
	// vi.resetModules + dynamic import keeps this module-level cache isolated
	// from the shared module instance the encoder-selection tests above use.
	async function freshModule() {
		vi.resetModules();
		return import("./videoExporter");
	}

	it("keeps the known-good encoder first after it is learned", async () => {
		const module = await freshModule();
		expect(module.getEncoderPreferenceOrder()).toEqual(["prefer-hardware", "prefer-software"]);
		module.applyEncoderPreferenceHint("prefer-software");
		expect(module.getEncoderPreferenceOrder()).toEqual(["prefer-software", "prefer-hardware"]);
	});

	it("clears back to the default order when the hint is empty", async () => {
		const module = await freshModule();
		module.applyEncoderPreferenceHint("prefer-software");
		module.applyEncoderPreferenceHint(undefined);
		expect(module.getEncoderPreferenceOrder()).toEqual(ENCODER_PREFERENCES);
	});
});
