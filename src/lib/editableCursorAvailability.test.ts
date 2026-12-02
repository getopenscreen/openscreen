import { describe, expect, it, vi } from "vitest";
import { editableCursorAvailability } from "./editableCursorAvailability";

const answer = (available: boolean, success = true) => vi.fn(async () => ({ success, available }));

describe("editableCursorAvailability", () => {
	it("offers it on Windows without asking a helper", async () => {
		await expect(editableCursorAvailability("win32", {})).resolves.toBe("supported");
	});

	it("offers it on macOS and Linux when the native helper answers yes", async () => {
		await expect(
			editableCursorAvailability("darwin", { isNativeMacCaptureAvailable: answer(true) }),
		).resolves.toBe("supported");
		await expect(
			editableCursorAvailability("linux", { isNativeLinuxCaptureAvailable: answer(true) }),
		).resolves.toBe("supported");
	});

	it("shows an unsupported option when Linux has native capture but no cursor metadata", async () => {
		await expect(
			editableCursorAvailability("linux", {
				isNativeLinuxCaptureAvailable: answer(true),
				probeLinuxEditableCursorSupport: async () => false,
			}),
		).resolves.toBe("unsupported");
	});

	it("shows a known default before the background probe enables the control", async () => {
		let reply!: (supported: boolean) => void;
		const probe = new Promise<boolean>((resolve) => {
			reply = resolve;
		});
		const onHint = vi.fn();
		const result = editableCursorAvailability(
			"linux",
			{
				isNativeLinuxCaptureAvailable: async () => ({
					success: true,
					available: true,
					editableCursorHint: false,
				}),
				probeLinuxEditableCursorSupport: () => probe,
			},
			onHint,
		);

		await Promise.resolve();
		expect(onHint).toHaveBeenCalledWith("unsupported");
		reply(true);
		await expect(result).resolves.toBe("supported");
	});

	it("preserves the known default when the background probe cannot answer", async () => {
		await expect(
			editableCursorAvailability("linux", {
				isNativeLinuxCaptureAvailable: async () => ({
					success: true,
					available: true,
					editableCursorHint: false,
				}),
				probeLinuxEditableCursorSupport: async () => undefined,
			}),
		).resolves.toBe("unsupported");
	});

	it("hides it when the helper is missing, or its answer is no", async () => {
		await expect(
			editableCursorAvailability("darwin", { isNativeMacCaptureAvailable: answer(false) }),
		).resolves.toBe("hidden");
		await expect(
			editableCursorAvailability("linux", { isNativeLinuxCaptureAvailable: answer(true, false) }),
		).resolves.toBe("hidden");
	});

	it("hides it when the probe itself fails", async () => {
		const failing = vi.fn(async () => {
			throw new Error("ipc down");
		});
		await expect(
			editableCursorAvailability("darwin", { isNativeMacCaptureAvailable: failing }),
		).resolves.toBe("hidden");
	});

	it("asks the probe of its own platform", async () => {
		const mac = answer(true);
		const linux = answer(false);
		const api = { isNativeMacCaptureAvailable: mac, isNativeLinuxCaptureAvailable: linux };
		await expect(editableCursorAvailability("darwin", api)).resolves.toBe("supported");
		await expect(editableCursorAvailability("linux", api)).resolves.toBe("hidden");
		expect(mac).toHaveBeenCalledTimes(1);
		expect(linux).toHaveBeenCalledTimes(1);
	});

	it("falls back to the platform when there is no probe to ask", async () => {
		await expect(editableCursorAvailability("darwin", undefined)).resolves.toBe("supported");
		await expect(editableCursorAvailability("linux", {})).resolves.toBe("supported");
		await expect(editableCursorAvailability("freebsd", {})).resolves.toBe("hidden");
	});
});
