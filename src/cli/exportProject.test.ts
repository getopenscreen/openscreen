import { describe, expect, it, vi } from "vitest";
import {
	normalizeProjectEditor,
	PROJECT_VERSION,
	type ProjectEditorState,
	validateProjectData,
} from "@/components/video-editor/projectPersistence";
import { migrateProjectDataToAxcutDocument } from "@/lib/ai-edition/document/migrate";
import { isAxcutDocumentFile } from "@/lib/ai-edition/schema";
import { getEditorSettings } from "@/lib/ai-edition/store/editorSettings";
import { buildSceneDescription } from "@/native/sceneDescription";
import { legacyProjectEditor, loadDocumentProject, type VideoProbe } from "./exportProject";

const SCREEN = "/recordings/screen.mp4";
const CAMERA = "/recordings/camera.mp4";

const v2Project = (editor: Record<string, unknown> = {}) => ({
	version: PROJECT_VERSION,
	media: { screenVideoPath: SCREEN },
	editor,
});

/**
 * A project file as the editor writes it: the AxcutDocument itself, JSON round-tripped, its
 * primary asset carrying the dimensions and duration the editor probed on import, and `settings`
 * written straight into `legacyEditor`, where the editor keeps them.
 */
function savedDocument(settings: Record<string, unknown> = {}, schemaVersion?: number) {
	const migrated = migrateProjectDataToAxcutDocument({
		...v2Project(),
		editor: normalizeProjectEditor({}),
	});
	const doc = { ...migrated, legacyEditor: { ...migrated.legacyEditor, ...settings } };
	const assets = doc.assets.map((asset) => ({
		...asset,
		durationSec: 12,
		video: { codec: "h264", fps: 60, width: 1920, height: 1080 },
	}));
	const raw = JSON.parse(JSON.stringify({ ...doc, assets })) as Record<string, unknown>;
	if (schemaVersion !== undefined) raw.schemaVersion = schemaVersion;
	return raw;
}

const noProbe: VideoProbe = () =>
	Promise.reject(new Error("probed a video the document describes"));

describe("the project file shapes the CLI export reads", () => {
	it("tells a saved document from a legacy v2 project", () => {
		expect(isAxcutDocumentFile(savedDocument())).toBe(true);
		expect(isAxcutDocumentFile(v2Project())).toBe(false);
		// The v2 validator is what rejected every document before: it must stay out of their way.
		expect(validateProjectData(savedDocument())).toBe(false);
		expect(validateProjectData(v2Project())).toBe(true);
		expect(isAxcutDocumentFile(null)).toBe(false);
		expect(isAxcutDocumentFile({ schemaVersion: 8 })).toBe(false);
	});
});

describe("legacyProjectEditor", () => {
	it("keeps the render settings the normalizer does not know", () => {
		const editor = {
			cursorModel3d: true,
			cursorClickSound: true,
			cursorShow: false,
			webcamBackgroundMode: "blur",
			webcamBlurIntensity: 0.8,
			audioGainDb: 6,
		};
		const document = migrateProjectDataToAxcutDocument({
			...v2Project(),
			editor: legacyProjectEditor(editor as Partial<ProjectEditorState>),
		});
		const settings = getEditorSettings(document);
		expect(settings.cursor.model3d).toBe(true);
		expect(settings.cursor.clickSound).toBe(true);
		expect(settings.cursorShow).toBe(false);
		expect(settings.webcamBackgroundMode).toBe("blur");
		expect(settings.audioGainDb).toBe(6);
		expect(document.legacyEditor).toMatchObject(editor);
	});

	it("still normalizes the keys it knows", () => {
		expect(legacyProjectEditor({ aspectRatio: "nope" as never }).aspectRatio).toBe(
			normalizeProjectEditor({}).aspectRatio,
		);
	});
});

