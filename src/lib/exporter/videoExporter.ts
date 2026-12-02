import type { WebDemuxer } from "web-demuxer";
import type {
	AnnotationRegion,
	BlankSlideRegion,
	CropRegion,
	SpeedRegion,
	TrimRegion,
	VideoRegion,
	VideoTransformKeyframe,
	WebcamLayoutPreset,
	WebcamSizePreset,
	ZoomRegion,
} from "@/components/video-editor/types";
import { BackgroundLoadError } from "@/lib/wallpaper";
import type { CursorRecordingData } from "@/native/contracts";
import { getPlatform } from "@/utils/platformUtils";
import { AudioProcessor, type ExportAudioCodec, type ExternalAudioTrack } from "./audioEncoder";
import { WorkerExportRunner } from "./exportWorkerClient";
import { FrameRenderer } from "./frameRenderer";
import { decodeWithInsertedSlides, slideExportMetrics } from "./insertedSlideDecoder";
import { type MuxerChunkSink, VideoMuxer } from "./muxer";
import { StreamingVideoDecoder } from "./streamingDecoder";
import { TimestampedVideoFrameQueue } from "./timestampedVideoFrameQueue";
import type { ExportConfig, ExportProgress, ExportResult } from "./types";
import { VideoRegionFrameProvider } from "./videoRegionFrameProvider";

const ENCODER_STALL_TIMEOUT_MS = 15_000;
const ENCODER_FLUSH_TIMEOUT_MS = 20_000;

export interface VideoExporterConfig extends ExportConfig {
	videoUrl: string;
	webcamVideoUrl?: string;
	wallpaper: string;
	zoomRegions: ZoomRegion[];
	blankSlideRegions?: BlankSlideRegion[];
	trimRegions?: TrimRegion[];
	speedRegions?: SpeedRegion[];
	showShadow: boolean;
	shadowIntensity: number;
	showBlur: boolean;
	motionBlurAmount?: number;
	borderRadius?: number;
	padding?: number;
	videoPadding?: number;
	cropRegion: CropRegion;
	webcamLayoutPreset?: WebcamLayoutPreset;
	webcamMaskShape?: import("@/components/video-editor/types").WebcamMaskShape;
	webcamMirrored?: boolean;
	webcamReactiveZoom?: boolean;
	webcamSizePreset?: WebcamSizePreset;
	webcamPosition?: { cx: number; cy: number } | null;
	videoPosition?: { cx: number; cy: number } | null;
	videoScale?: number;
	videoTransformKeyframes?: VideoTransformKeyframe[];
	cursorRecordingData?: CursorRecordingData | null;
	cursorScale?: number;
	cursorSmoothing?: number;
	cursorMotionBlur?: number;
	cursorClickBounce?: number;
	cursorClipToBounds?: boolean;
	cursorTheme?: string;
	cursorHighlight?: boolean;
	cursorHighlightSize?: number;
	annotationRegions?: AnnotationRegion[];
	videoRegions?: VideoRegion[];
	audioRegions?: ExternalAudioTrack[];
	previewWidth?: number;
	previewHeight?: number;
	cursorTelemetry?: import("@/components/video-editor/types").CursorTelemetryPoint[];
	cursorClickTimestamps?: number[];
	onProgress?: (progress: ExportProgress) => void;
	/** Preloaded source bytes (worker mode): skips file I/O inside the worker. */
	sourceBlob?: Blob;
	webcamBlob?: Blob;
	videoRegionBlobs?: Map<string, Blob>;
	/** Absolute web-demuxer wasm URL (the worker cannot resolve page-relative URLs). */
	wasmUrl?: string;
	/** Platform hint so the worker never needs the Electron bridge. */
	platform?: string;
	/** Known-good encoder preference from a previous export; seeds the in-worker
	 *  preference order (the worker starts with fresh module state each run). */
	encoderPreferenceHint?: HardwareAcceleration;
	/** Full codec strings in probe order (e.g. HEVC first with the H.264
	 *  fallback). The winner is written back into config.codec. */
	codecCandidates?: string[];
	/**
	 * Worker mode: audio is decoded/encoded on the main thread (its pipeline
	 * needs DOM media elements) and streamed in as encoded chunks that this
	 * exporter muxes.
	 */
	externalAudio?: { codec: ExportAudioCodec } | null;
	/** Test/escape hatch: force the in-page pipeline even when workers exist. */
	disableWorkerExport?: boolean;
}

/**
 * Hardware first on every platform, software as the fallback. Windows used to
 * start with software, but on an Intel UHD 630 (D3D11) a 1920x1080@60 H.264
 * encode measured 66.5 ms/frame in software against 9.3 ms/frame in hardware,
 * which made software the dominant cost of an export. The hardware output was
 * decoded back and matched the source within normal compression error. A
 * hardware encoder that errors or stalls is still caught: export() retries the
 * whole export with the next preference.
 */
export const ENCODER_PREFERENCES: HardwareAcceleration[] = ["prefer-hardware", "prefer-software"];

/**
 * Encoder preference that most recently completed an export successfully.
 * The next export starts with it, so a machine whose hardware encoder stalls
 * does not re-render an entire video before reaching the software fallback on
 * every export of the session. Worker runs have fresh module state each time,
 * so the main thread reports the learned preference back into the result and
 * seeds the next worker run through `encoderPreferenceHint`.
 */
let lastGoodEncoderPreference: HardwareAcceleration | null = null;

/**
 * Applies the known-good preference learned from a previous export; `undefined`
 * clears the cache back to the default order (what a fresh worker's state is).
 */
export function applyEncoderPreferenceHint(preference: HardwareAcceleration | undefined): void {
	lastGoodEncoderPreference = preference ?? null;
}

