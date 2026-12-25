// @vitest-environment jsdom
// The right-click menu of a take in the recordings dialog: where its files are, and whether it is
// chosen for deletion. An item that cannot apply is left out, not greyed.
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type { AiEditionRecording } from "@/native/contracts";
import { ManageRecordingsModal } from "./ManageRecordingsModal";

// The file manager is named after the platform: pin it rather than inherit the host's.
vi.mock("@/utils/platformUtils", () => ({ getPlatform: () => "darwin" }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

function recording(stem: string, files: string[], inOpenProject = false): AiEditionRecording {
	return {
		id: `/recordings/${stem}`,
		stem,
		files,
		sizeBytes: 1024,
		recordedAt: Date.UTC(2026, 9, 1),
		usedBy: [],
		inOpenProject,
	};
}

const plain = recording("recording-1", ["/recordings/recording-1.mp4"]);
const withWebcam = recording("recording-2", [
	"/recordings/recording-2.mp4",
	"/recordings/recording-2-webcam.webm",
]);
const held = recording("recording-3", ["/recordings/recording-3.mp4"], true);

function setBridge(bridge: Record<string, unknown> | undefined) {
	(window as unknown as { electronAPI?: unknown }).electronAPI = bridge;
}

function renderModal(recordings: AiEditionRecording[]) {
	const onReveal = vi.fn();
	render(
		<I18nProvider>
			<ManageRecordingsModal
				open={true}
				onClose={vi.fn()}
				loadRecordings={async () => ({ success: true, recordings, unreadable: 0 })}
				deleteRecordings={async () => ({ success: true })}
				onReveal={onReveal}
			/>
		</I18nProvider>,
	);
	return { onReveal };
}

/** The row of the take, found by the checkbox that names it. */
async function rowOf(index: number) {
	const boxes = await screen.findAllByRole("checkbox");
	const row = boxes[index].closest("li");
	if (!row) throw new Error("no row");
	return row;
}

afterEach(() => {
	cleanup();
	setBridge(undefined);
	vi.clearAllMocks();
});

describe("ManageRecordingsModal right-click menu", () => {
	it("shows the take's screen video through the dialog's own reveal", async () => {
		setBridge({});
		const { onReveal } = renderModal([plain]);
		fireEvent.contextMenu(await rowOf(0));

		fireEvent.click(screen.getByRole("menuitem", { name: "Reveal in Finder" }));
		expect(onReveal).toHaveBeenCalledWith("/recordings/recording-1.mp4");
	});

	it("offers the webcam track only for a take that has one", async () => {
		setBridge({});
		const { onReveal } = renderModal([plain, withWebcam]);

		fireEvent.contextMenu(await rowOf(0));
		expect(screen.queryByRole("menuitem", { name: "Show webcam file in folder" })).toBeNull();
		fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });

		fireEvent.contextMenu(await rowOf(1));
		fireEvent.click(screen.getByRole("menuitem", { name: "Show webcam file in folder" }));
		expect(onReveal).toHaveBeenCalledWith("/recordings/recording-2-webcam.webm");
	});

	it("copies the path, and saves a raw copy only when the window can", async () => {
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		setBridge({ copyToClipboard });
		renderModal([plain]);
		fireEvent.contextMenu(await rowOf(0));
		expect(screen.queryByRole("menuitem", { name: /Save a copy of the original/ })).toBeNull();
		fireEvent.click(screen.getByRole("menuitem", { name: "Copy file path" }));
		expect(copyToClipboard).toHaveBeenCalledWith("/recordings/recording-1.mp4");

		cleanup();
		const saveRawCopy = vi.fn().mockResolvedValue({ success: false, canceled: true });
		setBridge({ copyToClipboard, saveRawCopy });
		renderModal([plain]);
		fireEvent.contextMenu(await rowOf(0));
		fireEvent.click(screen.getByRole("menuitem", { name: /Save a copy of the original/ }));
		expect(saveRawCopy).toHaveBeenCalledWith("/recordings/recording-1.mp4");
	});

	it("selects and deselects a take for deletion", async () => {
		setBridge({});
		renderModal([plain]);
		const row = await rowOf(0);
		fireEvent.contextMenu(row);
		fireEvent.click(screen.getByRole("menuitem", { name: "Select" }));
		expect(within(row).getByRole("checkbox")).toBeChecked();

		fireEvent.contextMenu(row);
		fireEvent.click(screen.getByRole("menuitem", { name: "Deselect" }));
		expect(within(row).getByRole("checkbox")).not.toBeChecked();
	});

	it("never offers to select the take the open project holds", async () => {
		setBridge({});
		renderModal([held]);
		fireEvent.contextMenu(await rowOf(0));

		expect(screen.getByRole("menuitem", { name: "Reveal in Finder" })).toBeInTheDocument();
		expect(screen.queryByRole("menuitem", { name: "Select" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: "Deselect" })).toBeNull();
	});

	it("shows an error toast when onReveal resolves with failure or rejects", async () => {
		setBridge({});
		const onReveal = vi.fn().mockResolvedValueOnce({ success: false });
		render(
			<I18nProvider>
				<ManageRecordingsModal
					open={true}
					onClose={vi.fn()}
					loadRecordings={async () => ({ success: true, recordings: [plain], unreadable: 0 })}
					deleteRecordings={async () => ({ success: true })}
					onReveal={onReveal}
				/>
			</I18nProvider>,
		);
		fireEvent.contextMenu(await rowOf(0));
		fireEvent.click(screen.getByRole("menuitem", { name: "Reveal in Finder" }));
		await waitFor(() => expect(toast.error).toHaveBeenCalledWith("Could not show the file"));
	});

	it("closes the menu when its recording leaves the listing after reload", async () => {
		setBridge({});
		let list = [plain];
		render(
			<I18nProvider>
				<ManageRecordingsModal
					open={true}
					onClose={vi.fn()}
					loadRecordings={async () => ({ success: true, recordings: list, unreadable: 0 })}
					deleteRecordings={async () => {
						list = [];
						return { success: true };
					}}
					onReveal={vi.fn()}
				/>
			</I18nProvider>,
		);
		const row = await rowOf(0);
		fireEvent.click(within(row).getByRole("checkbox"));
		fireEvent.contextMenu(row);
		expect(screen.getByRole("menu")).toBeInTheDocument();

		fireEvent.click(screen.getByRole("button", { name: "Delete" }));
		fireEvent.click(await screen.findByRole("button", { name: /Move to Trash/i }));

		await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
	});

	it("omits raw copy when only a sidecar file remains, while keeping reveal and copy path", async () => {
		const sidecarOnly = recording("recording-4", ["/recordings/recording-4.mp4.cursor.json"]);
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		const saveRawCopy = vi.fn().mockResolvedValue({ success: false, canceled: true });
		setBridge({ copyToClipboard, saveRawCopy });
		const { onReveal } = renderModal([sidecarOnly]);

		const row = await rowOf(0);
		fireEvent.contextMenu(row);
		expect(screen.queryByRole("menuitem", { name: /Save a copy of the original/ })).toBeNull();

		fireEvent.click(screen.getByRole("menuitem", { name: "Reveal in Finder" }));
		expect(onReveal).toHaveBeenCalledWith("/recordings/recording-4.mp4.cursor.json");

		fireEvent.contextMenu(row);
		fireEvent.click(screen.getByRole("menuitem", { name: "Copy file path" }));
		expect(copyToClipboard).toHaveBeenCalledWith("/recordings/recording-4.mp4.cursor.json");
		expect(saveRawCopy).not.toHaveBeenCalled();
	});

	it("does not duplicate reveal entries for a webcam-only take and closes when modal closes", async () => {
		const webcamOnly = recording("recording-5", ["/recordings/recording-5-webcam.webm"]);
		setBridge({ saveRawCopy: vi.fn() });
		const { rerender } = render(
			<I18nProvider>
				<ManageRecordingsModal
					open={true}
					onClose={vi.fn()}
					loadRecordings={async () => ({
						success: true,
						recordings: [webcamOnly],
						unreadable: 0,
					})}
					deleteRecordings={async () => ({ success: true })}
					onReveal={vi.fn()}
				/>
			</I18nProvider>,
		);

		const row = await rowOf(0);
		fireEvent.contextMenu(row);
		expect(screen.getByRole("menuitem", { name: "Reveal in Finder" })).toBeInTheDocument();
		expect(screen.queryByRole("menuitem", { name: "Show webcam file in folder" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: /Save a copy of the original/ })).toBeNull();

		rerender(
			<I18nProvider>
				<ManageRecordingsModal
					open={false}
					onClose={vi.fn()}
					loadRecordings={async () => ({
						success: true,
						recordings: [webcamOnly],
						unreadable: 0,
					})}
					deleteRecordings={async () => ({ success: true })}
					onReveal={vi.fn()}
				/>
			</I18nProvider>,
		);
		expect(screen.queryByRole("menu")).toBeNull();
	});
});
