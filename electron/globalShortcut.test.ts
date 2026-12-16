import { beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_GLOBAL_SHORTCUTS, type GlobalShortcutBindings } from "../src/lib/shortcuts";
import type { GlobalShortcutHandlers } from "./globalShortcut";

const registered = new Map<string, () => void>();
const register = vi.fn((accelerator: string, callback: () => void) => {
	if (!grants(accelerator) || registered.has(accelerator)) return false;
	registered.set(accelerator, callback);
	return true;
});
let grants: (accelerator: string) => boolean = () => true;

vi.mock("electron", () => ({
	globalShortcut: {
		register: (accelerator: string, callback: () => void) => register(accelerator, callback),
		unregister: (accelerator: string) => registered.delete(accelerator),
		unregisterAll: () => registered.clear(),
	},
}));
vi.mock("./ipc/handlers", () => ({ SHORTCUTS_FILE: "/nonexistent/shortcuts.json" }));

const OPEN_APP = { key: "o", ctrl: true, shift: true };

function makeHandlers(): GlobalShortcutHandlers {
	return {
		openApp: vi.fn(),
		startRecording: vi.fn(),
		pauseRecording: vi.fn(),
		resumeRecording: vi.fn(),
		stopRecording: vi.fn(),
	};
}

async function freshModule() {
	vi.resetModules();
	return import("./globalShortcut");
}

beforeEach(() => {
	registered.clear();
	register.mockClear();
	grants = () => true;
	vi.spyOn(console, "log").mockImplementation(() => undefined);
	vi.spyOn(console, "warn").mockImplementation(() => undefined);
});

describe("registerOpenAppShortcut", () => {
	// The rc.1 pass on GNOME Wayland: the session grants no global shortcut, so Save in
	// the shortcuts dialog failed on Open App every time and no binding could change.
	it("does not fail where the session grants no global shortcut, and says Open App is unavailable", async () => {
		grants = () => false;
		const shortcuts = await freshModule();

		expect(shortcuts.registerOpenAppShortcut(OPEN_APP, () => undefined)).toBe(true);
		expect(shortcuts.isGlobalShortcutAvailable()).toBe(false);
		// A later Save asks nothing more of a session that already said no.
		register.mockClear();
		expect(shortcuts.registerOpenAppShortcut({ ...OPEN_APP, key: "p" }, () => undefined)).toBe(
			true,
		);
		expect(register).not.toHaveBeenCalled();
	});

	it("still fails a key another app holds, where the session grants others", async () => {
		grants = (accelerator) => accelerator !== "CommandOrControl+Shift+O";
		const shortcuts = await freshModule();

		expect(shortcuts.registerOpenAppShortcut(OPEN_APP, () => undefined)).toBe(false);
		expect(shortcuts.isGlobalShortcutAvailable()).toBe(true);
		// The probe is released, not kept.
		expect([...registered.keys()]).toEqual([]);
	});

	it("keeps the old binding when the new key is taken", async () => {
		const shortcuts = await freshModule();
		expect(shortcuts.registerOpenAppShortcut(OPEN_APP, () => undefined)).toBe(true);

		grants = (accelerator) => accelerator !== "CommandOrControl+Shift+P";
		expect(shortcuts.registerOpenAppShortcut({ ...OPEN_APP, key: "p" }, () => undefined)).toBe(
			false,
		);
		expect([...registered.keys()]).toEqual(["CommandOrControl+Shift+O"]);
		expect(shortcuts.isGlobalShortcutAvailable()).toBe(true);
	});
});

