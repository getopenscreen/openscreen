import { afterEach, describe, expect, it, vi } from "vitest";

const electron = vi.hoisted(() => {
	class FakeWindow {
		options: { x?: number; y?: number; width?: number; height?: number };
		position: [number, number];
		constructor(options: { x?: number; y?: number; width?: number; height?: number } = {}) {
			this.options = options;
			this.position = [options.x ?? 0, options.y ?? 0];
		}
		webContents = {
			on: vi.fn(),
			once: vi.fn<(event: string, handler: () => void) => void>(),
			send: vi.fn(),
			ipc: { handle: vi.fn(), on: vi.fn() },
			setWindowOpenHandler: vi.fn(),
		};
		setContentProtection = vi.fn();
		setVisibleOnAllWorkspaces = vi.fn();
		setAlwaysOnTop = vi.fn();
		isAlwaysOnTop = () => true;
		hide = vi.fn();
		minimize = vi.fn();
		show = vi.fn();
		setResizable = vi.fn();
		setBounds = vi.fn((next: { x: number; y: number; width: number; height: number }) => {
			this.position = [next.x, next.y];
		});
		getPosition() {
			return [...this.position];
		}
		once = vi.fn<(event: string, handler: () => void) => void>();
		on = vi.fn();
		loadURL = vi.fn();
		loadFile = vi.fn();
		isDestroyed() {
			return false;
		}
		isMinimized() {
			return false;
		}
	}
	const getPrimaryDisplay = vi.fn(() => ({
		id: 1,
		workArea: { x: 0, y: 0, width: 1920, height: 1080 },
	}));
	const getDisplayNearestPoint = vi.fn(() => ({
		id: 2,
		workArea: { x: 1920, y: 0, width: 1920, height: 1080 },
	}));
	const getDisplayMatching = vi.fn(() => ({
		id: 1,
		workArea: { x: 0, y: 0, width: 1920, height: 1080 },
	}));
	const handlers = new Map<string, () => void>();
	return { FakeWindow, getPrimaryDisplay, getDisplayNearestPoint, getDisplayMatching, handlers };
});

vi.mock("electron", () => ({
	app: { commandLine: { getSwitchValue: () => "" } },
	BrowserWindow: electron.FakeWindow,
	ipcMain: {
		on: (channel: string, handler: () => void) => electron.handlers.set(channel, handler),
	},
	screen: {
		getPrimaryDisplay: electron.getPrimaryDisplay,
		getCursorScreenPoint: () => ({ x: 2000, y: 500 }),
		getDisplayNearestPoint: electron.getDisplayNearestPoint,
		getDisplayMatching: electron.getDisplayMatching,
		on: vi.fn(),
	},
}));

const REAL_PLATFORM = process.platform;

afterEach(() => {
	vi.unstubAllEnvs();
	Object.defineProperty(process, "platform", { value: REAL_PLATFORM, configurable: true });
	Reflect.deleteProperty(process, "getSystemVersion");
});

/** Opens a HUD on `platform` (windows.ts decides at import). */
async function createHudOn(platform: NodeJS.Platform, wayland = false) {
	vi.stubEnv("HEADLESS", undefined);
	vi.stubEnv("XDG_SESSION_TYPE", wayland ? "wayland" : "x11");
	vi.stubEnv("WAYLAND_DISPLAY", undefined);
	Object.defineProperty(process, "platform", { value: platform, configurable: true });
	Object.defineProperty(process, "getSystemVersion", {
		value: () => (platform === "darwin" ? "15.5.0" : "10.0.26100"),
		configurable: true,
	});
	vi.resetModules();
	electron.handlers.clear();
	electron.getPrimaryDisplay.mockClear();
	electron.getDisplayNearestPoint.mockClear();
	electron.getDisplayMatching.mockClear();
	const { createHudOverlayWindow } = await import("./windows");
	return createHudOverlayWindow() as unknown as InstanceType<typeof electron.FakeWindow>;
}

describe("Hide recording bar", () => {
	it.each(["x11", "wayland"])("hides rather than minimizes on Linux %s", async (backend) => {
		const win = await createHudOn("linux", backend === "wayland");
		electron.handlers.get("hud-overlay-hide")?.();
		expect(win.hide).toHaveBeenCalledOnce();
		expect(win.minimize).not.toHaveBeenCalled();
	});

	it.each(["win32", "darwin"] as const)("still minimizes the HUD on %s", async (platform) => {
		const win = await createHudOn(platform);
		electron.handlers.get("hud-overlay-hide")?.();
		expect(win.minimize).toHaveBeenCalledOnce();
		expect(win.hide).not.toHaveBeenCalled();
	});
});

