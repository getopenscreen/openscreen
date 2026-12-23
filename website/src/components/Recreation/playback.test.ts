import assert from "node:assert/strict";
import { test } from "node:test";

import { editorScroll, followScroll } from "./playback.ts";
import { BEATS, frameAt } from "./scene.ts";

test("scrolling through the hero and film leaves the first editor frame in place", () => {
	for (const top of [1280, 352, 0]) {
		assert.deepEqual(editorScroll(top, 7200, 800), { span: 6400, offset: 0 });
	}
});

test("only the sticky range advances the editor, in either direction", () => {
	for (const [top, expected] of [
		[-3200, 0.5],
		[-6400, 1],
		[-7200, 1],
		[-1600, 0.25],
	]) {
		const { span, offset } = editorScroll(top, 7200, 800);
		assert.equal(offset / span, expected);
	}
});

test("the last scroll position keeps the zoom tools and timeline visible", () => {
	assert.deepEqual(
		BEATS.map(({ id }) => id),
		["style", "effects", "cursor", "timeline"],
	);
	for (const progress of [0.99, 1, 1.01]) {
		const end = frameAt(progress);
		assert.equal(end.beat, "timeline");
		assert.equal(end.palette, 1);
		assert.equal(end.panel, 0);
		assert.equal(end.tl, 1);
		assert.equal(end.zoomsPlaced, 3);
	}
});

test("a stage the size of its section cannot divide by zero", () => {
	assert.deepEqual(editorScroll(0, 640, 640), { span: 1, offset: 0 });
});

test("a wheel jump moves immediately and settles within a quarter second", () => {
	let offset = followScroll(0, 240, 16);
	assert.ok(offset > 0 && offset < 240);
	for (let elapsed = 16; elapsed < 240; elapsed += 16) offset = followScroll(offset, 240, 16);
	assert.equal(offset, 240);
	assert.ok(followScroll(offset, 0, 16) < offset, "scrolling back responds immediately too");
});

test("the smoothing has the same pace on 60 Hz and 120 Hz displays", () => {
	const at = (step: number) => {
		let offset = 0;
		for (let elapsed = 0; elapsed < 96; elapsed += step) offset = followScroll(offset, 240, step);
		return offset;
	};
	assert.ok(Math.abs(at(16) - at(8)) < 0.001);
});
