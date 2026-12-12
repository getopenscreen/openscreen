// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { assetSchema, clipSchema, createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { MediaWorkspace } from "./MediaWorkspace";
import { clearMediaPreviewCache } from "./mediaThumbnailLoader";
import {
	ASSET_MIME,
	buildTimelineIndicesMap,
	type DirectoryRecordingEntry,
	formatReadableRecordingTitle,
	RECORDING_PATH_MIME,
	withoutUnreferencedAsset,
} from "./mediaWorkspaceTypes";

const toastMocks = vi.hoisted(() => ({
	success: vi.fn(),
	error: vi.fn(),
	info: vi.fn(),
}));

vi.mock("sonner", () => ({ toast: toastMocks }));

vi.mock("@/contexts/I18nContext", () => ({
	useI18n: () => ({ locale: "en", setLocale: vi.fn() }),
	useScopedT: () => (key: string) => key,
}));

vi.mock("@/lib/ai-edition/store/transcriptionStore", async (importOriginal) => {
	const actual = await importOriginal<typeof import("@/lib/ai-edition/store/transcriptionStore")>();
	return {
		...actual,
		useAssetTranscriptions: () => ({}),
		useTranscriptionStore: (select: (state: { request: unknown }) => unknown) =>
			select({ request: vi.fn() }),
	};
});

const SAMPLE_ENTRIES: DirectoryRecordingEntry[] = [
	{
		path: "/recordings/recording-new.mp4",
		normalizedPath: "/recordings/recording-new.mp4",
		fileName: "recording-new.mp4",
		sizeBytes: 12_000_000,
		recordedAtMs: new Date(2026, 11, 8, 10, 42).getTime(),
		mtimeMs: new Date(2026, 11, 8, 10, 42).getTime(),
		hasSessionMetadata: true,
		hasCameraCompanion: false,
	},
	{
		path: "/recordings/recording-old.webm",
		normalizedPath: "/recordings/recording-old.webm",
		fileName: "recording-old.webm",
		sizeBytes: 5_000_000,
		recordedAtMs: new Date(2026, 11, 7, 9, 15).getTime(),
		mtimeMs: new Date(2026, 11, 7, 9, 15).getTime(),
		hasSessionMetadata: false,
		hasCameraCompanion: false,
	},
];

function makeClip(id: string, assetId: string, start: number, end: number) {
	return clipSchema.parse({
		id,
		assetId,
		sourceStartSec: 0,
		sourceEndSec: end - start,
		timelineStartSec: start,
		timelineEndSec: end,
		wordRefs: [],
		origin: "user",
		reason: "test",
	});
}

describe("mediaWorkspaceTypes helpers", () => {
	it("formats timestamped recording filenames into readable titles while preserving custom names", () => {
		const ts = new Date(2026, 11, 9, 9, 13).getTime();
		expect(formatReadableRecordingTitle("recording-1796647618066.mp4", ts, "Recording")).toBe(
			"09:13 Recording",
		);
		expect(formatReadableRecordingTitle("recording-alpha.webm", ts, "Recording")).toBe(
			"recording-alpha.webm",
		);
		expect(formatReadableRecordingTitle("demo.mp4", ts, "Recording")).toBe("demo.mp4");
		expect(formatReadableRecordingTitle("recording-1796647618066.mp4", null, "Recording")).toBe(
			"recording-1796647618066.mp4",
		);
	});

	it("maps 1-based timeline clip indices per asset", () => {
		const clips = [
			makeClip("c1", "a1", 0, 10),
			makeClip("c2", "a2", 10, 15),
			makeClip("c3", "a1", 15, 25),
		];
		const map = buildTimelineIndicesMap(clips);
		expect(map.get("a1")).toEqual([1, 3]);
		expect(map.get("a2")).toEqual([2]);
	});

	it("removes unreferenced assets without touching timeline clips and blocks referenced assets", () => {
		const baseDoc = createEmptyDocument({ projectId: "p1", title: "Demo" });
		const asset1 = assetSchema.parse({
			id: "asset-1",
			label: "First",
			originalPath: "/recordings/a.mp4",
		});
		const asset2 = assetSchema.parse({
			id: "asset-2",
			label: "Second",
			originalPath: "/recordings/b.mp4",
		});
		const doc = {
			...baseDoc,
			project: { ...baseDoc.project, primaryAssetId: "asset-2" },
			assets: [asset1, asset2],
			timeline: {
				...baseDoc.timeline,
				clips: [makeClip("clip-1", "asset-1", 0, 5)],
			},
		};

		expect(withoutUnreferencedAsset(doc, "asset-1")).toBeNull();
		const removed = withoutUnreferencedAsset(doc, "asset-2");
		expect(removed).not.toBeNull();
		expect(removed?.assets.map((a) => a.id)).toEqual(["asset-1"]);
		expect(removed?.project.primaryAssetId).toBe("asset-1");
	});
});

