import { beforeEach, describe, expect, it, vi } from "vitest";

const execFile = vi.hoisted(() =>
	vi.fn<
		(
			file: string,
			args: string[],
			options: { timeout: number },
			callback: (error: null, stdout: string) => void,
		) => void
	>(),
);
vi.mock("node:child_process", () => ({ execFile }));

import {
	backendFromProbe,
	isX11Session,
	linuxCaptureBackend,
	linuxPortalOwnsSources,
	resetLinuxCaptureBackendProbe,
	resolveX11CaptureSource,
} from "./linuxCaptureBackend";

describe("Linux capture backend", () => {
	beforeEach(() => {
		resetLinuxCaptureBackendProbe();
		execFile.mockReset();
	});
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
	it.each([
		{ embedded: true, expected: "pipewire" },
		{ embedded: false, expected: "x11" },
	])("discovers an X11 portal with embedded support: $embedded", async ({ embedded, expected }) => {
		execFile.mockImplementationOnce((_, __, ___, callback) => {
			callback(
				null,
				JSON.stringify({
					event: "ready",
					backend: "pipewire",
					cursorMetadataSupported: false,
					embeddedCursorSupported: embedded,
				}),
			);
		});
		await expect(linuxCaptureBackend("/helper", x11)).resolves.toBe(expected);
		expect(execFile).toHaveBeenCalledExactlyOnceWith(
			"/helper",
			['{"probeOnly":true,"cursorMode":"embedded"}'],
			{ timeout: 10_000 },
			expect.any(Function),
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

describe("Linux editable cursor probe", () => {
	let backend: typeof import("./linuxCaptureBackend");
	beforeEach(async () => {
		vi.resetModules();
		backend = await import("./linuxCaptureBackend");
	});
	const wayland = { XDG_SESSION_TYPE: "wayland", DISPLAY: ":0" };
	const hyprland = { ...wayland, XDG_CURRENT_DESKTOP: "SomeDesktop:Hyprland" };

	it("lets a live portal override the Hyprland hint without holding up source selection", async () => {
		let reply!: (stdout: string) => void;
		const probe = vi.fn(
			() =>
				new Promise<string>((resolve) => {
					reply = resolve;
				}),
		);
		const pending = backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe);

		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(false);
		await expect(backend.linuxPortalOwnsSources("linux", "/helper", hyprland)).resolves.toBe(true);
		backend.resetLinuxCaptureBackendProbe();
		expect(backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe)).toBe(pending);
		expect(probe).toHaveBeenCalledWith("/helper", 2_000, "embedded");
		expect(probe).toHaveBeenCalledTimes(1);

		reply('{"event":"ready","cursorMetadataSupported":true}');
		await expect(pending).resolves.toBe(true);
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(true);
	});

	it("ignores a superseded recording helper that reports after the newer one", () => {
		const publish = vi.fn(backend.updateLinuxEditableCursorSupport);
		const begin = backend.createLinuxCursorSupportPublisher(publish);
		const olderReport = begin();
		const currentReport = begin();

		olderReport({ backend: "pipewire", supported: false });
		expect(publish).not.toHaveBeenCalled();
		currentReport({ backend: "pipewire", supported: true });
		olderReport({ backend: "pipewire", supported: false });
		expect(publish).toHaveBeenCalledExactlyOnceWith({ backend: "pipewire", supported: true });
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(true);
	});

	it("keeps the recording helper's answer when an older background probe finishes", async () => {
		let reply!: (stdout: string) => void;
		const probe = () =>
			new Promise<string>((resolve) => {
				reply = resolve;
			});
		const pending = backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe);

		backend.updateLinuxEditableCursorSupport({ backend: "pipewire", supported: true });
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(true);

		reply('{"event":"ready","cursorMetadataSupported":false}');
		await expect(pending).resolves.toBe(true);
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(true);

		backend.updateLinuxEditableCursorSupport({ backend: "pipewire", supported: false });
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(false);
	});

	it("detects missing cursor metadata on an unlisted desktop", async () => {
		const probe = vi.fn(async () => 'log line\n{"event":"ready","cursorMetadataSupported":false}');
		expect(backend.linuxEditableCursorHint("pipewire", wayland)).toBeUndefined();
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe),
		).resolves.toBe(false);
		backend.resetLinuxCaptureBackendProbe();
		expect(backend.linuxEditableCursorHint("pipewire", wayland)).toBe(false);
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe),
		).resolves.toBe(false);
		expect(probe).toHaveBeenCalledTimes(1);
	});

	it.each([
		"",
		'{"event":"error","code":"portal-failed"}',
		'{"event":"ready"}',
	])("keeps the hint and allows a retry when the probe has no answer: %s", async (output) => {
		const probe = vi.fn(async () => output);
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe),
		).resolves.toBeUndefined();
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(false);
		expect(backend.linuxEditableCursorHint("pipewire", wayland)).toBeUndefined();
		probe.mockResolvedValueOnce('{"event":"ready","cursorMetadataSupported":true}');
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe),
		).resolves.toBe(true);
		expect(backend.linuxEditableCursorHint("pipewire", hyprland)).toBe(true);
	});

	it("uses the portal result on X11 when PipeWire is selected, but not for direct capture", async () => {
		const x11 = { XDG_SESSION_TYPE: "x11", DISPLAY: ":0" };
		const selectedBackend = await backend.linuxCaptureBackend(
			"/helper",
			x11,
			async () => "pipewire",
		);
		const probe = vi.fn(async () => "");
		backend.updateLinuxEditableCursorSupport({ backend: "pipewire", supported: false });

		expect(backend.linuxEditableCursorHint(selectedBackend, x11)).toBe(false);
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", selectedBackend, probe),
		).resolves.toBe(false);

		backend.resetLinuxCaptureBackendProbe();
		const directBackend = await backend.linuxCaptureBackend("/helper", x11, async () => "x11");
		expect(backend.linuxEditableCursorHint(directBackend, x11)).toBe(true);
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", directBackend, probe),
		).resolves.toBe(true);
		backend.updateLinuxEditableCursorSupport({ backend: "x11", supported: true });
		expect(backend.linuxEditableCursorHint(selectedBackend, x11)).toBe(false);
		expect(probe).not.toHaveBeenCalled();
	});

	it("does not cache X11 probe output as a PipeWire capability", async () => {
		const probe = vi.fn(
			async () => '{"event":"ready","backend":"x11","cursorMetadataSupported":true}',
		);
		await expect(
			backend.probeLinuxEditableCursorSupport("/helper", "pipewire", probe),
		).resolves.toBeUndefined();
		expect(backend.linuxEditableCursorHint("pipewire", wayland)).toBeUndefined();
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
