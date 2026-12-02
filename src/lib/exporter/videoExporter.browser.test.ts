import { describe, expect, it } from "vitest";
import clipUrl from "../../../tests/fixtures/clip-colors-and-tone.webm?url";
import sampleVideoUrl from "../../../tests/fixtures/sample.webm?url";
import { BackgroundLoadError } from "../wallpaper";
import { StreamingVideoDecoder } from "./streamingDecoder";
import type { ExportProgress } from "./types";
import { resolveExportFrameRate, VideoExporter } from "./videoExporter";

/** Counts MP4 stsz sample tables (video samples = the largest table). */
function countLargestStszTable(bytes: Uint8Array): number {
	let largest = 0;
	let offset = 0;
	for (;;) {
		const boxStart = bytes.indexOf(0x73, offset); // "s"
		if (boxStart < 0 || boxStart + 16 > bytes.length) break;
		offset = boxStart + 1;
		if (
			bytes[boxStart + 1] === 0x74 && // "t"
			bytes[boxStart + 2] === 0x73 && // "s"
			bytes[boxStart + 3] === 0x7a // "z"
		) {
			const view = new DataView(bytes.buffer, bytes.byteOffset + boxStart + 4);
			const sampleCount = view.getUint32(8);
			largest = Math.max(largest, sampleCount);
		}
	}
	return largest;
}

