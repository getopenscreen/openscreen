type CaptureAvailability = { success: boolean; available: boolean };

/** The slice of `window.electronAPI` the check below needs. */
type NativeCaptureProbe = {
	isNativeMacCaptureAvailable?: () => Promise<CaptureAvailability>;
	isNativeLinuxCaptureAvailable?: () => Promise<
		CaptureAvailability & { editableCursorSupported?: boolean }
	>;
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
): Promise<EditableCursorAvailability> {
	try {
		if (platform === "linux" && api?.isNativeLinuxCaptureAvailable) {
			const result = await api.isNativeLinuxCaptureAvailable();
			if (!result.success || !result.available) return "hidden";
			if (result.editableCursorSupported === false) return "unsupported";
			return "supported";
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
