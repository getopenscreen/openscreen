import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	backendFromProbe,
	isX11Session,
	linuxCaptureBackend,
	linuxPortalOwnsSources,
	resetLinuxCaptureBackendProbe,
	resolveLiveX11CaptureSource,
	resolveX11CaptureSource,
} from "./linuxCaptureBackend";

describe("Linux capture backend", () => {
	beforeEach(() => resetLinuxCaptureBackendProbe());
	const x11 = { XDG_SESSION_TYPE: "x11", DISPLAY: ":0" };

	it("takes X11 only when the helper reports no portal on an X11 session", async () => {
		const probe = vi.fn(async () => "x11" as const);
		await expect(linuxCaptureBackend("/helper", x11, probe)).resolves.toBe("x11");
		await expect(linuxCaptureBackend("/helper", x11, probe)).resolves.toBe("x11");
		expect(probe).toHaveBeenCalledTimes(1);
	});
	it("asks the helper again once a failed take forgets the probe", async () => {
		const probe = vi.fn<(helperPath: string) => Promise<"x11" | "pipewire">>(
			async () => "pipewire",
		);
		await linuxCaptureBackend("/helper", x11, probe);
		resetLinuxCaptureBackendProbe();
		probe.mockResolvedValueOnce("x11");
		await expect(linuxCaptureBackend("/helper", x11, probe)).resolves.toBe("x11");
		expect(probe).toHaveBeenCalledTimes(2);
	});
	it("keeps an X11 session with a working portal on the portal", async () => {
		await expect(linuxCaptureBackend("/helper", x11, async () => "pipewire")).resolves.toBe(
			"pipewire",
		);
	});
	it("keeps Wayland on its portal without probing, even when XWayland provides DISPLAY", async () => {
		const probe = vi.fn(async () => "x11" as const);
		for (const environment of [
			{ XDG_SESSION_TYPE: "wayland", DISPLAY: ":0" },
			{ WAYLAND_DISPLAY: "wayland-0", DISPLAY: ":0" },
		]) {
			expect(isX11Session(environment)).toBe(false);
			await expect(linuxCaptureBackend("/helper", environment, probe)).resolves.toBe("pipewire");
			await expect(linuxPortalOwnsSources("linux", "/helper", environment)).resolves.toBe(true);
		}
		expect(probe).not.toHaveBeenCalled();
	});
	it("does not report a native portal without a helper or off Linux", async () => {
		const environment = { XDG_SESSION_TYPE: "wayland" };
		await expect(linuxPortalOwnsSources("linux", null, environment)).resolves.toBe(false);
		await expect(linuxPortalOwnsSources("darwin", "/helper", environment)).resolves.toBe(false);
	});
	it("reads the backend from the helper's ready event", () => {
		expect(backendFromProbe('{"event":"ready","backend":"x11"}\n')).toBe("x11");
		expect(backendFromProbe('noise\n{"event":"ready","backend":"pipewire"}\n')).toBe("pipewire");
		expect(backendFromProbe('{"event":"ready"}\n')).toBe("pipewire");
		// No `ready`: a probe that failed, or was killed by its timeout, never leaves an X11
		// session on a portal that did not answer.
		expect(backendFromProbe('{"event":"error","code":"portal-failed"}\n')).toBe("x11");
		expect(backendFromProbe("")).toBe("x11");
	});
});

