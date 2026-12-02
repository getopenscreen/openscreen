import { execFile } from "node:child_process";
import type { NativeLinuxCaptureSource } from "../../src/lib/nativeLinuxRecording";
import type { PipeWireHelperEvent } from "../native-bridge/cursor/recording/pipeWireCursorAccumulator";

type SessionEnvironment = Readonly<Record<string, string | undefined>>;
type Backend = "x11" | "pipewire";
export type LinuxCursorSupport = { backend: Backend; supported: boolean };

const X11_BACKEND_PROBE_TIMEOUT_MS = 10_000;
const WAYLAND_CURSOR_PROBE_TIMEOUT_MS = 2_000;

// Startup hints, not a denylist. A live portal report overrides these defaults.
const WAYLAND_DESKTOPS_WITHOUT_CURSOR_METADATA = new Set([
	// Remove once Metadata support ships: https://github.com/hyprwm/xdg-desktop-portal-hyprland/issues/444
	"hyprland",
]);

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
	if (!ready || ready.backend === "x11") return "x11";
	if (ready.cursorMetadataSupported === false && ready.embeddedCursorSupported === false) {
		return "x11";
	}
	return "pipewire";
}

function readyFromProbe(stdout: string) {
	for (const line of stdout.split("\n")) {
		try {
			const event = JSON.parse(line) as PipeWireHelperEvent;
			if (event.event === "ready") return event;
		} catch {
			// Not an event line: the helper also prints logs.
		}
	}
}

function runProbe(helperPath: string, timeout: number, cursorMode: "embedded"): Promise<string> {
	return new Promise((resolve) => {
		execFile(
			helperPath,
			[JSON.stringify({ probeOnly: true, cursorMode })],
			{ timeout },
			(_, stdout) => resolve(stdout),
		);
	});
}

async function probeHelper(helperPath: string): Promise<Backend> {
	// Discover a usable portal even when it can record only an embedded cursor.
	return backendFromProbe(await runProbe(helperPath, X11_BACKEND_PROBE_TIMEOUT_MS, "embedded"));
}

let probed: Promise<Backend> | null = null;
let cursorProbe: Promise<boolean | undefined> | undefined;
let cursorProbeResult: boolean | undefined;

/** Initial state for the cursor control; never starts or waits for a probe. */
export function linuxEditableCursorHint(
	backend: Backend,
	environment: SessionEnvironment,
): boolean | undefined {
	// Direct X11 can sample the cursor, but an X11 session can also use PipeWire.
	if (backend === "x11") return true;
	if (cursorProbeResult !== undefined) return cursorProbeResult;
	const desktop = environment.XDG_CURRENT_DESKTOP || environment.XDG_SESSION_DESKTOP || "";
	return desktop
		.split(":")
		.some((name) => WAYLAND_DESKTOPS_WITHOUT_CURSOR_METADATA.has(name.toLowerCase()))
		? false
		: undefined;
}

/** Only the most recently requested capture can publish its startup result. */
export function createLinuxCursorSupportPublisher(publish: (support: LinuxCursorSupport) => void) {
	let latest = 0;
	return () => {
		const request = ++latest;
		return (support: LinuxCursorSupport | undefined) => {
			if (request === latest && support) publish(support);
		};
	};
}

/** The recording helper's portal answer outranks any outstanding background probe. */
export function updateLinuxEditableCursorSupport(support: LinuxCursorSupport): void {
	if (support.backend === "pipewire") cursorProbeResult = support.supported;
}

/** Optional background check for the cursor controls. It is never on the path to the picker. */
export function probeLinuxEditableCursorSupport(
	helperPath: string,
	backend: Backend,
	probe = runProbe,
): Promise<boolean | undefined> {
	if (backend === "x11") return Promise.resolve(true);
	if (cursorProbeResult !== undefined) return Promise.resolve(cursorProbeResult);
	// METADATA would fail before ready on Hyprland. EMBEDDED lets the helper
	// report what it detected without opening a picker.
	cursorProbe ??= probe(helperPath, WAYLAND_CURSOR_PROBE_TIMEOUT_MS, "embedded").then((stdout) => {
		const ready = readyFromProbe(stdout);
		if (ready?.backend !== "x11") cursorProbeResult ??= ready?.cursorMetadataSupported;
		// Don't cache a timeout or transient failure as an answer. A later window can retry.
		cursorProbe = undefined;
		return cursorProbeResult;
	});
	return cursorProbe;
}

/**
 * The portal first: it keeps dmabuf and GPU encoding, so an X11 session with a working
 * ScreenCast portal stays on it. Only the helper can tell whether the portal answers, so
 * it is asked once and asked again after a failed take. Wayland needs no backend probe.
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

/** Forget the X11 backend choice, so the next take asks the helper again. */
export function resetLinuxCaptureBackendProbe(): void {
	probed = null;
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
