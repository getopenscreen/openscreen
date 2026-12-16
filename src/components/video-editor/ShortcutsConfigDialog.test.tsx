// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import { ShortcutsProvider, useShortcuts } from "@/contexts/ShortcutsContext";
import { DEFAULT_SHORTCUTS } from "@/lib/shortcuts";
import { ShortcutsConfigDialog } from "./ShortcutsConfigDialog";

const toastMock = vi.hoisted(() => ({
	success: vi.fn(),
	error: vi.fn(),
	info: vi.fn(),
}));

vi.mock("sonner", () => ({
	toast: toastMock,
}));

function AutoOpenDialog() {
	const { openConfig } = useShortcuts();
	return (
		<>
			<button type="button" onClick={openConfig}>
				Open
			</button>
			<ShortcutsConfigDialog />
		</>
	);
}

let getShortcutsMock: ReturnType<typeof vi.fn>;
let saveShortcutsMock: ReturnType<typeof vi.fn>;
let updateGlobalShortcutsMock: ReturnType<typeof vi.fn>;
let setGlobalShortcutsSuspendedMock: ReturnType<typeof vi.fn>;
let isGlobalShortcutAvailableMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
	toastMock.success.mockClear();
	toastMock.error.mockClear();
	toastMock.info.mockClear();

	getShortcutsMock = vi.fn(async () => null);
	saveShortcutsMock = vi.fn(async () => ({ success: true }));
	updateGlobalShortcutsMock = vi.fn(async () => ({ success: true, failedActions: [] }));
	setGlobalShortcutsSuspendedMock = vi.fn(async () => ({ failedActions: [] }));
	isGlobalShortcutAvailableMock = vi.fn(async () => true);

	Object.defineProperty(window, "electronAPI", {
		configurable: true,
		writable: true,
		value: {
			getPlatform: () => "win32",
			getShortcuts: getShortcutsMock,
			saveShortcuts: saveShortcutsMock,
			updateGlobalShortcuts: updateGlobalShortcutsMock,
			setGlobalShortcutsSuspended: setGlobalShortcutsSuspendedMock,
			isGlobalShortcutAvailable: isGlobalShortcutAvailableMock,
			onShortcutsChanged: () => () => undefined,
			setLocale: vi.fn(),
		},
	});
});

afterEach(() => {
	cleanup();
});

async function renderOpenDialog() {
	render(
		<I18nProvider>
			<ShortcutsProvider>
				<AutoOpenDialog />
			</ShortcutsProvider>
		</I18nProvider>,
	);
	fireEvent.click(screen.getByText("Open"));
	await screen.findByTestId("shortcuts-global-section");
}

