/**
 * Gets the current platform.
 *
 * The renderer runs with `contextIsolation: true` / `nodeIntegration: false`,
 * so the Node `process` global does not exist here — it lives only in the
 * preload's isolated world. `electron/preload.ts` snapshots `process.platform`
 * once and exposes it as a plain string, which is what we read.
 *
 * Browser mode (`src/native/browserShim.ts`, `?browser`) has no `electronAPI`,
 * so fall back to sniffing `navigator` rather than throwing.
 */
export function getPlatform(): NodeJS.Platform {
	const fromPreload = window.electronAPI?.getPlatform?.();
	if (fromPreload) return fromPreload as NodeJS.Platform;

	if (typeof navigator !== "undefined") {
		const ua = `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`;
		if (/Mac|iPhone|iPad|iPod/.test(ua)) return "darwin";
		if (/Linux|Android/.test(ua)) return "linux";
	}
	return "win32";
}

/**
 * Detects if the current platform is macOS.
 */
export const isMac = (): boolean => getPlatform() === "darwin";

/**
 * Whether the renderer records the microphone of a macOS take.
 *
 * The ScreenCaptureKit helper records it with `captureMicrophone`: macOS 15 API. On 13 and
 * 14 the renderer records it with getUserMedia instead, and the main process adds it to the
 * take as one more audio track (#700, #1653). A version that does not parse is left to the
 * helper, which says when it records without the microphone.
 */
export function recordsMicrophoneInRenderer(): boolean {
	if (getPlatform() !== "darwin") return false;
	const major = Number.parseInt(window.electronAPI?.getSystemVersion?.() ?? "", 10);
	return !Number.isNaN(major) && major < 15;
}

export const LEGACY_MAC_MICROPHONE_MIME_TYPE = "audio/mp4;codecs=mp4a.40.2";

/** Whether a take can record the microphone on this machine. */
export function canRecordMicrophone(): boolean {
	return (
		!recordsMicrophoneInRenderer() ||
		(typeof navigator.mediaDevices?.getUserMedia === "function" &&
			typeof globalThis.MediaRecorder?.isTypeSupported === "function" &&
			MediaRecorder.isTypeSupported(LEGACY_MAC_MICROPHONE_MIME_TYPE))
	);
}