/** Preference order for an export: the known-good encoder first, if any. */
export function getEncoderPreferenceOrder(): HardwareAcceleration[] {
	if (!lastGoodEncoderPreference) {
		return [...ENCODER_PREFERENCES];
	}
	return [
		lastGoodEncoderPreference,
		...ENCODER_PREFERENCES.filter((preference) => preference !== lastGoodEncoderPreference),
	];
}

/**
 * OBS-style encoder config candidates in probe order: codec-major (the
 * preferred codec's candidates all come before the fallback codec's) and
 * quality-based rate control (CQP/CRF via bitrateMode "quantizer") before the
 * bitrate fallback within each codec. Some hardware encoder stacks (Media
 * Foundation on Windows) reject quantizer mode outright, and some reject
 * whole codecs (HEVC/AV1 without hardware blocks), so every candidate must be
 * verified with VideoEncoder.isConfigSupported before configure()
 * (docs/engineering/export-encoders.md).
 */
export function buildEncoderConfigCandidates(
	base: Pick<ExportConfig, "width" | "height" | "bitrate" | "frameRate"> & {
		codecs: string[];
		quantizer?: number;
	},
	hardwareAcceleration: HardwareAcceleration,
): VideoEncoderConfig[] {
	const common = {
		width: base.width,
		height: base.height,
		bitrate: base.bitrate,
		framerate: base.frameRate,
		latencyMode: "quality" as const,
		hardwareAcceleration,
	};
	const candidates: VideoEncoderConfig[] = [];
	for (const codec of base.codecs.length > 0 ? base.codecs : ["avc1.640033"]) {
		if (base.quantizer !== undefined) {
			// In quantizer mode the encoder disregards bitrate; the value stays so
			// the probe and mux-side metadata still see a well-formed config.
			candidates.push({ ...common, codec, bitrateMode: "quantizer" });
		}
		candidates.push({ ...common, codec, bitrateMode: "variable" });
	}
	return candidates;
}

/**
 * Per-frame quantizer encode option for the codec family of `codec`. WebCodecs
 * carries the quantizer under a codec-specific key (avc/hevc/vp9/av1); the
 * option object is assembled dynamically because the TS lib typings lag the
 * per-codec encode options.
 */
function encoderQuantizerOption(
	codec: string | undefined,
	quantizer: number,
): Record<string, { quantizer: number }> | undefined {
	const family = codec
		? codec.startsWith("avc1")
			? "avc"
			: codec.startsWith("hev") || codec.startsWith("hvc")
				? "hevc"
				: codec.startsWith("vp09")
					? "vp9"
					: codec.startsWith("av01")
						? "av1"
						: undefined
		: undefined;
	if (!family) return undefined;
	return { [family]: { quantizer } };
}

const SOURCE_COPY_EPSILON = 0.0001;

/**
 * Output frame rate for an export: the source's own frame rate when it is
 * lower than requested, so a 30 fps screen recording renders half the frames
 * a fixed 60 fps pass would. Never raises above the requested rate (fixtures
 * and tests request low rates deliberately) and is skipped entirely when
 * speed regions are active — re-timed segments benefit from the extra frames.
 */
export function resolveExportFrameRate(
	sourceFrameRate: number,
	requestedFrameRate: number,
	speedRegions?: SpeedRegion[],
): number {
	if (hasActiveSpeedRegions(speedRegions)) return requestedFrameRate;
	if (!Number.isFinite(sourceFrameRate) || sourceFrameRate <= 0) return requestedFrameRate;
	if (Math.round(sourceFrameRate) >= requestedFrameRate) return requestedFrameRate;
	return Math.min(requestedFrameRate, Math.max(24, Math.round(sourceFrameRate)));
}

function hasActiveTimeRegions(regions?: Array<{ startMs: number; endMs: number }>) {
	return Boolean(regions?.some((region) => region.endMs - region.startMs > SOURCE_COPY_EPSILON));
}

function hasActiveSpeedRegions(regions?: SpeedRegion[]) {
	return Boolean(
		regions?.some(
			(region) =>
				region.endMs - region.startMs > SOURCE_COPY_EPSILON &&
				Math.abs(region.speed - 1) > SOURCE_COPY_EPSILON,
		),
	);
}

function hasNativeCursorOverlay(config: VideoExporterConfig) {
	return (config.cursorScale ?? 0) > 0;
}

function isDefaultCrop(cropRegion: CropRegion) {
	return (
		Math.abs(cropRegion.x) <= SOURCE_COPY_EPSILON &&
		Math.abs(cropRegion.y) <= SOURCE_COPY_EPSILON &&
		Math.abs(cropRegion.width - 1) <= SOURCE_COPY_EPSILON &&
		Math.abs(cropRegion.height - 1) <= SOURCE_COPY_EPSILON
	);
}

export function isSourceCopyFastPathEligible(
	config: VideoExporterConfig,
	videoInfo: { width: number; height: number },
) {
	return getSourceCopyFastPathBlockers(config, videoInfo).length === 0;
}

