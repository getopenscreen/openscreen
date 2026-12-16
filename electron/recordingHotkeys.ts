import type { RecordingHotkeyAction } from "../src/lib/shortcuts";

export interface RecordingHotkeyRouteContext {
	isRecording: boolean;
	recordingStartPending: boolean;
	hasMainWindow: boolean;
	mainWindowIsEditor: boolean;
	editorHasUnsavedChanges: boolean;
	windowsUpdatePending: boolean;
}

export type RecordingHotkeyRouteDecision =
	| { kind: "ignore" }
	| { kind: "send-to-hud"; action: RecordingHotkeyAction }
	| { kind: "create-hud-and-start" }
	| { kind: "switch-editor-to-hud-and-start" }
	| { kind: "prompt-editor-start" };

/**
 * Decides how the main process routes a global recording hotkey across the HUD
 * and editor windows. Pure on purpose so every state combination is unit-tested
 * without Electron windows.
 */
export function routeRecordingHotkey(
	action: RecordingHotkeyAction,
	ctx: RecordingHotkeyRouteContext,
): RecordingHotkeyRouteDecision {
	if (action === "start") {
		if (ctx.isRecording || ctx.recordingStartPending || ctx.windowsUpdatePending) {
			return { kind: "ignore" };
		}
		if (!ctx.hasMainWindow) {
			return { kind: "create-hud-and-start" };
		}
		if (ctx.mainWindowIsEditor) {
			return ctx.editorHasUnsavedChanges
				? { kind: "prompt-editor-start" }
				: { kind: "switch-editor-to-hud-and-start" };
		}
		return { kind: "send-to-hud", action: "start" };
	}

	// Pause, resume and stop operate on the active HUD recorder session.
	if (!ctx.hasMainWindow || ctx.mainWindowIsEditor) {
		return { kind: "ignore" };
	}
	return { kind: "send-to-hud", action };
}
