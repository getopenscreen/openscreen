// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type { HotkeyNotificationPayload } from "@/lib/shortcuts";
import { HotkeyNotificationOverlay } from "./HotkeyNotificationOverlay";

let listener: ((payload: HotkeyNotificationPayload | null) => void) | null = null;

beforeEach(() => {
	listener = null;
	Object.defineProperty(window, "electronAPI", {
		configurable: true,
		writable: true,
		value: {
			onHotkeyNotification: (cb: (payload: HotkeyNotificationPayload | null) => void) => {
				listener = cb;
				return () => {
					listener = null;
				};
			},
			setLocale: vi.fn(),
		},
	});
});

afterEach(() => {
	cleanup();
});

describe("HotkeyNotificationOverlay", () => {
	it("renders nothing until a hotkey notification arrives, then displays status and key chip", () => {
		render(
			<I18nProvider>
				<HotkeyNotificationOverlay />
			</I18nProvider>,
		);

		expect(screen.queryByTestId("hotkey-notification-pill")).toBeNull();

		act(() => {
			listener?.({ state: "started", shortcut: "Shift + Alt + R", id: 1 });
		});

		const pill = screen.getByTestId("hotkey-notification-pill");
		expect(pill).toHaveAttribute("data-state", "started");
		expect(pill).toHaveAttribute("data-visible", "true");
		expect(pill).toHaveTextContent("Recording started");
		expect(pill).toHaveTextContent("Shift + Alt + R");

		act(() => {
			listener?.({ state: "paused", shortcut: "Shift + Alt + P", id: 2 });
		});
		expect(screen.getByTestId("hotkey-notification-pill")).toHaveTextContent("Recording paused");

		act(() => {
			listener?.({ state: "resumed", shortcut: "Shift + Alt + U", id: 3 });
		});
		expect(screen.getByTestId("hotkey-notification-pill")).toHaveTextContent("Recording resumed");

		act(() => {
			listener?.({ state: "stopped", shortcut: "Shift + Alt + S", id: 4 });
		});
		expect(screen.getByTestId("hotkey-notification-pill")).toHaveTextContent("Recording stopped");

		// Fade-out signal marks data-visible="false" while keeping text intact during transition
		act(() => {
			listener?.(null);
		});
		expect(screen.getByTestId("hotkey-notification-pill")).toHaveAttribute("data-visible", "false");
		expect(screen.getByTestId("hotkey-notification-pill")).toHaveTextContent("Recording stopped");
	});
});
