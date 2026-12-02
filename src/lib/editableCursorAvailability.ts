type CaptureAvailability = { success: boolean; available: boolean };

/** The slice of `window.electronAPI` the check below needs. */
type NativeCaptureProbe = {
	isNativeMacCaptureAvailable?: () => Promise<CaptureAvailability>;
	isNativeLinuxCaptureAvailable?: () => Promise<
		CaptureAvailability & { editableCursorHint?: boolean }
	>;
	probeLinuxEditableCursorSupport?: () => Promise<boolean | undefined>;
};

export type EditableCursorAvailability = "hidden" | "unsupported" | "supported";

/**
 * Without native capture, macOS and Linux hide the toggle: browser capture bakes
 * in the cursor. A native Linux backend may record normally but explicitly
 * lack cursor metadata; show the disabled choice so the user knows why.
 */
export async function editableCursorAvailability(
	platform: string,
	api: NativeCaptureProbe | undefined,
	onHint?: (availability: EditableCursorAvailability) => void,
): Promise<EditableCursorAvailability> {
	try {
		if (platform === "linux" && api?.isNativeLinuxCaptureAvailable) {
			const result = await api.isNativeLinuxCaptureAvailable();
			if (!result.success || !result.available) return "hidden";
			const hint = result.editableCursorHint === false ? "unsupported" : "supported";
			// Keep the control in place while the optional probe checks an unknown desktop.
			onHint?.(hint);
			const supported = await api.probeLinuxEditableCursorSupport?.().catch(() => undefined);
			// An inconclusive probe cannot confirm a desktop hint. Leave the
			// choice usable; the recording helper still negotiates the live modes.
			if (supported === undefined) return "supported";
			return supported ? "supported" : "unsupported";
		}
		if (platform === "darwin" && api?.isNativeMacCaptureAvailable) {
			const result = await api.isNativeMacCaptureAvailable();
			return result.success && result.available ? "supported" : "hidden";
		}
		return platform === "win32" || platform === "darwin" || platform === "linux"
			? "supported"
			: "hidden";
	} catch {
		return "hidden";
	}
}
