import { describe, expect, it } from "vitest";
import { rotatedSize } from "./rotate";

describe("rotated size", () => {
	it("swaps the sides on a quarter turn and keeps them on a half turn", () => {
		expect(rotatedSize(640, 360, 90)).toEqual({ width: 360, height: 640 });
		expect(rotatedSize(640, 360, 270)).toEqual({ width: 360, height: 640 });
		expect(rotatedSize(640, 360, 450)).toEqual({ width: 360, height: 640 });
		expect(rotatedSize(640, 360, -90)).toEqual({ width: 360, height: 640 });
		expect(rotatedSize(640, 360, 180)).toEqual({ width: 640, height: 360 });
		expect(rotatedSize(640, 360, 0)).toEqual({ width: 640, height: 360 });
	});

	it("grows to the box that holds the turned image on any other angle", () => {
		expect(rotatedSize(100, 100, 45)).toEqual({ width: 142, height: 142 });
		expect(rotatedSize(100, 50, 30)).toEqual({ width: 112, height: 94 });
	});
});
