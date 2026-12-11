import { readFile, writeFile } from "node:fs/promises";
import { shapePreviewPeak } from "../../src/lib/ai-edition/previewAudioLevel";

export const VOICE_SAMPLE_RATE = 48_000;

/** Read PCM without assuming FFmpeg omitted its optional metadata chunks. */
export async function readVoiceWav(path: string): Promise<Buffer> {
	const wav = await readFile(path);
	if (wav.toString("ascii", 0, 4) !== "RIFF" || wav.toString("ascii", 8, 12) !== "WAVE") {
		throw new Error("Expected a WAV file");
	}
	let validFormat = false;
	for (let offset = 12; offset + 8 <= wav.length; ) {
		const size = wav.readUInt32LE(offset + 4);
		const start = offset + 8;
		if (start + size > wav.length) break;
		const type = wav.toString("ascii", offset, offset + 4);
		if (type === "fmt ") {
			validFormat =
				size >= 16 &&
				wav.readUInt16LE(start) === 1 &&
				wav.readUInt16LE(start + 2) === 1 &&
				wav.readUInt32LE(start + 4) === VOICE_SAMPLE_RATE &&
				wav.readUInt16LE(start + 14) === 16;
		}
		if (type === "data" && validFormat && size > 0 && size % 2 === 0) {
			return wav.subarray(start, start + size);
		}
		offset = start + size + (size % 2);
	}
	throw new Error("Expected mono 48 kHz 16-bit PCM audio");
}

export function writeVoiceWav(path: string, samples: Buffer): Promise<void> {
	const header = Buffer.alloc(44);
	header.write("RIFF");
	header.writeUInt32LE(36 + samples.length, 4);
	header.write("WAVEfmt ", 8);
	header.writeUInt32LE(16, 16);
	header.writeUInt16LE(1, 20);
	header.writeUInt16LE(1, 22);
	header.writeUInt32LE(VOICE_SAMPLE_RATE, 24);
	header.writeUInt32LE(VOICE_SAMPLE_RATE * 2, 28);
	header.writeUInt16LE(2, 32);
	header.writeUInt16LE(16, 34);
	header.write("data", 36);
	header.writeUInt32LE(samples.length, 40);
	return writeFile(path, Buffer.concat([header, samples]));
}

export function fitVoiceLength(samples: Buffer, byteLength: number): Buffer {
	if (samples.length === byteLength) return samples;
	const fitted = Buffer.alloc(byteLength);
	samples.copy(fitted, 0, 0, Math.min(samples.length, byteLength));
	return fitted;
}

/** Match the same active windows, then apply the reference loudness gain to both sides. */
export function matchVoicePreview(
	original: Buffer,
	treated: Buffer,
	referenceGainDb?: number | null,
): [Buffer, Buffer] {
	const window = (VOICE_SAMPLE_RATE / 5) * 2;
	let originalPeak = 1;
	let treatedPeak = 1;
	let loudest = 0;
	const energies: Array<[number, number]> = [];
	for (let start = 0; start < original.length; start += window) {
		let dry = 0;
		let wet = 0;
		for (let i = start; i < Math.min(start + window, original.length); i += 2) {
			const a = original.readInt16LE(i);
			const b = treated.readInt16LE(i);
			dry += a * a;
			wet += b * b;
			originalPeak = Math.max(originalPeak, Math.abs(a));
			treatedPeak = Math.max(treatedPeak, Math.abs(b));
		}
		loudest = Math.max(loudest, dry);
		energies.push([dry, wet]);
	}
	let drySum = 0;
	let wetSum = 0;
	for (const [dry, wet] of energies) {
		if (dry < loudest / 100) continue;
		drySum += dry;
		wetSum += wet;
	}
	if (!wetSum || !drySum) return [original, treated];
	const ratio = Math.max(0.25, Math.min(4, Math.sqrt(drySum / wetSum)));
	const gain =
		typeof referenceGainDb === "number" && Number.isFinite(referenceGainDb)
			? 10 ** (referenceGainDb / 20)
			: Math.min(1, 29_200 / Math.max(originalPeak, treatedPeak * ratio));
	const scale = (samples: Buffer, amount: number) => {
		const output = Buffer.allocUnsafe(samples.length);
		for (let i = 0; i < samples.length; i += 2) {
			const level = (samples.readInt16LE(i) * amount) / 32768;
			const value = Math.round(shapePreviewPeak(level) * 32768);
			output.writeInt16LE(Math.min(32767, value), i);
		}
		return output;
	};
	return [scale(original, gain), scale(treated, gain * ratio)];
}
