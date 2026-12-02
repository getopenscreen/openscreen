import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	backendFromProbe,
	isX11Session,
	linuxCaptureBackend,
	linuxEditableCursorHint,
	linuxPortalOwnsSources,
	linuxRecordingCursorMode,
	probeLinuxEditableCursorSupport,
	resetLinuxCaptureBackendProbe,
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

describe("Linux recording cursor mode", () => {
	beforeEach(() => resetLinuxCaptureBackendProbe());
	const wayland = { XDG_SESSION_TYPE: "wayland", DISPLAY: ":0" };

	const hyprland = { ...wayland, XDG_CURRENT_DESKTOP: "SomeDesktop:Hyprland" };

	it("lets a live portal override the Hyprland default without waiting before recording", async () => {
		let reply!: (stdout: string) => void;
		const probe = vi.fn(
			() =>
				new Promise<string>((resolve) => {
					reply = resolve;
				}),
		);
		const pending = probeLinuxEditableCursorSupport("/helper", hyprland, probe);

		expect(linuxEditableCursorHint(hyprland)).toBe(false);
		expect(linuxRecordingCursorMode(hyprland)).toBe("system");
		expect(linuxRecordingCursorMode(hyprland, "editable-overlay")).toBe("system");
		await expect(linuxPortalOwnsSources("linux", "/helper", hyprland)).resolves.toBe(true);
		expect(probeLinuxEditableCursorSupport("/helper", hyprland, probe)).toBe(pending);
		expect(probe).toHaveBeenCalledWith("/helper", 2_000, "embedded");
		expect(probe).toHaveBeenCalledTimes(1);

		reply('{"event":"ready","cursorMetadataSupported":true}');
		await expect(pending).resolves.toBe(true);
		expect(linuxEditableCursorHint(hyprland)).toBe(true);
		expect(linuxRecordingCursorMode(hyprland)).toBe("editable-overlay");
		expect(linuxRecordingCursorMode(hyprland, "system")).toBe("system");
	});

	it("uses System cursor on an unlisted desktop once the portal reports no metadata", async () => {
		const probe = vi.fn(async () => 'log line\n{"event":"ready","cursorMetadataSupported":false}');
		expect(linuxEditableCursorHint(wayland)).toBeUndefined();
		expect(linuxRecordingCursorMode(wayland)).toBe("editable-overlay");
		await expect(probeLinuxEditableCursorSupport("/helper", wayland, probe)).resolves.toBe(false);
		expect(linuxRecordingCursorMode(wayland)).toBe("system");
		await expect(probeLinuxEditableCursorSupport("/helper", wayland, probe)).resolves.toBe(false);
		expect(probe).toHaveBeenCalledTimes(1);
	});

	it.each([
		"",
		'{"event":"error","code":"portal-failed"}',
		'{"event":"ready","cursorMetadataSupported":"false"}',
	])("keeps the hint and allows a retry when the probe has no answer: %s", async (output) => {
		const probe = vi.fn(async () => output);
		await expect(
			probeLinuxEditableCursorSupport("/helper", hyprland, probe),
		).resolves.toBeUndefined();
		expect(linuxRecordingCursorMode(hyprland)).toBe("system");
		expect(linuxRecordingCursorMode(wayland)).toBe("editable-overlay");
		probe.mockResolvedValueOnce('{"event":"ready","cursorMetadataSupported":true}');
		await expect(probeLinuxEditableCursorSupport("/helper", hyprland, probe)).resolves.toBe(true);
		expect(linuxRecordingCursorMode(hyprland)).toBe("editable-overlay");
	});

	it("keeps Editable cursor available on X11 without a Wayland cursor probe", async () => {
		const probe = vi.fn(async () => "");
		const x11 = { XDG_SESSION_TYPE: "x11", DISPLAY: ":0", XDG_CURRENT_DESKTOP: "Hyprland" };
		await expect(probeLinuxEditableCursorSupport("/helper", x11, probe)).resolves.toBe(true);
		expect(linuxRecordingCursorMode(x11)).toBe("editable-overlay");
		expect(probe).not.toHaveBeenCalled();
	});
});

describe("X11 source resolution", () => {
	const displays = [
		{ id: 7, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
		{ id: 9, bounds: { x: 1920, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
	];
	it("preserves the selected monitor's physical bounds", () => {
		expect(resolveX11CaptureSource({ id: "screen:9:0", display_id: "9" }, displays)).toEqual({
			kind: "display",
			x: 1920,
			y: 0,
			width: 1920,
			height: 1080,
		});
	});
	it("targets a selected XID without substituting a monitor", () => {
		expect(resolveX11CaptureSource({ id: "window:12345:0" }, displays)).toEqual({
			kind: "window",
			windowId: 12345,
		});
	});
	it("translates a monitor left of the primary into X11 root coordinates", () => {
		const arranged = [displays[0], { ...displays[1], bounds: { ...displays[1].bounds, x: -1920 } }];
		expect(resolveX11CaptureSource({ id: "screen:7:0", display_id: "7" }, arranged)).toMatchObject({
			x: 1920,
			y: 0,
		});
		expect(resolveX11CaptureSource({ id: "screen:9:0", display_id: "9" }, arranged)).toMatchObject({
			x: 0,
			y: 0,
		});
	});
	it("records the only display when Electron's X11 display_id matches no screen id (#1629)", () => {
		const laptop = [
			{ id: 2_147_483_648, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scaleFactor: 1 },
		];
		expect(resolveX11CaptureSource({ id: "screen:383:0", display_id: "2" }, laptop)).toEqual({
			kind: "display",
			x: 0,
			y: 0,
			width: 1920,
			height: 1080,
		});
	});
	it("rejects stale, missing and malformed sources instead of recording something else", () => {
		expect(() => resolveX11CaptureSource(null, displays)).toThrow();
		expect(() =>
			resolveX11CaptureSource({ id: "screen:3:0", display_id: "3" }, displays),
		).toThrow();
		expect(() => resolveX11CaptureSource({ id: "window:4294967296:0" }, displays)).toThrow();
		expect(() => resolveX11CaptureSource({ id: "window:invalid:0" }, displays)).toThrow();
	});
	it("rejects ambiguous mixed-DPI monitor coordinates while retaining window capture", () => {
		const mixed = [displays[0], { ...displays[1], scaleFactor: 2 }];
		expect(() => resolveX11CaptureSource({ id: "screen:9:0", display_id: "9" }, mixed)).toThrow(
			"matching display scale factors",
		);
		expect(resolveX11CaptureSource({ id: "window:12345:0" }, mixed)).toEqual({
			kind: "window",
			windowId: 12345,
		});
	});
});
