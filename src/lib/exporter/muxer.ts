import {
	BufferTarget,
	EncodedAudioPacketSource,
	EncodedPacket,
	EncodedVideoPacketSource,
	Mp4OutputFormat,
	Output,
	StreamTarget,
} from "mediabunny";
import { muxerVideoCodec } from "./exportCodecs";
import type { ExportConfig } from "./types";

export type ExportAudioMuxerCodec = "aac" | "opus";

/**
 * Receives muxed MP4 bytes for streaming exports (config.outputPath set):
 * chunks carry the file position so the receiver can write sparse/patched
 * data instead of assuming sequential appends.
 */
export interface MuxerChunkSink {
	onChunk(data: Uint8Array, position: number): void;
	/** Called once after finalize, awaited so queued writes complete first;
	 *  close the receiver's file handle here. */
	onDone(): void | Promise<void>;
}

export class VideoMuxer {
	private output: Output | null = null;
	private videoSource: EncodedVideoPacketSource | null = null;
	private audioSource: EncodedAudioPacketSource | null = null;
	private hasAudio: boolean;
	private target: BufferTarget | StreamTarget | null = null;
	private config: ExportConfig;
	private audioCodec: ExportAudioMuxerCodec;
	private chunkSink: MuxerChunkSink | null;

	constructor(
		config: ExportConfig,
		hasAudio = false,
		audioCodec: ExportAudioMuxerCodec = "aac",
		chunkSink: MuxerChunkSink | null = null,
	) {
		this.config = config;
		this.hasAudio = hasAudio;
		this.audioCodec = audioCodec;
		// Stream straight to disk only when a sink is provided; without one
		// (browser tests, GIF path) the whole file buffers in memory as before.
		this.chunkSink = config.outputPath && chunkSink ? chunkSink : null;
	}

	async initialize(): Promise<void> {
		const chunkSink = this.chunkSink;
		if (chunkSink) {
			this.target = new StreamTarget(
				new WritableStream({
					write: (chunk) => {
						chunkSink.onChunk(chunk.data, chunk.position);
					},
				}),
				// Accumulate into bounded ~16 MiB writes so the IPC channel is not
				// flooded with per-packet messages.
				{ chunked: true },
			);
			this.output = new Output({
				// fastStart "in-memory" requires the whole file buffered, which
				// defeats streaming; the moov box lands at the end instead.
				format: new Mp4OutputFormat({ fastStart: false }),
				target: this.target,
			});
		} else {
			this.target = new BufferTarget();
			this.output = new Output({
				format: new Mp4OutputFormat({
					fastStart: "in-memory",
				}),
				target: this.target,
			});
		}

		// Codec follows the encoder's winning codec string (HEVC/AV1 when the
		// probe picked one, H.264 by default).
		this.videoSource = new EncodedVideoPacketSource(
			muxerVideoCodec(this.config.codec || "avc1.640033"),
		);
		this.output.addVideoTrack(this.videoSource, {
			frameRate: this.config.frameRate,
		});

		if (this.hasAudio) {
			this.audioSource = new EncodedAudioPacketSource(this.audioCodec);
			this.output.addAudioTrack(this.audioSource);
		}

		await this.output.start();
	}

	async addVideoChunk(chunk: EncodedVideoChunk, meta?: EncodedVideoChunkMetadata): Promise<void> {
		if (!this.videoSource) {
			throw new Error("Muxer not initialized");
		}

		const packet = EncodedPacket.fromEncodedChunk(chunk);

		await this.videoSource.add(packet, meta);
	}

	async addAudioChunk(chunk: EncodedAudioChunk, meta?: EncodedAudioChunkMetadata): Promise<void> {
		if (!this.audioSource) {
			throw new Error("Audio not configured for this muxer");
		}

		const packet = EncodedPacket.fromEncodedChunk(chunk);

		await this.audioSource.add(packet, meta);
	}

	/** Resolves the output blob, or null when the mux streamed to outputPath. */
	async finalize(): Promise<Blob | null> {
		if (!this.output || !this.target) {
			throw new Error("Muxer not initialized");
		}

		await this.output.finalize();

		if (this.chunkSink) {
			await this.chunkSink.onDone();
			return null;
		}

		const buffer = (this.target as BufferTarget).buffer;
		if (!buffer) {
			throw new Error("Failed to finalize output");
		}

		return new Blob([buffer], { type: "video/mp4" });
	}
}
