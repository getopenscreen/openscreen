// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { confirmSttModelDownload } from "./models";

describe("confirmSttModelDownload", () => {
	const originalElectronApi = window.electronAPI;

	afterEach(() => {
		window.electronAPI = originalElectronApi;
		vi.restoreAllMocks();
	});

	it("returns true without prompting when getModelsInfo is unavailable", async () => {
		const confirmSpy = vi.spyOn(window, "confirm");
		window.electronAPI = undefined as unknown as typeof window.electronAPI;

		await expect(confirmSttModelDownload((size) => `Download ${size}?`)).resolves.toBe(true);
		expect(confirmSpy).not.toHaveBeenCalled();
	});

	it("returns true without prompting when models are already present", async () => {
		const confirmSpy = vi.spyOn(window, "confirm");
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => ({
					modelsPresent: true,
					diskBytes: 264_885_098,
					downloadBytes: 264_885_098,
				})),
			},
		} as unknown as typeof window.electronAPI;

		await expect(confirmSttModelDownload((size) => `Download ${size}?`)).resolves.toBe(true);
		expect(confirmSpy).not.toHaveBeenCalled();
	});

	it("prompts with the download size and respects the user's choice", async () => {
		const confirmSpy = vi
			.spyOn(window, "confirm")
			.mockReturnValueOnce(false)
			.mockReturnValueOnce(true);
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => ({
					modelsPresent: false,
					diskBytes: 0,
					downloadBytes: 264_885_098,
				})),
			},
		} as unknown as typeof window.electronAPI;

		await expect(confirmSttModelDownload((size) => `Download ${size}?`)).resolves.toBe(false);
		expect(confirmSpy).toHaveBeenLastCalledWith("Download 253 MB?");

		await expect(confirmSttModelDownload((size) => `Download ${size}?`)).resolves.toBe(true);
		expect(confirmSpy).toHaveBeenCalledTimes(2);
	});

	it("still prompts with the fallback size if getModelsInfo rejects", async () => {
		const confirmSpy = vi.spyOn(window, "confirm").mockReturnValueOnce(false);
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => {
					throw new Error("IPC error");
				}),
			},
		} as unknown as typeof window.electronAPI;

		await expect(confirmSttModelDownload((size) => `Download ${size}?`)).resolves.toBe(false);
		expect(confirmSpy).toHaveBeenCalledWith("Download 253 MB?");
	});
});
