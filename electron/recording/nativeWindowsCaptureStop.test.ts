import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { EventEmitter } from "node:events";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { PassThrough, Writable } from "node:stream";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	isSalvageableFragmentedCapture,
	NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES,
	readMicrophoneDefaulted,
	readMicrophoneNotFound,
	readMicrophoneUnavailable,
	readSecondaryWindowsApplied,
	readSoftwareEncoderAdapters,
	readStalledEncoderAdapter,
	readStoppedPath,
	readWasapiAudioLost,
	readWebcamFormat,
	readWebcamUnavailable,
	rememberSoftwareEncoderAdapter,
	terminateNativeWindowsCapture,
	waitForNativeWindowsCaptureStop,
} from "./nativeWindowsCaptureStop";

/**
 * Stands in for wgc-capture.exe. `exitCode`/`signalCode` are real properties on
 * `ChildProcess` and the code under test reads them to decide whether waiting
 * for 'close' can still pay off, so the fake has to model them honestly.
 */
class FakeHelper extends EventEmitter {
	stdout = new PassThrough();
	stderr = new PassThrough();
	stdin: Writable;
	exitCode: number | null = null;
	signalCode: string | null = null;
	pid: number | undefined = 4242;
	killCalls = 0;
	/** When false, kill() is recorded but the process refuses to die. */
	diesOnKill = true;

	constructor() {
		super();
		this.stdin = new Writable({
			write(_chunk, _encoding, callback) {
				callback();
			},
		});
	}

	kill() {
		this.killCalls += 1;
		if (this.diesOnKill) {
			this.exit(1);
		}
		return true;
	}

	exit(code: number) {
		this.exitCode = code;
		this.emit("close", code);
	}
}

function asProc(helper: FakeHelper) {
	return helper as unknown as ChildProcessWithoutNullStreams;
}

let helper: FakeHelper;

beforeEach(() => {
	vi.useFakeTimers();
	helper = new FakeHelper();
});

afterEach(() => {
	vi.useRealTimers();
	vi.restoreAllMocks();
});

describe("readWasapiAudioLost", () => {
	it.each([
		"microphone",
		"system-audio",
	])("keeps a finalized take after losing %s", async (source) => {
		let output = "Recording started\n";
		helper.stderr.on("data", (chunk: Buffer) => {
			output += chunk.toString();
		});
		const stop = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: null,
			readOutput: () => output,
		});
		helper.stderr.write('{"event":"warning","code":"wasapi-');
		helper.stderr.write(
			`audio-lost","source":"${source}","operation":"GetNextPacketSize","hr":"0x88890004"}\n`,
		);
		output += "Recording stopped. Output path: take.mp4\n";
		helper.exit(0);

		await expect(stop).resolves.toEqual({ ok: true, screenVideoPath: "take.mp4" });
		expect(readWasapiAudioLost(output)).toBe(true);
		expect(helper.killCalls).toBe(0);
	});

	it("ignores normal stop and other helper warnings", () => {
		expect(
			readWasapiAudioLost(
				'{"event":"warning","code":"microphone-defaulted"}\nRecording stopped. Output path: take.mp4',
			),
		).toBe(false);
	});
});

describe("readStoppedPath", () => {
	it("reads the finalized path out of the helper log", () => {
		expect(readStoppedPath("Recording stopped. Output path: C:\\rec\\a.mp4\n")).toBe(
			"C:\\rec\\a.mp4",
		);
	});

	it("is null when the helper never reported a finalized file", () => {
		expect(readStoppedPath("Recording started\n[stop-timing] step=microphone elapsed_ms=0\n")).toBe(
			null,
		);
	});
});

describe("readStalledEncoderAdapter", () => {
	it("reads the adapter the helper gave up on", () => {
		const output = [
			'{"event":"hardware-encoder-stalled","schemaVersion":2,"adapter":"AMD Radeon RX 9070 XT"}',
			'{"event":"stop-timeout","schemaVersion":2,"step":"encoder-finalize"}',
		].join("\r\n");
		expect(readStalledEncoderAdapter(output)).toBe("AMD Radeon RX 9070 XT");
	});

	it("unescapes the name", () => {
		const output =
			'{"event":"hardware-encoder-stalled","schemaVersion":2,"adapter":"A \\"B\\" \\\\C"}';
		expect(readStalledEncoderAdapter(output)).toBe('A "B" \\C');
	});

	it("is null for a plain watchdog timeout or an unnamed adapter", () => {
		expect(
			readStalledEncoderAdapter(
				'{"event":"stop-timeout","schemaVersion":2,"step":"encoder-finalize"}',
			),
		).toBeNull();
		expect(
			readStalledEncoderAdapter(
				'{"event":"hardware-encoder-stalled","schemaVersion":2,"adapter":""}',
			),
		).toBeNull();
	});
});

