import fs from "node:fs";
import { describe, expect, it } from "vitest";

function workflow(name) {
	return fs.readFileSync(new URL(`../workflows/${name}.yml`, import.meta.url), "utf8");
}

describe("Native QA and release permissions", () => {
	it("keeps signing protected and allows explicit unsigned QA builds", () => {
		const native = workflow("release-native");
		expect(native).toContain(
			"environment: ${{ github.event_name == 'workflow_dispatch' && inputs.notarize_macos == false && 'native-qa' || 'release' }}",
		);
		expect(native).toMatch(
			/notarize_macos:\s+description:.*\s+required: false\s+default: true\s+type: boolean/,
		);
		expect(native).toMatch(
			/id: signing\s+if: github.event_name == 'push' \|\| inputs.notarize_macos == true/,
		);
	});

	it("reads milestone issues without a deployment or an owner token", () => {
		const announce = workflow("announce-release");
		expect(announce).not.toMatch(/^\s*environment:/m);
		expect(announce).not.toContain("secrets.OPENSCREEN_RELEASE_TOKEN");
		expect(announce).toContain("issues: read");
		expect(announce).toContain("GITHUB_TOKEN: ${{ github.token }}");
		expect(announce).toContain("DISCORD_BOT_TOKEN: ${{ secrets.DISCORD_BOT_TOKEN }}");
	});
});
