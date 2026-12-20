import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	hasUncSymlinkAncestor,
	isAllowedRawCopyExtension,
	isUncPath,
	resolveRealRevealDirectory,
	resolveRealRevealPath,
	validateRevealDirectory,
	validateRevealPath,
} from "./revealPathGuard";

const root = path.join(os.tmpdir(), "openscreen-guard-test");
const recordings = path.join(root, "recordings");
const projects = path.join(root, "projects");
const elsewhere = path.join(root, "elsewhere");

function options(approved: string[] = []) {
	return {
		allowedDirs: [recordings, projects],
		approvedPaths: new Set(approved.map((p) => path.resolve(p))),
	};
}

describe("isUncPath", () => {
	it("recognises network and device paths", () => {
		expect(isUncPath("\\\\host\\share\\a.mp4")).toBe(true);
		expect(isUncPath("//host/share/a.mp4")).toBe(true);
		expect(isUncPath("\\\\?\\C:\\a.mp4")).toBe(true);
		expect(isUncPath(path.join(root, "a.mp4"))).toBe(false);
	});
});

describe("validateRevealPath", () => {
	it("allows a file inside the recordings or projects folder", () => {
		const inRecordings = path.join(recordings, "take.mp4");
		const inProjects = path.join(projects, "abc.openscreen");
		expect(validateRevealPath(inRecordings, options())).toBe(path.resolve(inRecordings));
		expect(validateRevealPath(inProjects, options())).toBe(path.resolve(inProjects));
	});

	it("allows the folder itself", () => {
		expect(validateRevealPath(recordings, options())).toBe(path.resolve(recordings));
	});

	it("allows an approved file outside the app's folders, such as an export", () => {
		const exported = path.join(elsewhere, "demo.mp4");
		expect(validateRevealPath(exported, options([exported]))).toBe(path.resolve(exported));
	});

	it("refuses a file nobody approved", () => {
		expect(validateRevealPath(path.join(elsewhere, "demo.mp4"), options())).toBeNull();
	});

	it("refuses non-strings, empty strings and null bytes", () => {
		expect(validateRevealPath(undefined, options())).toBeNull();
		expect(validateRevealPath(42, options())).toBeNull();
		expect(validateRevealPath("   ", options())).toBeNull();
		expect(validateRevealPath(`${path.join(recordings, "a.mp4")}\0.txt`, options())).toBeNull();
	});

	it("refuses relative paths", () => {
		expect(validateRevealPath("take.mp4", options())).toBeNull();
		expect(validateRevealPath(path.join("recordings", "take.mp4"), options())).toBeNull();
	});

	it("refuses a path that climbs out of an allowed folder", () => {
		const climbing = `${recordings}${path.sep}..${path.sep}elsewhere${path.sep}demo.mp4`;
		expect(validateRevealPath(climbing, options())).toBeNull();
	});

	it("refuses a sibling folder that only shares the prefix", () => {
		const sibling = path.join(root, "recordings-evil", "take.mp4");
		expect(validateRevealPath(sibling, options())).toBeNull();
	});

	it("refuses network paths even when the string looks like an allowed folder", () => {
		expect(validateRevealPath("\\\\host\\share\\take.mp4", options())).toBeNull();
		expect(validateRevealPath("//host/share/take.mp4", options())).toBeNull();
	});

	it("refuses system files", () => {
		const system = process.platform === "win32" ? "C:\\Windows\\System32\\cmd.exe" : "/etc/passwd";
		expect(validateRevealPath(system, options())).toBeNull();
	});

	it("compares without regard to case on Windows", () => {
		const upper = path.join(recordings, "TAKE.mp4");
		const approved = new Set([path.resolve(path.join(elsewhere, "Demo.mp4"))]);
		const win = { allowedDirs: [recordings.toUpperCase()], approvedPaths: approved };
		expect(validateRevealPath(upper, { ...win, platform: "win32" })).not.toBeNull();
		expect(
			validateRevealPath(path.join(elsewhere, "demo.mp4"), { ...win, platform: "win32" }),
		).not.toBeNull();
	});
});