describe("rememberSoftwareEncoderAdapter", () => {
	let dir: string;
	beforeEach(async () => {
		dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-encoder-adapters-"));
	});
	afterEach(async () => {
		await fs.rm(dir, { recursive: true, force: true });
	});

	it("keeps each adapter once and reads a missing file as none", async () => {
		const file = path.join(dir, "adapters.json");
		expect(await readSoftwareEncoderAdapters(file)).toEqual([]);
		await rememberSoftwareEncoderAdapter(file, "AMD Radeon RX 9070 XT");
		await rememberSoftwareEncoderAdapter(file, "AMD Radeon RX 9070 XT");
		await rememberSoftwareEncoderAdapter(file, "Other GPU");
		expect(await readSoftwareEncoderAdapters(file)).toEqual(["AMD Radeon RX 9070 XT", "Other GPU"]);
		expect(await fs.readdir(dir)).toEqual(["adapters.json"]);
	});

	it("reads a corrupt file as none", async () => {
		const file = path.join(dir, "adapters.json");
		await fs.writeFile(file, "{not json", "utf-8");
		expect(await readSoftwareEncoderAdapters(file)).toEqual([]);
	});
});

describe("readWebcamUnavailable", () => {
	it("sees the helper giving up on the camera", () => {
		const output =
			'{"event":"ready","schemaVersion":2}\n' +
			"WARNING: Failed to initialize native webcam capture; continuing without webcam\n" +
			'{"event":"warning","code":"webcam-unavailable","message":"Failed to initialize native webcam capture"}\n' +
			"Recording started\n";
		expect(readWebcamUnavailable(output)).toBe(true);
	});

	it("is false for a run whose camera worked", () => {
		const output =
			'{"event":"webcam-format","schemaVersion":2,"width":1920,"height":1080,"fps":30,"deviceName":"Camera (NVIDIA Broadcast)"}\n' +
			"Recording started\n";
		expect(readWebcamUnavailable(output)).toBe(false);
	});
});

describe("readMicrophoneDefaulted", () => {
	// The helper keys the event on the OUTCOME — it ended up on the default input
	// — not on which lookup failed, so both routes to that fallback land here.
	it("sees the fallback when no microphone name was supplied", () => {
		const output =
			'{"event":"warning","code":"microphone-defaulted","message":"The requested microphone could not be resolved; capturing the default input"}\n' +
			"Recording started\n";
		expect(readMicrophoneDefaulted(output)).toBe(true);
	});

	it("sees it when a supplied name matched no endpoint", () => {
		const output =
			"WARNING: Could not resolve microphone by name; using default capture endpoint\n" +
			'{"event":"warning","code":"microphone-defaulted","message":"The requested microphone could not be resolved; capturing the default input"}\n';
		expect(readMicrophoneDefaulted(output)).toBe(true);
	});

	it("is false when the requested microphone was found", () => {
		const output =
			'{"event":"audio-format","schemaVersion":2,"microphone":true,"microphoneDeviceName":"Microphone (Logitech PRO X)"}\n';
		expect(readMicrophoneDefaulted(output)).toBe(false);
	});
});

describe("readSecondaryWindowsApplied", () => {
	it("is true when the helper drew menus and popups into the capture", () => {
		const output =
			'{"event":"cursor-capture","schemaVersion":2,"requested":false,"applied":false}\n' +
			'{"event":"secondary-windows","applied":true}\n' +
			"Recording started\n";
		expect(readSecondaryWindowsApplied(output)).toBe(true);
	});

	it("is false on a runtime older than Windows 11 24H2", () => {
		expect(readSecondaryWindowsApplied('{"event":"secondary-windows","applied":false}\n')).toBe(
			false,
		);
	});

	it("is null when the helper said nothing, as for a monitor source", () => {
		const output = '{"event":"cursor-capture","applied":true}\nRecording started\n';
		expect(readSecondaryWindowsApplied(output)).toBe(null);
	});
});

