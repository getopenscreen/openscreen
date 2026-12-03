// @vitest-environment jsdom
// The "Made with OpenScreen" credit: off until the user turns it on, remembered once they do,
// and added to the scene of that export only. Then the done panel's share button.
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => ({
	toast: { success: vi.fn(), error: vi.fn() },
}));

vi.mock("@/native", () => ({
	exportMultiNative: vi.fn(async () => ({ videoDurationS: 10, wallS: 2 })),
	exportGifNative: vi.fn(async () => ({ videoDurationS: 10, wallS: 2 })),
	useIsCpuCompositor: () => false,
}));

vi.mock("@/native/sceneDescription", () => ({
	buildSceneDescription: vi.fn(() => ({ speedRegions: [] })),
	resolveVisibleClips: (doc: AxcutDocument) => doc.timeline.clips,
}));

import { I18nProvider } from "@/contexts/I18nContext";
import { type AxcutDocument, axcutSchemaVersion } from "@/lib/ai-edition/schema";
import { MADE_WITH_CREDIT_ID } from "@/lib/exporter/madeWithCredit";
import { loadUserPreferences } from "@/lib/userPreferences";
import { exportMultiNative } from "@/native";
import { buildSceneDescription } from "@/native/sceneDescription";
import { ExportDialog } from "./ExportDialog";

type ElectronAPI = Window["electronAPI"];

const noop = () => undefined;

const DOC: AxcutDocument = {
	schemaVersion: axcutSchemaVersion,
	project: {
		id: "proj_1",
		title: "Params",
		createdAt: "2026-09-25T10:00:00Z",
		updatedAt: "2026-09-25T10:00:00Z",
		primaryAssetId: "a1",
	},
	assets: [
		{
			id: "a1",
			kind: "video",
			label: "asset",
			originalPath: "/tmp/a.mp4",
			cameraTrack: null,
			video: { codec: "h264", width: 1920, height: 1080, fps: 60 },
		},
	],
	transcript: null,
	transcripts: [],
	timeline: {
		clips: [
			{
				id: "c1",
				assetId: "a1",
				sourceStartSec: 0,
				sourceEndSec: 10,
				timelineStartSec: 0,
				timelineEndSec: 10,
				wordRefs: [],
				origin: "user",
				reason: "",
			},
		],
		gaps: [],
		trimRanges: [],
		muteRanges: [],
		speedRanges: [],
		captionRanges: [],
	},
	annotations: [],
	zoomRanges: [],
	audioTracks: [],
	// A fixed format, so the 1080p tier is exactly 1920x1080 (Auto adds its padding border).
	legacyEditor: { aspectRatio: "16:9" },
};

function renderDialog() {
	render(
		<I18nProvider>
			<ExportDialog open={true} onClose={noop} document={DOC} />
		</I18nProvider>,
	);
}

/** Exports an MP4 and hands back the ids of the annotations its scene was built with. */
async function exportedAnnotationIds() {
	fireEvent.click(screen.getByRole("button", { name: /export mp4/i }));
	await waitFor(() => expect(exportMultiNative).toHaveBeenCalled());
	await screen.findByTestId("export-show-in-folder");
	const built = vi.mocked(buildSceneDescription).mock.calls.at(-1)?.[0] as AxcutDocument;
	return built.annotations.map((a) => a.id);
}

describe("ExportDialog Made with OpenScreen credit", () => {
	let openExternalUrl: ReturnType<typeof vi.fn>;

	beforeEach(() => {
		localStorage.clear();
		openExternalUrl = vi.fn(async () => ({ success: true }));
		window.electronAPI = {
			pickExportSavePath: vi.fn(async () => ({ path: "/tmp/out.mp4" })),
			onNativeExportProgress: vi.fn(() => noop),
			openExternalUrl,
		} as unknown as ElectronAPI;
	});

	afterEach(() => {
		cleanup();
		vi.clearAllMocks();
	});

	it("exports without the credit by default, and offers no share on X then", async () => {
		renderDialog();
		expect(await exportedAnnotationIds()).toEqual([]);
		expect(screen.queryByTestId("export-share-x")).not.toBeInTheDocument();
	});

	it("adds the credit to the export, not to the project, once turned on, and remembers it", async () => {
		renderDialog();
		const toggle = screen.getByRole("button", { name: /made with openscreen/i });
		expect(toggle).toHaveAttribute("aria-pressed", "false");
		fireEvent.click(toggle);
		expect(loadUserPreferences().exportCredit).toBe(true);
		expect(await exportedAnnotationIds()).toEqual([MADE_WITH_CREDIT_ID]);
		expect(DOC.annotations).toEqual([]);
	});

	it("opens X's composer with the credit link from the done panel", async () => {
		renderDialog();
		fireEvent.click(screen.getByRole("button", { name: /made with openscreen/i }));
		await exportedAnnotationIds();
		fireEvent.click(screen.getByTestId("export-share-x"));
		expect(openExternalUrl).toHaveBeenCalledTimes(1);
		const url = new URL(openExternalUrl.mock.calls[0][0] as string);
		expect(url.origin).toBe("https://x.com");
		expect(url.searchParams.get("text")).toContain("ref=made-with");
	});
});