export function getSourceCopyFastPathBlockers(
	config: VideoExporterConfig,
	videoInfo: { width: number; height: number },
) {
	const blockers: string[] = [];

	if (config.width !== videoInfo.width || config.height !== videoInfo.height) {
		blockers.push(
			`output-size ${config.width}x${config.height} differs from source ${videoInfo.width}x${videoInfo.height}`,
		);
	}
	if (config.webcamVideoUrl) blockers.push("webcam overlay is enabled");
	if (hasActiveTimeRegions(config.trimRegions)) blockers.push("trim regions are present");
	if (hasActiveSpeedRegions(config.speedRegions)) blockers.push("speed regions are present");
	if (hasActiveTimeRegions(config.zoomRegions)) blockers.push("zoom regions are present");
	if (hasActiveTimeRegions(config.blankSlideRegions)) blockers.push("blank slides are present");
	if (hasActiveTimeRegions(config.annotationRegions))
		blockers.push("annotation regions are present");
	if (hasActiveTimeRegions(config.videoRegions)) blockers.push("video components are present");
	if (hasActiveTimeRegions(config.audioRegions)) blockers.push("added audio tracks are present");
	if (hasNativeCursorOverlay(config)) blockers.push("editable cursor overlay is enabled");
	if (!isDefaultCrop(config.cropRegion)) blockers.push("crop is not default");
	if ((config.padding ?? 0) > SOURCE_COPY_EPSILON) blockers.push("padding is not zero");
	if ((config.videoPadding ?? 0) > SOURCE_COPY_EPSILON) blockers.push("video padding is not zero");
	if (config.videoPosition) blockers.push("main video position is customized");
	if (Math.abs((config.videoScale ?? 1) - 1) > SOURCE_COPY_EPSILON) {
		blockers.push("main video size is customized");
	}
	if (config.videoTransformKeyframes?.length) {
		blockers.push("main video transform keyframes are present");
	}
	if ((config.borderRadius ?? 0) > SOURCE_COPY_EPSILON) blockers.push("roundness is not zero");
	if (config.showShadow || config.shadowIntensity > SOURCE_COPY_EPSILON) {
		blockers.push("shadow is enabled");
	}
	if (config.showBlur) blockers.push("background blur is enabled");
	if ((config.motionBlurAmount ?? 0) > SOURCE_COPY_EPSILON) blockers.push("motion blur is enabled");

	return blockers;
}

