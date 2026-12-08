import { describe, expect, it } from "vitest";
import { isWindowsMicrophoneBlocked } from "./microphoneAccess";

const denied = "ERROR: IAudioClient::Initialize(loopback) failed (hr=0x80070005)";

describe("isWindowsMicrophoneBlocked", () => {
	it("recognises a microphone refused by Windows", () => {
		expect(
			isWindowsMicrophoneBlocked(
				`${denied}\nERROR: Failed to initialize WASAPI microphone capture`,
			),
		).toBe(true);
	});

	it("leaves a refused system audio capture alone", () => {
		expect(
			isWindowsMicrophoneBlocked(`${denied}\nERROR: Failed to initialize WASAPI loopback capture`),
		).toBe(false);
	});

	it("leaves another microphone failure alone", () => {
		expect(
			isWindowsMicrophoneBlocked(
				"ERROR: IAudioClient::Initialize(loopback) failed (hr=0x8889000A)\nERROR: Failed to initialize WASAPI microphone capture",
			),
		).toBe(false);
	});
});