describe("readMicrophoneUnavailable", () => {
	// The line ScreenCaptureRecorder.swift emits on macOS 13 and 14, which have no
	// `captureMicrophone`, before recording the take without it (#700).
	it("sees the macOS helper record without the microphone", () => {
		const output =
			'{"code":"microphone-unavailable","event":"warning","message":"Native microphone capture requires ScreenCaptureKit microphone support on this macOS version."}\n' +
			'{"event":"ready","schemaVersion":1}\n';
		expect(readMicrophoneUnavailable(output)).toBe(true);
	});

	it("is false when the microphone was only defaulted", () => {
		const output =
			'{"event":"warning","code":"microphone-defaulted","message":"The requested microphone could not be resolved; capturing the default input."}\n';
		expect(readMicrophoneUnavailable(output)).toBe(false);
	});
});

describe("readMicrophoneNotFound", () => {
	// The line ScreenCaptureRecorder.swift emits when macOS lists no audio input (#995).
	it("sees the macOS helper record without a microphone that does not exist", () => {
		const output =
			'{"code":"microphone-not-found","event":"warning","message":"No audio input is connected; recording without the microphone."}\n';
		expect(readMicrophoneNotFound(output)).toBe(true);
		expect(readMicrophoneUnavailable(output)).toBe(false);
	});

	it("is false when this macOS cannot capture the microphone", () => {
		const output =
			'{"code":"microphone-unavailable","event":"warning","message":"Native microphone capture requires ScreenCaptureKit microphone support on this macOS version."}\n';
		expect(readMicrophoneNotFound(output)).toBe(false);
	});
});

describe("readWebcamFormat", () => {
	it("reads the negotiated camera format", () => {
		const output =
			'{"event":"webcam-format","schemaVersion":2,"width":1920,"height":1080,"fps":30,"deviceName":"Camera (NVIDIA Broadcast)"}\n';
		expect(readWebcamFormat(output)).toMatchObject({
			width: 1920,
			height: 1080,
			deviceName: "Camera (NVIDIA Broadcast)",
		});
	});

	// Captured verbatim from a real run: the helper's stderr diagnostic and its
	// stdout event land in the same drained chunk, with no newline between them.
	// Parsing that line whole throws, which used to read as "no camera at all".
	it("reads the event even when stderr is glued onto the front of it", () => {
		const output =
			"INFO: DirectShow webcam connected subtype NV12 720x1280 " +
			'stride=2880{"event":"webcam-format","schemaVersion":2,"width":720,"height":1280,"fps":30,"deviceName":"OBS Virtual Camera"}\n';
		expect(readWebcamFormat(output)).toMatchObject({
			width: 720,
			height: 1280,
			deviceName: "OBS Virtual Camera",
		});
	});

	// A friendly name is free text from the driver, so it can contain the very
	// character that used to end the slice. Cutting the object there dropped a
	// camera that was working perfectly.
	it("reads a device name that contains a closing brace", () => {
		const output =
			'{"event":"webcam-format","schemaVersion":2,"width":1280,"height":720,"fps":30,"deviceName":"Camera } Studio"}\n';
		expect(readWebcamFormat(output)).toMatchObject({
			width: 1280,
			deviceName: "Camera } Studio",
		});
	});

	it("reads a device name whose escaped quote precedes a brace", () => {
		const output =
			'{"event":"webcam-format","schemaVersion":2,"width":640,"height":480,"fps":30,"deviceName":"Cam \\"X\\" } 2"}\n';
		expect(readWebcamFormat(output)).toMatchObject({ deviceName: 'Cam "X" } 2' });
	});

	it("is null when the object is cut off mid-way", () => {
		expect(readWebcamFormat('{"event":"webcam-format","width":1280')).toBe(null);
	});

	it("is null when the helper never announced a camera", () => {
		expect(readWebcamFormat("Recording started\n")).toBe(null);
	});
});

describe("isSalvageableFragmentedCapture", () => {
	const big = NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES * 8;

	// The whole point of the fragmented container, and the case that used to be
	// deleted-or-disowned while the file on disk played perfectly (#252).
	it("keeps a fragmented capture whose stop never finalized", () => {
		expect(isSalvageableFragmentedCapture("fragmented-mp4", big)).toBe(true);
	});

	// The ablation. Same size, same failed stop, no index anywhere in the file:
	// this one really is lost, and saying otherwise would open an empty editor.
	it("does not pretend a plain MP4 survived the same failure", () => {
		expect(isSalvageableFragmentedCapture("mp4", big)).toBe(false);
	});

	it("rejects a fragmented file too small to hold a complete fragment", () => {
		expect(
			isSalvageableFragmentedCapture("fragmented-mp4", NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES - 1),
		).toBe(false);
	});

	it("takes the floor itself as salvageable", () => {
		expect(
			isSalvageableFragmentedCapture("fragmented-mp4", NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES),
		).toBe(true);
	});

	// A helper predating the fragmented sink reports no container at all. Absent
	// is not fragmented -- guessing here would resurrect the total loss.
	it("refuses to guess when the helper never reported a container", () => {
		expect(isSalvageableFragmentedCapture(null, big)).toBe(false);
		expect(isSalvageableFragmentedCapture(undefined, big)).toBe(false);
	});

	it("rejects a file that is not there at all", () => {
		expect(isSalvageableFragmentedCapture("fragmented-mp4", null)).toBe(false);
	});
});

