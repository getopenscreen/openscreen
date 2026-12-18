import assert from "node:assert/strict";
import { test } from "node:test";

import { demoShortcut, demoTimeline } from "./model.ts";

test("erasing keeps all the frames, cutting closes the gap and reset restores the voice", () => {
	const mute = demoTimeline("mute");
	const cut = demoTimeline("cut");
	const original = demoTimeline("original");
	assert.deepEqual(
		mute.filter((b) => b.visible).map((b) => b.second),
		[0, 1, 2, 3, 4],
	);
	assert.deepEqual(
		mute.filter((b) => b.audible).map((b) => b.second),
		[0, 1, 3, 4],
	);
	assert.deepEqual(
		cut.filter((b) => b.visible).map((b) => b.second),
		[0, 1, 3, 4],
	);
	assert.deepEqual(
		cut.filter((b) => b.audible),
		mute.filter((b) => b.audible),
	);
	assert.equal(original.filter((b) => b.visible && b.audible).length, 5);
});

test("the demo mirrors Backspace and Ctrl+Backspace and leaves other keys alone", () => {
	const key = { key: "Backspace", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };
	assert.equal(demoShortcut(key), "mute");
	assert.equal(demoShortcut({ ...key, ctrlKey: true }), "cut");
	assert.equal(demoShortcut({ ...key, key: "Escape" }), "original");
	assert.equal(demoShortcut({ ...key, altKey: true }), null);
	assert.equal(demoShortcut({ ...key, key: "Enter" }), null);
});
