import { type ChildProcessWithoutNullStreams, execFile } from "node:child_process";
import fs from "node:fs/promises";
import { renameWithRetry } from "../atomic-rename";

/**
 * Stopping a native Windows (WGC) recording, as a unit that can be tested.
 *
 * This lives outside `electron/ipc/handlers.ts` for one reason: that module
 * calls `app.getPath()` while it is being imported, so nothing in it can be
 * loaded from a test. The stop path shipped broken twice (issues #115, #252)
 * with no test able to see it, so it moved here.
 */

/**
 * The outer bound on a stop, and deliberately not the lever.
 *
 * This was raised from 15s to 60s for issue #34 so `IMFSinkWriter::Finalize`
 * had room to drain on slow encoders, and it stays at 60s for the same reason:
 * a parent that gave up first would kill a working save.
 *
 * It must stay above the helper's own shutdown ceiling
 * (`OPENSCREEN_WGC_STOP_BUDGET_MS`, 50s — see the stop sequence in
 * `electron/native/wgc-capture/src/main.cpp`), which is what guarantees the
 * helper always ends itself rather than being killed mid-finalize from here.
 * Raise one and raise the other.
 *
 * What changed for issue #252 is that reaching this timeout is no longer how a
 * wedged recorder is caught: the helper bounds every shutdown step itself and
 * force-exits within seconds, so 'close' arrives long before this fires.
 * Getting here means the helper is stuck somewhere even `TerminateProcess`
 * could not reach.
 */
export const NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS = 60_000;

/** How long a killed helper gets to actually die before we escalate. */
const NATIVE_WINDOWS_CAPTURE_KILL_GRACE_MS = 2_000;

/** What `mf_encoder.h`'s `kContainerFormatFragmentedMp4` puts on the wire. */
export const NATIVE_WINDOWS_FRAGMENTED_CONTAINER = "fragmented-mp4";

/**
 * An MP4 the helper never indexed is a few bytes of header at most. Anything
 * larger might be a real recording, and deleting one of those to tidy up after
 * a failed stop is a far worse outcome than leaving a stray file behind.
 */
export const NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES = 64 * 1024;

/**
 * Did a stop that failed its handshake still leave a recording worth opening?
 *
 * Only the fragmented container can. A plain MP4 writes its one index in
 * `Finalize()`, so a helper that never reached it leaves bytes no demuxer can
 * read — the total loss issues #252 / #292 / #327 reported. A fragmented one
 * writes `moov` up front and a self-describing `moof`+`mdat` pair about every
 * second, so the same file plays up to the last complete fragment with nothing
 * else needed. Which one a run used is not a property of the version: the
 * fragmented sink degrades to the plain one rather than failing a recording,
 * which is exactly why the helper reports the flavour it settled on.
 *
 * The size floor is shared with the cleanup that deletes unusable leftovers, so
 * the two agree by construction: nothing is recovered that the tidy-up would
 * have judged a stub, and nothing is deleted that this would have called a
 * recording.
 */
export function isSalvageableFragmentedCapture(
	container: string | null | undefined,
	sizeBytes: number | null,
): boolean {
	if (container !== NATIVE_WINDOWS_FRAGMENTED_CONTAINER) {
		return false;
	}
	return sizeBytes !== null && sizeBytes >= NATIVE_WINDOWS_SALVAGEABLE_OUTPUT_BYTES;
}

const RECORDING_STOPPED_PATTERN = /Recording stopped\. Output path: (.+)/;
const STOP_TIMEOUT_EVENT_PATTERN = /"event":"stop-timeout"[^\n]*"step":"([^"]+)"/;
const HARDWARE_ENCODER_STALLED_PATTERN =
	/"event":"hardware-encoder-stalled"[^\n]*"adapter":("(?:[^"\\]|\\.)*")/;

export type NativeWindowsCaptureStopReason = "stop-timeout" | "helper-failed";

export type NativeWindowsCaptureStopResult =
	| { ok: true; screenVideoPath: string }
	| {
			ok: false;
			reason: NativeWindowsCaptureStopReason;
			message: string;
			/** False when a wedged helper survived even the forced kill. */
			exited: boolean;
	  };

export function readStoppedPath(output: string) {
	return output.match(RECORDING_STOPPED_PATTERN)?.[1]?.trim() || null;
}

/** The step the helper's shutdown watchdog gave up on, if it fired. */
export function readAbandonedStep(output: string) {
	return output.match(STOP_TIMEOUT_EVENT_PATTERN)?.[1] ?? null;
}

/**
 * The adapter whose hardware encoder never finished `Finalize()`, if the helper
 * gave up on one. On the AMD card in getopenscreen/openscreen#1544 it stalled on
 * every take, so the next ones go to the software encoder instead.
 */
