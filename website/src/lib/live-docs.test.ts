import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";

const root = resolve(import.meta.dirname, "../..");
const english = join(root, "docs");
const i18n = join(root, "i18n");
const translations = readdirSync(i18n, { withFileTypes: true })
	.filter((entry) => entry.isDirectory() && entry.name !== "en")
	.map(({ name }) => join(i18n, name, "docusaurus-plugin-content-docs/current"));

function guides(dir: string) {
	return readdirSync(dir, { recursive: true, encoding: "utf8" })
		.filter((file) => /\.mdx?$/.test(file))
		.sort();
}

test("the current guides and their translations stay independent of OpenScreen releases", () => {
	// Platform requirements (macOS 13, for instance) and dated blog posts have their own versions.
	const release = /\bOpenScreen\s+v?\d+(?:\.(?:\d+|x)){0,2}\b|\bopenscreen-\d+(?:\.md|\/)/i;
	for (const dir of [english, ...translations]) {
		for (const file of guides(dir)) {
			const path = join(dir, file);
			assert.doesNotMatch(readFileSync(path, "utf8"), release, path);
		}
	}
});

test("translated guides cover the same tasks and show the same OpenScreen commands", () => {
	const files = guides(english);
	const commands = (dir: string, file: string) =>
		Array.from(
			readFileSync(join(dir, file), "utf8").matchAll(/^```(?:sh|bash)\r?\n([\s\S]*?)^```/gm),
		).flatMap(([, block]) => block.match(/^openscreen(?:-cli|-mcp)?[ \t]+.*$/gm) ?? []);
	for (const dir of translations) {
		assert.deepEqual(guides(dir), files, dir);
		for (const file of files) {
			assert.deepEqual(commands(dir, file), commands(english, file), join(dir, file));
		}
	}
});

test("the illustrated guides use the same controls and have local media in every language", () => {
	for (const dir of [english, ...translations]) {
		const marks = (guide: string) => readFileSync(join(dir, guide + ".md"), "utf8");
		assert.match(marks("captions"), /<DemoLoop name="edit-by-transcript" \/>/, dir);
		const language =
			dir === join(i18n, "fr", "docusaurus-plugin-content-docs/current") ? "fr" : "en";
		for (const [guide, screenshot] of [
			["quick-start", "recording-bar"],
			["editing-timeline", "studio-" + language],
			["voice-and-avatar", "voice-camera-" + language],
		]) {
			const image = "/img/guides/" + screenshot + ".webp";
			assert.ok(marks(guide).includes(image), join(dir, guide));
			assert.ok(existsSync(join(root, "static", image)), image);
		}
	}
});
