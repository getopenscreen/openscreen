// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type { AxcutDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { MediaStage } from "./MediaStage";

const bridge = vi.hoisted(() => ({
	create: vi.fn(),
	save: vi.fn(),
	addAsset: vi.fn(),
	delete: vi.fn(),
}));

const toast = vi.hoisted(() => ({
	success: vi.fn(),
	error: vi.fn(),
	info: vi.fn(),
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: { aiEdition: bridge },
}));

vi.mock("sonner", () => ({ toast }));

vi.mock("@/lib/ai-edition/timeline/duration", async (importOriginal) => ({
	...(await importOriginal<typeof import("@/lib/ai-edition/timeline/duration")>()),
	probeVideoDuration: vi.fn(async () => null),
}));

const sampleDoc = vi.hoisted(
	(): AxcutDocument => ({
		schemaVersion: 9,
		project: {
			id: "proj_test",
			title: "Test",
			createdAt: "2026-06-25T10:00:00.000Z",
			updatedAt: "2026-06-25T10:00:00.000Z",
		},
		assets: [],
		transcript: null,
		transcripts: [],
		timeline: {
			clips: [],
			gaps: [],
			trimRanges: [],
			muteRanges: [],
			speedRanges: [],
			captionRanges: [],
		},
		annotations: [],
		zoomRanges: [],
		audioTracks: [],
		legacyEditor: null,
	}),
);

function documentWithAsset(path: string, label: string): AxcutDocument {
	return {
		...sampleDoc,
		assets: [
			{
				id: "asset_1",
				kind: "video",
				label,
				originalPath: path,
				cameraTrack: null,
			},
		],
		project: { ...sampleDoc.project, primaryAssetId: "asset_1" },
	};
}

function stubPicker(result: {
	success: boolean;
	path?: string;
	name?: string;
	canceled?: boolean;
	message?: string;
}) {
	Object.assign(window, {
		electronAPI: { openVideoFilePicker: vi.fn(async () => result) },
	});
}

function renderStage(props: { onNewProject?: () => void; onOpenProject?: () => void } = {}) {
	return render(
		<I18nProvider>
			<MediaStage onAddToTimeline={vi.fn(async () => undefined)} {...props} />
		</I18nProvider>,
	);
}

function loadExistingProject() {
	useProjectStore.setState({
		projectId: "proj_existing",
		document: {
			...documentWithAsset("/rec/take.mp4", "take.mp4"),
			project: { ...sampleDoc.project, id: "proj_existing" },
		},
		revision: 1,
		status: "ready",
		error: null,
		sourceDurationSec: 0,
		currentTimeSec: 0,
		dirty: false,
		lastSavedAt: new Date(),
	});
}

describe("MediaStage without a project", () => {
	beforeEach(() => {
		useProjectStore.getState().clear();
		for (const mock of [...Object.values(bridge), ...Object.values(toast)]) mock.mockReset();
		bridge.create.mockResolvedValue({ success: true, document: sampleDoc });
		bridge.delete.mockResolvedValue({ success: true });
	});

	afterEach(() => {
		cleanup();
	});

	it("explains that importing creates a project and offers new/open project actions", () => {
		const onNewProject = vi.fn();
		const onOpenProject = vi.fn();
		renderStage({ onNewProject, onOpenProject });

		expect(screen.getByText(/no project yet/i)).toBeInTheDocument();
		expect(screen.getByText(/importing media creates a new project/i)).toBeInTheDocument();
		expect(
			screen.getByRole("button", { name: /import media and create project/i }),
		).toBeInTheDocument();
		expect(screen.queryByPlaceholderText(/search media/i)).not.toBeInTheDocument();
		expect(screen.queryByText(/no media yet/i)).not.toBeInTheDocument();

		fireEvent.click(screen.getByRole("button", { name: /new project/i }));
		expect(onNewProject).toHaveBeenCalledTimes(1);
		fireEvent.click(screen.getByRole("button", { name: /open project/i }));
		expect(onOpenProject).toHaveBeenCalledTimes(1);
	});

	it("creates nothing when the picker is canceled", async () => {
		stubPicker({ success: false, canceled: true });
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /import media and create project/i }));
		});

		await waitFor(() => expect(window.electronAPI?.openVideoFilePicker).toHaveBeenCalledTimes(1));
		expect(bridge.create).not.toHaveBeenCalled();
		expect(bridge.addAsset).not.toHaveBeenCalled();
		expect(useProjectStore.getState().projectId).toBeNull();
	});

	it("creates a project and adds the picked file, then toasts success", async () => {
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockResolvedValue({
			success: true,
			document: documentWithAsset("/tmp/recording.mp4", "recording.mp4"),
		});
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /import media and create project/i }));
		});

		await waitFor(() => {
			expect(bridge.create).toHaveBeenCalledWith("Untitled project");
			expect(bridge.addAsset).toHaveBeenCalledWith(
				"proj_test",
				"/tmp/recording.mp4",
				"recording.mp4",
			);
			expect(toast.success).toHaveBeenCalledWith("Added recording.mp4");
		});
	});

	it("does not toast when the import is superseded", async () => {
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockResolvedValue({ success: true, document: sampleDoc });
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /import media and create project/i }));
		});

		await waitFor(() => expect(bridge.addAsset).toHaveBeenCalledTimes(1));
		expect(toast.success).not.toHaveBeenCalled();
		expect(toast.error).not.toHaveBeenCalled();
		expect(bridge.delete).not.toHaveBeenCalled();
	});

	it("mentions automatic cleanup when the empty project could not be removed", async () => {
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockRejectedValue(new Error("Could not read the file"));
		bridge.delete.mockResolvedValue({ success: false, error: "disk busy" });
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /import media and create project/i }));
		});

		await waitFor(() => {
			expect(toast.error).toHaveBeenCalledWith("Could not add asset", {
				description: "Could not read the file The new project could not be removed automatically.",
			});
		});
	});

	it("cleans up the auto-created project and toasts the error when adding fails", async () => {
		stubPicker({ success: true, path: "/tmp/broken.mp4" });
		bridge.addAsset.mockRejectedValue(new Error("Could not read the file"));
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /import media and create project/i }));
		});

		await waitFor(() => {
			expect(bridge.delete).toHaveBeenCalledWith("proj_test", "keep");
			expect(toast.error).toHaveBeenCalledWith("Could not add asset", {
				description: "Could not read the file",
			});
		});
		expect(useProjectStore.getState().projectId).toBeNull();
	});
});

describe("MediaStage with a project", () => {
	beforeEach(() => {
		loadExistingProject();
		for (const mock of [...Object.values(bridge), ...Object.values(toast)]) mock.mockReset();
		bridge.delete.mockResolvedValue({ success: true });
	});

	afterEach(() => {
		cleanup();
	});

	it("imports into the open project without creating another one", async () => {
		stubPicker({ success: true, path: "/tmp/recording.mp4" });
		bridge.addAsset.mockResolvedValue({
			success: true,
			document: documentWithAsset("/tmp/recording.mp4", "recording.mp4"),
		});
		renderStage();

		await act(async () => {
			fireEvent.click(screen.getByRole("button", { name: /^import media$/i }));
		});

		await waitFor(() => {
			expect(bridge.addAsset).toHaveBeenCalledWith(
				"proj_existing",
				"/tmp/recording.mp4",
				"recording.mp4",
			);
			expect(toast.success).toHaveBeenCalledWith("Added recording.mp4");
		});
		expect(bridge.create).not.toHaveBeenCalled();
	});
});