function isMp4Source(videoUrl: string, blob: Blob) {
	if (blob.type.toLowerCase().includes("mp4")) {
		return true;
	}

	try {
		const path = new URL(videoUrl, window.location.href).pathname;
		return path.toLowerCase().endsWith(".mp4");
	} catch {
		return videoUrl.toLowerCase().split(/[?#]/, 1)[0].endsWith(".mp4");
	}
}

export class VideoExporter {
	private config: VideoExporterConfig;
	private streamingDecoder: StreamingVideoDecoder | null = null;
	private renderer: FrameRenderer | null = null;
	private encoder: VideoEncoder | null = null;
	private muxer: VideoMuxer | null = null;
	private audioProcessor: AudioProcessor | null = null;
	private webcamDecoder: StreamingVideoDecoder | null = null;
	private videoRegionFrameProvider: VideoRegionFrameProvider | null = null;
	private cancelled = false;
	private encodeQueue = 0;
	// Keep a smaller queue for software encoding so Windows does not balloon memory.
	private readonly MAX_ENCODE_QUEUE = 120;
	private videoDescription: Uint8Array | undefined;
	private videoColorSpace: VideoColorSpaceInit | undefined;
	private muxingPromises: Promise<void>[] = [];
	private chunkCount = 0;
	private lastEncoderOutputAt = 0;
	private fatalEncoderError: Error | null = null;
	private encoderAcceleration: "prefer-hardware" | "prefer-software" | null = null;
	private activeRateControl: "quantizer" | "bitrate" = "bitrate";
	private activeQuantizer: number | null = null;
	// Worker mode audio hand-off: chunks may arrive before the muxer exists.
	private externalAudioQueue: {
		chunk: { type: EncodedAudioChunkType; timestamp: number; data: ArrayBuffer };
		meta?: EncodedAudioChunkMetadata;
	}[] = [];
	private externalAudioDone: Promise<void> | null = null;
	private resolveExternalAudio: (() => void) | null = null;
	private externalAudioError: Error | null = null;
	private externalAudioSettled = false;

	private workerRunner: WorkerExportRunner | null = null;

	constructor(config: VideoExporterConfig) {
		this.config = config;
		// Created up front so audio-complete can arrive (and be remembered)
		// before the pipeline reaches the muxing stage.
		if (config.externalAudio) {
			this.externalAudioDone = new Promise<void>((resolve) => {
				this.resolveExternalAudio = resolve;
			});
		}
	}

	async export(): Promise<ExportResult> {
		// The render/encode pipeline runs in a dedicated worker when possible so
		// exporting never blocks the UI; any worker failure falls back to the
		// in-page pipeline below.
		if (!this.config.disableWorkerExport && typeof Worker !== "undefined") {
			this.workerRunner = new WorkerExportRunner();
			try {
				const workerResult = await this.workerRunner.run({
					...this.config,
					// The worker starts with fresh module state; seed its preference
					// order with the encoder that succeeded most recently.
					encoderPreferenceHint: getEncoderPreferenceOrder()[0],
				});
				if (workerResult) {
					if (workerResult.encoderAcceleration) {
						lastGoodEncoderPreference = workerResult.encoderAcceleration;
					}
					if (workerResult.success) {
						return { ...workerResult, viaWorker: true };
					}
					// The worker exhausted its encoder preferences (e.g. its WebGL
					// context never came up). The main-thread pipeline runs in a
					// different GPU context, so retry here instead of surfacing the
					// worker's failure.
					console.warn(
						"[VideoExporter] Worker export failed; retrying on the main thread:",
						workerResult.error,
					);
				}
			} catch (error) {
				if (this.cancelled) {
					return { success: false, error: "Export cancelled" };
				}
				if (error instanceof BackgroundLoadError) {
					throw error;
				}
				console.warn("[VideoExporter] Worker export failed; retrying on the main thread:", error);
			} finally {
				this.workerRunner = null;
			}
		}

		const encoderPreferences = this.getEncoderPreferences();
		let lastError: Error | null = null;

		for (const encoderPreference of encoderPreferences) {
			try {
				const result = await this.exportWithEncoderPreference(encoderPreference);
				lastGoodEncoderPreference = encoderPreference;
				return result;
			} catch (error) {
				const normalizedError = error instanceof Error ? error : new Error(String(error));
				lastError = normalizedError;

				if (this.cancelled) {
					return { success: false, error: "Export cancelled" };
				}

				if (normalizedError instanceof BackgroundLoadError) {
					throw normalizedError;
				}

				if (encoderPreferences.length > 1) {
					console.warn(
						`[VideoExporter] ${encoderPreference} export attempt failed:`,
						normalizedError,
					);
				}
			} finally {
				this.cleanup();
			}
		}

		return {
			success: false,
			error: lastError?.message || "Export failed",
		};
	}

	private async exportWithEncoderPreference(
		encoderPreference: HardwareAcceleration,
	): Promise<ExportResult> {
		let webcamFrameQueue: TimestampedVideoFrameQueue | null = null;
		let stopWebcamDecode = false;
		let webcamDecodeError: Error | null = null;
		let webcamDecodePromise: Promise<void> | null = null;
		let webcamDecoder: StreamingVideoDecoder | null = null;
		let videoRegionFrameProvider: VideoRegionFrameProvider | null = null;
		// Audio pass started after muxer init and awaited before finalize; see below.
		let audioTask: Promise<void> | null = null;
		const warnings: string[] = [];
		const onWarning = (message: string) => warnings.push(message);

		this.cleanup();
		this.cancelled = false;
		this.fatalEncoderError = null;

		try {
			const platform = this.config.platform ?? (await getPlatform());

			const streamingDecoder = new StreamingVideoDecoder();
			this.streamingDecoder = streamingDecoder;
			const videoInfo = await streamingDecoder.loadMetadata(this.config.videoUrl, {
				blob: this.config.sourceBlob,
				wasmUrl: this.config.wasmUrl,
			});
			// Everything downstream (encoder config, GOP cadence, total frame
			// count, frame timestamps) derives from config.frameRate, so adapt it
			// once here before any consumer reads it.
			const adaptedFrameRate = resolveExportFrameRate(
				videoInfo.frameRate,
				this.config.frameRate,
				this.config.speedRegions,
			);
			if (adaptedFrameRate !== this.config.frameRate) {
				console.info(
					`[VideoExporter] Matching output frame rate to source: ${adaptedFrameRate} fps (source ${videoInfo.frameRate.toFixed(2)})`,
				);
				this.config.frameRate = adaptedFrameRate;
			}
			const sourceCopyResult = await this.trySourceCopyFastPath(videoInfo);
			if (sourceCopyResult) {
				return sourceCopyResult;
			}

			let webcamInfo: Awaited<ReturnType<StreamingVideoDecoder["loadMetadata"]>> | null = null;
			if (this.config.webcamVideoUrl) {
				webcamDecoder = new StreamingVideoDecoder();
				this.webcamDecoder = webcamDecoder;
				webcamInfo = await webcamDecoder.loadMetadata(this.config.webcamVideoUrl, {
					blob: this.config.webcamBlob,
					wasmUrl: this.config.wasmUrl,
				});
			}
			if (this.config.videoRegions?.length) {
				videoRegionFrameProvider = new VideoRegionFrameProvider();
				this.videoRegionFrameProvider = videoRegionFrameProvider;
				await videoRegionFrameProvider.initialize(this.config.videoRegions, {
					blobs: this.config.videoRegionBlobs,
					wasmUrl: this.config.wasmUrl,
				});
			}

			const renderer = new FrameRenderer({
				width: this.config.width,
				height: this.config.height,
				wallpaper: this.config.wallpaper,
				zoomRegions: this.config.zoomRegions,
				blankSlideRegions: this.config.blankSlideRegions,
				showShadow: this.config.showShadow,
				shadowIntensity: this.config.shadowIntensity,
				showBlur: this.config.showBlur,
				motionBlurAmount: this.config.motionBlurAmount,
				borderRadius: this.config.borderRadius,
				padding: this.config.padding,
				cropRegion: this.config.cropRegion,
				cursorRecordingData: this.config.cursorRecordingData,
				cursorScale: this.config.cursorScale,
				cursorSmoothing: this.config.cursorSmoothing,
				cursorMotionBlur: this.config.cursorMotionBlur,
				cursorClickBounce: this.config.cursorClickBounce,
				cursorClipToBounds: this.config.cursorClipToBounds,
				cursorTheme: this.config.cursorTheme,
				cursorHighlight: this.config.cursorHighlight,
				cursorHighlightSize: this.config.cursorHighlightSize,
				videoWidth: videoInfo.width,
				videoHeight: videoInfo.height,
				webcamSize: webcamInfo ? { width: webcamInfo.width, height: webcamInfo.height } : null,
				webcamLayoutPreset: this.config.webcamLayoutPreset,
				webcamMaskShape: this.config.webcamMaskShape,
				webcamMirrored: this.config.webcamMirrored,
				webcamReactiveZoom: this.config.webcamReactiveZoom,
				webcamSizePreset: this.config.webcamSizePreset,
				webcamPosition: this.config.webcamPosition,
				videoPosition: this.config.videoPosition,
				videoScale: this.config.videoScale,
				videoTransformKeyframes: this.config.videoTransformKeyframes,
				annotationRegions: this.config.annotationRegions,
				videoRegions: this.config.videoRegions,
				speedRegions: this.config.speedRegions,
				previewWidth: this.config.previewWidth,
				previewHeight: this.config.previewHeight,
				cursorTelemetry: this.config.cursorTelemetry,
				cursorClickTimestamps: this.config.cursorClickTimestamps,
				platform,
			});
			this.renderer = renderer;
			await renderer.initialize();

			await this.initializeEncoder(encoderPreference);

			const sourceDemuxer = streamingDecoder.getDemuxer();
			const hasExternalAudio = Boolean(this.config.audioRegions?.length);
			const audioExportCodec = this.config.externalAudio
				? this.config.externalAudio.codec
				: hasExternalAudio
					? await AudioProcessor.selectSupportedExportCodec(48_000, 2)
					: videoInfo.hasAudio && sourceDemuxer
						? await AudioProcessor.selectSupportedExportCodecForSource(sourceDemuxer)
						: null;
			if ((videoInfo.hasAudio || hasExternalAudio) && !audioExportCodec) {
				console.warn("[VideoExporter] No supported audio export codec, exporting video-only.");
			}

			const hasAudio = Boolean(audioExportCodec);
			const muxer = new VideoMuxer(
				this.config,
				hasAudio,
				audioExportCodec?.muxerCodec,
				this.buildMuxerChunkSink(),
			);
			this.muxer = muxer;
			await muxer.initialize();
			if (this.externalAudioQueue.length > 0) {
				const queued = this.externalAudioQueue.splice(0, this.externalAudioQueue.length);
				for (const item of queued) {
					await muxer.addAudioChunk(
						new EncodedAudioChunk({
							type: item.chunk.type,
							timestamp: item.chunk.timestamp,
							data: new Uint8Array(item.chunk.data),
						}),
						item.meta,
					);
				}
			}

			// Audio runs concurrently with the video frame loop. The muxer accepts
			// audio chunks independently (mediabunny buffers packets by timestamp),
			// and audio decode/encode is dominated by native WebCodecs threads, so
			// overlapping it removes what used to be a serial second half of the
			// export. The plain-track path gets a dedicated demuxer because the
			// video loop is still reading from the shared one. Errors are deferred
			// until the video pass finishes so an audio failure cannot discard
			// already-encoded video frames, matching the previous post-video
			// error semantics.
			let audioError: Error | null = null;
			if (this.config.externalAudio && this.externalAudioSettled) {
				// complete/fail already arrived before the pipeline started.
				this.resolveExternalAudio?.();
			}
			audioTask =
				hasAudio && audioExportCodec && !this.config.externalAudio
					? (async () => {
							this.audioProcessor = new AudioProcessor();
							let audioDemuxer: WebDemuxer | null = null;
							try {
								if (hasExternalAudio || this.config.blankSlideRegions?.length) {
									console.log("[VideoExporter] Mixing added audio tracks...");
									await this.audioProcessor.processMixed(
										this.config.videoUrl,
										videoInfo.hasAudio,
										this.config.audioRegions ?? [],
										muxer,
										this.config.trimRegions,
										this.config.speedRegions,
										videoInfo.duration,
										audioExportCodec,
										this.config.blankSlideRegions,
									);
								} else {
									console.log("[VideoExporter] Processing audio track...");
									audioDemuxer = await StreamingVideoDecoder.loadDemuxer(this.config.videoUrl);
									await this.audioProcessor.process(
										audioDemuxer,
										muxer,
										this.config.videoUrl,
										this.config.trimRegions,
										this.config.speedRegions,
										videoInfo.duration,
										audioExportCodec,
									);
								}
							} catch (error) {
								audioError = error instanceof Error ? error : new Error(String(error));
							} finally {
								if (audioDemuxer) {
									try {
										audioDemuxer.destroy();
									} catch {
										/* ignore */
									}
								}
							}
						})()
					: null;

			const { totalFrames } = slideExportMetrics(
				streamingDecoder,
				videoInfo.duration,
				this.config.frameRate,
				this.config.trimRegions,
				this.config.speedRegions,
				this.config.blankSlideRegions,
			);

			const frameDuration = 1_000_000 / this.config.frameRate;
			let frameIndex = 0;
			const maxEncodeQueue =
				encoderPreference === "prefer-software"
					? Math.min(this.MAX_ENCODE_QUEUE, 32)
					: this.MAX_ENCODE_QUEUE;

			webcamFrameQueue = this.config.webcamVideoUrl ? new TimestampedVideoFrameQueue() : null;
			webcamDecodePromise =
				webcamDecoder && webcamFrameQueue
					? (() => {
							const queue = webcamFrameQueue;
							return decodeWithInsertedSlides(
								webcamDecoder,
								videoInfo.duration,
								this.config.frameRate,
								this.config.trimRegions,
								this.config.speedRegions,
								this.config.blankSlideRegions,
								async (webcamFrame, _exportTimestampUs, webcamSourceTimestampMs) => {
									while (queue.length >= 12 && !this.cancelled && !stopWebcamDecode) {
										await new Promise((resolve) => setTimeout(resolve, 2));
									}
									if (this.cancelled || stopWebcamDecode) {
										webcamFrame.close();
										return;
									}
									queue.enqueue(webcamFrame, webcamSourceTimestampMs);
								},
								onWarning,
								() => this.cancelled || stopWebcamDecode,
							)
								.catch((error) => {
									webcamDecodeError = error instanceof Error ? error : new Error(String(error));
									throw webcamDecodeError;
								})
								.finally(() => {
									if (webcamDecodeError) {
										queue.fail(webcamDecodeError);
									} else {
										queue.close();
									}
								});
						})()
					: null;
			videoRegionFrameProvider?.start(this.config.frameRate, onWarning);

			await decodeWithInsertedSlides(
				streamingDecoder,
				videoInfo.duration,
				this.config.frameRate,
				this.config.trimRegions,
				this.config.speedRegions,
				this.config.blankSlideRegions,
				async (videoFrame, _exportTimestampUs, sourceTimestampMs) => {
					let webcamFrame: VideoFrame | null = null;
					let videoRegionFrames: Map<string, VideoFrame> | null = null;
					try {
						if (this.cancelled) {
							return;
						}

						if (this.fatalEncoderError) {
							throw this.fatalEncoderError;
						}

						const timestamp = frameIndex * frameDuration;
						webcamFrame = webcamFrameQueue
							? await webcamFrameQueue.frameAt(sourceTimestampMs)
							: null;
						if (this.cancelled) {
							return;
						}

						const sourceTimestampUs = sourceTimestampMs * 1000;
						videoRegionFrames = videoRegionFrameProvider
							? await videoRegionFrameProvider.framesAt(
									sourceTimestampMs,
									this.config.blankSlideRegions,
								)
							: null;
						await renderer.renderFrame(
							videoFrame,
							sourceTimestampUs,
							webcamFrame,
							videoRegionFrames ?? undefined,
						);

						const canvas = renderer.getCanvas();

						let exportFrame: VideoFrame;

						// On some Linux systems the GPU shared-image path (EGL/Ozone) fails
						// silently, producing empty frames, so we force a CPU readback instead.
						if (platform === "linux") {
							const canvasCtx = canvas.getContext("2d") as CanvasRenderingContext2D;
							const imageData = canvasCtx.getImageData(0, 0, canvas.width, canvas.height);
							exportFrame = new VideoFrame(imageData.data.buffer, {
								format: "RGBA",
								codedWidth: canvas.width,
								codedHeight: canvas.height,
								timestamp,
								duration: frameDuration,
								colorSpace: {
									primaries: "bt709",
									transfer: "iec61966-2-1",
									matrix: "rgb",
									fullRange: true,
								},
							});
						} else {
							exportFrame = new VideoFrame(canvas, {
								timestamp,
								duration: frameDuration,
							});
						}

						while (
							this.encoder &&
							this.encoder.encodeQueueSize >= maxEncodeQueue &&
							!this.cancelled
						) {
							if (Date.now() - this.lastEncoderOutputAt > ENCODER_STALL_TIMEOUT_MS) {
								exportFrame.close();
								throw new Error(
									encoderPreference === "prefer-hardware"
										? "The hardware video encoder stopped responding. Retrying with a safer encoder."
										: "The video encoder stopped responding during export.",
								);
							}
							await new Promise((resolve) => setTimeout(resolve, 5));
						}

						if (this.encoder && this.encoder.state === "configured") {
							this.encodeQueue++;
							// OBS-style 2 s keyframe interval instead of a fixed frame
							// count, so the GOP stays 2 s at any adapted frame rate.
							const keyFrameInterval = Math.max(1, Math.round(this.config.frameRate * 2));
							const encodeOptions: VideoEncoderEncodeOptions = {
								keyFrame: frameIndex % keyFrameInterval === 0,
							};
							if (this.activeQuantizer !== null) {
								// Quantizer mode: per-frame quality instead of bitrate
								// (OBS CQP/CRF style); the configured bitrate is ignored.
								Object.assign(
									encodeOptions,
									encoderQuantizerOption(this.config.codec, this.activeQuantizer),
								);
							}
							this.encoder.encode(exportFrame, encodeOptions);
						} else {
							console.warn(
								`[Frame ${frameIndex}] Encoder not ready! State: ${this.encoder?.state}`,
							);
						}

						exportFrame.close();
						frameIndex++;

						this.reportProgress({
							currentFrame: frameIndex,
							totalFrames,
							percentage: (frameIndex / totalFrames) * 100,
							estimatedTimeRemaining: 0,
						});
					} finally {
						videoFrame.close();
						webcamFrame?.close();
						for (const frame of videoRegionFrames?.values() ?? []) frame.close();
					}
				},
				onWarning,
				() => this.cancelled,
			);

			if (this.cancelled) {
				return { success: false, error: "Export cancelled" };
			}

			if (this.fatalEncoderError) {
				throw this.fatalEncoderError;
			}

			stopWebcamDecode = true;
			webcamFrameQueue?.destroy();
			webcamDecoder?.cancel();
			await webcamDecodePromise;
			await videoRegionFrameProvider?.stop();

			if (this.encoder && this.encoder.state === "configured") {
				await this.withTimeout(
					this.encoder.flush(),
					ENCODER_FLUSH_TIMEOUT_MS,
					encoderPreference === "prefer-hardware"
						? "The hardware video encoder stopped responding while finalizing the export."
						: "The video encoder stopped responding while finalizing the export.",
				);
			}

			if (this.fatalEncoderError) {
				throw this.fatalEncoderError;
			}

			await Promise.all(this.muxingPromises);

			this.reportProgress({
				currentFrame: totalFrames,
				totalFrames,
				percentage: 100,
				estimatedTimeRemaining: 0,
				phase: "finalizing",
			});

			if (this.config.externalAudio) {
				await this.externalAudioDone;
				if (this.externalAudioError) {
					throw this.externalAudioError;
				}
			}
			await audioTask;
			if (audioError) {
				throw audioError;
			}

			const blob = await muxer.finalize();
			return {
				success: true,
				...(blob ? { blob } : {}),
				warnings: warnings.length > 0 ? warnings : undefined,
				encoderAcceleration: this.encoderAcceleration ?? undefined,
				rateControl: this.activeRateControl,
				codec: this.config.codec,
				...(this.config.outputPath ? { writtenToPath: true } : {}),
			};
		} finally {
			// Stop the concurrent audio pass and wait for it before tearing down
			// the muxer it may still be writing chunks into.
			this.audioProcessor?.cancel();
			await audioTask;
			stopWebcamDecode = true;
			webcamFrameQueue?.destroy();
			webcamDecoder?.cancel();
			if (webcamDecodePromise) {
				await webcamDecodePromise.catch(() => undefined);
			}
			if (videoRegionFrameProvider) {
				await videoRegionFrameProvider.stop().catch(() => undefined);
				videoRegionFrameProvider.destroy();
				if (this.videoRegionFrameProvider === videoRegionFrameProvider) {
					this.videoRegionFrameProvider = null;
				}
			}
		}
	}

	/**
	 * Chunk sink for streaming exports (config.outputPath set). In the worker
	 * the muxed bytes are posted to the main thread, which owns the Electron
	 * file bridge; on the main thread they go straight to the IPC append.
	 * Writes are chained to preserve mediabunny's write order (positions can
	 * be patched out of order at finalize).
	 */
	private buildMuxerChunkSink(): MuxerChunkSink | null {
		if (!this.config.outputPath) return null;
		let writeQueue: Promise<void> = Promise.resolve();

		if (typeof document === "undefined") {
			// Worker: forward positioned chunks to the main thread.
			const workerSelf = self as unknown as {
				postMessage(message: unknown, transfer?: ArrayBuffer[]): void;
			};
			return {
				onChunk: (data, position) => {
					const copy = new Uint8Array(data);
					workerSelf.postMessage({ type: "export-chunk", position, data: copy.buffer }, [
						copy.buffer,
					]);
				},
				onDone: () => {
					workerSelf.postMessage({ type: "export-finished" });
				},
			};
		}

		const outputPath = this.config.outputPath;
		return {
			onChunk: (data, position) => {
				const copy = new Uint8Array(data);
				writeQueue = writeQueue.then(async () => {
					try {
						await window.electronAPI?.appendExportChunk?.(outputPath, position, copy.buffer);
					} catch (error) {
						console.error("[VideoExporter] Failed to append export chunk:", error);
					}
				});
			},
			onDone: () => {
				return writeQueue.then(async () => {
					try {
						await window.electronAPI?.closeExportFile?.(outputPath);
					} catch (error) {
						console.error("[VideoExporter] Failed to close export file:", error);
					}
				});
			},
		};
	}

	private async initializeEncoder(hardwareAcceleration: HardwareAcceleration): Promise<void> {
		this.encodeQueue = 0;
		this.muxingPromises = [];
		this.chunkCount = 0;
		this.lastEncoderOutputAt = Date.now();
		this.fatalEncoderError = null;
		this.encoderAcceleration =
			hardwareAcceleration === "prefer-software" ? "prefer-software" : "prefer-hardware";
		let videoDescription: Uint8Array | undefined;

		this.encoder = new VideoEncoder({
			output: (chunk, meta) => {
				this.lastEncoderOutputAt = Date.now();

				if (meta?.decoderConfig?.description && !videoDescription) {
					const desc = meta.decoderConfig.description;
					if (desc instanceof ArrayBuffer || desc instanceof SharedArrayBuffer) {
						videoDescription = new Uint8Array(desc);
					} else if (ArrayBuffer.isView(desc)) {
						videoDescription = new Uint8Array(desc.buffer, desc.byteOffset, desc.byteLength);
					}
					this.videoDescription = videoDescription;
				}

				if (meta?.decoderConfig?.colorSpace && !this.videoColorSpace) {
					this.videoColorSpace = meta.decoderConfig.colorSpace;
				}

				const isFirstChunk = this.chunkCount === 0;
				this.chunkCount++;

				const muxingPromise = (async () => {
					try {
						if (isFirstChunk && this.videoDescription) {
							const colorSpace = this.videoColorSpace || {
								primaries: "bt709",
								transfer: "iec61966-2-1",
								matrix: "rgb",
								fullRange: true,
							};

							const metadata: EncodedVideoChunkMetadata = {
								decoderConfig: {
									codec: this.config.codec || "avc1.640033",
									codedWidth: this.config.width,
									codedHeight: this.config.height,
									description: this.videoDescription,
									colorSpace,
								},
							};

							await this.muxer!.addVideoChunk(chunk, metadata);
						} else {
							await this.muxer!.addVideoChunk(chunk, meta);
						}
					} catch (error) {
						console.error("Muxing error:", error);
					}
				})();

				this.muxingPromises.push(muxingPromise);
				this.encodeQueue = Math.max(0, this.encodeQueue - 1);
			},
			error: (error) => {
				console.error("[VideoExporter] Encoder error:", error);
				this.fatalEncoderError =
					error instanceof Error ? error : new Error(`Video encoder error: ${String(error)}`);
				this.streamingDecoder?.cancel();
				this.webcamDecoder?.cancel();
			},
		});

		// OBS-style rate control and codec selection: probe quality-based
		// (CQP/CRF) first when the quality preset requests it, then fall back to
		// bitrate mode; codec candidates (HEVC/AV1 with the H.264 fallback) are
		// probed codec-major. Hardware encoder stacks such as Media Foundation
		// on Windows may reject quantizer mode or whole codecs, so every
		// candidate is verified with isConfigSupported before configure() is
		// called (docs/engineering/export-encoders.md).
		const candidates = buildEncoderConfigCandidates(
			{
				codecs:
					this.config.codecCandidates ??
					(this.config.codec ? [this.config.codec] : ["avc1.640033"]),
				width: this.config.width,
				height: this.config.height,
				bitrate: this.config.bitrate,
				frameRate: this.config.frameRate,
				...(this.config.rateControl === "quantizer" && this.config.quantizer !== undefined
					? { quantizer: this.config.quantizer }
					: {}),
			},
			hardwareAcceleration,
		);

		let encoderConfig: VideoEncoderConfig | null = null;
		for (const candidate of candidates) {
			const support = await VideoEncoder.isConfigSupported(candidate);
			if (support.supported) {
				encoderConfig = candidate;
				break;
			}
			console.warn(
				`[VideoExporter] ${hardwareAcceleration === "prefer-hardware" ? "Hardware" : "Software"} encoder rejected ${candidate.codec} with ${candidate.bitrateMode} rate control${candidate.bitrateMode === "quantizer" ? "; falling back to bitrate mode" : ""}`,
			);
		}

		if (!encoderConfig) {
			throw new Error(
				hardwareAcceleration === "prefer-hardware"
					? "Hardware video encoding is not supported on this system."
					: "Software video encoding is not supported on this system.",
			);
		}

		// Consumers downstream (muxer packet source, first-chunk metadata,
		// quantizer encode options) all read the winning codec from config.
		this.config.codec = encoderConfig.codec;
		this.activeRateControl = encoderConfig.bitrateMode === "quantizer" ? "quantizer" : "bitrate";
		this.activeQuantizer =
			this.activeRateControl === "quantizer" ? (this.config.quantizer ?? null) : null;

		console.log(
			`[VideoExporter] Using ${encoderConfig.codec} via ${hardwareAcceleration === "prefer-hardware" ? "hardware" : "software"} acceleration with ${this.activeRateControl} rate control`,
		);
		this.encoder.configure(encoderConfig);
	}

	/** Worker mode: mux an audio chunk encoded on the main thread. */
	addExternalAudioChunk(
		chunk: { type: EncodedAudioChunkType; timestamp: number; data: ArrayBuffer },
		meta?: EncodedAudioChunkMetadata,
	): void {
		if (!this.muxer) {
			this.externalAudioQueue.push({ chunk, meta });
			return;
		}
		void this.muxer.addAudioChunk(
			new EncodedAudioChunk({
				type: chunk.type,
				timestamp: chunk.timestamp,
				data: new Uint8Array(chunk.data),
			}),
			meta,
		);
	}

	/** Worker mode: the main thread finished streaming audio chunks. */
	completeExternalAudio(): void {
		this.externalAudioSettled = true;
		this.resolveExternalAudio?.();
	}

	/** Worker mode: the main thread audio pass failed; fail the export. */
	failExternalAudio(message: string): void {
		this.externalAudioError = new Error(message);
		this.externalAudioSettled = true;
		this.resolveExternalAudio?.();
	}

	cancel(): void {
		this.cancelled = true;
		this.workerRunner?.cancel();
		// Release a worker-mode export blocked on streamed audio.
		this.resolveExternalAudio?.();
		if (this.streamingDecoder) {
			this.streamingDecoder.cancel();
		}
		if (this.webcamDecoder) {
			this.webcamDecoder.cancel();
		}
		this.videoRegionFrameProvider?.destroy();
		if (this.audioProcessor) {
			this.audioProcessor.cancel();
		}
		this.cleanup();
	}

	private cleanup(): void {
		this.videoRegionFrameProvider?.destroy();
		this.videoRegionFrameProvider = null;
		if (this.encoder) {
			try {
				if (this.encoder.state === "configured") {
					this.encoder.close();
				}
			} catch (e) {
				console.warn("Error closing encoder:", e);
			}
			this.encoder = null;
		}

		if (this.streamingDecoder) {
			try {
				this.streamingDecoder.destroy();
			} catch (e) {
				console.warn("Error destroying streaming decoder:", e);
			}
			this.streamingDecoder = null;
		}

		if (this.webcamDecoder) {
			try {
				this.webcamDecoder.destroy();
			} catch (e) {
				console.warn("Error destroying webcam decoder:", e);
			}
			this.webcamDecoder = null;
		}

		if (this.renderer) {
			try {
				this.renderer.destroy();
			} catch (e) {
				console.warn("Error destroying renderer:", e);
			}
			this.renderer = null;
		}

		this.audioProcessor = null;
		this.muxer = null;
		this.encodeQueue = 0;
		this.muxingPromises = [];
		this.chunkCount = 0;
		this.videoDescription = undefined;
		this.videoColorSpace = undefined;
		this.lastEncoderOutputAt = 0;
		this.fatalEncoderError = null;
	}

	private getEncoderPreferences(): HardwareAcceleration[] {
		return getEncoderPreferenceOrder();
	}

	private async trySourceCopyFastPath(videoInfo: { width: number; height: number }) {
		const blockers = getSourceCopyFastPathBlockers(this.config, videoInfo);
		if (blockers.length > 0) {
			console.info("[VideoExporter] source-copy fast path disabled", {
				blockers,
				output: { width: this.config.width, height: this.config.height },
				source: videoInfo,
			});
			return null;
		}

		const sourceBlob = await this.loadSourceBlob();
		if (!sourceBlob || !isMp4Source(this.config.videoUrl, sourceBlob)) {
			console.info("[VideoExporter] source-copy fast path disabled", {
				blockers: ["source is not a readable MP4"],
				source: videoInfo,
			});
			return null;
		}

		if (this.cancelled) {
			return { success: false, error: "Export cancelled" };
		}

		this.reportProgress({
			currentFrame: 1,
			totalFrames: 1,
			percentage: 100,
			estimatedTimeRemaining: 0,
			phase: "finalizing",
		});
		console.info("[VideoExporter] using source-copy fast path", {
			source: videoInfo,
			bytes: sourceBlob.size,
		});

		return {
			success: true,
			blob: sourceBlob.type ? sourceBlob : new Blob([sourceBlob], { type: "video/mp4" }),
		} satisfies ExportResult;
	}

	private async loadSourceBlob() {
		const videoUrl = this.config.videoUrl;
		const isRemoteUrl = /^(https?:|blob:|data:)/i.test(videoUrl);

		if (!isRemoteUrl && window.electronAPI?.readBinaryFile) {
			const result = await window.electronAPI.readBinaryFile(videoUrl);
			if (!result.success || !result.data) {
				return null;
			}

			const type = videoUrl.toLowerCase().split(/[?#]/, 1)[0].endsWith(".mp4") ? "video/mp4" : "";
			return new Blob([result.data], type ? { type } : undefined);
		}

		const response = await fetch(videoUrl);
		if (!response.ok) {
			return null;
		}

		return response.blob();
	}

	private reportProgress(progress: ExportProgress): void {
		this.config.onProgress?.(progress);
	}

	private withTimeout<T>(promise: Promise<T>, timeoutMs: number, message: string): Promise<T> {
		return new Promise<T>((resolve, reject) => {
			const timer = globalThis.setTimeout(() => reject(new Error(message)), timeoutMs);
			promise.then(
				(value) => {
					globalThis.clearTimeout(timer);
					resolve(value);
				},
				(error) => {
					globalThis.clearTimeout(timer);
					reject(error);
				},
			);
		});
	}
}
