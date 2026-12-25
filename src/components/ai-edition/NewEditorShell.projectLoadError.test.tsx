// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const bridgeMocks = vi.hoisted(() => ({
	listProjects: vi.fn(),
	get: vi.fn(),
}));

const toastMocks = vi.hoisted(() => ({
	error: vi.fn(),
	success: vi.fn(),
	warning: vi.fn(),
	info: vi.fn(),
}));

vi.mock("sonner", () => ({ toast: toastMocks }));

vi.mock("@/native/client", () => {
	const aiEdition = new Proxy(
		{ listProjects: bridgeMocks.listProjects, get: bridgeMocks.get },
		{
			get(target, prop) {
				if (prop in target) return (target as Record<string | symbol, unknown>)[prop];
				return vi.fn(async () => ({ success: false }));
			},
		},
	);
	return { nativeBridgeClient: { aiEdition } };
});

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
	useI18n: () => ({ locale: "en", setLocale: vi.fn() }),
	useScopedT: () => (key: string) => key,
}));

import { TooltipProvider } from "@/components/ui/tooltip";
import { EditorDialogsProvider } from "@/contexts/EditorDialogsContext";
import { createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { NewEditorShell } from "./NewEditorShell";

function renderShell() {
	return render(
		<TooltipProvider>
			<EditorDialogsProvider>
				<NewEditorShell />
			</EditorDialogsProvider>
		</TooltipProvider>,
	);
}

beforeEach(() => {
	useProjectStore.getState().clear();
	bridgeMocks.listProjects.mockReset();
	bridgeMocks.get.mockReset();
	for (const mock of Object.values(toastMocks)) mock.mockReset();
	(window as unknown as { electronAPI?: unknown }).electronAPI = {
		getCurrentRecordingSession: () => Promise.resolve({ success: false }),
		onMenuLoadProject: () => () => undefined,
		onMenuNewProject: () => () => undefined,
		onAiEditionChatEvent: () => () => undefined,
		setTitleBarOverlay: () => undefined,
		setHasUnsavedChanges: () => undefined,
		onRequestCloseConfirm: () => () => undefined,
		onRequestSaveBeforeClose: () => () => undefined,
		sendCloseConfirmResponse: () => undefined,
		findRecordingCamera: () => Promise.resolve(null),
		preparePreviewAudioTrack: () => Promise.resolve(null),
		isAppPackaged: () => false,
	};
	Element.prototype.scrollTo = () => undefined;
	(globalThis as unknown as { ResizeObserver?: unknown }).ResizeObserver = class {
		observe() {
			/* no layout in jsdom */
		}
		unobserve() {
			/* no layout in jsdom */
		}
		disconnect() {
			/* no layout in jsdom */
		}
	};
});

afterEach(() => {
	cleanup();
	useProjectStore.getState().clear();
	(window as unknown as { electronAPI?: unknown }).electronAPI = undefined;
});

describe("NewEditorShell project load errors", () => {
	it("toasts and stays idle when the most recent project fails to auto-load", async () => {
		bridgeMocks.listProjects.mockResolvedValue([
			{ id: "proj_broken", title: "Broken", updatedAt: "2026-06-25T10:00:00.000Z", assetCount: 0 },
		]);
		bridgeMocks.get.mockResolvedValue({ success: false, error: "not found" });

		renderShell();

		await waitFor(() => {
			expect(toastMocks.error).toHaveBeenCalledWith("project.openFailed", {
				description: "not found",
			});
		});
		const state = useProjectStore.getState();
		expect(state.projectId).toBeNull();
		expect(state.document).toBeNull();
		expect(state.status).toBe("idle");
	});

	it("toasts and keeps the current project when a project picked from the dialog fails to load", async () => {
		const currentDoc = createEmptyDocument({ projectId: "proj_current", title: "Current" });
		useProjectStore.setState({
			projectId: "proj_current",
			document: currentDoc,
			revision: 1,
			status: "ready",
			error: null,
			dirty: false,
			lastSavedAt: new Date(),
		});
		bridgeMocks.listProjects.mockResolvedValue([
			{
				id: "proj_current",
				title: "Current",
				updatedAt: "2026-06-25T10:00:00.000Z",
				assetCount: 0,
			},
			{ id: "proj_broken", title: "Broken", updatedAt: "2026-06-24T10:00:00.000Z", assetCount: 0 },
		]);
		bridgeMocks.get.mockImplementation(async (id: string) => {
			if (id === "proj_current") return { success: true, document: currentDoc };
			return { success: false, error: "not found" };
		});

		renderShell();
		await waitFor(() => expect(bridgeMocks.get).toHaveBeenCalledWith("proj_current"));
		const loadedDoc = useProjectStore.getState().document;
		expect(loadedDoc?.project.id).toBe("proj_current");
		toastMocks.error.mockClear();

		await act(async () => {
			fireEvent.keyDown(document.body, { key: "o", ctrlKey: true });
		});
		await waitFor(() => expect(screen.getByRole("dialog")).toBeInTheDocument());

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /Broken/ }));
		});

		await waitFor(() => {
			expect(toastMocks.error).toHaveBeenCalledWith("project.openFailed", {
				description: "not found",
			});
		});
		const state = useProjectStore.getState();
		expect(state.projectId).toBe("proj_current");
		expect(state.document).toBe(loadedDoc);
		expect(state.status).toBe("ready");
	});
});