describe("X11 source resolution", () => {
	const displays = [
		{ id: 7, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
		{ id: 9, bounds: { x: 1920, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
	];
	/** The selection, still listed unchanged when the take starts. */
	const pick = (id: string, display_id: string) =>
		[{ id, display_id }, [{ id, display_id }]] as const;
	const resolve = (
		[source, live]: ReturnType<typeof pick>,
		on: Parameters<typeof resolveX11CaptureSource>[1],
	) => resolveX11CaptureSource(source, on, live);

	it("preserves the selected monitor's physical bounds", () => {
		expect(resolve(pick("screen:9:0", "9"), displays)).toEqual({
			kind: "display",
			x: 1920,
			y: 0,
			width: 1920,
			height: 1080,
		});
	});
	it("targets a selected XID without substituting a monitor or enumerating screens", () => {
		expect(resolveX11CaptureSource({ id: "window:12345:0" }, displays, [])).toEqual({
			kind: "window",
			windowId: 12345,
		});
	});
	it("translates a monitor left of the primary into X11 root coordinates", () => {
		const arranged = [displays[0], { ...displays[1], bounds: { ...displays[1].bounds, x: -1920 } }];
		expect(resolve(pick("screen:7:0", "7"), arranged)).toMatchObject({ x: 1920, y: 0 });
		expect(resolve(pick("screen:9:0", "9"), arranged)).toMatchObject({ x: 0, y: 0 });
	});
	it("records the only display when Electron's X11 display_id matches no screen id (#1629)", () => {
		const laptop = [
			{ id: 2_147_483_648, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
		];
		expect(resolve(pick("screen:383:0", "2"), laptop)).toEqual({
			kind: "display",
			x: 0,
			y: 0,
			width: 1920,
			height: 1080,
		});
	});
	it("matches the reported display_ids, the low 32 bits of 64-bit screen ids (#1810)", () => {
		const docked = [
			{
				id: 2_785_062_953_156_674,
				bounds: { x: 1920, y: 0, width: 1920, height: 1080 },
				scaleFactor: 1,
			},
			{
				id: 8_695_433_221_238_084,
				bounds: { x: 0, y: 0, width: 1920, height: 1080 },
				scaleFactor: 1,
			},
		];
		expect(resolve(pick("screen:411:0", "66"), docked)).toMatchObject({ x: 1920, y: 0 });
		expect(resolve(pick("screen:412:0", "1347546436"), docked)).toMatchObject({ x: 0, y: 0 });
	});
	it("matches a high-bit unsigned display_id as a positive decimal", () => {
		const highBit = [
			displays[0],
			{ ...displays[1], id: 0x3_ffff_ff42 }, // low 32 bits: 0xffffff42
		];
		expect(resolve(pick("screen:412:0", "4294967106"), highBit)).toMatchObject({ x: 1920, y: 0 });
	});
	it("refuses a display_id that more than one live display truncates to", () => {
		const colliding = [
			{ ...displays[0], id: 0x1_0000_0042 },
			{ ...displays[1], id: 0x2_0000_0042 },
		];
		expect(() => resolve(pick("screen:411:0", "66"), colliding)).toThrow("cannot be told apart");
		// A small full id is its own truncation, so it collides with a truncated one.
		const smallAndTruncated = [
			{ ...displays[0], id: 66 },
			{ ...displays[1], id: 0x1_0000_0042 },
		];
		expect(() => resolve(pick("screen:411:0", "66"), smallAndTruncated)).toThrow(
			"cannot be told apart",
		);
	});
	it("fails closed when an unsafe display id hides its low bits", () => {
		const unsafe = [displays[0], { ...displays[1], id: 2 ** 60 + 2 ** 12 }];
		expect(Number.isSafeInteger(unsafe[1].id)).toBe(false);
		expect(() => resolve(pick("screen:7:0", "7"), unsafe)).toThrow("cannot be told apart");
		expect(resolve(pick("screen:9:0", "4096"), [unsafe[1]])).toMatchObject({ kind: "display" });
	});
	it("refuses a selection whose screen changed or disappeared since it was picked", () => {
		const selected = { id: "screen:412:0", display_id: "9" };
		// The other monitor took its place: same RandR monitor atom, a new display_id.
		expect(() =>
			resolveX11CaptureSource(selected, displays, [{ id: "screen:412:0", display_id: "7" }]),
		).toThrow("no longer available");
		// Unplugged: its source is gone, though a remaining display still truncates to 9.
		expect(() =>
			resolveX11CaptureSource(selected, displays, [{ id: "screen:411:0", display_id: "7" }]),
		).toThrow("no longer available");
		// Even the single-display fallback needs the selection to be live.
		expect(() => resolveX11CaptureSource(selected, [displays[0]], [])).toThrow(
			"no longer available",
		);
	});
	it("rejects stale, missing and malformed sources instead of recording something else", () => {
		expect(() => resolveX11CaptureSource(null, displays, [])).toThrow();
		expect(() => resolve(pick("screen:3:0", "3"), displays)).toThrow();
		expect(() => resolve(pick("screen:3:0", ""), displays)).toThrow();
		expect(() => resolve(pick("screen:3:0", "4294967296"), displays)).toThrow();
		expect(() => resolveX11CaptureSource({ id: "window:4294967296:0" }, displays, [])).toThrow();
		expect(() => resolveX11CaptureSource({ id: "window:invalid:0" }, displays, [])).toThrow();
	});
	it("rejects ambiguous mixed-DPI monitor coordinates while retaining window capture", () => {
		const mixed = [displays[0], { ...displays[1], scaleFactor: 2 }];
		expect(() => resolve(pick("screen:9:0", "9"), mixed)).toThrow("matching display scale factors");
		expect(resolveX11CaptureSource({ id: "window:12345:0" }, mixed, [])).toEqual({
			kind: "window",
			windowId: 12345,
		});
	});
});

describe("X11 source resolution at the start of a take", () => {
	const displays = [
		{ id: 7, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
		{ id: 9, bounds: { x: 1920, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
	];
	const liveScreens = [
		{ id: "screen:411:0", display_id: "7" },
		{ id: "screen:412:0", display_id: "9" },
	];

	it("keeps the pick it started with when another is selected while screens are listed", async () => {
		let selected: { id: string; display_id?: string } = { id: "screen:412:0", display_id: "9" };
		const picked = selected;
		const resolved = resolveLiveX11CaptureSource(
			picked,
			async () => {
				selected = { id: "window:12345:0" };
				return liveScreens;
			},
			() => displays,
		);
		await expect(resolved).resolves.toMatchObject({ kind: "display", x: 1920, y: 0 });
		expect(selected.id).toBe("window:12345:0");
	});
	it("lists screens only for a screen pick", async () => {
		const listScreens = vi.fn(async () => liveScreens);
		await expect(
			resolveLiveX11CaptureSource({ id: "window:12345:0" }, listScreens, () => displays),
		).resolves.toEqual({ kind: "window", windowId: 12345 });
		expect(listScreens).not.toHaveBeenCalled();
	});
	it("rejects a layout change during screen enumeration", async () => {
		let currentDisplays = displays;
		await expect(
			resolveLiveX11CaptureSource(
				{ id: "screen:411:0", display_id: "7" },
				async () => {
					currentDisplays = displays.map((display) => ({
						...display,
						bounds: { ...display.bounds, x: 1920 - display.bounds.x },
					}));
					return liveScreens;
				},
				() => currentDisplays,
			),
		).rejects.toThrow("display layout changed");
	});
	it("fails the take when listing the screens fails", async () => {
		await expect(
			resolveLiveX11CaptureSource(
				{ id: "screen:411:0", display_id: "7" },
				async () => {
					throw new Error("Desktop source enumeration did not return within 30000ms.");
				},
				() => displays,
			),
		).rejects.toThrow("did not return");
	});
});
