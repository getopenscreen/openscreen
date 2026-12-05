// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	canRecordMicrophone,
	getPlatform,
	isMac,
	recordsMicrophoneInRenderer,
} from "./platformUtils";

// The renderer has no Node `process` global (contextIsolation: true), and
// browser mode has no `electronAPI` at all. jsdom provides `process`, so a
// regression here is invisible to every other gate — this file is the guard.

const original = window.electronAPI;

afterEach(() => {
	window.electronAPI = original;
	vi.unstubAllGlobals();
});

describe("getPlatform", () => {
	it("reads the value the preload exposes", () => {
		window.electronAPI = { getPlatform: () => "darwin" } as typeof window.electronAPI;
		expect(getPlatform()).toBe("darwin");
		expect(isMac()).toBe(true);
	});

	it("falls back to navigator when electronAPI is absent (browser mode)", () => {
		// @ts-expect-error — browser mode genuinely has no electronAPI.
		window.electronAPI = undefined;
		expect(() => getPlatform()).not.toThrow();
		expect(typeof getPlatform()).toBe("string");
	});
});

describe("canRecordMicrophone", () => {
	const pin = (platform: string, systemVersion: string | undefined) => {
		window.electronAPI = {
			getPlatform: () => platform,
			getSystemVersion: () => systemVersion,
		} as unknown as typeof window.electronAPI;
	};

	// ScreenCaptureKit's `captureMicrophone` is macOS 15 API (#700): the renderer stands in
	// for it with getUserMedia (#1653).
	it("is true on macOS 13 and 14 when the renderer can capture and encode AAC", () => {
		vi.stubGlobal("navigator", { ...navigator, mediaDevices: { getUserMedia: vi.fn() } });
		const isTypeSupported = vi.fn(() => true);
		vi.stubGlobal("MediaRecorder", { isTypeSupported });
		for (const version of ["13.0", "13.7.4", "14.0", "14.6.1"]) {
			pin("darwin", version);
			expect(canRecordMicrophone(), version).toBe(true);
			expect(recordsMicrophoneInRenderer(), version).toBe(true);
		}
		expect(isTypeSupported).toHaveBeenCalledWith("audio/mp4;codecs=mp4a.40.2");
	});

	it("is false when the legacy renderer lacks AAC encoding", () => {
		pin("darwin", "14.6.1");
		vi.stubGlobal("navigator", { ...navigator, mediaDevices: { getUserMedia: vi.fn() } });
		vi.stubGlobal("MediaRecorder", undefined);
		expect(canRecordMicrophone()).toBe(false);
		vi.stubGlobal("MediaRecorder", { isTypeSupported: () => false });
		expect(canRecordMicrophone()).toBe(false);
	});

	it("is false on macOS 13 and 14 without getUserMedia", () => {
		vi.stubGlobal("navigator", { ...navigator, mediaDevices: undefined });
		for (const version of ["13.0", "14.6.1"]) {
			pin("darwin", version);
			expect(canRecordMicrophone(), version).toBe(false);
		}
		vi.unstubAllGlobals();
	});

	it("leaves the microphone to the helper from macOS 15 and elsewhere", () => {
		for (const [platform, version] of [
			["darwin", "15.0"],
			["darwin", "26.5.0"],
			["darwin", undefined],
			["win32", "10.0.26200"],
			["linux", "6.8.0-45-generic"],
		] as const) {
			pin(platform, version);
			expect(recordsMicrophoneInRenderer(), `${platform} ${version}`).toBe(false);
		}
	});

	it("is true from macOS 15", () => {
		for (const version of ["15.0", "15.5", "26.5.0"]) {
			pin("darwin", version);
			expect(canRecordMicrophone(), version).toBe(true);
		}
	});

	it("leaves Windows and Linux alone", () => {
		pin("win32", "10.0.26200");
		expect(canRecordMicrophone()).toBe(true);
		pin("linux", "6.8.0-45-generic");
		expect(canRecordMicrophone()).toBe(true);
	});

	it("keeps the microphone when the macOS version is unknown", () => {
		pin("darwin", undefined);
		expect(canRecordMicrophone()).toBe(true);
		pin("darwin", "");
		expect(canRecordMicrophone()).toBe(true);
	});
});