export function readStalledEncoderAdapter(output: string): string | null {
	const quoted = output.match(HARDWARE_ENCODER_STALLED_PATTERN)?.[1];
	if (!quoted) {
		return null;
	}
	try {
		const adapter: unknown = JSON.parse(quoted);
		return typeof adapter === "string" && adapter ? adapter : null;
	} catch {
		return null;
	}
}

/** Adapters whose hardware encoder stalled before. A missing or bad file is none. */
export async function readSoftwareEncoderAdapters(filePath: string): Promise<string[]> {
	try {
		const parsed: unknown = JSON.parse(await fs.readFile(filePath, "utf-8"));
		return Array.isArray(parsed)
			? parsed.filter((adapter): adapter is string => typeof adapter === "string")
			: [];
	} catch {
		return [];
	}
}

// ponytail: keyed by adapter name only, so a driver update that fixes the encoder
// keeps the software one until the file is deleted. Add the driver version if
// that matters.
export async function rememberSoftwareEncoderAdapter(filePath: string, adapter: string) {
	const adapters = await readSoftwareEncoderAdapters(filePath);
	if (adapters.includes(adapter)) {
		return;
	}
	// Temp then rename: a write that fails halfway must not lose the adapters already kept.
	const temporary = `${filePath}.${process.pid}.${Date.now()}.tmp`;
	try {
		await fs.writeFile(temporary, JSON.stringify([...adapters, adapter]), "utf-8");
		await renameWithRetry(temporary, filePath);
	} catch (error) {
		console.warn("[native-wgc] could not remember the stalled encoder adapter:", error);
	} finally {
		await fs.rm(temporary, { force: true }).catch((error: unknown) => {
			// Best effort too: a failed cleanup must not fail the stop.
			console.warn("[native-wgc] could not remove the temporary adapter file:", error);
		});
	}
}

/**
 * Did the helper give up on the camera and record the screen alone?
 *
 * It says so and then carries on, which is the right call — a screen-and-audio
 * take the user can still edit beats losing the whole recording over one
 * device. What was missing was anyone listening: nothing read this event, so a
 * recording started WITH a camera came back without one, and without a word
 * (getopenscreen/openscreen#387).
 *
 * A substring test and not a per-line parse, for the reason below.
 */
export function readWebcamUnavailable(output: string) {
	return output.includes('"code":"webcam-unavailable"');
}

/**
 * Did the helper record the Windows default input instead of the microphone
 * that was asked for?
 *
 * It falls back rather than failing, which is right — a take with the wrong
 * microphone still holds the screen and the moment. But it used to fall back in
 * silence, and the only symptom was a recording that sounded wrong
 * (getopenscreen/openscreen#404).
 */
export function readMicrophoneDefaulted(output: string) {
	return output.includes('"code":"microphone-defaulted"');
}

/** Capture stopped delivering audio while the helper kept saving the take. */
export function readWasapiAudioLost(output: string) {
	return output.includes('{"event":"warning","code":"wasapi-audio-lost",');
}

/**
 * Did the helper draw menus and popups into a window recording?
 *
 * `true` on Windows 11 24H2+, `false` where the runtime cannot (the recording is
 * the window alone, as before), `null` when the helper never said: a monitor
 * source, the kill switch, or an older helper (getopenscreen/openscreen#894).
 */
export function readSecondaryWindowsApplied(output: string) {
	if (output.includes('"event":"secondary-windows","applied":true')) {
		return true;
	}
	return output.includes('"event":"secondary-windows","applied":false') ? false : null;
}

/**
 * Did the macOS helper record without the microphone it was asked for?
 *
 * It captures the mic through ScreenCaptureKit's `captureMicrophone`, macOS 15
 * API. Earlier it says so and records the take anyway, and nothing read that:
 * the take came back with no voice and no word (getopenscreen/openscreen#700).
 */
export function readMicrophoneUnavailable(output: string) {
	return output.includes('"code":"microphone-unavailable"');
}

/**
 * Did the macOS helper record without the microphone because no audio input exists?
 *
 * Asked for one anyway, ScreenCaptureKit starts that take and never starts the next one
 * in the same picker session: the take after a Restart was lost (getopenscreen/openscreen#995).
 */
export function readMicrophoneNotFound(output: string) {
	return output.includes('"code":"microphone-not-found"');
}

/**
 * Index of the `}` that closes the object starting at `start`, or -1.
 *
 * Stopping at the first `}` is wrong for a value that contains one, and a
 * camera's friendly name is free text straight from the driver — "Camera }
 * Studio" is unusual but nothing forbids it, and cutting the object there turns
 * a working camera into one that reported no format at all. So brace depth is
 * counted, and braces inside a JSON string are skipped along with anything an
 * escape protects.
 */