describe("VideoExporter (real browser)", () => {
	it("exports a valid MP4 blob from a real video", async () => {
		const progressEvents: ExportProgress[] = [];

		const exporter = new VideoExporter({
			videoUrl: sampleVideoUrl,
			width: 320,
			height: 180,
			frameRate: 15,
			bitrate: 1_000_000,
			wallpaper: "#1a1a2e",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
			onProgress: (p) => progressEvents.push(p),
		});

		const result = await exporter.export();

		expect(result.success, result.error).toBe(true);
		expect(result.viaWorker).toBe(true);
		expect(result.blob).toBeInstanceOf(Blob);

		const buf = await result.blob!.arrayBuffer();
		const bytes = new Uint8Array(buf);
		const ftyp = new TextDecoder().decode(bytes.slice(4, 8));
		expect(ftyp).toBe("ftyp");

		expect(result.blob!.size).toBeGreaterThan(1024);

		expect(progressEvents.length).toBeGreaterThan(0);

		const finalizing = progressEvents.filter((p) => p.phase === "finalizing");
		expect(finalizing.length).toBeGreaterThan(0);
		expect(finalizing.at(-1)!.percentage).toBe(100);
	});

	it("exports the source audio track through the concurrent audio pass", async () => {
		// No slides, trims, speeds or added clips: this configuration takes the
		// plain source-audio path, which decodes through a dedicated demuxer
		// while the video frame loop is still running.
		const exporter = new VideoExporter({
			videoUrl: clipUrl,
			width: 320,
			height: 180,
			frameRate: 15,
			bitrate: 1_000_000,
			wallpaper: "#1a1a2e",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
		});

		const result = await exporter.export();
		expect(result.success, result.error).toBe(true);

		const context = new AudioContext();
		try {
			const audio = await context.decodeAudioData(await result.blob!.arrayBuffer());
			// The fixture is a ~3 s clip that carries a continuous tone.
			expect(audio.duration).toBeGreaterThan(2.8);
			expect(audio.duration).toBeLessThan(3.4);
			const data = audio.getChannelData(0);
			const samples = data.slice(0, Math.min(data.length, audio.sampleRate * 2));
			const rms = Math.sqrt(
				samples.reduce((sum, value) => sum + value * value, 0) / samples.length,
			);
			expect(rms).toBeGreaterThan(0.01);
		} finally {
			await context.close();
		}
	});

	it("exports successfully with an image wallpaper (served by Vite dev server)", async () => {
		const exporter = new VideoExporter({
			videoUrl: sampleVideoUrl,
			width: 320,
			height: 180,
			frameRate: 15,
			bitrate: 1_000_000,
			wallpaper: "/wallpapers/wallpaper1.jpg",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
		});

		const result = await exporter.export();
		expect(result.success, result.error).toBe(true);
		expect(result.blob!.size).toBeGreaterThan(1024);
	});

	it("adapts output frame rate down to a lower-fps source", async () => {
		const decoder = new StreamingVideoDecoder();
		const info = await decoder.loadMetadata(sampleVideoUrl);
		decoder.destroy();

		const exporter = new VideoExporter({
			videoUrl: sampleVideoUrl,
			width: 320,
			height: 180,
			frameRate: 60,
			bitrate: 1_000_000,
			wallpaper: "#1a1a2e",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
		});

		const result = await exporter.export();
		expect(result.success, result.error).toBe(true);
		expect(result.blob).toBeInstanceOf(Blob);

		const bytes = new Uint8Array(await result.blob!.arrayBuffer());
		const sampleCount = countLargestStszTable(bytes);
		const expectedFrames = Math.round(info.duration * resolveExportFrameRate(info.frameRate, 60));
		console.info(
			`[fps-adaptation] source ${info.frameRate.toFixed(2)} fps, ${info.duration.toFixed(2)} s -> expected ~${expectedFrames} frames, got ${sampleCount}`,
		);
		expect(sampleCount).toBeGreaterThanOrEqual(expectedFrames - 2);
		expect(sampleCount).toBeLessThanOrEqual(expectedFrames + 2);
	});

	it("streams the export to outputPath chunks instead of a blob", async () => {
		const chunks: { position: number; data: ArrayBuffer }[] = [];
		let closed = false;
		// The streaming path talks to the Electron bridge; stub it to collect
		// the positioned writes so the assembled file image can be verified.
		// readBinaryFile must keep working: the worker preload uses it for
		// non-http URLs, so mirror its fetch fallback here.
		window.electronAPI = {
			readBinaryFile: async (url: string) => {
				try {
					const response = await fetch(url);
					if (!response.ok) return { success: false, message: "Fetch failed" };
					return { success: true, data: await response.arrayBuffer() };
				} catch (error) {
					return { success: false, error: String(error) };
				}
			},
			appendExportChunk: async (_path: string, position: number, data: ArrayBuffer) => {
				chunks.push({ position, data });
				return { success: true };
			},
			closeExportFile: async () => {
				closed = true;
				return { success: true };
			},
		} as unknown as typeof window.electronAPI;

		try {
			const decoder = new StreamingVideoDecoder();
			const info = await decoder.loadMetadata(sampleVideoUrl);
			decoder.destroy();

			const exporter = new VideoExporter({
				videoUrl: sampleVideoUrl,
				width: 320,
				height: 180,
				frameRate: 60,
				bitrate: 1_000_000,
				wallpaper: "#1a1a2e",
				zoomRegions: [],
				showShadow: false,
				shadowIntensity: 0,
				showBlur: false,
				cropRegion: { x: 0, y: 0, width: 1, height: 1 },
				outputPath: "C:\\fake\\streamed-export.mp4",
			});

			const result = await exporter.export();
			expect(result.success, result.error).toBe(true);
			expect(result.writtenToPath).toBe(true);
			expect(result.blob).toBeUndefined();
			expect(chunks.length).toBeGreaterThan(0);
			expect(closed).toBe(true);

			// Reassemble the positioned chunks into the file image and verify it
			// is a valid MP4 with the adapted frame count.
			let size = 0;
			for (const chunk of chunks) size = Math.max(size, chunk.position + chunk.data.byteLength);
			const file = new Uint8Array(size);
			for (const chunk of chunks) file.set(new Uint8Array(chunk.data), chunk.position);

			const ftyp = new TextDecoder().decode(file.slice(4, 8));
			expect(ftyp).toBe("ftyp");
			const sampleCount = countLargestStszTable(file);
			const expectedFrames = Math.round(info.duration * resolveExportFrameRate(info.frameRate, 60));
			expect(sampleCount).toBeGreaterThanOrEqual(expectedFrames - 2);
			expect(sampleCount).toBeLessThanOrEqual(expectedFrames + 2);
		} finally {
			delete (window as unknown as { electronAPI?: unknown }).electronAPI;
		}
	});

	it("falls back to H.264 when a preferred codec is unsupported", async () => {
		// chrome-headless-shell ships no HEVC encoder, so the probe must land
		// on the H.264 fallback while the export still succeeds.
		const exporter = new VideoExporter({
			videoUrl: sampleVideoUrl,
			width: 320,
			height: 180,
			frameRate: 60,
			bitrate: 1_000_000,
			wallpaper: "#1a1a2e",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
			codecCandidates: ["hev1.1.6.L120.B0", "avc1.640033"],
		});

		const result = await exporter.export();
		expect(result.success, result.error).toBe(true);
		expect(result.codec).toBe("avc1.640033");
	});

	it("throws BackgroundLoadError when wallpaper fails to load (no silent black fallback)", async () => {
		const exporter = new VideoExporter({
			videoUrl: sampleVideoUrl,
			width: 320,
			height: 180,
			frameRate: 15,
			bitrate: 1_000_000,
			wallpaper: "/wallpapers/does-not-exist.jpg",
			zoomRegions: [],
			showShadow: false,
			shadowIntensity: 0,
			showBlur: false,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
		});

		const rejection = exporter.export();
		await expect(rejection).rejects.toBeInstanceOf(BackgroundLoadError);
		await expect(rejection).rejects.toMatchObject({
			url: expect.stringContaining("does-not-exist"),
		});
	});
});