describe("loadDocumentProject", () => {
	function savedCameraProject(dimensions: { width?: number; height?: number } = {}) {
		const raw = savedDocument({
			webcamSizePreset: 25,
			webcamMaskShape: "rectangle",
			aspectRatio: "16:9",
		});
		const assets = raw.assets as Record<string, unknown>[];
		assets[0].cameraTrack = {
			sourcePath: CAMERA,
			startMs: 0,
			offsetMs: 0,
			visible: true,
			...dimensions,
		};
		return raw;
	}

	it("matches preview PiP framing when only the camera metadata needs probing", async () => {
		const dimensions = { width: 1920, height: 1080 };
		const probe = vi.fn<VideoProbe>().mockResolvedValue({ ...dimensions, durationMs: 12000 });
		const cli = await loadDocumentProject(savedCameraProject(), probe);
		const preview = await loadDocumentProject(savedCameraProject(dimensions), noProbe);
		const cliScene = buildSceneDescription(cli.document);
		const previewScene = buildSceneDescription(preview.document);
		const rect = previewScene.layout.webcamRect!;
		expect(Math.round(rect.width * previewScene.output.width)).toBe(270);
		expect(Math.round(rect.height * previewScene.output.height)).toBe(152);
		expect(cliScene.layout.webcamRect).toEqual(rect);
		expect(probe.mock.calls).toEqual([[CAMERA]]);
	});

	it("preserves saved camera dimensions without probing", async () => {
		const dimensions = { width: 640, height: 480 };
		const probe = vi.fn<VideoProbe>();
		const project = await loadDocumentProject(savedCameraProject(dimensions), probe);
		expect(project.document.assets[0]?.cameraTrack).toMatchObject(dimensions);
		expect(probe).not.toHaveBeenCalled();
	});

	it.each([
		"unreadable",
		"empty",
	])("retains the fallback when camera metadata is %s", async (failure) => {
		const probe = vi.fn<VideoProbe>();
		if (failure === "unreadable") probe.mockRejectedValue(new Error("Cannot read camera"));
		else probe.mockResolvedValue({ width: 0, height: 0, durationMs: 0 });
		const project = await loadDocumentProject(savedCameraProject(), probe);
		expect(project.document.assets[0]?.cameraTrack?.width).toBeUndefined();
		expect(project.document.assets[0]?.cameraTrack?.height).toBeUndefined();
		expect(probe.mock.calls).toEqual([[CAMERA]]);
	});

	it("reads the media, length and size off the document without probing", async () => {
		const project = await loadDocumentProject(savedDocument(), noProbe);
		expect(project.screenVideoPath).toBe(SCREEN);
		expect(project.durationMs).toBe(12_000);
		expect(project.sourceDims).toEqual({ width: 1920, height: 1080 });
		expect(project.document.assets[0]?.originalPath).toBe(SCREEN);
	});

	it("preserves the saved geometry of an undersized Arabic annotation", async () => {
		const annotation = {
			id: "arabic",
			startMs: 0,
			endMs: 1000,
			type: "text",
			content: "????????? OpenScreen!",
			space: "frame",
			position: { x: 40, y: 30 },
			size: { width: 4, height: 2 },
			style: { fontSize: 64 },
			zIndex: 0,
		};
		const raw = savedDocument();
		raw.annotations = [annotation];
		const project = await loadDocumentProject(raw, noProbe);
		expect(project.document.annotations[0]).toMatchObject(annotation);
	});

	it("keeps what the editor saved, the frame included", async () => {
		const project = await loadDocumentProject(
			savedDocument({ frame: "phone", padding: 30, exportFormat: "gif", exportQuality: "source" }),
			noProbe,
		);
		expect(project.document.legacyEditor).toMatchObject({ frame: "phone", padding: 30 });
		expect(project.editor).toMatchObject({ exportFormat: "gif", exportQuality: "source" });
	});

	it("upgrades an older schemaVersion the way the editor does on open", async () => {
		const raw = savedDocument({}, 7);
		delete (raw.legacyEditor as Record<string, unknown>).aspectRatio;
		const project = await loadDocumentProject(raw, noProbe);
		expect(project.document.schemaVersion).toBe(9);
		expect(project.document.legacyEditor?.aspectRatio).toBe("16:9");
	});

	it("probes the recording only when the document lacks its size or length", async () => {
		const raw = savedDocument();
		const assets = raw.assets as Record<string, unknown>[];
		raw.assets = assets.map(({ video: _video, ...asset }) => asset);
		const probe = vi
			.fn<VideoProbe>()
			.mockResolvedValue({ width: 1280, height: 720, durationMs: 4000 });
		const project = await loadDocumentProject(raw, probe);
		expect(probe).toHaveBeenCalledWith(SCREEN);
		expect(project.sourceDims).toEqual({ width: 1280, height: 720 });
		expect(project.durationMs).toBe(4000);
	});

	it("refuses a document with no media, and one that does not validate", async () => {
		await expect(loadDocumentProject({ ...savedDocument(), assets: [] }, noProbe)).rejects.toThrow(
			"does not reference any recorded media",
		);
		await expect(
			loadDocumentProject({ ...savedDocument(), project: null }, noProbe),
		).rejects.toThrow();
	});
});
