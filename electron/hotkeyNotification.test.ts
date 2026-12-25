import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	createHotkeyNotificationController,
	HOTKEY_NOTIFICATION_DURATION_MS,
	HOTKEY_NOTIFICATION_FADE_MS,
	type HotkeyNotificationWindowLike,
} from "./hotkeyNotification";

function createFakeWindow(loading = false) {
	let visible = false;
	const send = vi.fn();
	const show = vi.fn(() => {
		visible = true;
	});
	const showInactive = vi.fn(() => {
		visible = true;
	});
	const hide = vi.fn(() => {
		visible = false;
	});
	const win: HotkeyNotificationWindowLike = {
		isDestroyed: () => false,
		isVisible: () => visible,
		show,
		showInactive,
		hide,
		webContents: {
			isLoading: () => loading,
			send,
		},
	};
	return { win, send, show, showInactive, hide };
}

beforeEach(() => {
	vi.useFakeTimers();
});

afterEach(() => {
	vi.useRealTimers();
});

describe("createHotkeyNotificationController", () => {
	it("shows inactive, delivers payload, fades out, and hides after duration", () => {
		const fake = createFakeWindow(false);
		const reposition = vi.fn();
		const controller = createHotkeyNotificationController({
			getOrCreateWindow: () => fake.win,
			repositionWindow: reposition,
		});

		controller.show("started", "Alt + Shift + R");

		expect(reposition).toHaveBeenCalledTimes(1);
		expect(fake.showInactive).toHaveBeenCalledTimes(1);
		expect(fake.show).not.toHaveBeenCalled();
		expect(fake.send).toHaveBeenCalledWith("hotkey-notification-update", {
			state: "started",
			shortcut: "Alt + Shift + R",
			id: 1,
		});

		vi.advanceTimersByTime(HOTKEY_NOTIFICATION_DURATION_MS);
		expect(fake.send).toHaveBeenLastCalledWith("hotkey-notification-update", null);
		expect(fake.hide).not.toHaveBeenCalled();

		vi.advanceTimersByTime(HOTKEY_NOTIFICATION_FADE_MS);
		expect(fake.hide).toHaveBeenCalledTimes(1);
	});

	it("queues payload while window is loading and presents once renderer is ready", () => {
		const fake = createFakeWindow(true);
		const controller = createHotkeyNotificationController({
			getOrCreateWindow: () => fake.win,
		});

		controller.show("paused", "Alt + Shift + P");
		expect(fake.send).not.toHaveBeenCalled();
		expect(fake.showInactive).not.toHaveBeenCalled();

		controller.markReady();
		expect(fake.showInactive).toHaveBeenCalledTimes(1);
		expect(fake.send).toHaveBeenCalledWith("hotkey-notification-update", {
			state: "paused",
			shortcut: "Alt + Shift + P",
			id: 1,
		});
	});

	it("resets the auto-hide timer on rapid consecutive hotkey triggers", () => {
		const fake = createFakeWindow(false);
		const controller = createHotkeyNotificationController({
			getOrCreateWindow: () => fake.win,
		});

		controller.show("paused", "Alt + Shift + P");
		vi.advanceTimersByTime(HOTKEY_NOTIFICATION_DURATION_MS - 200);
		controller.show("resumed", "Alt + Shift + U");

		// Original timer window expires — must stay visible for the new notification
		vi.advanceTimersByTime(500);
		expect(fake.hide).not.toHaveBeenCalled();

		vi.advanceTimersByTime(HOTKEY_NOTIFICATION_DURATION_MS - 500 + HOTKEY_NOTIFICATION_FADE_MS);
		expect(fake.hide).toHaveBeenCalledTimes(1);
	});

	it("uses show() on Wayland and does nothing in headless mode", () => {
		const waylandFake = createFakeWindow(false);
		const waylandController = createHotkeyNotificationController({
			getOrCreateWindow: () => waylandFake.win,
			isWayland: () => true,
		});
		waylandController.show("stopped");
		expect(waylandFake.show).toHaveBeenCalledTimes(1);
		expect(waylandFake.showInactive).not.toHaveBeenCalled();

		const headlessGet = vi.fn();
		const headlessController = createHotkeyNotificationController({
			getOrCreateWindow: headlessGet,
			isHeadless: () => true,
		});
		headlessController.show("started");
		expect(headlessGet).not.toHaveBeenCalled();
	});

	it("honors markReady sent by a pre-created window before show() is called", () => {
		const fake = createFakeWindow(true);
		const controller = createHotkeyNotificationController({
			getOrCreateWindow: () => fake.win,
		});

		// Pre-created window (e.g. macOS ScreenCaptureKit exclusion) becomes ready before show().
		controller.markReady(fake.win);
		controller.show("started", "Shift + Alt + R");

		expect(fake.showInactive).toHaveBeenCalledTimes(1);
		expect(fake.send).toHaveBeenCalledWith("hotkey-notification-update", {
			state: "started",
			shortcut: "Shift + Alt + R",
			id: 1,
		});
	});

	it("suppresses and hides notifications when canShow vetoes display during capture", () => {
		const fake = createFakeWindow(false);
		let allowed = true;
		const controller = createHotkeyNotificationController({
			getOrCreateWindow: () => fake.win,
			canShow: () => allowed,
		});

		controller.show("selectSource");
		expect(fake.win.isVisible()).toBe(true);

		// Capture starts on a backend that cannot exclude overlays (Linux): suppress & hide.
		allowed = false;
		controller.show("started");
		expect(fake.hide).toHaveBeenCalledTimes(1);
		expect(fake.win.isVisible()).toBe(false);

		// Queued payload while loading is also suppressed if canShow flips false before readiness.
		const loadingFake = createFakeWindow(true);
		let loadingAllowed = true;
		const loadingController = createHotkeyNotificationController({
			getOrCreateWindow: () => loadingFake.win,
			canShow: () => loadingAllowed,
		});
		loadingController.show("selectSource");
		loadingAllowed = false;
		loadingController.markReady(loadingFake.win);
		expect(loadingFake.showInactive).not.toHaveBeenCalled();
	});
});
