import fs from "node:fs";
import { describe, expect, it } from "vitest";

const workflow = (name) =>
	fs.readFileSync(new URL(`../workflows/${name}.yml`, import.meta.url), "utf8");

describe("Release access", () => {
	it("announces a release without the release environment or the owner's token", () => {
		const announce = workflow("announce-release");
		expect(announce).not.toMatch(/^\s*environment:/m);
		expect(announce).not.toContain("secrets.OPENSCREEN_RELEASE_TOKEN");
		expect(announce).toContain("issues: read");
	});

	it("reads signing secrets on owner-only refs and builds unsigned elsewhere", () => {
		const line = workflow("build").match(/environment: \$\{\{ (.*) \}\}/)?.[1] ?? "";
		for (const ref of ["refs/tags/v", "refs/heads/main", "refs/heads/release/", "refs/heads/qa/"]) {
			expect(line).toContain(`'${ref}'`);
		}
		expect(line).toMatch(/&& 'release' \|\| 'native-qa'$/);
	});
});
