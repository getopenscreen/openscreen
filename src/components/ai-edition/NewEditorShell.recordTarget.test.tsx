// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { EditorDialogsProvider } from "@/contexts/EditorDialogsContext";
import { createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";

vi.mock("@/contexts/ShortcutsContext", async () => {
	const { DEFAULT_SHORTCUTS } = await import("@/lib/shortcuts");
	return {
		useShortcuts: () => ({
			shortcuts: DEFAULT_SHORTCUTS,
			isMac: false,
			isConfigOpen: false,
			openConfig: vi.fn(),
			closeConfig: vi.fn(),
			setShortcuts: vi.fn(),
			persistShortcuts: () => Promise.resolve(true),
		}),
	};
});

vi.mock("@/contexts/I18nContext", () => ({
	useI18n: () => ({
		locale: "en",
		setLocale: () => undefined,
	}),
	useScopedT: (scope: string) => (key: string, params?: Record<string, unknown>) =>
		params?.project ? `${scope}.${key}:${String(params.project)}` : `${scope}.${key}`,
}));

vi.mock("./LeftPanel", () => ({
	ChatStripPanel: () => null,
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: {
			listProjects: vi.fn(async () => []),
		},
	},
}));

import { NewEditorShell } from "./NewEditorShell";

const originalSave = useProjectStore.getState().saveDocument;

function renderShell() {
	return render(
		<TooltipProvider>
			<EditorDialogsProvider>
				<NewEditorShell />
			</EditorDialogsProvider>
		</TooltipProvider>,
	);
}

describe("NewEditorShell Record-tab target and unsaved-changes flow", () => {
	let startNewRecording: ReturnType<typeof vi.fn>;
	let saveDocument: ReturnType<typeof vi.fn>;

	beforeEach(() => {
		startNewRecording = vi.fn(async () => ({ success: true }));
		saveDocument = vi.fn(async () => true);
		useProjectStore.setState({
			document: null,
			projectId: null,
			dirty: false,
			saveDocument: saveDocument as typeof originalSave,
		});
		(window as unknown as { electronAPI?: unknown }).electronAPI = {
			onAiEditionChatEvent: () => () => undefined,
			setTitleBarOverlay: () => undefined,
			setHasUnsavedChanges: () => undefined,
			onRequestCloseConfirm: () => () => undefined,
			onRequestSaveBeforeClose: () => () => undefined,
			sendCloseConfirmResponse: () => undefined,
			findRecordingCamera: () => Promise.resolve(null),
			preparePreviewAudioTrack: () => Promise.resolve(null),
			getPlatform: () => "win32",
			startNewRecording,
		};
		Element.prototype.scrollTo = () => undefined;
		(globalThis as unknown as { ResizeObserver?: unknown }).ResizeObserver = class {
			observe() {
				/* noop */
			}
			unobserve() {
				/* noop */
			}
			disconnect() {
				/* noop */
			}
		};
		Object.defineProperty(navigator, "mediaDevices", {
			configurable: true,
			value: {
				enumerateDevices: vi.fn(async () => []),
				addEventListener: vi.fn(),
				removeEventListener: vi.fn(),
			},
		});
	});

	afterEach(() => {
		cleanup();
		useProjectStore.setState({
			document: null,
			projectId: null,
			dirty: false,
			saveDocument: originalSave,
		});
		(window as unknown as { electronAPI?: unknown }).electronAPI = undefined;
	});

	async function openRecMode() {
		renderShell();
		await act(async () => {
			fireEvent.click(screen.getByRole("tab", { name: "editor.topbar.modes.rec" }));
		});
	}

	it("shows a single start button when no project is open", async () => {
		await openRecMode();

		const startBtn = screen.getByRole("button", { name: "editor.rec.startRecording" });
		expect(screen.queryByRole("button", { name: "editor.rec.addToCurrentProject" })).toBeNull();
		expect(screen.queryByRole("button", { name: "editor.rec.newProjectRecording" })).toBeNull();

		await act(async () => {
			fireEvent.click(startBtn);
		});
		expect(startNewRecording).toHaveBeenCalledTimes(1);
		expect(startNewRecording).toHaveBeenCalledWith(undefined);
	});

	it("routes current-project vs new-project buttons cleanly when clean", async () => {
		const doc = createEmptyDocument({ projectId: "proj_open", title: "Demo Project" });
		useProjectStore.setState({ projectId: "proj_open", document: doc, dirty: false });

		await openRecMode();

		expect(
			screen.getByText("editor.rec.startRecordingInProjectHint:Demo Project"),
		).toBeInTheDocument();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: "editor.rec.addToCurrentProject" }));
		});
		expect(startNewRecording).toHaveBeenCalledTimes(1);
		expect(startNewRecording).toHaveBeenLastCalledWith("proj_open");

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: "editor.rec.newProjectRecording" }));
		});
		expect(startNewRecording).toHaveBeenCalledTimes(2);
		expect(startNewRecording).toHaveBeenLastCalledWith(undefined);
	});

	it.each([
		{
			button: "editor.rec.addToCurrentProject",
			choice: "dialogs.unsavedChanges.modal.saveAndContinue",
			shouldSave: true,
			expectedTarget: "proj_open",
		},
		{
			button: "editor.rec.addToCurrentProject",
			choice: "dialogs.unsavedChanges.modal.discard",
			shouldSave: false,
			expectedTarget: "proj_open",
		},
		{
			button: "editor.rec.newProjectRecording",
			choice: "dialogs.unsavedChanges.modal.saveAndContinue",
			shouldSave: true,
			expectedTarget: undefined,
		},
		{
			button: "editor.rec.newProjectRecording",
			choice: "dialogs.unsavedChanges.modal.discard",
			shouldSave: false,
			expectedTarget: undefined,
		},
	])("calls startNewRecording exactly once when dirty ($button -> $choice)", async ({
		button,
		choice,
		shouldSave,
		expectedTarget,
	}) => {
		const doc = createEmptyDocument({ projectId: "proj_open", title: "Demo Project" });
		useProjectStore.setState({ projectId: "proj_open", document: doc, dirty: true });

		await openRecMode();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: button }));
		});
		expect(screen.getByText("dialogs.unsavedChanges.modal.recordTitle")).toBeInTheDocument();
		expect(startNewRecording).not.toHaveBeenCalled();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: choice }));
		});

		await waitFor(() => expect(startNewRecording).toHaveBeenCalledTimes(1));
		expect(startNewRecording).toHaveBeenCalledWith(expectedTarget);
		if (shouldSave) {
			expect(saveDocument).toHaveBeenCalledTimes(1);
		} else {
			expect(saveDocument).not.toHaveBeenCalled();
		}
	});

	it("does not start recording when dirty prompt is cancelled or save fails", async () => {
		const doc = createEmptyDocument({ projectId: "proj_open", title: "Demo Project" });
		useProjectStore.setState({ projectId: "proj_open", document: doc, dirty: true });

		await openRecMode();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: "editor.rec.addToCurrentProject" }));
		});
		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: "common.actions.cancel" }));
		});
		expect(startNewRecording).not.toHaveBeenCalled();

		saveDocument.mockResolvedValueOnce(false);
		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: "editor.rec.newProjectRecording" }));
		});
		await act(async () => {
			fireEvent.click(
				screen.getByRole("button", { name: "dialogs.unsavedChanges.modal.saveAndContinue" }),
			);
		});
		await waitFor(() => expect(saveDocument).toHaveBeenCalledTimes(1));
		expect(startNewRecording).not.toHaveBeenCalled();
	});
});
