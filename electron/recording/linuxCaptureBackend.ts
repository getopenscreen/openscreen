import { execFile } from "node:child_process";
import type { NativeLinuxCaptureSource } from "../../src/lib/nativeLinuxRecording";
import type { CursorCaptureMode } from "../../src/lib/recordingSession";

type SessionEnvironment = Readonly<Record<string, string | undefined>>;
type Backend = "x11" | "pipewire";

/** A Wayland session's XWayland DISPLAY never authorizes direct X11 capture. */
export function isX11Session(environment: SessionEnvironment): boolean {
	if (environment.XDG_SESSION_TYPE === "wayland" || environment.WAYLAND_DISPLAY) return false;
	return Boolean(
		environment.DISPLAY &&
			(!environment.XDG_SESSION_TYPE || environment.XDG_SESSION_TYPE === "x11"),
	);
}

/**
 * The backend the helper's `ready` names; a helper that predates the field is the portal.
 * Only an X11 session is probed, so a probe with no `ready` (timed out, crashed, or the
 * portal failed) takes X11: direct capture needs no portal, and the portal path would
 * fail the same way on the take.
 */
export function backendFromProbe(stdout: string): Backend {
	const ready = readyFromProbe(stdout);
	return !ready || ready.backend === "x11" ? "x11" : "pipewire";
}

function readyFromProbe(
	stdout: string,
): { backend?: string; cursorMetadataSupported?: boolean } | undefined {
	for (const line of stdout.split("\n")) {
		try {
			const event = JSON.parse(line) as {
				event?: string;
				backend?: string;
				cursorMetadataSupported?: unknown;
			};
			if (event.event === "ready") {
				return {
					backend: event.backend,
					cursorMetadataSupported:
						typeof event.cursorMetadataSupported === "boolean"
							? event.cursorMetadataSupported
							: undefined,
				};
			}
		} catch {
			// Not an event line: the helper also prints logs.
		}
	}
}

function runProbe(helperPath: string, cursorMode?: "embedded"): Promise<string> {
	return new Promise((resolve) => {
		execFile(
			helperPath,
			[JSON.stringify({ probeOnly: true, cursorMode })],
			{ timeout: 10_000 },
			(_, stdout) => resolve(String(stdout ?? "")),
		);
	});
}

async function probeHelper(helperPath: string): Promise<Backend> {
	return backendFromProbe(await runProbe(helperPath));
}

let probed: Promise<Backend> | null = null;
let probedEditableCursor: Promise<boolean | undefined> | null = null;

/** Unconfirmed capability is not a reason to downgrade a recording. */
export function linuxEditableCursorSupported(
	helperPath: string,
	environment: SessionEnvironment,
	probe = runProbe,
): Promise<boolean | undefined> {
	// X11's existing backend probe asks for METADATA, falling back to direct
	// X11 capture (which supplies pointer positions) if the portal cannot serve it.
	if (isX11Session(environment)) return Promise.resolve(true);
	// METADATA would fail before ready on Hyprland. EMBEDDED lets the helper
	// report what it detected without opening a picker.
	probedEditableCursor ??= probe(helperPath, "embedded").then(
		(stdout) => readyFromProbe(stdout)?.cursorMetadataSupported,
	);
	return probedEditableCursor;
}

export async function linuxRecordingCursorMode(
	helperPath: string,
	environment: SessionEnvironment,
	requested: CursorCaptureMode = "editable-overlay",
	probe = runProbe,
): Promise<CursorCaptureMode> {
	if (
		requested === "editable-overlay" &&
		(await linuxEditableCursorSupported(helperPath, environment, probe)) === false
	) {
		return "system";
	}
	return requested;
}

/**
 * The portal first: it keeps dmabuf and GPU encoding, so an X11 session with a working
 * ScreenCast portal stays on it. Only the helper can tell whether the portal answers, so
 * it is asked once and asked again after a failed take; Wayland never spawns the probe.
 * The helper follows this choice: a take given an X11 source records X11.
 */
export function linuxCaptureBackend(
	helperPath: string,
	environment: SessionEnvironment,
	probe: (helperPath: string) => Promise<Backend> = probeHelper,
): Promise<Backend> {
	if (!isX11Session(environment)) return Promise.resolve("pipewire");
	probed ??= probe(helperPath);
	return probed;
}

export async function linuxPortalOwnsSources(
	platform: string,
	helperPath: string | null,
	environment: SessionEnvironment,
): Promise<boolean> {
	if (platform !== "linux" || !helperPath) return false;
	return (await linuxCaptureBackend(helperPath, environment)) === "pipewire";
}

/** Forget the cached probe, so the next take asks the helper again. */
export function resetLinuxCaptureBackendProbe(): void {
	probed = null;
	probedEditableCursor = null;
}

type Display = {
	id: number;
	bounds: { x: number; y: number; width: number; height: number };
	scaleFactor: number;
};

/** Resolve only the explicitly selected source; never substitute the whole desktop. */
export function resolveX11CaptureSource(
	source: { id?: string; display_id?: string } | null,
	displays: readonly Display[],
): NativeLinuxCaptureSource {
	if (!source?.id) throw new Error("Select an X11 display or window before recording.");
	const window = /^window:(\d+):/.exec(source.id);
	if (window) {
		const windowId = Number(window[1]);
		if (!Number.isSafeInteger(windowId) || windowId <= 0 || windowId > 0xffffffff) {
			throw new Error("The selected X11 window id is invalid.");
		}
		return { kind: "window", windowId };
	}
	if (!source.id.startsWith("screen:")) throw new Error("Unsupported X11 recording source.");
	// Electron derives desktopCapturer's X11 display_id with its own copy of Chromium's
	// EDID logic, which falls back to the output index for an output id above 0xff
	// (NVIDIA): it then matches no `screen` id (#1629). A single display is still the
	// one picked. ponytail: several displays still need the id to match; resolving the
	// RandR monitor atom of `screen:<atom>:0` in the helper would cover them.
	const display =
		displays.find((candidate) => String(candidate.id) === source.display_id) ??
		(displays.length === 1 ? displays[0] : undefined);
	if (!display) throw new Error("The selected X11 display is no longer available.");
	const { bounds, scaleFactor } = display;
	if (displays.some((candidate) => candidate.scaleFactor !== scaleFactor)) {
		throw new Error(
			"X11 display capture requires matching display scale factors; select a window instead.",
		);
	}
	// Electron places the primary display at (0, 0); the X11 root starts at
	// the top-left of the complete desktop, including displays to its left.
	const rootX = Math.min(
		...displays.map((candidate) => candidate.bounds.x * candidate.scaleFactor),
	);
	const rootY = Math.min(
		...displays.map((candidate) => candidate.bounds.y * candidate.scaleFactor),
	);
	return {
		kind: "display",
		x: Math.round(bounds.x * scaleFactor - rootX),
		y: Math.round(bounds.y * scaleFactor - rootY),
		width: Math.round(bounds.width * scaleFactor),
		height: Math.round(bounds.height * scaleFactor),
	};
}
