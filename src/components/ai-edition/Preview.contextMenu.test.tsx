// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/contexts/I18nContext", () => ({
	useScopedT: () => (key: string) => key,
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() } }));
vi.mock("@/utils/platformUtils", () => ({ getPlatform: () => "linux" }));
vi.mock("@/native/client", () => ({
	nativeBridgeClient: { aiEdition: {} },
}));
vi.mock("./PreviewCanvas", () => ({
	PreviewCanvas: () => <div data-testid="preview-canvas" />,
}));

import { type AxcutClip, assetSchema, createEmptyDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { Preview } from "./Preview";
import type { VideoSource } from "./VirtualPreview";

function setBridge(bridge: Record<string, unknown> | undefined) {
	(window as unknown as { electronAPI?: unknown }).electronAPI = bridge;
}

const initialStoreState = useProjectStore.getState();

const asset1 = assetSchema.parse({
	id: "asset-1",
	label: "take1",
	originalPath: "/rec/take1.mp4",
});
const asset2 = assetSchema.parse({
	id: "asset-2",
	label: "take2",
	originalPath: "/rec/take2.mp4",
	cameraTrack: { sourcePath: "/rec/take2-webcam.webm" },
});

const clips: AxcutClip[] = [
	{
		id: "clip-1",
		assetId: "asset-1",
		sourceStartSec: 0,
		sourceEndSec: 5,
		timelineStartSec: 0,
		timelineEndSec: 5,
		wordRefs: [],
		origin: "user",
		reason: "",
	},
	{
		id: "clip-2",
		assetId: "asset-2",
		sourceStartSec: 0,
		sourceEndSec: 5,
		timelineStartSec: 5,
		timelineEndSec: 10,
		wordRefs: [],
		origin: "user",
		reason: "",
	},
];

const videoSources: VideoSource[] = [
	{ id: "asset-1", src: "file:///rec/take1.mp4", label: "take1" },
	{ id: "asset-2", src: "file:///rec/take2.mp4", label: "take2" },
];

function seedStore(currentTimeSec: number) {
	const document = createEmptyDocument({ projectId: "proj_demo", title: "Demo" });
	useProjectStore.setState({
		projectId: "proj_demo",
		currentTimeSec,
		document: { ...document, assets: [asset1, asset2] },
	});
}

function renderPreview(overrides?: {
	hasProject?: boolean;
	hasAsset?: boolean;
	playing?: boolean;
	onTogglePlay?: () => void;
	playShortcut?: string;
	playAriaShortcut?: string;
}) {
	return render(
		<Preview
			hasProject={overrides?.hasProject ?? true}
			hasAsset={overrides?.hasAsset ?? true}
			videoSources={videoSources}
			clips={clips}
			seekTarget={null}
			onTimeChange={vi.fn()}
			onSeek={vi.fn()}
			onLoadedMetadata={vi.fn()}
			onVideoElement={vi.fn()}
			playing={overrides?.playing ?? false}
			onTogglePlay={overrides?.onTogglePlay}
			playShortcut={overrides?.playShortcut}
			playAriaShortcut={overrides?.playAriaShortcut}
		/>,
	);
}

describe("Preview context menu", () => {
	let revealInFolder: ReturnType<typeof vi.fn>;
	let revealProjectInFolder: ReturnType<typeof vi.fn>;
	let getProjectFilePath: ReturnType<typeof vi.fn>;
	let saveRawCopy: ReturnType<typeof vi.fn>;

	beforeEach(() => {
		revealInFolder = vi.fn(async () => ({ success: true }));
		revealProjectInFolder = vi.fn(async () => ({ success: true }));
		getProjectFilePath = vi.fn(async () => ({
			success: true,
			path: "/projects/proj_demo.openscreen",
		}));
		saveRawCopy = vi.fn(async () => ({ success: true, canceled: true }));
		setBridge({
			revealInFolder,
			revealProjectInFolder,
			getProjectFilePath,
			saveRawCopy,
		});
	});

	afterEach(() => {
		cleanup();
		setBridge(undefined);
		useProjectStore.setState(initialStoreState, true);
	});

	it("opens menu for the clip under the playhead and hides webcam action when absent", () => {
		seedStore(1);
		const onTogglePlay = vi.fn();
		renderPreview({ playing: false, onTogglePlay });

		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 120, clientY: 80 });

		expect(screen.getByRole("menu")).toBeInTheDocument();
		expect(screen.getByRole("menuitem", { name: "contextMenu.play" })).toBeInTheDocument();
		expect(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" })).toBeInTheDocument();
		expect(screen.getByRole("menuitem", { name: "contextMenu.copyFilePath" })).toBeInTheDocument();
		expect(screen.getByRole("menuitem", { name: "contextMenu.saveRawCopy" })).toBeInTheDocument();
		expect(
			screen.getByRole("menuitem", { name: "contextMenu.showProjectInFolder" }),
		).toBeInTheDocument();
		expect(
			screen.getByRole("menuitem", { name: "contextMenu.copyProjectPath" }),
		).toBeInTheDocument();
		expect(
			screen.queryByRole("menuitem", { name: "contextMenu.showWebcamInFolder" }),
		).not.toBeInTheDocument();

		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.play" }));
		expect(onTogglePlay).toHaveBeenCalledTimes(1);

		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 120, clientY: 80 });
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/take1.mp4");

		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 120, clientY: 80 });
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showProjectInFolder" }));
		expect(revealProjectInFolder).toHaveBeenCalledWith("proj_demo");
	});

	it("shows pause label while playing and exposes webcam track for the active clip", () => {
		seedStore(7);
		renderPreview({ playing: true, onTogglePlay: vi.fn() });

		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 140, clientY: 90 });

		expect(screen.getByRole("menuitem", { name: "contextMenu.pause" })).toBeInTheDocument();
		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showWebcamInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/take2-webcam.webm");
	});

	it("does not open a menu when there is no project or no asset", () => {
		seedStore(1);
		renderPreview({ hasAsset: false, onTogglePlay: vi.fn() });
		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 100, clientY: 100 });
		expect(screen.queryByRole("menu")).not.toBeInTheDocument();

		cleanup();
		renderPreview({ hasProject: false, onTogglePlay: vi.fn() });
		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 100, clientY: 100 });
		expect(screen.queryByRole("menu")).not.toBeInTheDocument();
	});

	it("targets the last clip at the exact end of the timeline and shows playShortcut", () => {
		seedStore(10);
		renderPreview({
			playing: false,
			onTogglePlay: vi.fn(),
			playShortcut: "Space",
			playAriaShortcut: "Space",
		});
		fireEvent.contextMenu(screen.getByTestId("preview"), { clientX: 120, clientY: 80 });

		const playItem = screen.getByRole("menuitem", { name: "contextMenu.play" });
		expect(playItem).toHaveAttribute("aria-keyshortcuts", "Space");
		expect(playItem.querySelector("kbd")).toHaveTextContent("Space");

		fireEvent.click(screen.getByRole("menuitem", { name: "contextMenu.showInFolder" }));
		expect(revealInFolder).toHaveBeenCalledWith("/rec/take2.mp4");
	});
});
