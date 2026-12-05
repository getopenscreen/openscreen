import fs, { type FileHandle } from "node:fs/promises";
import {
	ALL_FORMATS,
	EncodedAudioPacketSource,
	EncodedPacketSink,
	EncodedVideoPacketSource,
	FilePathSource,
	Input,
	type InputAudioTrack,
	type InputTrack,
	type InputVideoTrack,
	Mp4OutputFormat,
	Output,
	StreamTarget,
} from "mediabunny";

/**
 * Adds a separately recorded microphone to a screen recording, as one more audio track.
 *
 * Before macOS 15 the ScreenCaptureKit helper has no microphone (#700, #1653): the renderer
 * records it with getUserMedia, and this folds it into the helper's MP4. No re-encode: the
 * packets are copied. The editor already plays and exports every audio track of a recording
 * (see `mediaClockAudioArgs` and `prepareSupplementalPreviewAudioTrack`).
 *
 * `offsetMs` is where the microphone's first sample sits on the screen's clock: negative when
 * its recorder started before the screen did. Packets that fall before zero are dropped.
 *
 * The screen file is replaced only once the new one is complete.
 */
export async function muxMicrophoneTrack(
	screenPath: string,
	microphonePath: string,
	offsetMs: number,
): Promise<void> {
	const tmpPath = `${screenPath}.mic.tmp.mp4`;
	const screen = new Input({ source: new FilePathSource(screenPath), formats: ALL_FORMATS });
	const microphone = new Input({
		source: new FilePathSource(microphonePath),
		formats: ALL_FORMATS,
	});
	let output: Output | undefined;
	let file: FileHandle | undefined;
	let copying: Promise<unknown> = Promise.resolve();
	try {
		try {
			const micTrack = await microphone.getPrimaryAudioTrack();
			if (!micTrack?.codec) throw new Error("The microphone recording has no audio track.");

			// Our own handle rather than a FilePathTarget: mediabunny does not close that one when
			// finalize fails, and the handle would hold the file's disk space until the app quits.
			const handle = await fs.open(tmpPath, "w");
			file = handle;
			output = new Output({
				format: new Mp4OutputFormat(),
				target: new StreamTarget(
					new WritableStream({
						write: async (chunk) => {
							const { bytesWritten } = await handle.write(
								chunk.data,
								0,
								chunk.data.byteLength,
								chunk.position,
							);
							// A full disk can write part of a chunk: never replace the screen file then.
							if (bytesWritten !== chunk.data.byteLength) {
								throw new Error("The merged recording could not be written in full.");
							}
						},
					}),
					{ chunked: true },
				),
			});
			const copies: Array<() => Promise<void>> = [];
			for (const track of await screen.getTracks()) {
				const copy = addTrack(output, track, 0);
				if (copy) copies.push(copy);
			}
			const micCopy = addTrack(output, micTrack, offsetMs / 1000);
			if (!micCopy) throw new Error("The microphone recording has no audio track.");
			copies.push(micCopy);

			await output.start();
			// Concurrently, so the muxer's backpressure interleaves the tracks instead of holding
			// one whole track in memory while the other is read.
			const running = copies.map((copy) => copy());
			copying = Promise.allSettled(running);
			await Promise.all(running);
			await output.finalize();
		} catch (error) {
			// Canceling closes the temporary file and makes the remaining copies reject.
			if (output?.state === "started") await output.cancel();
			await copying;
			throw error;
		} finally {
			await file?.close();
			screen.dispose();
			microphone.dispose();
		}
		await fs.rename(tmpPath, screenPath);
	} catch (error) {
		await fs.rm(tmpPath, { force: true });
		throw error;
	}
}

function addTrack(
	output: Output,
	track: InputTrack,
	shiftSec: number,
): (() => Promise<void>) | null {
	if (track.isVideoTrack() && track.codec) {
		const source = new EncodedVideoPacketSource(track.codec);
		output.addVideoTrack(source, { rotation: track.rotation });
		return () => copyPackets(track, source, 0);
	}
	if (track.isAudioTrack() && track.codec) {
		const source = new EncodedAudioPacketSource(track.codec);
		output.addAudioTrack(source);
		return () => copyPackets(track, source, shiftSec);
	}
	return null;
}

async function copyPackets(
	track: InputVideoTrack | InputAudioTrack,
	source: EncodedVideoPacketSource | EncodedAudioPacketSource,
	shiftSec: number,
): Promise<void> {
	const decoderConfig = await track.getDecoderConfig();
	let first = true;
	for await (const packet of new EncodedPacketSink(track).packets()) {
		const timestamp = packet.timestamp + shiftSec;
		if (timestamp < 0) continue;
		const shifted = shiftSec === 0 ? packet : packet.clone({ timestamp });
		const meta = first && decoderConfig ? { decoderConfig } : undefined;
		// The two sources take the same packets; only their metadata types differ.
		await (source as EncodedAudioPacketSource).add(shifted, meta as EncodedAudioChunkMetadata);
		first = false;
	}
	source.close();
}
