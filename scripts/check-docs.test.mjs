// check-docs.mjs gained `.harness/` because that tree rotted unwatched:
// `git-workflow.md` and `memory/MEMORY.md` both described the pre-#90
// `release/vX.Y.Z-rc.N` branch naming for a month, sending anyone who read them
// to a branch the workflows never create, while the same fact stayed correct
// under technical-documentation/ because this script was watching that tree.
//
// The failure mode worth guarding is not a missed doc — it is this script
// reporting OK while checking nothing. If the walk silently stops covering a
// tree, or a LEGACY entry stops matching, the output is still a green
// `check-docs: OK` and the rot resumes invisibly for months. So assert the
// script actually *rejects* something, not just that it exits 0.
//
// Run as a subprocess rather than imported: the script exits on failure and
// resolves its own root from `import.meta.dirname`, so it is not parameterisable
// without a refactor the guard does not need.

import { execFileSync } from "node:child_process";
import { rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SCRIPT = path.join(ROOT, "scripts", "check-docs.mjs");

/** @returns {{code: number, out: string}} */
function run(...args) {
	try {
		return {
			code: 0,
			out: execFileSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8" }),
		};
	} catch (e) {
		return { code: e.status ?? 1, out: `${e.stdout ?? ""}${e.stderr ?? ""}` };
	}
}

describe("check-docs", () => {
	it("passes on the tree as committed", () => {
		const { code, out } = run();
		expect(out).toContain("check-docs: OK");
		expect(code).toBe(0);
	});

	// Both spellings, because the rot used both and the first version of this
	// guard only caught one. The prose said `release/vX.Y.Z-rc.N`, but the
	// copy-pasteable shell block said `release/v1.5.0-rc.1` — and that block is
	// what an operator restores from git history when the dispatch UI is down.
	// A substring check on the placeholder waves the concrete one straight
	// through, which is the more dangerous of the two.
	for (const naming of ["release/vX.Y.Z-rc.N", "release/v1.5.0-rc.1"]) {
		it(`rejects the retired release-branch naming "${naming}" inside .harness/`, () => {
			// .harness/ specifically: technical-documentation/ was never the tree that
			// went stale, so planting there would pass even if the walk lost .harness/.
			const probe = path.join(ROOT, ".harness", "docs", "_check-docs-probe.md");
			writeFileSync(probe, `# probe\n\n\`\`\`bash\ngit checkout ${naming}\n\`\`\`\n`);
			try {
				const { code, out } = run();
				expect(out).toContain("_check-docs-probe.md");
				expect(out).toContain(naming);
				expect(code).toBe(1);
			} finally {
				rmSync(probe, { force: true });
			}
		});
	}

	// A guard that over-fires gets switched off, so pin what must NOT trip it:
	// RC *tags* carry the `-rc.N` suffix and are current, the stable release
	// branch and its ephemeral sync branch are current, and backport lines use
	// `release/1.4.x`.
	it("accepts the naming that is still current", () => {
		const probe = path.join(ROOT, ".harness", "docs", "_check-docs-probe.md");
		writeFileSync(
			probe,
			"# probe\n\nTag `v1.6.0-rc.1` on `release/v1.6.0`, synced via `release/v1.6.0-sync`; backports on `release/1.4.x`.\n",
		);
		try {
			const { code, out } = run();
			expect(out).toContain("check-docs: OK");
			expect(code).toBe(0);
		} finally {
			rmSync(probe, { force: true });
		}
	});
});

describe("scoped documentation checks", () => {
	const page = "technical-documentation/README.md";
	it("counts the selected files once with either spelling", () => {
		const result = run("--only", page, "--only=./" + page);
		expect(result.code, result.out).toBe(0);
		expect(result.out).toContain("OK (1 file");
	});
	it.each([
		["--only="],
		["--only"],
		["--only=" + page + ",typo.md"],
		["--only=README.md"],
		["--only=" + page + ","],
	])("rejects incomplete selections (%s)", (arg) => {
		expect(run(arg).code).toBe(1);
	});

	it("checks same-page and cross-page headings even outside the selected slice", () => {
		const probe = ".harness/docs/_headings.md";
		const target = ".harness/docs/_target.md";
		try {
			writeFileSync(
				path.join(ROOT, target),
				"# Résumé: `test`\n## Run\n## Run\n~~~md\n# Example\n~~~",
			);
			const valid = [
				"# Here",
				"[local](#here)",
				"[duplicate](_target.md#run-1)",
				"[encoded](_target.md#r%C3%A9sum%C3%A9-test)",
				"`[sample](#unknown)`",
				"~~~",
				"[sample](#example)",
				"~~~",
			];
			writeFileSync(path.join(ROOT, probe), valid.join("\n"));
			const pass = run("--only", probe);
			expect(pass.code, pass.out).toBe(0);
			writeFileSync(
				path.join(ROOT, probe),
				[...valid, "[stale](#gone)", "[example](_target.md#example)", "[invalid](#%ZZ)"].join("\n"),
			);
			const fail = run("--only=" + probe);
			expect(fail.code).toBe(1);
			expect(fail.out).toContain(probe + ":9: missing heading → #gone");
			expect(fail.out).toContain("_target.md#example");
			expect(fail.out).toContain("invalid link encoding");
		} finally {
			for (const file of [probe, target]) rmSync(path.join(ROOT, file), { force: true });
		}
	});

	it("respects escaped backticks, emphasis and the entire fragment", () => {
		const probe = ".harness/docs/_markdown-links.md";
		try {
			writeFileSync(
				path.join(ROOT, probe),
				[
					"# _Run_",
					"## __Run__ steps",
					"## read_file",
					"[ok](#run) [ok](#run-steps) [ok](#read_file)",
					"```inline```",
					"[bad](#run#missing)",
					"\\`[escaped](#missing)\\`",
					"`[code](#ignored)`",
				].join("\n"),
			);
			const { code, out } = run("--only", probe);
			expect(code).toBe(1);
			expect(out).toContain("2 problem(s)");
			expect(out).toContain(probe + ":6: missing heading → #run#missing");
			expect(out).toContain(probe + ":7: missing heading → #missing");
		} finally {
			rmSync(path.join(ROOT, probe), { force: true });
		}
	});
});
