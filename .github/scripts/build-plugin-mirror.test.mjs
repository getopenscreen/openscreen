import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { applyDirectoryEdition, buildPluginMirror } from "./build-plugin-mirror.mjs";

let dir;

function write(rel, text) {
	const path = join(dir, "plugin", rel);
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(path, text);
}

beforeEach(() => {
	dir = mkdtempSync(join(tmpdir(), "plugin-mirror-"));
	write(
		".claude-plugin/plugin.json",
		'{ "name": "openscreen", "version": "2.4.0", "network": { "hosts": ["github.com"] } }\n',
	);
	write(".mcp.json", '{ "mcpServers": {} }\n');
	write(".claude-plugin/icon.png", "png");
	write(".codex-plugin/plugin.json", '{ "interface": { "logo": "./.claude-plugin/icon.png" } }\n');
	write("scripts/server.mjs", "#!/usr/bin/env node\n");
	write("evals/README.md", "graders\n");
	write("skills/demo/scripts/capture.mjs", "export {};\n");
	write("skills/openscreen-avatar/SKILL.md", "Avatar guide.\n");
	write(
		"skills/demo/SKILL.md",
		[
			"Setup. <!-- full-plugin -->The plugin's launcher starts it.<!-- /full-plugin -->",
			"<!-- directory-plugin",
			"Register it by hand.",
			"-->",
			"End.",
			"",
		].join("\n"),
	);
	writeFileSync(join(dir, "LICENSE"), "MIT\n");
});

afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("buildPluginMirror", () => {
	it("ships the skills alone in the directory edition", () => {
		const out = join(dir, "out");
		const files = buildPluginMirror(join(dir, "plugin"), out, { license: join(dir, "LICENSE") });
		expect(files).toEqual([".claude-plugin/plugin.json", "LICENSE", "skills/demo/SKILL.md"]);
		expect(JSON.parse(readFileSync(join(out, ".claude-plugin/plugin.json"), "utf8"))).toEqual({
			name: "openscreen",
			version: "2.4.0",
		});
		expect(readFileSync(join(out, "skills/demo/SKILL.md"), "utf8")).toBe(
			"Setup. Register it by hand.\nEnd.\n",
		);
	});

	it("keeps plugin/ as it is, less evals/, in the full edition", () => {
		const out = join(dir, "out");
		const files = buildPluginMirror(join(dir, "plugin"), out, { edition: "full" });
		expect(files).toContain(".mcp.json");
		expect(files).toContain(".codex-plugin/plugin.json");
		expect(files).toContain(".claude-plugin/icon.png");
		expect(files).toContain("skills/demo/scripts/capture.mjs");
		expect(files).toContain("skills/openscreen-avatar/SKILL.md");
		expect(existsSync(join(out, "evals"))).toBe(false);
		expect(readFileSync(join(out, "skills/demo/SKILL.md"), "utf8")).toContain(
			"<!-- directory-plugin",
		);
	});

	it("refuses directory text that still points at what the edition drops", () => {
		write("skills/demo/SKILL.md", "Run capture.mjs.\n");
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(
			/still mentions/,
		);
	});

	it("refuses directory text that names the icon", () => {
		write("skills/demo/SKILL.md", "See .claude-plugin/icon.png.\n");
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(
			/still mentions/,
		);
	});

	it.each([
		["README.md", "Install this package."],
		["skills/demo/references/actions.md", "Download a newer version."],
		["skills/demo/SKILL.md", "Run `gh pr comment`."],
		[".claude-plugin/plugin.json", '{"name":"demo","description":"Run npm"}'],
	])("rejects setup steps and shell commands in %s", (file, text) => {
		write(file, text);
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(
			/setup or command/,
		);
	});

	it("allows README links and full-only commands, but rejects links inside skills", () => {
		write("README.md", "[Guide](https://getopenscreen.com/docs/)");
		write("skills/demo/SKILL.md", "<!-- full-plugin -->Run gh pr view<!-- /full-plugin -->");
		buildPluginMirror(join(dir, "plugin"), join(dir, "out"));
		write("skills/demo/SKILL.md", "Read https://getopenscreen.com/docs/");
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(
			/top-level README/,
		);
	});

	it("refuses a file the directory does not accept", () => {
		write("skills/demo/tool.py", "print(1)\n");
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(/tool\.py/);
	});

	it("refuses music generation, even when a line wraps between the words", () => {
		for (const text of [
			"Generate\nmusic from the prompt.\n",
			"Music: compose a track.\n",
			"Generate\n**music** from the prompt.\n",
			"Music:\n**compose** a track.\n",
			"> Generate\n> music from the prompt.\n",
			"> Music from the prompt,\n> generated.\n",
			"- Generate\n  music from the prompt.\n",
		]) {
			write("skills/demo/SKILL.md", text);
			expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(
				/making music/,
			);
		}
	});

	it("allows music from a file next to generated narration, and compositing", () => {
		for (const text of [
			"Generate the narration.\n\nMusic comes from a file.\n",
			"- Generate narration\n- Use music from a file\n",
			"- Use music from a file\n- Generate narration\n",
			"Music: composite the video over it.\n",
			"> Generate the narration.\n>\n> Music comes from a file.\n",
			"Generate the narration.\n> Music comes from a file.\n",
			"## Generate narration\nMusic comes from a file.\n",
			"> Generate narration\n>> Music comes from a file\n",
			"Generate narration\n---\nMusic comes from a file\n",
			"Generate narration\n===\nMusic comes from a file\n",
			"Generate narration\n```text\nMusic comes from a file\n```\n",
			"```text\nGenerate narration\n```\nMusic comes from a file\n",
		]) {
			write("skills/demo/SKILL.md", text);
			expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).not.toThrow();
		}
	});

	it.each([
		"preview.PNG",
		"poster.webp",
		"font.woff2",
	])("rejects unexpected assets like %s", (file) => {
		write(`skills/demo/${file}`, "fixture");
		expect(() => buildPluginMirror(join(dir, "plugin"), join(dir, "out"))).toThrow(file);
	});

	it("refuses an edition marker left open", () => {
		write("skills/demo/SKILL.md", "<!-- full-plugin -->never closed\n");
		expect(() =>
			buildPluginMirror(join(dir, "plugin"), join(dir, "out"), { edition: "full" }),
		).toThrow(/not closed/);
	});
});

describe("applyDirectoryEdition", () => {
	it("drops full-only text and unwraps the directory text", () => {
		expect(
			applyDirectoryEdition(
				"a<!-- full-plugin -->b<!-- /full-plugin -->c\n<!-- directory-plugin\nd\n-->\ne",
			),
		).toBe("ac\nd\ne");
	});

	it("unwraps inline directory text, as in a table cell", () => {
		expect(
			applyDirectoryEdition(
				"| <!-- full-plugin -->x<!-- /full-plugin --><!-- directory-plugin y --> |\n",
			),
		).toBe("| y |\n");
	});
});
