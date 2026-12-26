// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import { useTranscriptionStore } from "@/lib/ai-edition/store/transcriptionStore";
import { loadUserPreferences, saveUserPreferences } from "@/lib/userPreferences";
import { TranscriptionSettings } from "./TranscriptionSettings";

function renderSection() {
	return render(
		<I18nProvider>
			<TranscriptionSettings />
		</I18nProvider>,
	);
}

describe("TranscriptionSettings", () => {
	const originalElectronApi = window.electronAPI;

	afterEach(() => {
		cleanup();
		window.electronAPI = originalElectronApi;
		useTranscriptionStore.setState({ autoTranscribe: false });
		localStorage.clear();
		vi.restoreAllMocks();
	});

	it("shows automatic transcription off by default", () => {
		renderSection();
		expect(screen.getByTestId("auto-transcribe-toggle")).toHaveAttribute("aria-pressed", "false");
	});

	it("reflects the store's value", () => {
		useTranscriptionStore.setState({ autoTranscribe: true });
		renderSection();
		expect(screen.getByTestId("auto-transcribe-toggle")).toHaveAttribute("aria-pressed", "true");
	});

	it("turns it off and saves the choice", () => {
		saveUserPreferences({ autoTranscribe: true });
		useTranscriptionStore.setState({ autoTranscribe: true });
		renderSection();
		fireEvent.click(screen.getByTestId("auto-transcribe-toggle"));
		expect(screen.getByTestId("auto-transcribe-toggle")).toHaveAttribute("aria-pressed", "false");
		expect(useTranscriptionStore.getState().autoTranscribe).toBe(false);
		expect(loadUserPreferences().autoTranscribe).toBe(false);
	});

	it("turns it on and saves the choice", async () => {
		renderSection();
		fireEvent.click(screen.getByTestId("auto-transcribe-toggle"));
		await waitFor(() => {
			expect(screen.getByTestId("auto-transcribe-toggle")).toHaveAttribute("aria-pressed", "true");
		});
		expect(useTranscriptionStore.getState().autoTranscribe).toBe(true);
		expect(loadUserPreferences().autoTranscribe).toBe(true);
	});

	it("asks for approval with the download size before enabling when models are missing", async () => {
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
				removeModels: vi.fn(),
			},
		} as unknown as typeof window.electronAPI;

		renderSection();
		await waitFor(() => {
			expect(screen.getByTestId("stt-models-status")).toHaveTextContent("253 MB");
		});
		expect(screen.queryByTestId("remove-stt-models-button")).not.toBeInTheDocument();

		fireEvent.click(screen.getByTestId("auto-transcribe-toggle"));
		await waitFor(() => expect(confirmSpy).toHaveBeenCalledTimes(1));
		expect(confirmSpy.mock.calls[0]?.[0]).toContain("253 MB");
		expect(useTranscriptionStore.getState().autoTranscribe).toBe(false);

		fireEvent.click(screen.getByTestId("auto-transcribe-toggle"));
		await waitFor(() => {
			expect(useTranscriptionStore.getState().autoTranscribe).toBe(true);
		});
	});

	it("removes downloaded models and turns off automatic transcription on confirm", async () => {
		const removeModels = vi.fn(async () => ({
			modelsPresent: false,
			diskBytes: 0,
			downloadBytes: 264_885_098,
		}));
		const confirmSpy = vi
			.spyOn(window, "confirm")
			.mockReturnValueOnce(false)
			.mockReturnValueOnce(true);
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => ({
					modelsPresent: true,
					diskBytes: 264_885_098,
					downloadBytes: 264_885_098,
				})),
				removeModels,
			},
		} as unknown as typeof window.electronAPI;
		useTranscriptionStore.setState({ autoTranscribe: true });

		renderSection();
		await waitFor(() => {
			expect(screen.getByTestId("remove-stt-models-button")).toBeInTheDocument();
		});
		expect(screen.getByTestId("stt-models-status")).toHaveTextContent("Downloaded (253 MB)");

		fireEvent.click(screen.getByTestId("remove-stt-models-button"));
		expect(removeModels).not.toHaveBeenCalled();

		fireEvent.click(screen.getByTestId("remove-stt-models-button"));
		await waitFor(() => expect(removeModels).toHaveBeenCalledTimes(1));
		await waitFor(() => {
			expect(screen.queryByTestId("remove-stt-models-button")).not.toBeInTheDocument();
		});
		expect(useTranscriptionStore.getState().autoTranscribe).toBe(false);
		expect(confirmSpy).toHaveBeenCalledTimes(2);
	});

	it("shows an error alert when removing models fails", async () => {
		vi.spyOn(window, "confirm").mockReturnValue(true);
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => ({
					modelsPresent: true,
					diskBytes: 10 * 1024 * 1024,
					downloadBytes: 264_885_098,
				})),
				removeModels: vi.fn(async () => {
					throw new Error("EACCES");
				}),
			},
		} as unknown as typeof window.electronAPI;

		renderSection();
		await waitFor(() => {
			expect(screen.getByTestId("remove-stt-models-button")).toBeInTheDocument();
		});
		fireEvent.click(screen.getByTestId("remove-stt-models-button"));

		await waitFor(() => {
			expect(screen.getByRole("alert")).toHaveTextContent("Could not remove the speech models");
		});
	});

	it("refreshes model info after a download finishes while settings stays mounted", async () => {
		let statusListener: (event: { phase: "model" | "transcribe" }) => void = () => undefined;
		const getModelsInfo = vi
			.fn()
			.mockResolvedValueOnce({
				modelsPresent: false,
				diskBytes: 0,
				downloadBytes: 264_885_098,
			})
			.mockResolvedValueOnce({
				modelsPresent: true,
				diskBytes: 264_885_098,
				downloadBytes: 264_885_098,
			});
		window.electronAPI = {
			stt: {
				getModelsInfo,
				removeModels: vi.fn(),
				onStatus: vi.fn((cb: (event: { phase: "model" | "transcribe" }) => void) => {
					statusListener = cb;
					return () => {
						statusListener = () => undefined;
					};
				}),
			},
		} as unknown as typeof window.electronAPI;

		renderSection();
		await waitFor(() => {
			expect(screen.getByTestId("stt-models-status")).toHaveTextContent("Not downloaded");
		});
		expect(screen.queryByTestId("remove-stt-models-button")).not.toBeInTheDocument();

		act(() => {
			statusListener({ phase: "model" });
			statusListener({ phase: "transcribe" });
		});

		await waitFor(() => {
			expect(screen.getByTestId("stt-models-status")).toHaveTextContent("Downloaded (253 MB)");
		});
		expect(screen.getByTestId("remove-stt-models-button")).toBeInTheDocument();
		expect(getModelsInfo).toHaveBeenCalledTimes(2);
	});

	it("disables the toggle during pending removal and clears a live autoTranscribe change", async () => {
		let resolveRemove: (info: {
			modelsPresent: boolean;
			diskBytes: number;
			downloadBytes: number;
		}) => void = () => undefined;
		vi.spyOn(window, "confirm").mockReturnValue(true);
		window.electronAPI = {
			stt: {
				getModelsInfo: vi.fn(async () => ({
					modelsPresent: true,
					diskBytes: 264_885_098,
					downloadBytes: 264_885_098,
				})),
				removeModels: vi.fn(
					() =>
						new Promise((resolve) => {
							resolveRemove = resolve;
						}),
				),
			},
		} as unknown as typeof window.electronAPI;
		useTranscriptionStore.setState({ autoTranscribe: false });

		renderSection();
		await waitFor(() => {
			expect(screen.getByTestId("remove-stt-models-button")).toBeInTheDocument();
		});

		fireEvent.click(screen.getByTestId("remove-stt-models-button"));
		expect(screen.getByTestId("auto-transcribe-toggle")).toBeDisabled();

		// Simulate the preference flipping on while removal is still pending.
		act(() => {
			useTranscriptionStore.setState({ autoTranscribe: true });
			resolveRemove({
				modelsPresent: false,
				diskBytes: 0,
				downloadBytes: 264_885_098,
			});
		});

		await waitFor(() => {
			expect(screen.getByTestId("auto-transcribe-toggle")).not.toBeDisabled();
		});
		expect(useTranscriptionStore.getState().autoTranscribe).toBe(false);
	});
});
