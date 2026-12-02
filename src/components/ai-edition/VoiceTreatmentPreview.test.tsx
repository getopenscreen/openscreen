// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import { VoiceTreatmentPreview } from "./VoiceTreatmentPreview";

it("loads approved WAV previews through IPC and releases the two playback URLs", async () => {
	const original = "/recordings/original.wav";
	const treated = "/recordings/treated.wav";
	const readFileChunk = vi.fn().mockResolvedValue({ success: true, data: new ArrayBuffer(64) });
	const createObjectURL = vi
		.fn()
		.mockReturnValueOnce("blob:original")
		.mockReturnValueOnce("blob:treated");
	const revokeObjectURL = vi.fn();
	vi.stubGlobal("electronAPI", { readFileChunk });
	vi.stubGlobal("URL", Object.assign(class extends URL {}, { createObjectURL, revokeObjectURL }));
	const pause = vi.spyOn(HTMLMediaElement.prototype, "pause").mockReturnValue(undefined);
	try {
		const { container, unmount } = render(
			<I18nProvider>
				<VoiceTreatmentPreview preview={{ original, treated }} />
			</I18nProvider>,
		);
		const audio = container.querySelector("audio");
		await waitFor(() => expect(audio).toHaveAttribute("src", "blob:treated"));
		expect(readFileChunk.mock.calls).toEqual([
			[original, 0, 1024 * 1024],
			[treated, 0, 1024 * 1024],
		]);
		fireEvent.click(screen.getByRole("button", { name: "Original" }));
		expect(audio).toHaveAttribute("src", "blob:original");
		unmount();
		expect(revokeObjectURL.mock.calls).toEqual([["blob:original"], ["blob:treated"]]);
	} finally {
		pause.mockRestore();
		vi.unstubAllGlobals();
	}
});
