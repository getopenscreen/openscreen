// @vitest-environment jsdom
// The right-click menu of a card in the media list: put it on the timeline, or get at its files.
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// An echoing translator: the assertions read against keys, not prose that drifts with copy edits.
vi.mock("@/contexts/I18nContext", () => ({
	useI18n: () => ({ locale: "en", setLocale: vi.fn() }),
	useScopedT: () => (key: string) => key,
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() } }));
vi.mock("@/utils/platformUtils", () => ({ getPlatform: () => "linux" }));
vi.mock("@/lib/ai-edition/store/transcriptionStore", async (importOriginal) => {
	const actual = await importOriginal<typeof import("@/lib/ai-edition/store/transcriptionStore")>();
	return {
		...actual,
		useAssetTranscriptions: () => ({}),
		useTranscriptionStore: (select: (state: { request: unknown }) => unknown) =>
			select({ request: vi.fn() }),
	};
});

import { TooltipProvider } from "@/components/ui/tooltip";
import { assetSchema, createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { MediaStage } from "./MediaStage";

class StubResizeObserver {
	observe = vi.fn();
	unobserve = vi.fn();
	disconnect = vi.fn();
}

function setBridge(bridge: Record<string, unknown> | undefined) {
	(window as unknown as { electronAPI?: unknown }).electronAPI = bridge;
}

function setAssets(assets: unknown[]) {
	const document = createEmptyDocument({ projectId: "p", title: "t" });
	useProjectStore.setState({
		projectId: "p",
		document: { ...document, assets: assets as typeof document.assets },
	});
}

const screenOnly = assetSchema.parse({
	id: "asset-1",
	label: "take",
	originalPath: "/rec/take.mp4",
});
const withCamera = assetSchema.parse({
	id: "asset-2",
	label: "talk",
	originalPath: "/rec/talk.mp4",
	cameraTrack: { sourcePath: "/rec/talk-webcam.webm" },
});

function renderStage() {
	const onAddToTimeline = vi.fn(async () => undefined);
	render(
		<TooltipProvider>
			<MediaStage onAddToTimeline={onAddToTimeline} />
		</TooltipProvider>,
	);
	return { onAddToTimeline };
}

beforeEach(() => {
	vi.stubGlobal("ResizeObserver", StubResizeObserver);
});

afterEach(() => {
	cleanup();
	vi.unstubAllGlobals();
	setBridge(undefined);
	useProjectStore.setState({ document: null });
});

describe("MediaStage right-click menu", () => {
	it("puts the card on the timeline", async () => {
		setBridge({});
		setAssets([screenOnly]);
		const { onAddToTimeline } = renderStage();
		fireEvent.contextMenu(await screen.findByRole("button", { name: /take/ }));

		fireEvent.click(screen.getByRole("menuitem", { name: "mediaStage.addToTimeline" }));
		await vi.waitFor(() => expect(onAddToTimeline).toHaveBeenCalledWith("asset-1"));
	});

	it("shows the file, and the webcam track only when the recording has one", async () => {
		const revealInFolder = vi.fn().mockResolvedValue({ success: true });
		setBridge({ revealInFolder });
		setAssets([screenOnly, withCamera]);
		renderStage();

		fireEvent.contextMenu(await screen.findByRole("button", { name: /take/ }));
		expect(screen.queryByRole("menuitem", { name: "contextMenu.showWebcamInFolder" })).toBeNull();
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/take.mp4");

		fireEvent.contextMenu(screen.getByRole("button", { name: /talk/ }));
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showWebcamInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/talk-webcam.webm");
	});

	it("copies the path and saves a raw copy through the bridge", async () => {
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		const saveRawCopy = vi.fn().mockResolvedValue({ success: false, canceled: true });
		setBridge({ copyToClipboard, saveRawCopy });
		setAssets([screenOnly]);
		renderStage();

		fireEvent.contextMenu(await screen.findByRole("button", { name: /take/ }));
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.copyFilePath" }));
		expect(copyToClipboard).toHaveBeenCalledWith("/rec/take.mp4");

		fireEvent.contextMenu(screen.getByRole("button", { name: /take/ }));
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.saveRawCopy" }));
		expect(saveRawCopy).toHaveBeenCalledWith("/rec/take.mp4");
	});

	it("leaves out what the window cannot do", async () => {
		setBridge({});
		setAssets([screenOnly]);
		renderStage();
		fireEvent.contextMenu(await screen.findByRole("button", { name: /take/ }));

		expect(screen.queryByRole("menuitem", { name: "contextMenu.showInFolder" })).toBeNull();
		expect(screen.queryByRole("menuitem", { name: "contextMenu.saveRawCopy" })).toBeNull();
		expect(screen.getByRole("menuitem", { name: "contextMenu.copyFilePath" })).toBeInTheDocument();
	});
});
