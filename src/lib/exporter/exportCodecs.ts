import type { ExportCodecChoice } from "./types";

/** H.264 High profile; level 5.2 for 4K, 5.1 otherwise. */
export function avcCodecString(width: number, height: number): string {
	return width * height >= 3840 * 2160 ? "avc1.640034" : "avc1.640033";
}

/** HEVC Main; the level follows the output size (L4.0 ≤1080p, L5.0 ≤1440p, L5.1 4K). */
export function hevcCodecString(width: number, height: number): string {
	const pixels = width * height;
	if (pixels >= 3840 * 2160) return "hev1.1.6.L153.B0";
	if (pixels >= 2560 * 1440) return "hev1.1.6.L150.B0";
	return "hev1.1.6.L120.B0";
}

/** AV1 main profile, 8-bit. Encoding is software (libaom) unless hardware AV1
 *  is present, so callers should only prefer it when the probe accepts it. */
export function av1CodecString(): string {
	return "av01.0.08M.08";
}

/**
 * Ordered full codec strings for an export codec choice. The chosen codec
 * comes first and H.264 always follows as the compatibility fallback, so the
 * encoder probe degrades gracefully on machines without hardware support
 * ("auto" prefers HEVC for the smaller files hardware encoders produce).
 */
export function resolveCodecCandidates(
	choice: ExportCodecChoice,
	width: number,
	height: number,
): string[] {
	switch (choice) {
		case "hevc":
		case "auto":
			return [hevcCodecString(width, height), avcCodecString(width, height)];
		case "av1":
			return [av1CodecString(), avcCodecString(width, height)];
		default:
			return [avcCodecString(width, height)];
	}
}

/** mediabunny packet-source codec matching a full codec string. */
export function muxerVideoCodec(codecString: string): "avc" | "hevc" | "vp9" | "av1" {
	if (codecString.startsWith("hev") || codecString.startsWith("hvc")) return "hevc";
	if (codecString.startsWith("vp09")) return "vp9";
	if (codecString.startsWith("av01")) return "av1";
	return "avc";
}
