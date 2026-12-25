import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

// Windows at 125 %, as in #1004: a 1920x1080 panel whose taskbar leaves a 1032px work area.
const WORK_AREA_BOTTOM_PX = 1032;
// The bar as LaunchWindow lays it out: centred, 20 CSS px above the window's bottom edge.
const BAR = { width: 560, height: 64, bottomInset: 20 };

const electron = vi.hoisted(() => {
	type Rect = { x: number; y: number; width: number; height: number };
	const scale = 1.25;
	// Chromium's DIP <-> pixel conversion on Windows (ui/display/win/screen_win.cc): the
	// origin is rounded, the size is ScaleToEnclosingRect's, i.e. the span rounded outwards.
	const enclosing = (start: number, size: number, factor: number) =>
		Math.ceil((start + size) * factor) - Math.floor(start * factor);
	const convert = (rect: Rect, factor: number): Rect => ({
		x: Math.round(rect.x * factor),
		y: Math.round(rect.y * factor),
		width: enclosing(rect.x, rect.width, factor),
		height: enclosing(rect.y, rect.height, factor),
	});

	/** A BrowserWindow as Electron drives one on Windows: only the pixel rect is real. */
	class FakeWindow {
		pixels: Rect;
		webContents = { on: vi.fn(), send: vi.fn() };
		setContentProtection = vi.fn();
		// WS_EX_TOPMOST, which Windows can take away behind Electron's back (#1193).
		topmost = true;
		minimized = false;
		isAlwaysOnTop = () => this.topmost;
		setAlwaysOnTop = vi.fn((flag: boolean) => {
			this.topmost = flag;
		});
		setIgnoreMouseEvents = vi.fn();
		once = vi.fn();
		on = vi.fn();
		loadURL = vi.fn();
		loadFile = vi.fn();
		constructor(options: Rect) {
			this.pixels = convert(options, scale);
		}
		getBounds() {
			return convert(this.pixels, 1 / scale);
		}
		getPosition() {
			const { x, y } = this.getBounds();
			return [x, y];
		}
		setBounds(bounds: Rect) {
			this.pixels = convert(bounds, scale);
		}
		// Electron's own implementation (shell/browser/native_window.cc).
		setPosition(x: number, y: number) {
			const { width, height } = this.getBounds();
			this.setBounds({ x, y, width, height });
		}
		isDestroyed() {
			return false;
		}
		isMinimized() {
			return this.minimized;
		}
	}

	// 1920x1032 px of work area, enclosed in DIP the way Chromium reports it.
	const display = {
		id: 1,
		workArea: { x: 0, y: 0, width: 1536, height: 826 },
		workAreaSize: { width: 1536, height: 826 },
	};
	const secondaryDisplay = {
		id: 2,
		workArea: { x: 1536, y: 0, width: 1200, height: 800 },
		workAreaSize: { width: 1200, height: 800 },
	};
	const displays = [display, secondaryDisplay];
	const cursor = { x: 200, y: 200 };
	const displayForRect = (rect: Rect) => {
		const centerX = rect.x + rect.width / 2;
		return (
			displays.find((d) => centerX >= d.workArea.x && centerX < d.workArea.x + d.workArea.width) ??
			display
		);
	};
	const displayForPoint = (point: { x: number; y: number }) =>
		displays.find((d) => point.x >= d.workArea.x && point.x < d.workArea.x + d.workArea.width) ??
		display;
	const handlers = new Map<string, (event: unknown, ...args: unknown[]) => void>();
	return {
		scale,
		FakeWindow,
		display,
		secondaryDisplay,
		cursor,
		displayForRect,
		displayForPoint,
		handlers,
	};
});

vi.mock("electron", () => ({
	app: {},
	BrowserWindow: electron.FakeWindow,
	ipcMain: {
		on: (channel: string, handler: (event: unknown, ...args: unknown[]) => void) =>
			electron.handlers.set(channel, handler),
	},
	screen: {
		getPrimaryDisplay: () => electron.display,
		getDisplayMatching: electron.displayForRect,
		getCursorScreenPoint: () => electron.cursor,
		getDisplayNearestPoint: electron.displayForPoint,
		on: vi.fn(),
	},
}));

const REAL_PLATFORM = process.platform;
let createHudOverlayWindow: typeof import("./windows").createHudOverlayWindow;
let createSourceSelectorWindow: typeof import("./windows").createSourceSelectorWindow;
let moveHudToCursorDisplay: typeof import("./windows").moveHudToCursorDisplay;

beforeAll(async () => {
	// windows.ts decides at import whether to clamp the bar or, on Linux, the whole window,
	// and reads the Windows build for content protection (Electron-only API, absent here).
	Object.defineProperty(process, "platform", { value: "win32", configurable: true });
	Object.defineProperty(process, "getSystemVersion", {
		value: () => "10.0.26100",
		configurable: true,
	});
	({ createHudOverlayWindow, createSourceSelectorWindow, moveHudToCursorDisplay } = await import(
		"./windows"
	));
});

afterAll(() => {
	Object.defineProperty(process, "platform", { value: REAL_PLATFORM, configurable: true });
	Reflect.deleteProperty(process, "getSystemVersion");
});

const send = (channel: string, ...args: unknown[]) => electron.handlers.get(channel)?.({}, ...args);

