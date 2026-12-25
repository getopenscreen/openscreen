// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { toast } from "sonner";
import type { ContextMenuActionItem } from "@/components/ui/context-menu";
import {
	copyPathWithFeedback,
	copyProjectPathWithFeedback,
	getFileActionSupport,
	projectFileEntries,
	revealFileWithFeedback,
	revealFolderLabelKey,
	revealProjectWithFeedback,
	saveRawCopyWithFeedback,
	sourceFileEntries,
} from "./contextMenuActions";

const t = (key: string) => key;

type Api = NonNullable<Window["electronAPI"]>;
const setApi = (api: Partial<Api>) => {
	(window as unknown as { electronAPI?: Partial<Api> }).electronAPI = api;
};
const ids = (entries: unknown[]) =>
	entries.filter(Boolean).map((entry) => (entry as ContextMenuActionItem).id);

beforeEach(() => {
	vi.mocked(toast.success).mockClear();
	vi.mocked(toast.error).mockClear();
});

afterEach(() => {
	(window as unknown as { electronAPI?: unknown }).electronAPI = undefined;
});

describe("revealFolderLabelKey", () => {
	it("names the file manager of the platform", () => {
		expect(revealFolderLabelKey("win32")).toBe("contextMenu.showInExplorer");
		expect(revealFolderLabelKey("darwin")).toBe("contextMenu.revealInFinder");
		expect(revealFolderLabelKey("linux")).toBe("contextMenu.showInFolder");
	});
});

describe("getFileActionSupport", () => {
	it("offers nothing without the bridge", () => {
		expect(getFileActionSupport()).toEqual({
			reveal: false,
			revealProject: false,
			projectPath: false,
			rawCopy: false,
		});
	});
});

describe("revealFileWithFeedback", () => {
	it("stays quiet when the file was shown", async () => {
		const revealInFolder = vi.fn().mockResolvedValue({ success: true });
		setApi({ revealInFolder });
		await revealFileWithFeedback("/rec/a.mp4", t);
		expect(revealInFolder).toHaveBeenCalledWith("/rec/a.mp4");
		expect(toast.error).not.toHaveBeenCalled();
	});

	it("reports a refusal and a rejection", async () => {
		setApi({ revealInFolder: vi.fn().mockResolvedValue({ success: false }) });
		await revealFileWithFeedback("/rec/a.mp4", t);
		setApi({ revealInFolder: vi.fn().mockRejectedValue(new Error("x")) });
		await revealFileWithFeedback("/rec/a.mp4", t);
		expect(toast.error).toHaveBeenCalledTimes(2);
		expect(toast.error).toHaveBeenCalledWith("contextMenu.revealFailed");
	});
});

describe("revealProjectWithFeedback", () => {
	it("reports a project that has no file", async () => {
		setApi({ revealProjectInFolder: vi.fn().mockResolvedValue({ success: false }) });
		await revealProjectWithFeedback("proj_1", t);
		expect(toast.error).toHaveBeenCalledWith("contextMenu.revealFailed");
	});
});

describe("copyPathWithFeedback", () => {
	it("copies through the bridge when there is one", async () => {
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		setApi({ copyToClipboard });
		await copyPathWithFeedback("/rec/a.mp4", t);
		expect(copyToClipboard).toHaveBeenCalledWith("/rec/a.mp4");
		expect(toast.success).toHaveBeenCalledWith("contextMenu.pathCopied");
	});

	it("reports a failed copy", async () => {
		setApi({ copyToClipboard: vi.fn().mockRejectedValue(new Error("denied")) });
		await copyPathWithFeedback("/rec/a.mp4", t);
		expect(toast.error).toHaveBeenCalledWith("contextMenu.copyFailed");
	});
});

