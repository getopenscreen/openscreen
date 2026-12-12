import { describe, expect, it } from "vitest";
import { assetSchema, clipSchema, createEmptyDocument } from "@/lib/ai-edition/schema";
import {
	buildHandoffTask,
	includesFileDelivery,
	projectCapabilities,
	projectFileBasename,
} from "./buildHandoffTask";
import { getHandoffCopy } from "./handoffCopy";

function sampleDocument(options?: { withWebcam?: boolean; vocabulary?: string }) {
	const base = createEmptyDocument({ projectId: "proj_demo_1", title: "MCP 演示工程" });
	const asset = assetSchema.parse({
		id: "asset_1",
		label: "01_核心讲解",
		originalPath: "/Users/test/Library/Application Support/openscreen/recordings/rec-1.mp4",
		durationSec: 64,
		cameraTrack: options?.withWebcam
			? {
					sourcePath: "/Users/test/Library/Application Support/openscreen/recordings/cam-1.mp4",
					visible: true,
				}
			: null,
	});
	const clip = clipSchema.parse({
		id: "clip_1",
		assetId: asset.id,
		sourceStartSec: 0,
		sourceEndSec: 64,
		timelineStartSec: 0,
		timelineEndSec: 64,
		origin: "user",
	});
	return {
		...base,
		project: {
			...base.project,
			...(options?.vocabulary ? { vocabulary: options.vocabulary } : {}),
		},
		assets: [asset],
		timeline: { ...base.timeline, clips: [clip] },
		transcripts: [
			{
				assetId: asset.id,
				language: "zh",
				segments: [],
				words: [],
			},
		],
	};
}

describe("buildHandoffTask", () => {
	it("returns null when both goal and actions are empty", () => {
		const doc = sampleDocument();
		expect(
			buildHandoffTask(
				doc,
				{
					goal: "   ",
					actions: [],
					outputDirectory: null,
					projectPath: "/tmp/proj_demo_1.openscreen",
				},
				getHandoffCopy("zh-CN"),
			),
		).toBeNull();
	});

	it("routes by projectId and read-only .openscreen path without listing raw recording paths", () => {
		const doc = sampleDocument({ vocabulary: "OpenScreen, Codex, Antigravity" });
		const projectPath =
			"/Users/test/Library/Application Support/openscreen/projects/proj_demo_1.openscreen";
		const task = buildHandoffTask(
			doc,
			{
				goal: "剪掉口误并保留结果",
				actions: ["trim", "captions", "chapterBar"],
				outputDirectory: null,
				projectPath,
			},
			getHandoffCopy("zh-CN"),
		);
		expect(task).not.toBeNull();
		expect(task).toContain("proj_demo_1");
		expect(task).toContain(projectPath);
		expect(task).toContain("切勿直接改写该文件");
		expect(task).toContain("OpenScreen, Codex, Antigravity");
		expect(task).toContain("addEffect");
		expect(task).toContain("ctx.time");
		expect(task).toContain("insetY");
		expect(task).toContain("createCheckpoint");
		expect(task).toContain("getContactSheet");
		expect(task).not.toContain("/recordings/rec-1.mp4");
		expect(task).not.toContain("交付目录");
	});

	it("filters out camera layout action when the project has no webcam track", () => {
		const withoutCam = sampleDocument({ withWebcam: false });
		const taskNoCam = buildHandoffTask(
			withoutCam,
			{ goal: "", actions: ["layout"], outputDirectory: null, projectPath: "/tmp/p.openscreen" },
			getHandoffCopy("en"),
		);
		expect(taskNoCam).toBeNull();

		const withCam = sampleDocument({ withWebcam: true });
		const taskWithCam = buildHandoffTask(
			withCam,
			{ goal: "", actions: ["layout"], outputDirectory: null, projectPath: "/tmp/p.openscreen" },
			getHandoffCopy("en"),
		);
		expect(taskWithCam).toContain("addLayoutChange");
	});

	it("includes delivery section only for translate or export actions and adds audio report check for audio", () => {
		const doc = sampleDocument();
		expect(includesFileDelivery(["trim", "chapterBar"])).toBe(false);
		expect(includesFileDelivery(["translate"])).toBe(true);
		expect(includesFileDelivery(["export"])).toBe(true);

		const withoutFolder = buildHandoffTask(
			doc,
			{
				goal: "",
				actions: ["audio", "export"],
				outputDirectory: null,
				projectPath: "/tmp/p.openscreen",
			},
			getHandoffCopy("en"),
		);
		expect(withoutFolder).toContain("## Delivery");
		expect(withoutFolder).toContain("No delivery folder was specified");
		expect(withoutFolder).toContain("getAudioReport");

		const withFolder = buildHandoffTask(
			doc,
			{
				goal: "",
				actions: ["translate"],
				outputDirectory: "/Users/test/Deliverables",
				projectPath: "/tmp/p.openscreen",
			},
			getHandoffCopy("en"),
		);
		expect(withFolder).toContain('"/Users/test/Deliverables"');
	});

	it("summarizes project capabilities and extracts .openscreen basename cleanly", () => {
		const caps = projectCapabilities(sampleDocument({ withWebcam: true, vocabulary: "MCP" }));
		expect(caps).toEqual({
			clipCount: 1,
			assetCount: 1,
			transcript: "ready",
			hasWebcam: true,
			hasVocabulary: true,
		});
		expect(projectFileBasename("/a/b/proj_demo_1.openscreen")).toBe("proj_demo_1.openscreen");
		expect(projectFileBasename("C:\\projects\\proj_demo_1.openscreen")).toBe(
			"proj_demo_1.openscreen",
		);
	});
});
