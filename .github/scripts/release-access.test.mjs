import fs from "node:fs";
import { describe, expect, it } from "vitest";

const workflow = (name) =>
	fs
		.readFileSync(new URL(`../workflows/${name}.yml`, import.meta.url), "utf8")
		.replaceAll("\r\n", "\n");

describe("Release access", () => {
	it("announces a release without the release environment or the owner's token", () => {
		const announce = workflow("announce-release");
		expect(announce).not.toMatch(/^\s*environment:/m);
		expect(announce).not.toContain("secrets.OPENSCREEN_RELEASE_TOKEN");
		expect(announce).toContain("issues: read");
	});

	it("reads signing secrets on owner-only refs and builds unsigned elsewhere", () => {
		const job = workflow("build").split("\n  build-macos:\n")[1];
		expect(job.match(/^ {4}environment: (.*)$/m)?.[1]).toBe(
			"${{ (startsWith(github.ref, 'refs/tags/v') || github.ref == 'refs/heads/main' || startsWith(github.ref, 'refs/heads/release/') || startsWith(github.ref, 'refs/heads/qa/')) && 'release' || 'native-qa' }}",
		);
	});
});
