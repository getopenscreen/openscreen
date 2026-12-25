// @vitest-environment jsdom
// The right-click menu of a project in the open-project dialog: open it, find its file, or start
// deleting it. Deleting only arms the inline confirmation, as the trash button does.
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import { OpenProjectModal } from "./Modals";

vi.mock("@/utils/platformUtils", () => ({ getPlatform: () => "darwin" }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const projects = [
	{ id: "proj_one", title: "First project", updatedAt: "2026-08-12T10:00:00.000Z" },
	{ id: "proj_two", title: "Second project", updatedAt: "2026-08-13T10:00:00.000Z" },
];

function setBridge(bridge: Record<string, unknown> | undefined) {
	(window as unknown as { electronAPI?: unknown }).electronAPI = bridge;
}

function renderModal(activeProjectId: string | null = null) {
	const onSelect = vi.fn();
	const onClose = vi.fn();
	const onDelete = vi.fn(async () => undefined);
	render(
		<I18nProvider>
			<OpenProjectModal
				open={true}
				onClose={onClose}
				projects={projects}
				activeProjectId={activeProjectId}
				onSelect={onSelect}
				onDelete={onDelete}
				loadRecordings={async () => ({
					success: true,
					count: 0,
					sizeBytes: 0,
					keptFor: [],
					unreadable: 0,
				})}
				onBrowse={vi.fn()}
			/>
		</I18nProvider>,
	);
	return { onSelect, onClose, onDelete };
}

afterEach(() => {
	cleanup();
	setBridge(undefined);
	vi.clearAllMocks();
});

describe("OpenProjectModal right-click menu", () => {
	it("opens the project it was opened on", () => {
		setBridge({});
		const { onSelect, onClose } = renderModal();
		fireEvent.contextMenu(screen.getByText("Second project"));

		fireEvent.click(screen.getByRole("menuitem", { name: "Open project" }));
		expect(onSelect).toHaveBeenCalledWith("proj_two");
		expect(onClose).toHaveBeenCalled();
	});

	it("does not offer to open the project that is already open", () => {
		setBridge({});
		renderModal("proj_one");
		fireEvent.contextMenu(screen.getByText("First project"));

		expect(screen.queryByRole("menuitem", { name: "Open project" })).toBeNull();
		expect(screen.getByRole("menuitem", { name: "Delete" })).toBeInTheDocument();
	});

	it("shows the project file and copies its path", async () => {
		const revealProjectInFolder = vi.fn().mockResolvedValue({ success: true });
		const getProjectFilePath = vi
			.fn()
			.mockResolvedValue({ success: true, path: "/data/projects/proj_one.openscreen" });
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		setBridge({ revealProjectInFolder, getProjectFilePath, copyToClipboard });
		renderModal();

		fireEvent.contextMenu(screen.getByText("First project"));
		fireEvent.click(screen.getByRole("menuitem", { name: "Show project file in folder" }));
		expect(revealProjectInFolder).toHaveBeenCalledWith("proj_one");

		fireEvent.contextMenu(screen.getByText("First project"));
		fireEvent.click(screen.getByRole("menuitem", { name: "Copy project file path" }));
		await waitFor(() =>
			expect(copyToClipboard).toHaveBeenCalledWith("/data/projects/proj_one.openscreen"),
		);
	});

	it("leaves out the file entries the window cannot do", () => {
		setBridge({});
		renderModal();
		fireEvent.contextMenu(screen.getByText("First project"));

		expect(screen.queryByRole("menuitem", { name: "Show project file in folder" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: "Copy project file path" })).toBeNull();
	});

	it("starts the confirmation instead of deleting at once", async () => {
		setBridge({});
		const { onDelete } = renderModal();
		fireEvent.contextMenu(screen.getByText("Second project"));

		// Arming looks up the project's recordings; let that answer land inside the act.
		await act(async () => {
			fireEvent.click(screen.getByRole("menuitem", { name: "Delete" }));
		});
		expect(onDelete).not.toHaveBeenCalled();
		expect(screen.getByText(/recordings are kept/i)).toBeInTheDocument();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /^delete$/i }));
		});
		expect(onDelete).toHaveBeenCalledWith("proj_two", "keep");
	});
});