describe("waitForNativeWindowsCaptureStop", () => {
	it("resolves with the path the helper reported", async () => {
		let output = "Recording started\n";
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => output,
		});

		output += "Recording stopped. Output path: C:\\rec\\a.mp4\n";
		helper.exit(0);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	it("falls back to the requested path when the helper exits 0 quietly", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "",
		});

		helper.exit(0);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	/**
	 * The helper can be gone before the stop IPC even runs -- it force-exits on
	 * its own shutdown watchdog, and a lost D3D device kills it outright. Node
	 * never re-emits 'close' for a process that already exited, so waiting for
	 * one burned the entire stop timeout and reported it as a hang (issue #252).
	 */
	it("settles immediately when the helper has already exited", async () => {
		helper.exitCode = 0;
		helper.stdout.destroy();
		helper.stderr.destroy();

		const result = await waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "Recording stopped. Output path: C:\\rec\\a.mp4\n",
		});

		expect(result).toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
		// No timers were needed: nothing was ever scheduled to wait on.
		expect(vi.getTimerCount()).toBe(0);
	});

	/**
	 * Exited is not drained: the pipes can still hold the log's tail when the
	 * stop runs, and reading then lost "Recording stopped" (issue #1561).
	 */
	it("waits for the output to drain when the helper exited but its pipes are open", async () => {
		helper.exitCode = 0;
		let output = "Recording started\n";
		let settled = false;
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: null,
			readOutput: () => output,
		}).then((result) => {
			settled = true;
			return result;
		});

		await Promise.resolve();
		expect(settled).toBe(false);

		output += "Recording stopped. Output path: C:\\rec\\a.mp4\n";
		helper.emit("close", 0);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	/**
	 * The helper announces a finalized recording before it releases the GPU
	 * device, so its own watchdog killing it during teardown must still count as
	 * a success -- the MP4 on disk is complete, and the caller deletes files it
	 * is told are failures.
	 */
	it("keeps the recording when the helper was killed after finalizing", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () =>
				"[stop-timing] step=encoder-finalize elapsed_ms=400\n" +
				"Recording stopped. Output path: C:\\rec\\a.mp4\n" +
				"[stop-timing] step=wgc-session-close elapsed_ms=8001 phase=abandoned\n" +
				'{"event":"stop-timeout","schemaVersion":2,"step":"wgc-session-close"}\n',
		});

		helper.exit(3);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	/**
	 * The webcam is a second, optional file, and the helper announces the screen
	 * recording before finalizing it precisely so a bad camera clip cannot veto a
	 * complete capture. The exit code is non-zero and the reason is on stderr;
	 * the screen MP4 is still finished and must still be kept.
	 */
	it("keeps the screen recording when only the webcam failed to finalize", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () =>
				"Recording stopped. Output path: C:\\rec\\a.mp4\n" +
				"[stop-timing] step=webcam-encoder-finalize elapsed_ms=900\n" +
				"ERROR: Failed to finalize the webcam recording\n",
		});

		helper.exit(1);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	it("classifies the helper's own shutdown watchdog as a stop timeout", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () =>
				"[stop-timing] step=video-writer-join elapsed_ms=8001 phase=abandoned\n" +
				'{"event":"stop-timeout","schemaVersion":2,"step":"video-writer-join"}\n',
		});

		helper.exit(3);

		await expect(pending).resolves.toEqual({
			ok: false,
			reason: "stop-timeout",
			message: "The recorder stalled while shutting down (video-writer-join).",
			exited: true,
		});
	});

	it("reports a helper failure with its output rather than a timeout", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "ERROR: Failed to encode WGC frame\n",
		});

		helper.exit(1);

		await expect(pending).resolves.toEqual({
			ok: false,
			reason: "helper-failed",
			message: "ERROR: Failed to encode WGC frame",
			exited: true,
		});
	});

	/** Every run ends with diagnostics, so "the last line" is never the cause. */
	it("skips diagnostic noise when picking the user-facing failure message", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () =>
				"ERROR: Failed to initialize Media Foundation encoder\n" +
				"[stop-timing] step=microphone elapsed_ms=2\n" +
				'{"event":"warning","code":"webcam-unavailable"}\n',
		});

		helper.exit(1);

		await expect(pending).resolves.toMatchObject({
			reason: "helper-failed",
			message: "ERROR: Failed to initialize Media Foundation encoder",
		});
	});

	it("still settles when killing the wedged helper throws", async () => {
		helper.diesOnKill = false;
		const forceKill = vi.fn(async () => {
			throw new Error("EPERM");
		});

		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "",
			timeoutMs: 20_000,
			killGraceMs: 2_000,
			forceKill,
		});

		await vi.advanceTimersByTimeAsync(20_000);
		await vi.advanceTimersByTimeAsync(4_000);

		await expect(pending).resolves.toMatchObject({
			ok: false,
			reason: "stop-timeout",
			exited: false,
		});
	});

	it("kills the helper and reports a timeout when it never finalizes", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "[stop-timing] step=video-writer-join phase=begin elapsed_ms=0\n",
			timeoutMs: 20_000,
		});

		await vi.advanceTimersByTimeAsync(20_000);

		await expect(pending).resolves.toEqual({
			ok: false,
			reason: "stop-timeout",
			// A short sentence, not the log: this ends up in a toast.
			message: "The recorder did not shut down in time.",
			exited: true,
		});
		expect(helper.killCalls).toBe(1);
	});

	/** The timeout path is the likeliest place for an already-finalized file. */
	it("keeps a recording the helper finalized before the parent gave up", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () =>
				"Recording stopped. Output path: C:\\rec\\a.mp4\n" +
				"[stop-timing] step=wgc-session-close elapsed_ms=1 phase=begin\n",
			timeoutMs: 20_000,
		});

		await vi.advanceTimersByTimeAsync(20_000);

		await expect(pending).resolves.toEqual({ ok: true, screenVideoPath: "C:\\rec\\a.mp4" });
	});

	it("reports the exit code rather than a progress line when nothing failed loudly", async () => {
		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => 'Recording started\n{"event":"ready","schemaVersion":2}\n',
		});

		helper.exit(9);

		await expect(pending).resolves.toMatchObject({
			reason: "helper-failed",
			message: "Native Windows capture exited with code=9",
		});
	});

	it("escalates to a forced tree kill when the helper survives kill()", async () => {
		helper.diesOnKill = false;
		const forceKill = vi.fn(async () => {
			helper.exit(1);
		});

		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "",
			timeoutMs: 20_000,
			killGraceMs: 2_000,
			forceKill,
		});

		await vi.advanceTimersByTimeAsync(20_000);
		await vi.advanceTimersByTimeAsync(2_000);

		const result = await pending;
		expect(forceKill).toHaveBeenCalledWith(4242);
		expect(result).toMatchObject({ ok: false, reason: "stop-timeout", exited: true });
	});

	it("reports the helper as surviving when even the forced kill fails", async () => {
		helper.diesOnKill = false;
		// taskkill returns, but the helper is wedged below user mode and survives.
		const forceKill = vi.fn(async () => undefined);

		const pending = waitForNativeWindowsCaptureStop({
			proc: asProc(helper),
			targetPath: "C:\\rec\\a.mp4",
			readOutput: () => "",
			timeoutMs: 20_000,
			killGraceMs: 2_000,
			forceKill,
		});

		await vi.advanceTimersByTimeAsync(20_000);
		await vi.advanceTimersByTimeAsync(4_000);

		await expect(pending).resolves.toMatchObject({
			ok: false,
			reason: "stop-timeout",
			exited: false,
		});
	});
});

describe("terminateNativeWindowsCapture", () => {
	it("is a no-op for a helper that already exited", async () => {
		helper.exitCode = 0;

		await expect(terminateNativeWindowsCapture(asProc(helper))).resolves.toBe(true);
		expect(helper.killCalls).toBe(0);
	});

	it("does not wait out the grace period when kill() works", async () => {
		const pending = terminateNativeWindowsCapture(asProc(helper), { graceMs: 2_000 });

		await expect(pending).resolves.toBe(true);
		expect(helper.killCalls).toBe(1);
	});
});
