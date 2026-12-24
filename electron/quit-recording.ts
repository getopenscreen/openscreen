import type { RecordingCapture, RecordingCompletion } from "./mcp/recording-completion";
import type { QuitRecordingSession } from "./quit-coordinator";

export interface QuitRecordingControllerDeps {
	isAppRecording: () => boolean;
	isPreparing: () => boolean;
	recordingCompletion: RecordingCompletion;
	/** Send the stop signal to the HUD. Returns false when no live HUD window exists. */
	sendStopToHud: () => boolean;
	/** Called when a stop is requested while recording startup is still preparing. */
	onStopRequestedDuringPrepare?: () => void;
	/** Called when a quit save attempt finishes so no stale startup stop remains queued. */
	onClearPendingStop?: () => void;
	pollIntervalMs?: number;
	defaultTimeoutMs?: number;
}

export interface QuitRecordingController {
	isActive: () => boolean;
	beginQuit: () => QuitRecordingSession;
	stopAndWaitSaved: (timeoutMs?: number) => Promise<void>;
}

/**
 * Coordinates Save & Quit with the active take's lifecycle (#1785):
 * - Captures the target take before the quit dialog opens, so a take that fails
 *   while the user reads the dialog still rejects instead of looking saved.
 * - Queues a stop request across recording startup (e.g. Windows WGC helper boot)
 *   while preserving immediate stop for a take that is already running.
 */
export function createQuitRecordingController(
	deps: QuitRecordingControllerDeps,
): QuitRecordingController {
	const pollIntervalMs = deps.pollIntervalMs ?? 100;
	const defaultTimeoutMs = deps.defaultTimeoutMs ?? 120_000;

	const isActive = () => deps.isAppRecording() || deps.recordingCompletion.isActive();

	const requestStopIfRecording = () => {
		if (!deps.isAppRecording()) return;
		if (deps.isPreparing()) {
			deps.onStopRequestedDuringPrepare?.();
		}
		if (!deps.sendStopToHud()) {
			throw new Error("The recording window is gone, so the take cannot be stopped.");
		}
	};

	const stopAndWaitSavedWithCapture = async (
		capture: RecordingCapture,
		wasActiveAtCapture: boolean,
		timeoutMs: number,
	): Promise<void> => {
		try {
			const deadline = Date.now() + timeoutMs;

			if (!deps.isAppRecording() && !deps.recordingCompletion.isActive()) {
				if (capture.hasTake()) {
					// Resolves only for a verified completed save; rejects for a failed take.
					await capture.wait(Math.max(1, deadline - Date.now()), new AbortController().signal);
					return;
				}
				if (wasActiveAtCapture) {
					throw new Error("The recording did not finish starting and could not be saved.");
				}
				return;
			}

			requestStopIfRecording();

			let capturedSettled = false;
			while (
				deps.isAppRecording() ||
				deps.recordingCompletion.isActive() ||
				(capture.hasTake() && !capturedSettled)
			) {
				const remainingMs = deadline - Date.now();
				if (remainingMs <= 0) {
					throw new Error("Timed out waiting for the recording to stop and save.");
				}
				if (capture.hasTake() && !capturedSettled) {
					await capture.wait(remainingMs, new AbortController().signal);
					capturedSettled = true;
				} else if (deps.recordingCompletion.isActive()) {
					requestStopIfRecording();
					await deps.recordingCompletion.wait(remainingMs, new AbortController().signal);
				} else {
					await new Promise((resolve) =>
						setTimeout(resolve, Math.min(pollIntervalMs, remainingMs)),
					);
				}
			}

			if (!capturedSettled && wasActiveAtCapture) {
				throw new Error("The recording did not finish starting and could not be saved.");
			}
		} finally {
			deps.onClearPendingStop?.();
			capture.dispose();
		}
	};

	const beginQuit = (): QuitRecordingSession => {
		const wasActiveAtCapture = isActive();
		const capture = deps.recordingCompletion.capture();
		return {
			stopAndSave: () => stopAndWaitSavedWithCapture(capture, wasActiveAtCapture, defaultTimeoutMs),
			dispose: () => capture.dispose(),
		};
	};

	const stopAndWaitSaved = (timeoutMs = defaultTimeoutMs): Promise<void> => {
		const wasActiveAtCapture = isActive();
		const capture = deps.recordingCompletion.capture();
		return stopAndWaitSavedWithCapture(capture, wasActiveAtCapture, timeoutMs);
	};

	return {
		isActive,
		beginQuit,
		stopAndWaitSaved,
	};
}