/** A new HUD, sized by the renderer's first measurement: 944x705 DIP, 1180x882 px. */
function openHud() {
	const win = createHudOverlayWindow() as unknown as InstanceType<typeof electron.FakeWindow>;
	const size = { width: 944, height: 705 };
	send("hud-overlay-set-size", size.width, size.height, {
		x: (size.width - BAR.width) / 2,
		y: size.height - BAR.bottomInset - BAR.height,
		width: BAR.width,
		height: BAR.height,
	});
	return win;
}

/** A drag by the handle in small steps; the renderer sends the total travel each time. */
function drag(steps: number, stepX: number, stepY: number) {
	send("hud-overlay-drag-start");
	for (let i = 1; i <= steps; i++) {
		send("hud-overlay-drag-to", i * stepX, i * stepY);
	}
	send("hud-overlay-drag-end");
}

describe("HUD drag at 125 % scaling (#1004)", () => {
	it("keeps the window's size", () => {
		const win = openHud();
		const { width, height } = win.pixels;
		drag(40, 1.6, -2.4);
		// One DIP size lands on 1180 or 1181 px depending on where it starts: a pixel of
		// wobble, never growth.
		expect(Math.abs(win.pixels.width - width)).toBeLessThanOrEqual(1);
		expect(Math.abs(win.pixels.height - height)).toBeLessThanOrEqual(1);
	});

	it("keeps the bar above the taskbar after a long drag down", () => {
		const win = openHud();
		drag(40, 0.8, 40);
		const barBottom = win.pixels.y + win.pixels.height - BAR.bottomInset * electron.scale;
		// One row of slack: the work area Electron reports is enclosed in DIP (825.6 -> 826).
		expect(barBottom).toBeLessThanOrEqual(WORK_AREA_BOTTOM_PX + 1);
	});

	it("ignores an empty size instead of carrying it into the next move", () => {
		const win = openHud();
		const { width, height } = win.pixels;
		send("hud-overlay-set-size", 0, 0, null);
		drag(4, 2, 0);
		expect(Math.abs(win.pixels.width - width)).toBeLessThanOrEqual(1);
		expect(Math.abs(win.pixels.height - height)).toBeLessThanOrEqual(1);
	});
});

describe("HUD topmost on Windows (#1193)", () => {
	it.each([
		[
			"a popover closes",
			() => send("hud-overlay-content", { x: 192, y: 621, width: 560, height: 64 }),
		],
		["the bar is resized", () => send("hud-overlay-set-size", 900, 700, null)],
		["the pointer crosses the bar", () => send("hud-overlay-ignore-mouse-events", true)],
	])("is put back once Windows took it and %s", (_name, step) => {
		const win = openHud();
		win.topmost = false;
		try {
			step();
			expect(win.topmost).toBe(true);
		} finally {
			send("hud-overlay-ignore-mouse-events", false);
		}
	});

	it("is put back once Windows took it and the source picker closes", () => {
		const hud = openHud();
		const picker = createSourceSelectorWindow() as unknown as InstanceType<
			typeof electron.FakeWindow
		>;
		hud.topmost = false;
		for (const [event, listener] of picker.on.mock.calls) {
			if (event === "closed") listener();
		}
		expect(hud.topmost).toBe(true);
	});
});

describe("HUD follows the cursor display on open and reactivation (#1786)", () => {
	it("creates the HUD on the cursor's display", () => {
		electron.cursor.x = 2000;
		try {
			const win = openHud();
			const bounds = win.getBounds();
			const centerX = bounds.x + bounds.width / 2;
			expect(centerX).toBeGreaterThanOrEqual(electron.secondaryDisplay.workArea.x);
		} finally {
			electron.cursor.x = 200;
		}
	});

	it("moves the HUD to the cursor's display and updates its home anchor", () => {
		electron.cursor.x = 200;
		const win = openHud();
		const initialBounds = win.getBounds();
		expect(initialBounds.x + initialBounds.width / 2).toBeLessThan(
			electron.secondaryDisplay.workArea.x,
		);

		electron.cursor.x = 2000;
		expect(moveHudToCursorDisplay()).toBe(true);

		const movedBounds = win.getBounds();
		expect(movedBounds.x + movedBounds.width / 2).toBeCloseTo(
			electron.secondaryDisplay.workArea.x + electron.secondaryDisplay.workArea.width / 2,
			0,
		);

		// A later resize must keep the bar anchored on the new display, not snap back.
		send("hud-overlay-set-size", 944, 705, {
			x: (944 - BAR.width) / 2,
			y: 705 - BAR.bottomInset - BAR.height,
			width: BAR.width,
			height: BAR.height,
		});
		const afterResize = win.getBounds();
		expect(afterResize.x + afterResize.width / 2).toBeGreaterThanOrEqual(
			electron.secondaryDisplay.workArea.x,
		);
		electron.cursor.x = 200;
	});

	it("does not move when already on the cursor's display", () => {
		electron.cursor.x = 200;
		const win = openHud();
		drag(10, 8, -4);
		const draggedBounds = win.getBounds();

		expect(moveHudToCursorDisplay()).toBe(false);
		expect(win.getBounds()).toEqual(draggedBounds);
	});

	it("does not move while minimized or mid-drag", () => {
		electron.cursor.x = 200;
		const win = openHud();
		electron.cursor.x = 2000;

		win.minimized = true;
		expect(moveHudToCursorDisplay()).toBe(false);
		win.minimized = false;

		send("hud-overlay-drag-start");
		try {
			expect(moveHudToCursorDisplay()).toBe(false);
		} finally {
			send("hud-overlay-drag-end");
			electron.cursor.x = 200;
		}
	});
});