describe("ShortcutsConfigDialog", () => {
	it("shows all four recording global shortcuts alongside Open App and editor shortcuts", async () => {
		await renderOpenDialog();

		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent(
			"Shift + Alt + R",
		);
		expect(screen.getByTestId("shortcut-button-pauseRecording")).toHaveTextContent(
			"Shift + Alt + P",
		);
		expect(screen.getByTestId("shortcut-button-resumeRecording")).toHaveTextContent(
			"Shift + Alt + U",
		);
		expect(screen.getByTestId("shortcut-button-stopRecording")).toHaveTextContent(
			"Shift + Alt + S",
		);
		expect(screen.getByTestId("shortcut-button-openApp")).toHaveTextContent("Ctrl + Shift + O");
	});

	it("suspends global shortcuts during key capture, accepts custom Ctrl+Alt+K, and saves", async () => {
		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		await waitFor(() => expect(setGlobalShortcutsSuspendedMock).toHaveBeenCalledWith(true));

		fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true, altKey: true });

		await waitFor(() => expect(setGlobalShortcutsSuspendedMock).toHaveBeenLastCalledWith(false));
		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent(
			"Ctrl + Alt + K",
		);
		expect(screen.getByTestId("shortcut-reset-startRecording")).toBeInTheDocument();

		fireEvent.click(screen.getByRole("button", { name: "Save" }));

		await waitFor(() => {
			expect(updateGlobalShortcutsMock).toHaveBeenCalledWith(
				expect.objectContaining({
					startRecording: { key: "k", ctrl: true, alt: true },
				}),
			);
			expect(saveShortcutsMock).toHaveBeenCalledTimes(1);
			expect(toastMock.success).toHaveBeenCalledTimes(1);
		});
	});

	it("rejects a bare key with no modifier for a global recording shortcut", async () => {
		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-pauseRecording"));
		fireEvent.keyDown(window, { key: "p", code: "KeyP" });

		expect(toastMock.error).toHaveBeenCalledWith(expect.stringContaining("Ctrl, Alt, or Shift"));
		// Binding stays unchanged.
		expect(screen.getByTestId("shortcut-button-pauseRecording")).toHaveTextContent(
			"Shift + Alt + P",
		);
	});

	it("allows swapping two global shortcuts and blocks invalid editor-to-global swaps", async () => {
		await renderOpenDialog();

		// Swap two global shortcuts: startRecording takes stopRecording's Shift+Alt+S
		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		fireEvent.keyDown(window, { key: "S", code: "KeyS", altKey: true, shiftKey: true });

		const swapBtn = screen.getByRole("button", { name: "Swap" });
		fireEvent.click(swapBtn);

		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent(
			"Shift + Alt + S",
		);
		expect(screen.getByTestId("shortcut-button-stopRecording")).toHaveTextContent(
			"Shift + Alt + R",
		);

		// Editor shortcut (bare Z) collides with global pauseRecording (Shift+Alt+P):
		// Swap must NOT be offered because giving pauseRecording bare Z is invalid.
		fireEvent.click(screen.getByTestId("shortcut-button-addZoom"));
		fireEvent.keyDown(window, { key: "P", code: "KeyP", altKey: true, shiftKey: true });

		expect(screen.queryByRole("button", { name: "Swap" })).toBeNull();
	});

	it("supports per-action reset and Reset to defaults", async () => {
		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		fireEvent.keyDown(window, { key: "F9", code: "F9" });
		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent("F9");

		fireEvent.click(screen.getByTestId("shortcut-reset-startRecording"));
		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent(
			"Shift + Alt + R",
		);
		expect(screen.queryByTestId("shortcut-reset-startRecording")).toBeNull();

		// Modify another and reset all
		fireEvent.click(screen.getByTestId("shortcut-button-stopRecording"));
		fireEvent.keyDown(window, { key: "F10", code: "F10" });
		expect(screen.getByTestId("shortcut-button-stopRecording")).toHaveTextContent("F10");

		fireEvent.click(screen.getByRole("button", { name: /Reset to defaults/i }));
		expect(screen.getByTestId("shortcut-button-stopRecording")).toHaveTextContent(
			"Shift + Alt + S",
		);
	});

	it("does not persist to disk when OS global shortcut registration fails", async () => {
		updateGlobalShortcutsMock.mockResolvedValueOnce({
			success: false,
			failedActions: ["stopRecording"],
		});

		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-stopRecording"));
		fireEvent.keyDown(window, { key: "x", code: "KeyX", ctrlKey: true, shiftKey: true });

		fireEvent.click(screen.getByRole("button", { name: "Save" }));

		await waitFor(() => {
			expect(toastMock.error).toHaveBeenCalledWith(expect.stringContaining("Stop Recording"));
		});
		expect(saveShortcutsMock).not.toHaveBeenCalled();
	});

	it("shows the unavailability notice when the desktop session grants no global shortcuts", async () => {
		isGlobalShortcutAvailableMock.mockResolvedValueOnce(false);

		await renderOpenDialog();

		await waitFor(() => {
			expect(screen.getByTestId("shortcuts-global-unavailable")).toBeInTheDocument();
		});
		expect(screen.queryByTestId("shortcut-button-startRecording")).toBeNull();
		// Editor shortcuts are still configurable
		expect(screen.getByTestId("shortcut-button-addZoom")).toHaveTextContent(
			DEFAULT_SHORTCUTS.addZoom.key.toUpperCase(),
		);
	});

	it("releases capture suspension before committing global shortcuts when Save is clicked mid-capture", async () => {
		const callOrder: string[] = [];
		setGlobalShortcutsSuspendedMock.mockImplementation(async (suspended: boolean) => {
			callOrder.push(`suspend:${suspended}`);
			return { failedActions: [] };
		});
		updateGlobalShortcutsMock.mockImplementation(async () => {
			callOrder.push("updateGlobalShortcuts");
			return { success: true, failedActions: [] };
		});

		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		await waitFor(() => expect(setGlobalShortcutsSuspendedMock).toHaveBeenCalledWith(true));

		// Click Save while still in capture mode
		fireEvent.click(screen.getByRole("button", { name: "Save" }));

		await waitFor(() => expect(saveShortcutsMock).toHaveBeenCalledTimes(1));
		expect(callOrder).toEqual(["suspend:true", "suspend:false", "updateGlobalShortcuts"]);
	});

	it("notifies the user when resuming global shortcuts after capture fails to restore a binding", async () => {
		setGlobalShortcutsSuspendedMock.mockImplementation(async (suspended: boolean) =>
			suspended ? { failedActions: [] } : { failedActions: ["pauseRecording"] },
		);

		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		await waitFor(() => expect(setGlobalShortcutsSuspendedMock).toHaveBeenCalledWith(true));

		fireEvent.keyDown(window, { key: "Escape", code: "Escape" });

		await waitFor(() => {
			expect(toastMock.error).toHaveBeenCalledWith(expect.stringContaining("Pause Recording"));
		});
	});

	it("shows conflict feedback when per-action reset cannot legally swap onto a global shortcut", async () => {
		await renderOpenDialog();

		// Rebind editor copySelected (default Ctrl+C) to unmodified B
		fireEvent.click(screen.getByTestId("shortcut-button-copySelected"));
		fireEvent.keyDown(window, { key: "b", code: "KeyB" });
		expect(screen.getByTestId("shortcut-button-copySelected")).toHaveTextContent("B");

		// Rebind global startRecording to Ctrl+C (copySelected's default)
		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		fireEvent.keyDown(window, { key: "c", code: "KeyC", ctrlKey: true });
		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent("Ctrl + C");

		toastMock.error.mockClear();
		// Attempt per-action reset on copySelected: swapping bare B onto global startRecording is illegal
		fireEvent.click(screen.getByTestId("shortcut-reset-copySelected"));

		expect(toastMock.error).toHaveBeenCalledWith(expect.stringContaining("Ctrl, Alt, or Shift"));
		expect(screen.getByText(/Already used by Start Recording/i)).toBeInTheDocument();
		expect(screen.queryByRole("button", { name: "Swap" })).toBeNull();
		expect(screen.getByTestId("shortcut-button-copySelected")).toHaveTextContent("B");
		expect(screen.getByTestId("shortcut-button-startRecording")).toHaveTextContent("Ctrl + C");
	});

	it("rolls back global shortcuts and keeps the dialog open when saveShortcuts fails", async () => {
		saveShortcutsMock.mockResolvedValueOnce({ success: false, error: "EACCES" });

		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true, altKey: true });

		fireEvent.click(screen.getByRole("button", { name: "Save" }));

		await waitFor(() => {
			expect(toastMock.error).toHaveBeenCalledWith(
				expect.stringContaining("Failed to save keyboard shortcuts"),
			);
		});
		// First call registers the new key, second call rolls back to the previous defaults.
		expect(updateGlobalShortcutsMock).toHaveBeenCalledTimes(2);
		expect(updateGlobalShortcutsMock).toHaveBeenNthCalledWith(
			1,
			expect.objectContaining({ startRecording: { key: "k", ctrl: true, alt: true } }),
		);
		expect(updateGlobalShortcutsMock).toHaveBeenNthCalledWith(
			2,
			expect.objectContaining({ startRecording: DEFAULT_SHORTCUTS.startRecording }),
		);
		// Dialog remains open because persistence failed.
		expect(screen.getByTestId("shortcuts-global-section")).toBeInTheDocument();
		expect(toastMock.success).not.toHaveBeenCalled();
	});

	it("uses the serialized main-process commitShortcuts transaction when available", async () => {
		const commitShortcutsMock = vi.fn(async () => ({
			success: true,
			failedActions: [],
		}));
		window.electronAPI.commitShortcuts = commitShortcutsMock;

		await renderOpenDialog();

		fireEvent.click(screen.getByTestId("shortcut-button-startRecording"));
		fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true, altKey: true });

		fireEvent.click(screen.getByRole("button", { name: "Save" }));

		await waitFor(() => {
			expect(commitShortcutsMock).toHaveBeenCalledWith(
				expect.objectContaining({
					startRecording: { key: "k", ctrl: true, alt: true },
				}),
			);
			expect(toastMock.success).toHaveBeenCalledTimes(1);
		});
		// Renderer fallback methods are bypassed when the main transaction IPC is present.
		expect(updateGlobalShortcutsMock).not.toHaveBeenCalled();
		expect(saveShortcutsMock).not.toHaveBeenCalled();
	});
});
