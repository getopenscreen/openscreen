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

export interface RecordingHotkeyWebContentsLike {
	id: number;
	isDestroyed(): boolean;
	send(channel: string, action: RecordingHotkeyAction): void;
	once(event: "destroyed", listener: () => void): void;
	on(
		event: "did-start-navigation",
		listener: (details: { isSameDocument: boolean; isMainFrame: boolean }) => void,
	): void;
}

export interface RecordingHotkeyWindowLike {
	isDestroyed(): boolean;
	webContents: RecordingHotkeyWebContentsLike;
}

/**
 * Buffers recording-hotkey dispatches per WebContents until the renderer's
 * React subscriber signals `recording-hotkey-ready`. Using `did-finish-load`
 * alone loses hotkeys fired during cold HUD boot (after HTML load but before
 * React mounts and subscribes to `onRecordingHotkeyAction`) and across
 * main-frame reloads.
 */
export function createRecordingHotkeyDeliverer() {
	const readyIds = new Set<number>();
	const trackedIds = new Set<number>();
	const pendingByWindow = new Map<
		number,
		{ win: RecordingHotkeyWindowLike; action: RecordingHotkeyAction }
	>();

	const trackLifecycle = (webContents: RecordingHotkeyWebContentsLike) => {
		const { id } = webContents;
		if (trackedIds.has(id)) return;
		trackedIds.add(id);
		webContents.once("destroyed", () => {
			trackedIds.delete(id);
			readyIds.delete(id);
			pendingByWindow.delete(id);
		});
		webContents.on("did-start-navigation", (details) => {
			if (details.isMainFrame && !details.isSameDocument) {
				readyIds.delete(id);
			}
		});
	};

	const send = (win: RecordingHotkeyWindowLike, action: RecordingHotkeyAction) => {
		if (win.isDestroyed() || win.webContents.isDestroyed()) return;
		trackLifecycle(win.webContents);
		const { id } = win.webContents;
		if (readyIds.has(id)) {
			win.webContents.send("recording-hotkey-action", action);
			return;
		}
		const existing = pendingByWindow.get(id);
		if (existing?.action === "start") {
			// Idle pause/resume before a booting HUD mounts must not replace a queued Start.
			if (action === "pause" || action === "resume") {
				return;
			}
			// Stop cancels a queued Start before the HUD even finishes mounting.
			if (action === "stop") {
				pendingByWindow.delete(id);
				return;
			}
		}
		// Keep only the latest pending action while the window is still mounting.
		pendingByWindow.set(id, { win, action });
	};

	const markReady = (webContents: RecordingHotkeyWebContentsLike) => {
		if (webContents.isDestroyed()) return;
		trackLifecycle(webContents);
		const { id } = webContents;
		readyIds.add(id);
		const pending = pendingByWindow.get(id);
		if (!pending) return;
		pendingByWindow.delete(id);
		if (!pending.win.isDestroyed() && !pending.win.webContents.isDestroyed()) {
			pending.win.webContents.send("recording-hotkey-action", pending.action);
		}
	};

	return { send, markReady };
}
