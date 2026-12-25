import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	hasUncSymlinkAncestor,
	isAllowedRawCopyExtension,
	isMacBundleDirectory,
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
	it("recognises network, mixed-slash, and device paths", () => {
		expect(isUncPath("\\\\host\\share\\a.mp4")).toBe(true);
		expect(isUncPath("//host/share/a.mp4")).toBe(true);
		expect(isUncPath("\\/host\\share\\a.mp4")).toBe(true);
		expect(isUncPath("/\\host/share/a.mp4")).toBe(true);
		expect(isUncPath("\\\\?\\C:\\a.mp4")).toBe(true);
		expect(isUncPath("\\/?\\UNC\\host\\share\\a.mp4")).toBe(true);
		expect(isUncPath(path.join(root, "a.mp4"))).toBe(false);
	});
});

describe("isMacBundleDirectory", () => {
	it("detects macOS launchable bundle extensions case-insensitively", () => {
		expect(isMacBundleDirectory("/Users/a/Recordings/MyApp.app")).toBe(true);
		expect(isMacBundleDirectory("/Users/a/Recordings/Installer.PKG")).toBe(true);
		expect(isMacBundleDirectory("/Users/a/Recordings/Action.workflow")).toBe(true);
		expect(isMacBundleDirectory("/Users/a/Recordings/normal-folder")).toBe(false);
		expect(isMacBundleDirectory("/Users/a/Recordings")).toBe(false);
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
		base = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-real-")));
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

	it("rejects a multi-hop symlink chain ending in a UNC share before traversing child paths", async () => {
		const hop1 = path.join(recordingsDir, "hop1");
		const hop2 = path.join(outsideDir, "hop2");
		if (!(await link(hop2, hop1, "junction"))) return;
		const targetFile = path.join(hop1, "take.mp4");
		const realLstat = fs.lstat.bind(fs);
		const realReadlink = fs.readlink.bind(fs);
		const lstatSpy = vi.spyOn(fs, "lstat").mockImplementation(async (p) => {
			if (path.basename(String(p)) === "hop2") {
				return { isSymbolicLink: () => true } as Awaited<ReturnType<typeof fs.lstat>>;
			}
			return realLstat(p);
		});
		const readlinkSpy = vi.spyOn(fs, "readlink").mockImplementation(async (p) => {
			if (path.basename(String(p)) === "hop2") {
				return "\\\\attacker\\share";
			}
			return realReadlink(p);
		});
		const realpathSpy = vi.spyOn(fs, "realpath");
		try {
			expect(await resolveRealRevealPath(targetFile, realOptions())).toBeNull();
			expect(await hasUncSymlinkAncestor(targetFile)).toBe(true);
			expect(lstatSpy.mock.calls.some(([p]) => String(p).endsWith("take.mp4"))).toBe(false);
			expect(realpathSpy).not.toHaveBeenCalled();
		} finally {
			lstatSpy.mockRestore();
			readlinkSpy.mockRestore();
			realpathSpy.mockRestore();
		}
	});

	it("rejects a relative multi-hop symlink chain ending in a UNC share", async () => {
		const sub = path.join(recordingsDir, "sub");
		await fs.mkdir(sub);
		const hop1 = path.join(sub, "hop1");
		try {
			await fs.symlink("../../outside/hop2", hop1, "dir");
		} catch (error) {
			const code = (error as NodeJS.ErrnoException).code;
			if (code === "EPERM" || code === "EINVAL") return;
			throw error;
		}
		const targetFile = path.join(hop1, "take.mp4");
		const realLstat = fs.lstat.bind(fs);
		const realReadlink = fs.readlink.bind(fs);
		const lstatSpy = vi.spyOn(fs, "lstat").mockImplementation(async (p) => {
			if (path.basename(String(p)) === "hop2") {
				return { isSymbolicLink: () => true } as Awaited<ReturnType<typeof fs.lstat>>;
			}
			return realLstat(p);
		});
		const readlinkSpy = vi.spyOn(fs, "readlink").mockImplementation(async (p) => {
			if (path.basename(String(p)) === "hop2") {
				return "//attacker/share";
			}
			return realReadlink(p);
		});
		try {
			expect(await hasUncSymlinkAncestor(targetFile)).toBe(true);
			expect(lstatSpy.mock.calls.some(([p]) => String(p).endsWith("take.mp4"))).toBe(false);
		} finally {
			lstatSpy.mockRestore();
			readlinkSpy.mockRestore();
		}
	});

	it("rejects symlink cycles cleanly", async () => {
		const loopA = path.join(recordingsDir, "loopA");
		const loopB = path.join(recordingsDir, "loopB");
		if (!(await link(loopB, loopA, "junction"))) return;
		if (!(await link(loopA, loopB, "junction"))) return;
		const targetFile = path.join(loopA, "take.mp4");
		expect(await resolveRealRevealPath(targetFile, realOptions())).toBeNull();
		expect(await hasUncSymlinkAncestor(targetFile)).toBe(true);
	});

	it("allows revealing an explicitly approved export inside a local directory link while keeping unapproved paths rejected", async () => {
		const junction = path.join(recordingsDir, "exports");
		if (!(await link(outsideDir, junction, "junction"))) return;
		await fs.writeFile(path.join(outsideDir, "export.mp4"), "x");
		const exported = path.join(junction, "export.mp4");

		expect(await resolveRealRevealPath(exported, realOptions([exported]))).toBe(
			path.resolve(exported),
		);
		expect(await resolveRealRevealDirectory(junction, realOptions([exported]))).toBe(
			await fs.realpath(outsideDir),
		);
		expect(await resolveRealRevealPath(exported, realOptions())).toBeNull();
		expect(await resolveRealRevealDirectory(junction, realOptions())).toBeNull();
	});

	it.skipIf(process.platform === "win32")(
		"rejects an unapproved file behind a symlink whose name contains a literal backslash on POSIX",
		async () => {
			const trickyLink = path.join(recordingsDir, "hidden\\local");
			await fs.symlink(outsideDir, trickyLink);
			await fs.writeFile(path.join(outsideDir, "take.mp4"), "x");
			expect(
				await resolveRealRevealPath(path.join(trickyLink, "take.mp4"), realOptions()),
			).toBeNull();
		},
	);

	it.skipIf(process.platform === "win32")(
		"does not split a literal backslash inside a POSIX symlink target when checking UNC chains",
		async () => {
			const hop1 = path.join(recordingsDir, "hop1");
			const hop2 = path.join(outsideDir, "dir\\sub");
			await fs.symlink(hop2, hop1);
			const targetFile = path.join(hop1, "take.mp4");
			const realLstat = fs.lstat.bind(fs);
			const realReadlink = fs.readlink.bind(fs);
			const lstatSpy = vi.spyOn(fs, "lstat").mockImplementation(async (p) => {
				if (path.basename(String(p)) === "dir\\sub") {
					return { isSymbolicLink: () => true } as Awaited<ReturnType<typeof fs.lstat>>;
				}
				return realLstat(p);
			});
			const readlinkSpy = vi.spyOn(fs, "readlink").mockImplementation(async (p) => {
				if (path.basename(String(p)) === "dir\\sub") {
					return "\\\\attacker\\share";
				}
				return realReadlink(p);
			});
			try {
				expect(await resolveRealRevealPath(targetFile, realOptions())).toBeNull();
				expect(await hasUncSymlinkAncestor(targetFile)).toBe(true);
				expect(lstatSpy.mock.calls.some(([p]) => String(p).endsWith("take.mp4"))).toBe(false);
			} finally {
				lstatSpy.mockRestore();
				readlinkSpy.mockRestore();
			}
		},
	);

	it("rejects mixed-slash UNC symlink targets before traversing child paths", async () => {
		const linkDir = path.join(recordingsDir, "mixed");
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
				return "\\/attacker\\share\\dir";
			}
			return realReadlink(p);
		});
		try {
			expect(await resolveRealRevealPath(targetFile, realOptions())).toBeNull();
			expect(await hasUncSymlinkAncestor(targetFile)).toBe(true);
			expect(lstatSpy.mock.calls.some(([p]) => String(p).endsWith("take.mp4"))).toBe(false);
		} finally {
			lstatSpy.mockRestore();
			readlinkSpy.mockRestore();
		}
	});

	it("rejects root-relative and NT namespace symlink targets when platform is win32", async () => {
		const linkDir = path.join(recordingsDir, "winlink");
		const targetFile = path.join(linkDir, "take.mp4");
		const realLstat = fs.lstat.bind(fs);
		const lstatSpy = vi.spyOn(fs, "lstat").mockImplementation(async (p) => {
			if (path.resolve(String(p)) === path.resolve(linkDir)) {
				return { isSymbolicLink: () => true } as Awaited<ReturnType<typeof fs.lstat>>;
			}
			return realLstat(p);
		});
		const readlinkSpy = vi.spyOn(fs, "readlink");
		try {
			readlinkSpy.mockResolvedValueOnce("\\??\\UNC\\attacker\\share");
			expect(await hasUncSymlinkAncestor(targetFile, "win32")).toBe(true);
			readlinkSpy.mockResolvedValueOnce("\\outside\\folder");
			expect(await hasUncSymlinkAncestor(targetFile, "win32")).toBe(true);
		} finally {
			lstatSpy.mockRestore();
			readlinkSpy.mockRestore();
		}
	});

	it("rejects a missing file behind an escaping symlink to close the existence oracle", async () => {
		const escapeLink = path.join(recordingsDir, "escape");
		if (!(await link(outsideDir, escapeLink, "junction"))) return;
		expect(
			await resolveRealRevealPath(path.join(escapeLink, "missing.mp4"), realOptions()),
		).toBeNull();
	});

	it("allows opening a symlinked allowed directory root while rejecting nested symlinks", async () => {
		const symlinkedRoot = path.join(base, "recordings-link");
		if (!(await link(recordingsDir, symlinkedRoot, "junction"))) return;
		const nested = path.join(recordingsDir, "nested");
		if (!(await link(outsideDir, nested, "junction"))) return;

		const opts = { allowedDirs: [symlinkedRoot], approvedPaths: new Set<string>() };
		expect(await resolveRealRevealDirectory(symlinkedRoot, opts)).toBe(
			await fs.realpath(recordingsDir),
		);
		expect(await resolveRealRevealDirectory(nested, opts)).toBeNull();
	});
});
