import { describe, expect, it } from "vitest";
import {
	av1CodecString,
	avcCodecString,
	hevcCodecString,
	muxerVideoCodec,
	resolveCodecCandidates,
} from "./exportCodecs";

describe("codec strings", () => {
	it("raises the H.264 level for 4K output", () => {
		expect(avcCodecString(1920, 1080)).toBe("avc1.640033");
		expect(avcCodecString(3840, 2160)).toBe("avc1.640034");
	});

	it("raises the HEVC level with the output size", () => {
		expect(hevcCodecString(1920, 1080)).toBe("hev1.1.6.L120.B0");
		expect(hevcCodecString(2560, 1440)).toBe("hev1.1.6.L150.B0");
		expect(hevcCodecString(3840, 2160)).toBe("hev1.1.6.L153.B0");
		expect(av1CodecString()).toBe("av01.0.08M.08");
	});
});

describe("resolveCodecCandidates", () => {
	it("keeps H.264-only for the default choice", () => {
		expect(resolveCodecCandidates("avc", 1920, 1080)).toEqual(["avc1.640033"]);
	});

	it("prefers HEVC and auto with H.264 as the compatibility fallback", () => {
		expect(resolveCodecCandidates("hevc", 1920, 1080)).toEqual(["hev1.1.6.L120.B0", "avc1.640033"]);
		expect(resolveCodecCandidates("auto", 1920, 1080)).toEqual(["hev1.1.6.L120.B0", "avc1.640033"]);
	});

	it("prefers AV1 with H.264 as the compatibility fallback", () => {
		expect(resolveCodecCandidates("av1", 1920, 1080)).toEqual(["av01.0.08M.08", "avc1.640033"]);
	});
});

describe("muxerVideoCodec", () => {
	it("maps full codec strings onto mediabunny packet codecs", () => {
		expect(muxerVideoCodec("avc1.640033")).toBe("avc");
		expect(muxerVideoCodec("hev1.1.6.L120.B0")).toBe("hevc");
		expect(muxerVideoCodec("hvc1.1.6.L120.B0")).toBe("hevc");
		expect(muxerVideoCodec("av01.0.08M.08")).toBe("av1");
		expect(muxerVideoCodec("vp09.00.10.08")).toBe("vp9");
		expect(muxerVideoCodec("")).toBe("avc");
	});
});
