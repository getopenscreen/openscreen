/** E_ACCESSDENIED, as the Windows capture helper prints it. */
const WINDOWS_ACCESS_DENIED = "hr=0x80070005";
const MICROPHONE_INIT_FAILED = "Failed to initialize WASAPI microphone capture";

/**
 * True when a Windows recording failed to start because the privacy settings refuse the
 * microphone. Both audio captures share the helper's "Initialize(loopback)" line, so it is the
 * microphone line that says which one was refused.
 */
export function isWindowsMicrophoneBlocked(errorMessage: string): boolean {
	return (
		errorMessage.includes(MICROPHONE_INIT_FAILED) && errorMessage.includes(WINDOWS_ACCESS_DENIED)
	);
}