describe("MediaWorkspace", () => {
	const listMediaWorkspaceDir = vi.fn();
	const chooseMediaWorkspaceDir = vi.fn();
	const getRecordingsDir = vi.fn();
	const saveDocument = vi.fn();

	beforeEach(() => {
		clearMediaPreviewCache();
		toastMocks.success.mockClear();
		toastMocks.error.mockClear();
		saveDocument.mockReset();
		saveDocument.mockResolvedValue(true);

		getRecordingsDir.mockReset();
		getRecordingsDir.mockResolvedValue({ path: "/recordings", isDefault: true });

		listMediaWorkspaceDir.mockReset();
		listMediaWorkspaceDir.mockResolvedValue({
			success: true,
			directory: "/recordings",
			items: SAMPLE_ENTRIES,
		});

		chooseMediaWorkspaceDir.mockReset();
		chooseMediaWorkspaceDir.mockResolvedValue(null);

		Object.defineProperty(window, "electronAPI", {
			configurable: true,
			value: {
				getRecordingsDir,
				listMediaWorkspaceDir,
				chooseMediaWorkspaceDir,
				openVideoFilePicker: vi.fn(async () => ({ success: false, canceled: true })),
			},
		});

		const baseDoc = createEmptyDocument({ projectId: "p1", title: "Demo" });
		const importedAsset = assetSchema.parse({
			id: "asset-1",
			label: "Hero Walkthrough",
			originalPath: "/recordings/recording-new.mp4",
		});
		useProjectStore.setState({
			projectId: "p1",
			document: {
				...baseDoc,
				assets: [importedAsset],
			},
			saveDocument,
		});
	});

	afterEach(() => {
		cleanup();
		useProjectStore.setState({ projectId: null, document: null });
	});

	function renderWorkspace(overrides?: {
		onAddToTimeline?: (assetId: string) => Promise<void>;
		onAddRecordingPath?: (
			path: string,
		) => Promise<
			| { status: "added"; asset: ReturnType<typeof assetSchema.parse>; imported: boolean }
			| { status: "no_project" }
			| { status: "aborted" }
		>;
		onImportRecordingPath?: (
			path: string,
		) => Promise<
			| { status: "ready"; asset: ReturnType<typeof assetSchema.parse>; imported: boolean }
			| { status: "no_project" }
			| { status: "aborted" }
		>;
	}) {
		const onAddToTimeline = overrides?.onAddToTimeline ?? vi.fn(async () => undefined);
		const onAddRecordingPath =
			overrides?.onAddRecordingPath ??
			vi.fn(async (path: string) => ({
				status: "added" as const,
				asset: assetSchema.parse({
					id: "asset-2",
					label: "recording-old.webm",
					originalPath: path,
				}),
				imported: true,
			}));
		const onImportRecordingPath =
			overrides?.onImportRecordingPath ??
			vi.fn(async (path: string) => ({
				status: "ready" as const,
				asset: assetSchema.parse({
					id: "asset-2",
					label: "recording-old.webm",
					originalPath: path,
				}),
				imported: true,
			}));

		render(
			<TooltipProvider>
				<MediaWorkspace
					onAddToTimeline={onAddToTimeline}
					onAddRecordingPath={onAddRecordingPath}
					onImportRecordingPath={onImportRecordingPath}
				/>
			</TooltipProvider>,
		);

		return { onAddToTimeline, onAddRecordingPath, onImportRecordingPath };
	}

	it("defaults to Project media when a project is open and switches cleanly to Recordings library", async () => {
		renderWorkspace();

		// Default scope is Project media (shows only imported asset)
		expect(screen.getByRole("heading", { level: 1, name: "Project media" })).toBeInTheDocument();
		await waitFor(() => expect(listMediaWorkspaceDir).toHaveBeenCalledTimes(1));
		expect(screen.getByText("Hero Walkthrough")).toBeInTheDocument();
		expect(screen.queryByText("recording-old.webm")).toBeNull();

		// Switch to Recordings library
		fireEvent.click(screen.getByRole("button", { name: /Recordings library/ }));
		expect(
			screen.getByRole("heading", { level: 1, name: "Recordings library" }),
		).toBeInTheDocument();
		expect(await screen.findByText("recording-old.webm")).toBeInTheDocument();
		expect(screen.getByText("recording-new.mp4")).toBeInTheDocument();

		// Search filters list
		fireEvent.change(screen.getByRole("searchbox", { name: "Search media" }), {
			target: { value: "recording-old" },
		});
		expect(screen.queryByText("recording-new.mp4")).toBeNull();
		expect(screen.getByText("recording-old.webm")).toBeInTheDocument();

		// Clear search & verify sort order toggle
		fireEvent.change(screen.getByRole("searchbox", { name: "Search media" }), {
			target: { value: "" },
		});
		const sort = screen.getByRole("combobox", { name: "Sort by recording time" });
		fireEvent.change(sort, { target: { value: "oldest" } });
		const headings = screen.getAllByRole("heading", { level: 3 }).map((el) => el.textContent);
		expect(headings).toEqual(["recording-old.webm", "recording-new.mp4"]);

		// Cancel folder switch keeps current directory
		fireEvent.click(screen.getByRole("button", { name: "Switch folder" }));
		await waitFor(() => expect(chooseMediaWorkspaceDir).toHaveBeenCalledWith("/recordings"));
		expect(listMediaWorkspaceDir).toHaveBeenCalledTimes(1);

		// Confirm folder switch loads the chosen directory
		chooseMediaWorkspaceDir.mockResolvedValueOnce("/archive");
		listMediaWorkspaceDir.mockResolvedValueOnce({
			success: true,
			directory: "/archive",
			items: [],
		});
		fireEvent.click(screen.getByRole("button", { name: "Switch folder" }));
		expect(await screen.findByText("No recordings found in this folder.")).toBeInTheDocument();
	});

	it("hides card rename in Recordings library and allows renaming & removing unplaced assets in Project media", async () => {
		renderWorkspace();

		// In Project media, Rename & Remove are available for unplaced asset
		await waitFor(() => expect(listMediaWorkspaceDir).toHaveBeenCalledTimes(1));
		expect(screen.getByText("Hero Walkthrough")).toBeInTheDocument();
		fireEvent.click(screen.getByRole("button", { name: "Rename Hero Walkthrough" }));
		const input = await screen.findByLabelText("Display name");
		fireEvent.change(input, { target: { value: "Updated Walkthrough" } });
		fireEvent.click(screen.getByRole("button", { name: "Save name" }));

		await waitFor(() => expect(saveDocument).toHaveBeenCalledTimes(1));
		const [savedDoc, opts] = saveDocument.mock.calls[0];
		expect(opts).toEqual({ history: true });
		expect(savedDoc.assets[0].label).toBe("Updated Walkthrough");
		expect(savedDoc.assets[0].originalPath).toBe("/recordings/recording-new.mp4");

		// Remove unplaced asset from project (disk file untouched)
		fireEvent.click(screen.getByRole("button", { name: "Remove from project Hero Walkthrough" }));
		await waitFor(() => expect(saveDocument).toHaveBeenCalledTimes(2));
		expect(saveDocument.mock.calls[1][0].assets).toHaveLength(0);

		// In Recordings library, NO card shows a rename pencil button
		fireEvent.click(screen.getByRole("button", { name: /Recordings library/ }));
		expect(await screen.findByText("recording-new.mp4")).toBeInTheDocument();
		expect(screen.queryByRole("button", { name: /^Rename / })).toBeNull();
	});

	it("shows #1/#2 timeline order badges and hides remove button for assets on timeline", async () => {
		const baseDoc = createEmptyDocument({ projectId: "p1", title: "Demo" });
		const asset1 = assetSchema.parse({
			id: "asset-1",
			label: "First Take",
			originalPath: "/recordings/recording-1796647618066.mp4",
		});
		const asset2 = assetSchema.parse({
			id: "asset-2",
			label: "Second Take",
			originalPath: "/recordings/recording-old.webm",
		});
		useProjectStore.setState({
			projectId: "p1",
			document: {
				...baseDoc,
				assets: [asset1, asset2],
				timeline: {
					...baseDoc.timeline,
					clips: [makeClip("c1", "asset-1", 0, 10), makeClip("c2", "asset-2", 10, 15)],
				},
			},
			saveDocument,
		});

		renderWorkspace();

		await waitFor(() => expect(listMediaWorkspaceDir).toHaveBeenCalledTimes(1));
		expect(screen.getByText("In timeline · #1")).toBeInTheDocument();
		expect(screen.getByText("In timeline · #2")).toBeInTheDocument();
		expect(screen.getByText("#1")).toBeInTheDocument();
		expect(screen.getByText("#2")).toBeInTheDocument();
		expect(screen.queryByRole("button", { name: /^Remove from project / })).toBeNull();
	});

	it("supports importing an unimported recording from Recordings library card and detail panel without adding to timeline", async () => {
		const { onImportRecordingPath, onAddToTimeline } = renderWorkspace();

		fireEvent.click(screen.getByRole("button", { name: /Recordings library/ }));
		expect(await screen.findByText("recording-old.webm")).toBeInTheDocument();

		fireEvent.click(
			screen.getByRole("button", { name: /Open source transcript for recording-old\.webm/ }),
		);

		const detailImportBtn = (
			await screen.findAllByRole("button", { name: "Import to project" })
		)[0];
		fireEvent.click(detailImportBtn);

		await waitFor(() =>
			expect(onImportRecordingPath).toHaveBeenCalledWith("/recordings/recording-old.webm", {
				normalizedPath: "/recordings/recording-old.webm",
				label: "recording-old.webm",
			}),
		);
		expect(onAddToTimeline).not.toHaveBeenCalled();
	});

	it("sets correct drag MIME types for imported vs unimported cards in Recordings library", async () => {
		renderWorkspace();

		fireEvent.click(screen.getByRole("button", { name: /Recordings library/ }));
		expect(await screen.findByText("recording-new.mp4")).toBeInTheDocument();
		const cards = document.querySelectorAll("article[draggable='true']");
		expect(cards).toHaveLength(2);

		const setDataImported = vi.fn();
		fireEvent.dragStart(cards[0], {
			dataTransfer: { setData: setDataImported, effectAllowed: "" },
		});
		expect(setDataImported).toHaveBeenCalledWith(ASSET_MIME, "asset-1");

		const setDataUnimported = vi.fn();
		fireEvent.dragStart(cards[1], {
			dataTransfer: { setData: setDataUnimported, effectAllowed: "" },
		});
		expect(setDataUnimported).toHaveBeenCalledWith(
			RECORDING_PATH_MIME,
			"/recordings/recording-old.webm",
		);
	});

	it("shows clear error state when the browsed directory is missing", async () => {
		listMediaWorkspaceDir.mockResolvedValueOnce({
			success: false,
			directory: "/deleted",
			reason: "not_found",
			message: "ENOENT",
		});

		renderWorkspace();
		fireEvent.click(screen.getByRole("button", { name: /Recordings library/ }));
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"This folder no longer exists or was moved.",
		);
	});

	it("falls back to Recordings library without an open project and prompts before adding to timeline", async () => {
		useProjectStore.setState({ projectId: null, document: null });
		const { onAddRecordingPath } = renderWorkspace();

		expect(await screen.findByText("recording-new.mp4")).toBeInTheDocument();
		fireEvent.click(screen.getByRole("button", { name: "Add to timeline recording-new.mp4" }));

		expect(onAddRecordingPath).not.toHaveBeenCalled();
		expect(toastMocks.error).toHaveBeenCalledWith(
			"Open a project first before importing or adding media.",
		);
	});
});
