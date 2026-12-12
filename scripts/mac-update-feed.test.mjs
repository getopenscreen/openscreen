import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { archOf, buildFeedYml } from "./mac-update-feed.mjs";

const ARM = {
	version: "1.9.3",
	url: "Openscreen-Mac-arm64-1.9.3.zip",
	sha512: createHash("sha512").update("arm").digest("base64"),
	size: 111,
};
const X64 = {
	version: "1.9.3",
	url: "Openscreen-Mac-x64-1.9.3.zip",
	sha512: createHash("sha512").update("intel").digest("base64"),
	size: 222,
};
const NOW = new Date("2026-08-13T09:00:00.000Z");

describe("archOf", () => {
	it("reads the substring electron-updater actually matches on", () => {
		expect(archOf("Openscreen-Mac-arm64-1.9.3.zip")).toBe("arm64");
		expect(archOf("Openscreen-Mac-x64-1.9.3.zip")).toBe("x64");
	});

	// The whole reason this helper exists. Our DMGs are named for the user; the ZIPs must be
	// named for the updater, and the two conventions collide.
	it("refuses a marketing-named ZIP instead of silently calling it x64", () => {
		expect(() => archOf("Openscreen-macOS-Apple-Silicon-1.9.3.zip")).toThrow(/arm64/);
		expect(() => archOf("Openscreen-macOS-Intel-1.9.3.zip")).toThrow(/marketing/);
	});
});

describe("buildFeedYml", () => {
	it("emits one feed listing both architectures", () => {
		const yml = buildFeedYml([ARM, X64], NOW);
		expect(yml).toContain("version: 1.9.3");
		expect(yml).toContain("  - url: Openscreen-Mac-arm64-1.9.3.zip");
		expect(yml).toContain("  - url: Openscreen-Mac-x64-1.9.3.zip");
		expect(yml).toContain("releaseDate: '2026-08-13T09:00:00.000Z'");
		// Two entries, not one — the failure mode of electron-builder#5592 is a feed that
		// silently lists a single arch after the second job overwrites the first.
		expect(yml.match(/^ {2}- url:/gm)).toHaveLength(2);
	});

	it("points the arch-blind fallback at x64 so it degrades to Rosetta, never to broken", () => {
		const yml = buildFeedYml([ARM, X64], NOW);
		expect(yml).toMatch(/^path: Openscreen-Mac-x64-1\.9\.3\.zip$/m);
		expect(yml.split("\n")).toContain("sha512: " + X64.sha512);
	});

	it("is order-independent", () => {
		expect(buildFeedYml([X64, ARM], NOW)).toBe(buildFeedYml([ARM, X64], NOW));
	});

	it("refuses a half-built feed rather than publishing one arch", () => {
		expect(() => buildFeedYml([ARM], NOW)).toThrow(/exactly 2/);
		expect(() => buildFeedYml([ARM, X64, X64], NOW)).toThrow(/exactly 2/);
		expect(() => buildFeedYml([ARM, ARM], NOW)).toThrow(/one arm64/);
	});

	it("refuses to mix versions, which is what a stale artifact looks like", () => {
		expect(() => buildFeedYml([ARM, { ...X64, version: "1.9.2" }], NOW)).toThrow(/disagree/);
	});

	// build.yml folds the two Windows NSIS installers through the same merge.
	it("builds the Windows feed from the arch-tagged installer names", () => {
		const yml = buildFeedYml(
			[
				{ ...ARM, url: "Openscreen.Setup.1.9.3-arm64.exe" },
				{ ...X64, url: "Openscreen.Setup.1.9.3-x64.exe" },
			],
			NOW,
		);
		expect(yml).toContain("  - url: Openscreen.Setup.1.9.3-arm64.exe");
		expect(yml).toContain("  - url: Openscreen.Setup.1.9.3-x64.exe");
		expect(yml).toMatch(/^path: Openscreen\.Setup\.1\.9\.3-x64\.exe$/m);
	});
});

describe("release artifact validation", () => {
	it.each([
		[{ url: "Openscreen-Mac-ia32-1.9.3.zip" }, /explicit/],
		[{ url: "Openscreen-Mac-x64-arm64-1.9.3.zip" }, /explicit/],
		[{ url: "Openscreen-Mac-x64-1.9.2.zip" }, /version/],
		[{ url: "Openscreen.Setup.1.9.3-x64.exe" }, /mix/],
		[{ size: 0 }, /size/],
		[{ size: 1.5 }, /size/],
		[{ size: "123" }, /size/],
		[{ sha512: undefined }, /SHA-512/],
		[{ sha512: "a".repeat(128) }, /SHA-512/],
		[{ sha512: X64.sha512 + "!" }, /SHA-512/],
	])("rejects invalid sidecar fields %j", (patch, message) => {
		expect(() => buildFeedYml([ARM, { ...X64, ...patch }])).toThrow(message);
	});

	it.each([
		"mac",
		"win",
	])("describes and merges %s prerelease artifacts and rejects a damaged retry", (platform) => {
		const dir = mkdtempSync(path.join(tmpdir(), "openscreen-feed-"));
		const version = "2.5.0-rc.1";
		const run = (...args) =>
			spawnSync(process.execPath, [path.resolve("scripts/mac-update-feed.mjs"), ...args], {
				cwd: dir,
				encoding: "utf8",
			});
		try {
			const output = path.join(dir, "latest.yml");
			for (const arch of ["arm64", "x64"]) {
				const name =
					platform === "mac"
						? "Openscreen-Mac-" + arch + "-" + version + ".zip"
						: "Openscreen.Setup." + version + "-" + arch + ".exe";
				const bytes = Buffer.from("test artifact " + arch);
				writeFileSync(path.join(dir, name), bytes);
				const result = run("describe", name, version, arch + ".json");
				expect(result.status, result.stderr).toBe(0);
				expect(JSON.parse(readFileSync(path.join(dir, arch + ".json"), "utf8"))).toEqual({
					url: name,
					version,
					size: bytes.length,
					sha512: createHash("sha512").update(bytes).digest("base64"),
				});
			}
			const merge = () => run("merge", "x64.json", "arm64.json", output);
			const result = merge();
			expect(result.status, result.stderr).toBe(0);
			const feed = readFileSync(output, "utf8");
			expect(feed).toMatch(/^path: .*x64.*$/m);
			writeFileSync(path.join(dir, "arm64.json"), JSON.stringify({ version }));
			expect(merge().status).toBe(1);
			expect(readFileSync(output, "utf8")).toBe(feed);
		} finally {
			rmSync(dir, { recursive: true, force: true });
		}
	});
});
