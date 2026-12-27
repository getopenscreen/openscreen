// Making a window follow the user across macOS Spaces without demoting the whole app.
//
// `setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true })` does more than its name
// says. Unless `skipTransformProcessType` is passed, Electron's darwin implementation calls
// `app.dock.hide()` on the way through, which switches the process to the *accessory*
// activation policy (lsappinfo reports `ApplicationType = UIElement`). An accessory app has
// no Dock icon, is missing from Cmd+Tab, and never owns the menu bar, so the application
// menu, including "Save Diagnostics", vanished even while the editor had focus (reported on
// 1.11.0, macOS 26.6.2, while chasing #709).
//
// `main.ts` calls `app.dock.show()` on ready specifically to be a regular app, but the HUD
// is created after that and made the call above, so the policy was reversed the moment the
// first window opened. The source selector and the countdown overlay did the same.
//
// Skipping the transform has one catch: an ordinary window of a regular app cannot float
// over ANOTHER app's full-screen Space. A panel (NSPanel) can, with the app still regular,
// so the floating windows are also created with `overlayWindowOptions()`. Both are needed.

/** The slice of `BrowserWindow` this needs, so the rule can be tested without Electron. */
export type SpacesFollowingWindow = {
	setVisibleOnAllWorkspaces(
		visible: boolean,
		options?: { visibleOnFullScreen?: boolean; skipTransformProcessType?: boolean },
	): void;
};

export function followAcrossSpaces(
	win: SpacesFollowingWindow,
	platform: NodeJS.Platform = process.platform,
): void {
	if (platform !== "darwin") {
		return;
	}
	win.setVisibleOnAllWorkspaces(true, {
		visibleOnFullScreen: true,
		skipTransformProcessType: true,
	});
}

/**
 * Constructor options for a window that floats above other apps, full-screen ones included.
 * `type` only exists at construction time, so it cannot live in `followAcrossSpaces`.
 */
export function overlayWindowOptions(platform: NodeJS.Platform = process.platform): {
	type?: "panel";
} {
	return platform === "darwin" ? { type: "panel" } : {};
}