function findObjectEnd(output: string, start: number) {
	let depth = 0;
	let inString = false;
	let escaped = false;
	for (let index = start; index < output.length; index += 1) {
		const ch = output[index];
		if (escaped) {
			escaped = false;
			continue;
		}
		if (ch === "\\" && inString) {
			escaped = true;
			continue;
		}
		if (ch === '"') {
			inString = !inString;
			continue;
		}
		if (inString) continue;
		if (ch === "{") depth += 1;
		else if (ch === "}") {
			depth -= 1;
			if (depth === 0) return index;
		}
	}
	return -1;
}

/**
 * The format the helper negotiated with the camera, or null if it never said.
 *
 * Slices the object out of the buffer rather than parsing a line whole. Both
 * helper streams are drained into this one string, diagnostics go to stderr and
 * protocol to stdout, and a chunk boundary routinely glues them together — real
 * output contains lines like
 * `INFO: DirectShow webcam connected subtype NV12 {"event":"webcam-format",…}`.
 * `JSON.parse` on that throws, and a working camera reads as one that said
 * nothing at all.
 */
export function readWebcamFormat(output: string) {
	const start = output.lastIndexOf('{"event":"webcam-format"');
	if (start === -1) {
		return null;
	}
	const end = findObjectEnd(output, start);
	if (end === -1) {
		return null;
	}

	try {
		return JSON.parse(output.slice(start, end + 1)) as {
			width?: number;
			height?: number;
			fps?: number;
			deviceName?: string;
		};
	} catch {
		return null;
	}
}

/**
 * The most useful line of a failed helper run, for a toast.
 *
 * The log ends with `[stop-timing]` and JSON protocol lines on every run, so
 * "the last line" is reliably a diagnostic rather than a cause. Prefer what the
 * helper actually complained about.
 */
export function readHelperFailureMessage(output: string, code: number | null) {
	const complaints = output
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter((line) => line.startsWith("ERROR:") || line.startsWith("WARNING:"));

	// Only lines that describe a failure. The rest of a helper log is progress
	// ("Recording started") and diagnostics, and reporting the last of those as
	// the error reads like a success message on a red toast.
	return complaints.at(-1) ?? `Native Windows capture exited with code=${code ?? "unknown"}`;
}

function hasExited(proc: ChildProcessWithoutNullStreams) {
	return proc.exitCode !== null || proc.signalCode !== null;
}

/** Has every chunk of the helper's stdout and stderr been delivered? */
function hasDrainedOutput(proc: ChildProcessWithoutNullStreams) {
	return [proc.stdout, proc.stderr].every(
		(stream) => !stream || stream.readableEnded || stream.destroyed,
	);
}

/**
 * `taskkill /T /F` on the helper. `ChildProcess.kill()` maps to
 * `TerminateProcess` on Windows, which is already forceful but cannot touch a
 * thread that is stuck below user mode -- the exact state a wedged display
 * driver leaves the helper in. Escalating gives us a second chance, and an
 * orphan that survives both is worth reporting rather than pretending away.
 */
function forceKillProcessTree(pid: number) {
	return new Promise<void>((resolve) => {
		// Bounded: taskkill walks the process tree and opens handles, both of
		// which can block on exactly the wedged process it is being asked to
		// kill. Nothing else can settle the stop promise by this point, so a
		// taskkill that never returns would recreate the unbounded wait this
		// whole path exists to end.
		execFile(
			"taskkill",
			["/PID", String(pid), "/T", "/F"],
			{ timeout: NATIVE_WINDOWS_CAPTURE_KILL_GRACE_MS, windowsHide: true },
			() => resolve(),
		);
	});
}

function waitForExit(proc: ChildProcessWithoutNullStreams, timeoutMs: number) {
	if (hasExited(proc)) {
		return Promise.resolve(true);
	}

	return new Promise<boolean>((resolve) => {
		const settle = (exited: boolean) => {
			clearTimeout(timer);
			proc.off("close", onClose);
			resolve(exited);
		};
		const onClose = () => settle(true);
		const timer = setTimeout(() => settle(false), timeoutMs);
		proc.once("close", onClose);
	});
}

/**
 * Kills the helper and confirms it actually died, escalating once. Resolves to
 * whether the process is gone.
 */
export async function terminateNativeWindowsCapture(
	proc: ChildProcessWithoutNullStreams,
	options: {
		graceMs?: number;
		forceKill?: (pid: number) => Promise<void>;
	} = {},
) {
	if (hasExited(proc)) {
		return true;
	}

	const graceMs = options.graceMs ?? NATIVE_WINDOWS_CAPTURE_KILL_GRACE_MS;
	const forceKill = options.forceKill ?? forceKillProcessTree;

	proc.kill();
	if (await waitForExit(proc, graceMs)) {
		return true;
	}

	if (typeof proc.pid === "number") {
		await forceKill(proc.pid);
		return waitForExit(proc, graceMs);
	}

	return false;
}