describe("registerGlobalShortcuts", () => {
	it("registers all recording and Open App shortcuts and triggers their handlers", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();

		const result = shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers);
		expect(result).toEqual({ success: true, failedActions: [] });
		expect(registered.size).toBe(5);

		registered.get("Shift+Alt+R")?.();
		registered.get("Shift+Alt+P")?.();
		registered.get("Shift+Alt+U")?.();
		registered.get("Shift+Alt+S")?.();
		registered.get("CommandOrControl+Shift+O")?.();

		expect(handlers.startRecording).toHaveBeenCalledTimes(1);
		expect(handlers.pauseRecording).toHaveBeenCalledTimes(1);
		expect(handlers.resumeRecording).toHaveBeenCalledTimes(1);
		expect(handlers.stopRecording).toHaveBeenCalledTimes(1);
		expect(handlers.openApp).toHaveBeenCalledTimes(1);
	});

	it("swaps two global shortcuts cleanly without self-collision", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);

		const swapped: GlobalShortcutBindings = {
			...DEFAULT_GLOBAL_SHORTCUTS,
			startRecording: DEFAULT_GLOBAL_SHORTCUTS.stopRecording,
			stopRecording: DEFAULT_GLOBAL_SHORTCUTS.startRecording,
		};
		const result = shortcuts.registerGlobalShortcuts(swapped);
		expect(result).toEqual({ success: true, failedActions: [] });

		registered.get("Shift+Alt+S")?.();
		registered.get("Shift+Alt+R")?.();
		expect(handlers.startRecording).toHaveBeenCalledTimes(1);
		expect(handlers.stopRecording).toHaveBeenCalledTimes(1);
	});

	it("retains old bindings and reports failedActions when another app holds the requested key", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);

		grants = (accelerator) => accelerator !== "CommandOrControl+Alt+K";
		const updated: GlobalShortcutBindings = {
			...DEFAULT_GLOBAL_SHORTCUTS,
			pauseRecording: { key: "k", ctrl: true, alt: true },
		};
		const result = shortcuts.registerGlobalShortcuts(updated);
		expect(result).toEqual({ success: false, failedActions: ["pauseRecording"] });
		// Original pause binding stays registered and working.
		expect(registered.has("Shift+Alt+P")).toBe(true);
		expect(registered.has("CommandOrControl+Alt+K")).toBe(false);
	});

	it("rejects modifierless or duplicate global shortcuts without disrupting active bindings", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);

		const invalid = shortcuts.registerGlobalShortcuts({
			...DEFAULT_GLOBAL_SHORTCUTS,
			startRecording: { key: "r" },
		});
		expect(invalid).toEqual({ success: false, failedActions: ["startRecording"] });
		expect(registered.has("Shift+Alt+R")).toBe(true);

		const duplicate = shortcuts.registerGlobalShortcuts({
			...DEFAULT_GLOBAL_SHORTCUTS,
			pauseRecording: DEFAULT_GLOBAL_SHORTCUTS.startRecording,
		});
		expect(duplicate.success).toBe(false);
		expect(duplicate.failedActions).toEqual(["startRecording", "pauseRecording"]);
		expect(registered.size).toBe(5);
	});

	it("registers remaining defaults at startup even when another app holds one default key", async () => {
		grants = (accelerator) => accelerator !== "Shift+Alt+P";
		const shortcuts = await freshModule();
		const handlers = makeHandlers();

		await shortcuts.loadAndRegisterGlobalShortcuts(handlers);

		expect(shortcuts.isGlobalShortcutAvailable()).toBe(true);
		expect(registered.has("Shift+Alt+P")).toBe(false);
		expect(registered.has("Shift+Alt+R")).toBe(true);
		expect(registered.has("Shift+Alt+U")).toBe(true);
		expect(registered.has("Shift+Alt+S")).toBe(true);
		expect(registered.has("CommandOrControl+Shift+O")).toBe(true);
	});

	it("suspends active grabs during key capture and restores them on resume", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);
		expect(registered.size).toBe(5);

		shortcuts.suspendGlobalShortcuts(1);
		shortcuts.suspendGlobalShortcuts(2);
		expect(registered.size).toBe(0);

		// Still held by token 2
		expect(shortcuts.resumeGlobalShortcuts(1)).toEqual([]);
		expect(registered.size).toBe(0);

		// Last token releases -> all 5 restored
		expect(shortcuts.resumeGlobalShortcuts(2)).toEqual([]);
		expect(registered.size).toBe(5);
		registered.get("Shift+Alt+R")?.();
		expect(handlers.startRecording).toHaveBeenCalledTimes(1);
	});

	it("refuses to commit global shortcuts while key capture is still suspending grabs", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);

		shortcuts.suspendGlobalShortcuts(1);
		expect(registered.size).toBe(0);

		const result = shortcuts.registerGlobalShortcuts({
			...DEFAULT_GLOBAL_SHORTCUTS,
			startRecording: { key: "k", ctrl: true, alt: true },
		});
		expect(result).toEqual({ success: false, failedActions: [] });
		expect(registered.size).toBe(0);

		// Resuming restores the original bindings unchanged.
		expect(shortcuts.resumeGlobalShortcuts(1)).toEqual([]);
		expect(registered.has("Shift+Alt+R")).toBe(true);
		expect(registered.has("CommandOrControl+Alt+K")).toBe(false);
	});

	it("returns failedActions from resumeGlobalShortcuts when another app claimed a key during capture", async () => {
		const shortcuts = await freshModule();
		const handlers = makeHandlers();
		expect(shortcuts.registerGlobalShortcuts(DEFAULT_GLOBAL_SHORTCUTS, handlers).success).toBe(
			true,
		);

		shortcuts.suspendGlobalShortcuts(1);
		grants = (accelerator) => accelerator !== "Shift+Alt+P";

		const failed = shortcuts.resumeGlobalShortcuts(1);
		expect(failed).toEqual(["pauseRecording"]);
		expect(registered.has("Shift+Alt+P")).toBe(false);
		expect(registered.has("Shift+Alt+R")).toBe(true);
		expect(registered.size).toBe(4);
	});
});