describe("Initial HUD visibility", () => {
	it("shows after the Wayland page loads even without a first paint event", async () => {
		const win = await createHudOn("linux", true);
		const loadHandler = win.webContents.once.mock.calls.find(
			([event]) => event === "did-finish-load",
		)?.[1];
		expect(win.once).not.toHaveBeenCalledWith("ready-to-show", expect.any(Function));
		expect(win.show).not.toHaveBeenCalled();
		loadHandler?.();
		expect(win.show).toHaveBeenCalledOnce();
	});

	it("waits for the first paint on X11", async () => {
		const win = await createHudOn("linux");
		const paintHandler = win.once.mock.calls.find(([event]) => event === "ready-to-show")?.[1];
		expect(win.webContents.once).not.toHaveBeenCalledWith("did-finish-load", expect.any(Function));
		expect(win.show).not.toHaveBeenCalled();
		paintHandler?.();
		expect(win.show).toHaveBeenCalledOnce();
	});

	it("leaves HUD placement to the primary display and skips cursor-display moves on Wayland", async () => {
		await createHudOn("linux", true);
		expect(electron.getPrimaryDisplay).toHaveBeenCalledOnce();
		expect(electron.getDisplayNearestPoint).not.toHaveBeenCalled();
		const { moveHudToCursorDisplay } = await import("./windows");
		expect(moveHudToCursorDisplay()).toBe(false);
	});

	it("creates the HUD with the clamped size when the target work area is shorter on X11", async () => {
		const shortDisplay = {
			id: 2,
			workArea: { x: 1920, y: 0, width: 1200, height: 120 },
		};
		const tallDisplay = {
			id: 3,
			workArea: { x: 3120, y: 0, width: 1920, height: 1080 },
		};
		electron.getDisplayNearestPoint.mockReturnValueOnce(shortDisplay);
		const win = await createHudOn("linux", false);
		expect(win.options).toMatchObject({ width: 600, height: 120, x: 2220, y: 0 });

		const { moveHudToCursorDisplay } = await import("./windows");
		electron.getDisplayMatching.mockReturnValueOnce(shortDisplay);
		electron.getDisplayNearestPoint.mockReturnValueOnce(tallDisplay);
		expect(moveHudToCursorDisplay()).toBe(true);
		expect(electron.getDisplayMatching).toHaveBeenLastCalledWith({
			x: 2220,
			y: 0,
			width: 600,
			height: 120,
		});
		expect(win.setBounds).toHaveBeenLastCalledWith(
			expect.objectContaining({ width: 600, height: 120 }),
			false,
		);
	});

	it("skips moving when the cursor is already on the HUD's display on X11", async () => {
		const display = {
			id: 2,
			workArea: { x: 1920, y: 0, width: 1920, height: 1080 },
		};
		const win = await createHudOn("linux", false);
		const { moveHudToCursorDisplay } = await import("./windows");

		electron.getDisplayMatching.mockReturnValueOnce(display);
		electron.getDisplayNearestPoint.mockReturnValueOnce(display);
		expect(moveHudToCursorDisplay()).toBe(false);
		expect(electron.getDisplayMatching).toHaveBeenLastCalledWith({
			x: 2580,
			y: 885,
			width: 600,
			height: 190,
		});
		expect(win.setBounds).not.toHaveBeenCalled();
	});

	it("updates the cached HUD size when moving to a smaller work area on X11", async () => {
		const shortDisplay = {
			id: 2,
			workArea: { x: 1920, y: 0, width: 1200, height: 120 },
		};
		const tallDisplay = {
			id: 3,
			workArea: { x: 3120, y: 0, width: 1920, height: 1080 },
		};
		const win = await createHudOn("linux", false);
		const { moveHudToCursorDisplay } = await import("./windows");

		electron.getDisplayMatching.mockReturnValueOnce({
			id: 1,
			workArea: { x: 0, y: 0, width: 1920, height: 1080 },
		});
		electron.getDisplayNearestPoint.mockReturnValueOnce(shortDisplay);
		expect(moveHudToCursorDisplay()).toBe(true);
		expect(electron.getDisplayMatching).toHaveBeenLastCalledWith({
			x: 2580,
			y: 885,
			width: 600,
			height: 190,
		});
		expect(win.setBounds).toHaveBeenLastCalledWith(
			expect.objectContaining({ width: 600, height: 120 }),
			false,
		);

		// A subsequent move reads the cached size rather than the pre-clamp height (190).
		electron.getDisplayMatching.mockReturnValueOnce(shortDisplay);
		electron.getDisplayNearestPoint.mockReturnValueOnce(tallDisplay);
		expect(moveHudToCursorDisplay()).toBe(true);
		expect(electron.getDisplayMatching).toHaveBeenLastCalledWith({
			x: 2220,
			y: 0,
			width: 600,
			height: 120,
		});
		expect(win.setBounds).toHaveBeenLastCalledWith(
			expect.objectContaining({ width: 600, height: 120 }),
			false,
		);
	});
});