/**
 * Waits for the helper to report a finalized recording.
 *
 * Resolves rather than rejects on failure: the caller needs to tell a stop
 * timeout apart from a helper error to pick the right message, and an `Error`
 * carrying the whole accumulated helper log is not something to put in front of
 * a user.
 */
export function waitForNativeWindowsCaptureStop(options: {
	proc: ChildProcessWithoutNullStreams;
	/** Path we asked the helper to write, used when it exits 0 without saying so. */
	targetPath: string | null;
	/** The accumulated helper output; read lazily so late chunks are included. */
	readOutput: () => string;
	timeoutMs?: number;
	killGraceMs?: number;
	forceKill?: (pid: number) => Promise<void>;
}): Promise<NativeWindowsCaptureStopResult> {
	const { proc, targetPath, readOutput } = options;
	const timeoutMs = options.timeoutMs ?? NATIVE_WINDOWS_CAPTURE_STOP_TIMEOUT_MS;

	const settleFromOutput = (code: number | null): NativeWindowsCaptureStopResult => {
		const output = readOutput();
		// The helper announces this as soon as the MP4 index is written, before
		// it releases the GPU device. So a helper that was killed during teardown
		// still reports a recording that is complete and playable -- taking its
		// word for that is what keeps the file (issue #252).
		const stoppedPath = readStoppedPath(output);
		if (stoppedPath) {
			return { ok: true, screenVideoPath: stoppedPath };
		}
		if (code === 0 && targetPath) {
			return { ok: true, screenVideoPath: targetPath };
		}
		// The helper's own shutdown watchdog gave up. That is a stop timeout, not
		// a generic failure, and it knows which step stalled.
		const abandonedStep = readAbandonedStep(output);
		if (abandonedStep) {
			return {
				ok: false,
				reason: "stop-timeout",
				message: `The recorder stalled while shutting down (${abandonedStep}).`,
				exited: true,
			};
		}
		return {
			ok: false,
			reason: "helper-failed",
			message: readHelperFailureMessage(output, code),
			exited: true,
		};
	};

	// The helper may already be gone -- it force-exits on its own shutdown
	// watchdog, and a DXGI device loss can kill it outright mid-recording. Node
	// does not re-emit 'close' for a process that has already exited, so
	// registering a listener first would burn the whole timeout waiting for an
	// event that can never arrive.
	//
	// Exited is not drained, though: the pipes can still hold the tail of the
	// log, "Recording stopped" included. Until both streams end, 'close' is still
	// to come, so wait for it below (getopenscreen/openscreen#1561).
	if (hasExited(proc) && hasDrainedOutput(proc)) {
		return Promise.resolve(settleFromOutput(proc.exitCode));
	}

	return new Promise<NativeWindowsCaptureStopResult>((resolve) => {
		const onClose = (code: number | null) => {
			cleanup();
			resolve(settleFromOutput(code));
		};
		const onError = (error: Error) => {
			cleanup();
			resolve({
				ok: false,
				reason: "helper-failed",
				message: error.message,
				exited: hasExited(proc),
			});
		};
		const cleanup = () => {
			clearTimeout(timer);
			proc.off("close", onClose);
			proc.off("error", onError);
		};

		const timer = setTimeout(() => {
			cleanup();
			void (async () => {
				let exited = false;
				try {
					exited = await terminateNativeWindowsCapture(proc, {
						graceMs: options.killGraceMs,
						forceKill: options.forceKill,
					});
				} catch (error) {
					// Killing a wedged, possibly protected process can itself
					// fail. `cleanup()` has already dropped this promise's only
					// other path to settling, so swallowing the rejection here
					// would hang the stop handler forever -- the very failure
					// this timeout exists to end.
					console.warn("[native-wgc] could not terminate the wedged helper:", error);
				}
				// Check for a finalized recording before calling this a loss. The
				// helper announces the file as soon as its index is written and
				// only then does its GPU teardown, so the run most likely to end
				// up here is also the one most likely to have already produced a
				// perfectly playable MP4.
				const stoppedPath = readStoppedPath(readOutput());
				if (stoppedPath) {
					resolve({ ok: true, screenVideoPath: stoppedPath });
					return;
				}
				resolve({
					ok: false,
					reason: "stop-timeout",
					message: "The recorder did not shut down in time.",
					exited,
				});
			})();
		}, timeoutMs);

		proc.once("close", onClose);
		proc.once("error", onError);
	});
}