describe("copyProjectPathWithFeedback", () => {
	it("copies the project file's path", async () => {
		const copyToClipboard = vi.fn().mockResolvedValue(undefined);
		setApi({
			copyToClipboard,
			getProjectFilePath: vi
				.fn()
				.mockResolvedValue({ success: true, path: "/p/proj_1.openscreen" }),
		});
		await copyProjectPathWithFeedback("proj_1", t);
		expect(copyToClipboard).toHaveBeenCalledWith("/p/proj_1.openscreen");
	});

	it("reports a project with no file", async () => {
		setApi({ getProjectFilePath: vi.fn().mockResolvedValue({ success: false }) });
		await copyProjectPathWithFeedback("proj_1", t);
		expect(toast.error).toHaveBeenCalledWith("contextMenu.copyFailed");
	});
});

describe("saveRawCopyWithFeedback", () => {
	it("says nothing when the user cancels the dialog", async () => {
		setApi({ saveRawCopy: vi.fn().mockResolvedValue({ success: false, canceled: true }) });
		await saveRawCopyWithFeedback("/rec/a.mp4", t);
		expect(toast.success).not.toHaveBeenCalled();
		expect(toast.error).not.toHaveBeenCalled();
	});

	it("offers to show the saved copy", async () => {
		const revealInFolder = vi.fn().mockResolvedValue({ success: true });
		setApi({
			revealInFolder,
			saveRawCopy: vi.fn().mockResolvedValue({ success: true, path: "/out/a.mp4" }),
		});
		await saveRawCopyWithFeedback("/rec/a.mp4", t);
		const [message, options] = vi.mocked(toast.success).mock.calls[0];
		expect(message).toBe("contextMenu.rawCopySaved");
		(options as unknown as { action: { onClick: () => void } }).action.onClick();
		expect(revealInFolder).toHaveBeenCalledWith("/out/a.mp4");
	});

	it("reports a failed copy", async () => {
		setApi({ saveRawCopy: vi.fn().mockResolvedValue({ success: false, error: "no" }) });
		await saveRawCopyWithFeedback("/rec/a.mp4", t);
		expect(toast.error).toHaveBeenCalledWith("contextMenu.rawCopyFailed");
	});
});

describe("sourceFileEntries", () => {
	const fullApi = {
		revealInFolder: vi.fn(),
		saveRawCopy: vi.fn(),
	};

	it("offers every action for a recording with a webcam track", () => {
		setApi(fullApi);
		const entries = sourceFileEntries({
			filePath: "/rec/a.mp4",
			webcamPath: "/rec/a-webcam.webm",
			t,
		});
		expect(ids(entries)).toEqual(["reveal-source", "reveal-webcam", "copy-path", "save-raw-copy"]);
	});

	it("leaves out the webcam entry when there is no webcam track", () => {
		setApi(fullApi);
		expect(ids(sourceFileEntries({ filePath: "/rec/a.mp4", t }))).toEqual([
			"reveal-source",
			"copy-path",
			"save-raw-copy",
		]);
	});

	it("leaves out what the window cannot do", () => {
		setApi({ revealInFolder: vi.fn() });
		expect(ids(sourceFileEntries({ filePath: "/rec/a.mp4", t }))).toEqual([
			"reveal-source",
			"copy-path",
		]);
		setApi({});
		expect(ids(sourceFileEntries({ filePath: "/rec/a.mp4", t }))).toEqual(["copy-path"]);
	});

	it("offers nothing for a file with no path", () => {
		setApi(fullApi);
		expect(ids(sourceFileEntries({ filePath: "", t }))).toEqual([]);
		expect(ids(sourceFileEntries({ filePath: null, t }))).toEqual([]);
	});

	it("can hold back the raw copy", () => {
		setApi(fullApi);
		expect(ids(sourceFileEntries({ filePath: "/rec/a.mp4", allowRawCopy: false, t }))).toEqual([
			"reveal-source",
			"copy-path",
		]);
	});
});

describe("projectFileEntries", () => {
	it("offers the project file's actions when there is a project and a bridge", () => {
		setApi({ revealProjectInFolder: vi.fn(), getProjectFilePath: vi.fn() });
		expect(ids(projectFileEntries("proj_1", t))).toEqual(["reveal-project", "copy-project-path"]);
		expect(ids(projectFileEntries(null, t))).toEqual([]);
		setApi({});
		expect(ids(projectFileEntries("proj_1", t))).toEqual([]);
	});
});