describe("validateRevealDirectory", () => {
	it("allows the app's folders and the folder of an approved file", () => {
		const exported = path.join(elsewhere, "demo.mp4");
		expect(validateRevealDirectory(recordings, options())).toBe(path.resolve(recordings));
		expect(validateRevealDirectory(elsewhere, options([exported]))).toBe(path.resolve(elsewhere));
	});

	it("refuses any other folder", () => {
		expect(validateRevealDirectory(elsewhere, options())).toBeNull();
		expect(validateRevealDirectory(path.dirname(root), options())).toBeNull();
	});
});

describe("isAllowedRawCopyExtension", () => {
	it("allows media and refuses executables", () => {
		expect(isAllowedRawCopyExtension("take.MP4")).toBe(true);
		expect(isAllowedRawCopyExtension("voice.m4a")).toBe(true);
		expect(isAllowedRawCopyExtension("still.png")).toBe(true);
		expect(isAllowedRawCopyExtension("tool.exe")).toBe(false);
		expect(isAllowedRawCopyExtension("project.openscreen")).toBe(false);
		expect(isAllowedRawCopyExtension("noextension")).toBe(false);
	});
});

describe("resolveRealRevealPath", () => {
	let base: string;
	let recordingsDir: string;
	let outsideDir: string;

	beforeEach(async () => {
		base = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-real-"));
		recordingsDir = path.join(base, "recordings");
		outsideDir = path.join(base, "outside");
		await fs.mkdir(recordingsDir);
		await fs.mkdir(outsideDir);
	});

	afterEach(async () => {
		await fs.rm(base, { recursive: true, force: true });
	});

	const realOptions = (approved: string[] = []) => ({
		allowedDirs: [recordingsDir],
		approvedPaths: new Set(approved.map((p) => path.resolve(p))),
	});

	/** A junction needs no privilege on Windows; a file symlink may be refused there. */
	async function link(target: string, at: string, type: "file" | "junction"): Promise<boolean> {
		try {
			await fs.symlink(target, at, type);
			return true;
		} catch (error) {
			if ((error as NodeJS.ErrnoException).code === "EPERM") return false;
			throw error;
		}
	}

	it("allows a real file inside an allowed folder", async () => {
		const file = path.join(recordingsDir, "take.mp4");
		await fs.writeFile(file, "x");
		expect(await resolveRealRevealPath(file, realOptions())).toBe(path.resolve(file));
	});

	it("returns a missing file as it is, for the caller to report", async () => {
		const file = path.join(recordingsDir, "gone.mp4");
		expect(await resolveRealRevealPath(file, realOptions())).toBe(path.resolve(file));
	});

	it("still refuses a missing file outside the allowed folders", async () => {
		expect(await resolveRealRevealPath(path.join(outsideDir, "x.mp4"), realOptions())).toBeNull();
	});

	it("refuses a symlink to a file outside the allowed folder", async () => {
		const secret = path.join(outsideDir, "secret.mp4");
		await fs.writeFile(secret, "x");
		const at = path.join(recordingsDir, "recording-1.mp4");
		if (!(await link(secret, at, "file"))) return;
		expect(await resolveRealRevealPath(at, realOptions())).toBeNull();
	});

	it("refuses a file reached through a junction that leaves the allowed folder", async () => {
		await fs.writeFile(path.join(outsideDir, "secret.mp4"), "x");
		const junction = path.join(recordingsDir, "shortcut");
		if (!(await link(outsideDir, junction, "junction"))) return;
		const viaJunction = path.join(junction, "secret.mp4");
		expect(await resolveRealRevealPath(viaJunction, realOptions())).toBeNull();
		expect(await resolveRealRevealDirectory(junction, realOptions())).toBeNull();
	});

	it("refuses an approved path that has become a link", async () => {
		const secret = path.join(outsideDir, "secret.mp4");
		await fs.writeFile(secret, "x");
		const exported = path.join(outsideDir, "export.mp4");
		if (!(await link(secret, exported, "file"))) return;
		expect(await resolveRealRevealPath(exported, realOptions([exported]))).toBeNull();
	});

	it("allows an approved real file outside the allowed folders", async () => {
		const exported = path.join(outsideDir, "export.mp4");
		await fs.writeFile(exported, "x");
		expect(await resolveRealRevealPath(exported, realOptions([exported]))).toBe(
			path.resolve(exported),
		);
	});

	it("allows the folder of an approved file", async () => {
		const exported = path.join(outsideDir, "export.mp4");
		await fs.writeFile(exported, "x");
		expect(await resolveRealRevealDirectory(outsideDir, realOptions([exported]))).toBe(
			path.resolve(outsideDir),
		);
	});

	it("rejects an ancestor symlink inside allowedDirs pointing to a remote UNC share before realpath", async () => {
		const linkDir = path.join(recordingsDir, "remote");
		const targetFile = path.join(linkDir, "take.mp4");
		const realLstat = fs.lstat.bind(fs);
		const realReadlink = fs.readlink.bind(fs);
		const lstatSpy = vi.spyOn(fs, "lstat").mockImplementation(async (p) => {
			if (path.resolve(String(p)) === path.resolve(linkDir)) {
				return { isSymbolicLink: () => true } as Awaited<ReturnType<typeof fs.lstat>>;
			}
			return realLstat(p);
		});
		const readlinkSpy = vi.spyOn(fs, "readlink").mockImplementation(async (p) => {
			if (path.resolve(String(p)) === path.resolve(linkDir)) {
				return "\\\\attacker\\share";
			}
			return realReadlink(p);
		});
		const realpathSpy = vi.spyOn(fs, "realpath");
		try {
			expect(await resolveRealRevealPath(targetFile, realOptions())).toBeNull();
			expect(await hasUncSymlinkAncestor(linkDir)).toBe(true);
			expect(realpathSpy).not.toHaveBeenCalled();
		} finally {
			lstatSpy.mockRestore();
			readlinkSpy.mockRestore();
			realpathSpy.mockRestore();
		}
	});

	it("reports no UNC symlink ancestor for a normal local directory", async () => {
		expect(await hasUncSymlinkAncestor(recordingsDir)).toBe(false);
	});

	it("rejects overlong paths before scanning filesystem prefixes", async () => {
		const overlong = path.join(recordingsDir, ...Array(2200).fill("a"), "take.mp4");
		expect(overlong.length).toBeGreaterThan(4096);
		expect(validateRevealPath(overlong, realOptions())).toBeNull();
		expect(validateRevealDirectory(overlong, realOptions())).toBeNull();
		const lstatSpy = vi.spyOn(fs, "lstat");
		try {
			expect(await resolveRealRevealPath(overlong, realOptions())).toBeNull();
			expect(await hasUncSymlinkAncestor(overlong)).toBe(true);
			expect(lstatSpy).not.toHaveBeenCalled();
		} finally {
			lstatSpy.mockRestore();
		}
	});

	it("stops prefix inspection incrementally at the first missing segment", async () => {
		const deepMissing = path.join(recordingsDir, ...Array(400).fill("a"), "take.mp4");
		expect(deepMissing.length).toBeLessThanOrEqual(4096);
		const lstatSpy = vi.spyOn(fs, "lstat");
		try {
			expect(await resolveRealRevealPath(deepMissing, realOptions())).toBe(
				path.resolve(deepMissing),
			);
			expect(lstatSpy.mock.calls.length).toBeLessThan(30);

			lstatSpy.mockClear();
			expect(await hasUncSymlinkAncestor(deepMissing)).toBe(false);
			expect(lstatSpy.mock.calls.length).toBeLessThan(30);
		} finally {
			lstatSpy.mockRestore();
		}
	});
});
