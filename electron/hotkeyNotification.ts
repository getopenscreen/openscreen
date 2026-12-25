import type { HotkeyNotificationPayload, RecordingHotkeyNoticeState } from "../src/lib/shortcuts";

export const HOTKEY_NOTIFICATION_DURATION_MS = 1800;
export const HOTKEY_NOTIFICATION_FADE_MS = 220;

export interface HotkeyNotificationWindowLike {
	isDestroyed(): boolean;
	isVisible(): boolean;
	show(): void;
	showInactive(): void;
	hide(): void;
	webContents: {
		isLoading(): boolean;
		send(channel: string, payload: HotkeyNotificationPayload | null): void;
	};
}

export interface HotkeyNotificationControllerDeps {
	getOrCreateWindow: () => HotkeyNotificationWindowLike | null;
	repositionWindow?: (win: HotkeyNotificationWindowLike) => void;
	isWayland?: () => boolean;
	isHeadless?: () => boolean;
	/** Optional capture-aware gate (e.g. suppress overlay during active Linux capture). */
	canShow?: (state: RecordingHotkeyNoticeState) => boolean;
	durationMs?: number;
	fadeMs?: number;
}

export interface HotkeyNotificationController {
	show: (state: RecordingHotkeyNoticeState, shortcut?: string) => void;
	markReady: (win?: HotkeyNotificationWindowLike) => void;
	hideNow: () => void;
	resetWindow: () => void;
	dispose: () => void;
}

/**
 * Coordinates the brief non-focusable on-screen notification pill displayed
 * whenever a global hotkey triggers a recording state change.
 *
 * Lives in its own overlay window (separate from the HUD) so the notification:
 * - appears even when the HUD bar is minimized/hidden to the tray,
 * - survives the HUD -> Editor transition when Stop Recording fires,
 * - never steals keyboard focus from the user's active application.
 */
export function createHotkeyNotificationController(
	deps: HotkeyNotificationControllerDeps,
): HotkeyNotificationController {
	const durationMs = deps.durationMs ?? HOTKEY_NOTIFICATION_DURATION_MS;
	const fadeMs = deps.fadeMs ?? HOTKEY_NOTIFICATION_FADE_MS;
	const isWayland = deps.isWayland ?? (() => false);
	const isHeadless = deps.isHeadless ?? (() => false);
	const canShow = deps.canShow ?? (() => true);

	let sequenceId = 0;
	let rendererReady = false;
	const readyWindows = new WeakSet<HotkeyNotificationWindowLike>();
	let pendingPayload: HotkeyNotificationPayload | null = null;
	let activeWindow: HotkeyNotificationWindowLike | null = null;
	let fadeTimer: ReturnType<typeof setTimeout> | null = null;
	let hideTimer: ReturnType<typeof setTimeout> | null = null;

	const clearTimers = () => {
		if (fadeTimer) {
			clearTimeout(fadeTimer);
			fadeTimer = null;
		}
		if (hideTimer) {
			clearTimeout(hideTimer);
			hideTimer = null;
		}
	};

	const presentPayload = (
		win: HotkeyNotificationWindowLike,
		payload: HotkeyNotificationPayload,
	) => {
		if (win.isDestroyed()) return;
		deps.repositionWindow?.(win);
		win.webContents.send("hotkey-notification-update", payload);
		if (!win.isVisible()) {
			if (isWayland()) {
				win.show();
			} else {
				win.showInactive();
			}
		}

		const activeSeq = payload.id ?? sequenceId;
		clearTimers();
		fadeTimer = setTimeout(() => {
			fadeTimer = null;
			if (activeSeq !== sequenceId || win.isDestroyed()) return;
			win.webContents.send("hotkey-notification-update", null);
			hideTimer = setTimeout(() => {
				hideTimer = null;
				if (activeSeq !== sequenceId || win.isDestroyed()) return;
				win.hide();
			}, fadeMs);
		}, durationMs);
	};

	const hideNow = () => {
		sequenceId += 1;
		clearTimers();
		pendingPayload = null;
		if (activeWindow && !activeWindow.isDestroyed()) {
			activeWindow.webContents.send("hotkey-notification-update", null);
			if (activeWindow.isVisible()) {
				activeWindow.hide();
			}
		}
	};

	const show = (state: RecordingHotkeyNoticeState, shortcut?: string) => {
		if (isHeadless()) return;
		if (!canShow(state)) {
			hideNow();
			return;
		}
		clearTimers();
		sequenceId += 1;

		const win = deps.getOrCreateWindow();
		if (!win || win.isDestroyed()) return;

		if (activeWindow !== win) {
			activeWindow = win;
			rendererReady = readyWindows.has(win) || !win.webContents.isLoading();
		}

		const payload: HotkeyNotificationPayload = {
			state,
			...(shortcut ? { shortcut } : {}),
			id: sequenceId,
		};

		if (!rendererReady) {
			pendingPayload = payload;
			return;
		}

		pendingPayload = null;
		presentPayload(win, payload);
	};

	const markReady = (win?: HotkeyNotificationWindowLike) => {
		if (win) {
			readyWindows.add(win);
			if (activeWindow && win !== activeWindow) return;
		} else if (activeWindow) {
			readyWindows.add(activeWindow);
		}
		rendererReady = true;
		if (!pendingPayload || !activeWindow || activeWindow.isDestroyed()) return;
		const payload = pendingPayload;
		pendingPayload = null;
		if (!canShow(payload.state)) return;
		presentPayload(activeWindow, payload);
	};

	const resetWindow = () => {
		clearTimers();
		rendererReady = false;
		pendingPayload = null;
		activeWindow = null;
	};

	const dispose = () => {
		sequenceId += 1;
		resetWindow();
	};

	return {
		show,
		markReady,
		hideNow,
		resetWindow,
		dispose,
	};
}
