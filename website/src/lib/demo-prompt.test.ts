import assert from "node:assert/strict";
import { test } from "node:test";

import { copyDemoPrompt, DEMO_PROMPT } from "./demo-prompt.ts";

test("the prompt works without a vendor-specific plugin or a pinned build", () => {
	assert.match(DEMO_PROMPT, /https:\/\/github\.com\/getopenscreen\/openscreen\/releases\/latest/);
	assert.doesNotMatch(DEMO_PROMPT, /Claude|Codex|Cursor|npx|--no-live|--projects-dir|\.rc\./i);
	assert.match(DEMO_PROMPT, /openscreen-mcp --allow-edits/);
	assert.match(DEMO_PROMPT, /getSkill.*openscreen-demo/);
});

test("capture, edit the returned project and inspect a new local export in order", () => {
	assert.match(
		DEMO_PROMPT,
		/listSources.*startRecording.*projectId.*stopRecording.*createCheckpoint.*addZoom.*addAnnotation.*exportVideo.*1080p.*getFrames/s,
	);
	assert.match(DEMO_PROMPT, /window only.*microphone, camera and systemAudio off/);
	assert.match(DEMO_PROMPT, /Ask before.*sending media.*spending money.*publishing/);
});

test("a successful write copies the shared prompt once", async () => {
	const writes: string[] = [];
	const copied = await copyDemoPrompt({
		async writeText(text) {
			writes.push(text);
		},
	});
	assert.equal(copied, true);
	assert.deepEqual(writes, [DEMO_PROMPT]);
});

test("a missing or blocked clipboard requires manual copying", async () => {
	assert.equal(await copyDemoPrompt(undefined), false);
	assert.equal(
		await copyDemoPrompt({
			async writeText() {
				throw new Error("Permission denied");
			},
		}),
		false,
	);
});
