import { execFile } from "node:child_process";
import type { NativeLinuxCaptureSource } from "../../src/lib/nativeLinuxRecording";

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
	for (const line of stdout.split("\n")) {
		try {
			const event = JSON.parse(line) as { event?: string; backend?: string };
			if (event.event === "ready") return event.backend === "x11" ? "x11" : "pipewire";
		} catch {
			// Not an event line: the helper also prints logs.
		}
	}
	return "x11";
}

function probeHelper(helperPath: string): Promise<Backend> {
	return new Promise((resolve) => {
		execFile(helperPath, [JSON.stringify({ probeOnly: true })], { timeout: 10_000 }, (_, stdout) =>
			resolve(backendFromProbe(String(stdout ?? ""))),
		);
	});
}

let probed: Promise<Backend> | null = null;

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
}

type Display = {
	id: number;
	bounds: { x: number; y: number; width: number; height: number };
	scaleFactor: number;
};

/** A screen source as `desktopCapturer.getSources()` lists it when the take starts. */
type LiveScreenSource = { id: string; display_id: string };

const X11_DISPLAY_ID_RANGE = 0x1_0000_0000;

/**
 * The live display an X11 `display_id` names. Electron 41.2.1 emits the `screen` id's low
 * 32 bits as an unsigned decimal string, or leaves it empty (#1810). A match counts only
 * when exactly one display truncates to it: an id below 2^32 truncates to itself, so a
 * small full id that equals another display's truncated id is ambiguous too. An id above
 * 2^53 has already lost low bits to rounding, so no match can be proven unique.
 */
function displayForX11DisplayId(
	displayId: string,
	displays: readonly Display[],
): Display | "ambiguous" | undefined {
	if (!/^\d{1,10}$/.test(displayId)) return undefined;
	const target = Number(displayId);
	if (target >= X11_DISPLAY_ID_RANGE) return undefined;
	if (displays.some((candidate) => !Number.isSafeInteger(candidate.id) || candidate.id < 0)) {
		return "ambiguous";
	}
	const matches = displays.filter((candidate) => candidate.id % X11_DISPLAY_ID_RANGE === target);
	if (matches.length > 1) return "ambiguous";
	return matches[0];
}

function x11DisplayLayout(displays: readonly Display[]): string {
	return displays
		.map(({ id, bounds, scaleFactor }) =>
			[id, bounds.x, bounds.y, bounds.width, bounds.height, scaleFactor].join(","),
		)
		.sort()
		.join(";");
}

/**
 * Resolve `picked` against what is live when the take starts. The caller passes one
 * snapshot of its selection: a pick committed while the screens are being listed must
 * not retarget a take that already began. Screens are listed only for a screen pick,
 * and display geometry must stay stable across that listing.
 */
export async function resolveLiveX11CaptureSource(
	picked: { id?: string; display_id?: string } | null,
	listScreens: () => Promise<readonly LiveScreenSource[]>,
	listDisplays: () => readonly Display[],
): Promise<NativeLinuxCaptureSource> {
	if (!picked?.id?.startsWith("screen:")) return resolveX11CaptureSource(picked, [], []);
	const layout = x11DisplayLayout(listDisplays());
	const liveScreens = await listScreens();
	const displays = listDisplays();
	if (layout !== x11DisplayLayout(displays)) {
		throw new Error("The X11 display layout changed while starting recording. Try again.");
	}
	return resolveX11CaptureSource(picked, displays, liveScreens);
}

/**
 * Resolve only the explicitly selected source; never substitute the whole desktop.
 * `liveScreens` is the screen list enumerated when the take starts: a screen selection
 * must still be listed with the same `display_id`, so a monitor that was unplugged or
 * swapped since the pick is refused rather than mapped onto another display.
 */
export function resolveX11CaptureSource(
	source: { id?: string; display_id?: string } | null,
	displays: readonly Display[],
	liveScreens: readonly LiveScreenSource[],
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
	const live = liveScreens.find((candidate) => candidate.id === source.id);
	if (!live || live.display_id !== (source.display_id ?? "")) {
		throw new Error("The selected X11 display is no longer available.");
	}
	// Electron derives desktopCapturer's X11 display_id with its own copy of Chromium's
	// EDID logic, which falls back to the output index for an output id above 0xff
	// (NVIDIA): it then matches no `screen` id (#1629). A single display is still the
	// one picked, now that the selection itself was found live above.
	const match = displayForX11DisplayId(live.display_id, displays);
	if (match === "ambiguous" && displays.length > 1) {
		throw new Error(
			"The selected X11 display cannot be told apart from another display; select a window instead.",
		);
	}
	const display = displays.length === 1 ? displays[0] : match;
	if (!display || display === "ambiguous") {
		throw new Error("The selected X11 display is no longer available.");
	}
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
