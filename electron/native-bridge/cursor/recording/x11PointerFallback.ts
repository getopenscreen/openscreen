/**
 * Whether Linux recordings should sample the pointer via X11 when the ScreenCast
 * portal cannot supply METADATA cursor data.
 *
 * Wayland is excluded: `screen.getCursorScreenPoint()` returns {0,0} there, and
 * a well-formed sidecar full of origin samples is worse than no sidecar. X11
 * (including Xvfb cloud-agent desktops) can read the real pointer through
 * Electron even when `AvailableSourceTypes=0`.
 *
 * An empty `WAYLAND_DISPLAY` does not count as Wayland — cloud Xvfb sessions
 * often export the variable unset-or-blank alongside `DISPLAY=:N`.
 *
 * `OPENSCREEN_FORCE_X11_CURSOR=1` turns the fallback on even in a Wayland
 * session (Xwayland / diagnostics). `OPENSCREEN_DISABLE_X11_CURSOR=1` turns it
 * off everywhere.
 */
type Env = Readonly<Record<string, string | undefined>>;

export function isX11PointerFallbackEnabled(
	platform: NodeJS.Platform = process.platform,
	env: Env = process.env,
): boolean {
	if (env.OPENSCREEN_DISABLE_X11_CURSOR === "1") {
		return false;
	}
	if (platform !== "linux") {
		return false;
	}
	if (env.OPENSCREEN_FORCE_X11_CURSOR === "1") {
		return true;
	}
	if (env.XDG_SESSION_TYPE === "wayland") {
		return false;
	}
	if (typeof env.WAYLAND_DISPLAY === "string" && env.WAYLAND_DISPLAY.length > 0) {
		return false;
	}
	return true;
}

/**
 * How long a native Linux take runs before the sampler checks the helper's own
 * cursor track. Both helper backends emit samples at the sampling rate once they
 * have a cursor, moving or not, so a second without one means no track.
 */
export const X11_POINTER_FALLBACK_GRACE_MS = 1_000;

/**
 * The fallback samples 10 times a second, not at the helper's rate: each position
 * query launches xdotool, which costs about a third as much CPU at this rate.
 * Clicks are recorded as they happen either way.
 */
export const X11_POINTER_FALLBACK_SAMPLE_INTERVAL_MS = 100;

export interface X11PointerFallbackState {
	/** Cursor samples the capture helper has sent for this take. */
	helperSamples: number;
	/** The mode the helper negotiated: an embedded cursor is already in the pixels. */
	cursorMode: "metadata" | "embedded";
	paused: boolean;
}

/**
 * Whether to start the X11 sampler once the grace period has passed. Spawning
 * xdotool ~30 times a second is costly, so it runs only when the helper has
 * produced no cursor track of its own. A paused take sends no samples either, so
 * the check waits for the take to resume.
 */
export function decideX11PointerFallback(
	state: X11PointerFallbackState,
): "start" | "skip" | "wait" {
	if (state.cursorMode !== "metadata" || state.helperSamples > 0) return "skip";
	if (state.paused) return "wait";
	return "start";
}
