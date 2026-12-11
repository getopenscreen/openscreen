import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, it } from "vitest";

// Run the actual gate on a disposable catalogue, including the singular
// translations that legitimately omit a count.
function check(source, translated) {
	const root = mkdtempSync(path.join(tmpdir(), "openscreen-i18n-"));
	try {
		for (const file of ["src/i18n/locales", "src/i18n/config.ts", "electron-builder.json5"]) {
			cpSync(file, path.join(root, file), { recursive: true });
		}
		for (const locale of readdirSync(path.join(root, "src/i18n/locales"))) {
			const data = translated[locale] ?? source;
			writeFileSync(
				path.join(root, "src/i18n/locales", locale, "probe.json"),
				JSON.stringify({ nested: data }),
			);
		}
		return spawnSync(process.execPath, [path.resolve("scripts/i18n-check.mjs")], {
			cwd: root,
			encoding: "utf8",
		});
	} finally {
		rmSync(root, { recursive: true, force: true });
	}
}

it("allows repeated, reordered and formatted values", () => {
	const result = check(
		{ label: "{{time}} {{name}}" },
		{ de: { label: "{{- name}} {{ time, number }} {{name}}" } },
	);
	expect(result.status, result.stderr).toBe(0);
});

it("reports every lost and invented name alongside existing key diagnostics", () => {
	const result = check(
		{ label: "At {{time}}", other: "{{count}}", missing: "Label" },
		{
			de: { label: "Bei {{zeit}}", other: "Text", extra: "Extra" },
			cs: { label: "{{time}}", other: null, missing: "Label" },
		},
	);
	expect(result.status).toBe(1);
	expect(result.stderr).toContain("de/probe.nested.label: missing time; unexpected zeit");
	expect(result.stderr).toContain("de/probe.nested.other: missing count");
	expect(result.stderr).toContain("cs/probe.nested.other");
	expect(result.stderr).toContain("nested.missing");
	expect(result.stderr).toContain("nested.extra");
});
