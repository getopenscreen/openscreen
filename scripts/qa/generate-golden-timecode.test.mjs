import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { test } from "vitest";
import {
	buildCursorTelemetry,
	buildFixturePlan,
	buildSampleProject,
	buildScreenFiltergraph,
	buildWebcamFiltergraph,
	GOLDEN_CLICKS,
	generateGoldenTimecode,
} from "./generate-golden-timecode.mjs";

const REPO_ROOT = resolve(import.meta.dirname, "../..");

test("buildScreenFiltergraph emits drawtext frame counter, timecode, and progress bar", () => {
	const fg = buildScreenFiltergraph({ durationSec: 15, fps: 60, width: 1920, height: 1080 });
	assert.match(fg, /drawtext=text='FRAME %\{eif\\:n\\:d\\:4\} \/ 0900'/);
	assert.match(fg, /drawtext=text='TC %\{pts\\:hms\}'/);
	assert.match(fg, /overlay=x='120-1680\*\(1-t\/15\)'/);
	assert.match(fg, /C1 2\.0s/);
	assert.match(fg, /C2 6\.0s/);
	assert.match(fg, /C3 10\.0s/);
});

test("buildWebcamFiltergraph emits synced webcam counter and timecode", () => {
	const fg = buildWebcamFiltergraph({ durationSec: 15, fps: 30, width: 1280, height: 720 });
	assert.match(fg, /WEBCAM SYNCED FEED\s+1280x720@30/);
	assert.match(fg, /CAM FRAME %\{eif\\:n\\:d\\:4\} \/ 0450/);
	assert.match(fg, /CAM TC %\{pts\\:hms\}'/);
	assert.ok(fg.includes(";[cam_bg][1:v]overlay="));
});

test("buildCursorTelemetry includes deterministic clicks at 2s, 6s, and 10s", () => {
	const telemetry = buildCursorTelemetry({ durationSec: 15, fps: 60 });
	assert.equal(telemetry.version, 2);
	assert.equal(telemetry.provider, "native");
	assert.ok(Array.isArray(telemetry.assets));
	assert.ok(telemetry.samples.length >= 900);

	const clicks = telemetry.samples.filter((s) => s.interactionType === "click");
	assert.deepEqual(
		clicks.map((c) => ({ timeMs: c.timeMs, cx: c.cx, cy: c.cy })),
		GOLDEN_CLICKS.map((c) => ({ timeMs: c.timeMs, cx: c.cx, cy: c.cy })),
	);

	// Monotonic timestamps and normalized coordinates
	for (let i = 0; i < telemetry.samples.length; i++) {
		const s = telemetry.samples[i];
		assert.ok(s.cx >= 0 && s.cx <= 1);
		assert.ok(s.cy >= 0 && s.cy <= 1);
		if (i > 0) {
			assert.ok(s.timeMs >= telemetry.samples[i - 1].timeMs);
		}
	}
});

test("buildSampleProject produces a valid OpenScreen v2 project with all 5 region types", () => {
	const project = buildSampleProject({
		screenVideoPath: "/tmp/golden/screen.mp4",
		webcamVideoPath: "/tmp/golden/webcam.mp4",
		durationSec: 15,
	});

	assert.equal(project.version, 2);
	assert.equal(project.media.screenVideoPath, "/tmp/golden/screen.mp4");
	assert.equal(project.media.webcamVideoPath, "/tmp/golden/webcam.mp4");
	assert.equal(project.media.cursorCaptureMode, "editable-overlay");

	assert.ok(project.editor.cameraFullscreenRegions.length >= 1);
	assert.ok(project.editor.zoomRegions.length >= 2);
	assert.ok(project.editor.trimRegions.length >= 1);
	assert.ok(project.editor.speedRegions.length >= 1);
	assert.ok(project.editor.annotationRegions.length >= 1);
	assert.equal(project.editor.aspectRatio, "16:9");
});

test("generateGoldenTimecode --dry-run does not invoke ffmpeg", () => {
	let invoked = false;
	const res = generateGoldenTimecode({
		outDir: "/tmp/nonexistent-golden-dir",
		dryRun: true,
		execFileSyncImpl: () => {
			invoked = true;
		},
	});
	assert.equal(invoked, false);
	assert.equal(res.dryRun, true);
	assert.equal(res.plan.screen.width, 1920);
	assert.equal(res.plan.screen.height, 1080);
	assert.equal(res.plan.screen.fps, 60);
});

test("CLI --dry-run --plan-json outputs complete JSON plan cleanly", () => {
	const out = execFileSync(
		process.execPath,
		[
			"scripts/qa/generate-golden-timecode.mjs",
			"--out",
			"tmp-golden-plan",
			"--dry-run",
			"--plan-json",
		],
		{ cwd: REPO_ROOT, encoding: "utf8" },
	);
	const parsed = JSON.parse(out);
	assert.equal(parsed.dryRun, true);
	assert.equal(parsed.plan.durationSec, 15);
	assert.equal(parsed.plan.fps, 60);
	assert.ok(parsed.plan.ffmpegCommands.screen.args.some((a) => a.includes("1920x1080")));
	assert.ok(parsed.plan.ffmpegCommands.webcam.args.some((a) => a.includes("1280x720")));
	assert.equal(
		parsed.plan.cursorTelemetry.samples.filter((s) => s.interactionType === "click").length,
		3,
	);
	assert.equal(parsed.plan.project.version, 2);

	const directPlan = buildFixturePlan({ outDir: "tmp-golden-plan" });
	assert.equal(directPlan.files.cursorPath, `${directPlan.files.screenVideoPath}.cursor.json`);
});
