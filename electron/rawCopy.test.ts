import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { copyRawMediaFile } from "./rawCopy";

function errno(code: string, message = code): NodeJS.ErrnoException {
	const err = new Error(message) as NodeJS.ErrnoException;
	err.code = code;
	return err;
}

describe("copyRawMediaFile", () => {
	let rootDir: string;
	let srcDir: string;
	let dstDir: string;
	let source: string;

	beforeEach(async () => {
		rootDir = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-rawcopy-")));
		srcDir = path.join(rootDir, "src");
		dstDir = path.join(rootDir, "dst");
		await fs.mkdir(srcDir);
		await fs.mkdir(dstDir);
		source = path.join(srcDir, "take.mp4");
		await fs.writeFile(source, "raw-video-bytes");
	});

	afterEach(async () => {
		vi.restoreAllMocks();
		await fs.rm(rootDir, { recursive: true, force: true });
	});

	async function listTempArtifacts(dir: string): Promise<string[]> {
		const entries = await fs.readdir(dir);
		return entries.filter((name) => name.startsWith(".openscreen-"));
	}

	it("copies to a new destination atomically and leaves no temp artifacts", async () => {
		const destination = path.join(dstDir, "saved.mp4");
		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result).toEqual({ success: true, path: destination });
		expect(await fs.readFile(destination, "utf8")).toBe("raw-video-bytes");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it.skipIf(process.platform === "win32")(
		"preserves private 0600 permissions and strips execute bits for new destinations",
		async () => {
			await fs.chmod(source, 0o700);
			const destination = path.join(dstDir, "private.mp4");
			const result = await copyRawMediaFile({
				source,
				destination,
				platform: "linux",
				retryBaseDelayMs: 0,
			});
			expect(result.success).toBe(true);
			const mode = (await fs.stat(destination)).mode & 0o777;
			expect(mode).toBe(0o600);
		},
	);

	it("refuses overwriting the recording itself or a hardlink to it", async () => {
		expect(await copyRawMediaFile({ source, destination: source, retryBaseDelayMs: 0 })).toEqual({
			success: false,
			error: "The copy cannot replace the recording itself",
		});

		const hardlink = path.join(dstDir, "same-inode.mp4");
		await fs.link(source, hardlink);
		expect(await copyRawMediaFile({ source, destination: hardlink, retryBaseDelayMs: 0 })).toEqual({
			success: false,
			error: "The copy cannot replace the recording itself",
		});
	});

	it("handles take.mp4 to TAKE.mp4 by pinned platform and volume case sensitivity", async () => {
		const destination = path.join(srcDir, "TAKE.mp4");
		expect(
			await copyRawMediaFile({
				source,
				destination,
				platform: "win32",
				retryBaseDelayMs: 0,
			}),
		).toEqual({
			success: false,
			error: "The copy cannot replace the recording itself",
		});

		const caseInsensitiveVolume = (await fs.lstat(destination).catch(() => null)) !== null;
		const posixResult = await copyRawMediaFile({
			source,
			destination,
			platform: "linux",
			retryBaseDelayMs: 0,
		});
		if (caseInsensitiveVolume) {
			expect(posixResult).toEqual({
				success: false,
				error: "The copy cannot replace the recording itself",
			});
		} else {
			expect(posixResult).toEqual({ success: true, path: destination });
			expect(await fs.readFile(destination, "utf8")).toBe("raw-video-bytes");
		}
	});

	it("returns distinct errors for UNC paths and missing destination folders", async () => {
		expect(
			await copyRawMediaFile({
				source,
				destination: "\\/server\\share\\copy.mp4",
				retryBaseDelayMs: 0,
			}),
		).toEqual({
			success: false,
			error: "A network location cannot be used",
		});

		expect(
			await copyRawMediaFile({
				source,
				destination: path.join(rootDir, "does-not-exist", "copy.mp4"),
				retryBaseDelayMs: 0,
			}),
		).toEqual({
			success: false,
			error: "Destination folder could not be accessed",
		});
	});

	it("aborts with no overwrite when a concurrent writer creates the destination before fs.link", async () => {
		const destination = path.join(dstDir, "race.mp4");
		const realLink = fs.link.bind(fs);
		vi.spyOn(fs, "link").mockImplementation(async (existing, next) => {
			if (path.resolve(String(next)) === path.resolve(destination)) {
				await fs.writeFile(destination, "concurrent-winner");
				throw errno("EEXIST");
			}
			return realLink(existing, next);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result).toEqual({ success: false, error: "Destination file changed while saving" });
		expect(await fs.readFile(destination, "utf8")).toBe("concurrent-winner");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("falls back to O_EXCL when hard links are unsupported and retries staged cleanup in finally", async () => {
		const destination = path.join(dstDir, "fat32.mp4");
		vi.spyOn(fs, "link").mockRejectedValueOnce(errno("ENOTSUP"));
		const realUnlink = fs.unlink.bind(fs);
		let stagedUnlinkCalls = 0;
		vi.spyOn(fs, "unlink").mockImplementation(async (target) => {
			if (path.basename(String(target)).startsWith(".openscreen-copy-")) {
				stagedUnlinkCalls++;
				// Fail all 5 attempts during the pre-copy unlink so finally must retry and remove it.
				if (stagedUnlinkCalls <= 5) throw errno("EBUSY");
			}
			return realUnlink(target);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result).toEqual({ success: true, path: destination });
		expect(stagedUnlinkCalls).toBe(6);
		expect(await fs.readFile(destination, "utf8")).toBe("raw-video-bytes");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("preserves a concurrent replacement if the O_EXCL fallback fails mid-write", async () => {
		const destination = path.join(dstDir, "fat32-race.mp4");
		vi.spyOn(fs, "link").mockRejectedValueOnce(errno("ENOTSUP"));
		const realOpen = fs.open.bind(fs);
		vi.spyOn(fs, "open").mockImplementation(async (target, flags, mode) => {
			const handle = await realOpen(target, flags, mode);
			if (path.resolve(String(target)) === path.resolve(destination)) {
				const realWrite = handle.write.bind(handle);
				vi.spyOn(handle, "write").mockImplementationOnce(async (...args) => {
					await realWrite(...(args as Parameters<typeof realWrite>));
					await fs.unlink(destination);
					await fs.writeFile(destination, "replaced-during-write");
					throw errno("ENOSPC");
				});
			}
			return handle;
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result.success).toBe(false);
		expect(await fs.readFile(destination, "utf8")).toBe("replaced-during-write");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("aborts overwrite when an existing destination is deleted during staging", async () => {
		const destination = path.join(dstDir, "existing.mp4");
		await fs.writeFile(destination, "old-content");
		const realLstat = fs.lstat.bind(fs);
		let destLstatCount = 0;
		vi.spyOn(fs, "lstat").mockImplementation(async (target) => {
			if (path.resolve(String(target)) === path.resolve(destination)) {
				destLstatCount++;
				// Call 1: hasUncSymlinkAncestor, Call 2: initialDest, Call 3: pre-rename check.
				if (destLstatCount === 3) {
					await fs.unlink(destination);
					throw errno("ENOENT");
				}
			}
			return realLstat(target);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result).toEqual({ success: false, error: "Destination file changed while saving" });
		await expect(fs.access(destination)).rejects.toThrow();
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("retries transient EBUSY on rename and detects replacement during retry delay", async () => {
		const destination = path.join(dstDir, "retry.mp4");
		await fs.writeFile(destination, "old-content");
		const realRename = fs.rename.bind(fs);
		let attempts = 0;
		vi.spyOn(fs, "rename").mockImplementation(async (from, to) => {
			attempts++;
			if (attempts === 1) throw errno("EBUSY");
			return realRename(from, to);
		});

		const ok = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(ok).toEqual({ success: true, path: destination });
		expect(attempts).toBe(2);
		expect(await fs.readFile(destination, "utf8")).toBe("raw-video-bytes");

		await fs.writeFile(destination, "original-v2");
		let replacedAttempts = 0;
		vi.spyOn(fs, "rename").mockImplementation(async () => {
			replacedAttempts++;
			await fs.writeFile(destination, "concurrent-v3-longer");
			throw errno("EBUSY");
		});
		const aborted = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(aborted).toEqual({ success: false, error: "Destination file changed while saving" });
		expect(replacedAttempts).toBe(1);
		expect(await fs.readFile(destination, "utf8")).toBe("concurrent-v3-longer");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("backs up on EXDEV and restores safely with COPYFILE_EXCL when copy fails", async () => {
		const destination = path.join(dstDir, "msix.mp4");
		await fs.writeFile(destination, "original-msix");
		vi.spyOn(fs, "rename").mockRejectedValueOnce(errno("EXDEV"));
		const realCopyFile = fs.copyFile.bind(fs);
		vi.spyOn(fs, "copyFile").mockImplementation(async (from, to, mode) => {
			if (
				path.basename(String(from)).startsWith(".openscreen-copy-") &&
				path.resolve(String(to)) === path.resolve(destination)
			) {
				await fs.unlink(destination);
				throw errno("ENOSPC");
			}
			return realCopyFile(from, to, mode);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result.success).toBe(false);
		expect(await fs.readFile(destination, "utf8")).toBe("original-msix");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("keeps backup instead of overwriting a concurrent save during EXDEV restore", async () => {
		const destination = path.join(dstDir, "msix-race.mp4");
		await fs.writeFile(destination, "original-msix");
		vi.spyOn(fs, "rename").mockRejectedValueOnce(errno("EXDEV"));
		const realCopyFile = fs.copyFile.bind(fs);
		vi.spyOn(fs, "copyFile").mockImplementation(async (from, to, mode) => {
			if (
				path.basename(String(from)).startsWith(".openscreen-copy-") &&
				path.resolve(String(to)) === path.resolve(destination)
			) {
				await fs.writeFile(destination, "later-concurrent-save");
				throw errno("ENOSPC");
			}
			return realCopyFile(from, to, mode);
		});
		const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result.success).toBe(false);
		expect(await fs.readFile(destination, "utf8")).toBe("later-concurrent-save");
		const leftovers = await listTempArtifacts(dstDir);
		expect(leftovers.some((name) => name.startsWith(".openscreen-backup-"))).toBe(true);
		expect(leftovers.some((name) => name.startsWith(".openscreen-copy-"))).toBe(false);
		expect(await fs.readFile(path.join(dstDir, leftovers[0]), "utf8")).toBe("original-msix");
		consoleErrorSpy.mockRestore();
	});

	it("does not delete a pre-existing file if EXDEV backup copy fails with EEXIST", async () => {
		const destination = path.join(dstDir, "msix-eexist.mp4");
		await fs.writeFile(destination, "original-msix");
		vi.spyOn(fs, "rename").mockRejectedValueOnce(errno("EXDEV"));
		const unlinkSpy = vi.spyOn(fs, "unlink");
		vi.spyOn(fs, "copyFile").mockRejectedValueOnce(errno("EEXIST"));

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result.success).toBe(false);
		expect(
			unlinkSpy.mock.calls.some(([p]) =>
				path.basename(String(p)).startsWith(".openscreen-backup-"),
			),
		).toBe(false);
		expect(await fs.readFile(destination, "utf8")).toBe("original-msix");
	});

	it("rechecks inode before retrying unlink after EBUSY during O_EXCL cleanup", async () => {
		const destination = path.join(dstDir, "fat32-ebusy-race.mp4");
		vi.spyOn(fs, "link").mockRejectedValueOnce(errno("ENOTSUP"));
		const realOpen = fs.open.bind(fs);
		vi.spyOn(fs, "open").mockImplementation(async (target, flags, mode) => {
			const handle = await realOpen(target, flags, mode);
			if (path.resolve(String(target)) === path.resolve(destination)) {
				const realWrite = handle.write.bind(handle);
				vi.spyOn(handle, "write").mockImplementationOnce(async (...args) => {
					await realWrite(...(args as Parameters<typeof realWrite>));
					throw errno("ENOSPC");
				});
			}
			return handle;
		});
		const realUnlink = fs.unlink.bind(fs);
		let destUnlinkCalls = 0;
		vi.spyOn(fs, "unlink").mockImplementation(async (target) => {
			if (path.resolve(String(target)) === path.resolve(destination)) {
				destUnlinkCalls++;
				if (destUnlinkCalls === 1) {
					const other = path.join(dstDir, "other.tmp");
					await fs.writeFile(other, "concurrent-after-ebusy");
					await fs.rename(other, destination);
					throw errno("EBUSY");
				}
			}
			return realUnlink(target);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result.success).toBe(false);
		expect(destUnlinkCalls).toBe(1);
		expect(await fs.readFile(destination, "utf8")).toBe("concurrent-after-ebusy");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("retries EXDEV overwrite on transient EBUSY when destination is unchanged", async () => {
		const destination = path.join(dstDir, "msix-ebusy-ok.mp4");
		await fs.writeFile(destination, "original-msix");
		vi.spyOn(fs, "rename").mockRejectedValueOnce(errno("EXDEV"));
		const realCopyFile = fs.copyFile.bind(fs);
		let overwriteAttempts = 0;
		vi.spyOn(fs, "copyFile").mockImplementation(async (from, to, mode) => {
			if (
				path.basename(String(from)).startsWith(".openscreen-copy-") &&
				path.resolve(String(to)) === path.resolve(destination)
			) {
				overwriteAttempts++;
				if (overwriteAttempts === 1) throw errno("EBUSY");
			}
			return realCopyFile(from, to, mode);
		});

		const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
		expect(result).toEqual({ success: true, path: destination });
		expect(overwriteAttempts).toBe(2);
		expect(await fs.readFile(destination, "utf8")).toBe("raw-video-bytes");
		expect(await listTempArtifacts(dstDir)).toEqual([]);
	});

	it("aborts EXDEV overwrite retry without clobbering a concurrent save during EBUSY backoff", async () => {
		const destination = path.join(dstDir, "msix-ebusy-race.mp4");
		await fs.writeFile(destination, "original-msix");
		vi.spyOn(fs, "rename").mockRejectedValueOnce(errno("EXDEV"));
		const realCopyFile = fs.copyFile.bind(fs);
		let overwriteAttempts = 0;
		vi.spyOn(fs, "copyFile").mockImplementation(async (from, to, mode) => {
			if (
				path.basename(String(from)).startsWith(".openscreen-copy-") &&
				path.resolve(String(to)) === path.resolve(destination)
			) {
				overwriteAttempts++;
				await fs.writeFile(destination, "concurrent-during-ebusy");
				throw errno("EBUSY");
			}
			return realCopyFile(from, to, mode);
		});
		const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
		try {
			const result = await copyRawMediaFile({ source, destination, retryBaseDelayMs: 0 });
			expect(result).toEqual({ success: false, error: "Destination file changed while saving" });
			expect(overwriteAttempts).toBe(1);
			expect(await fs.readFile(destination, "utf8")).toBe("concurrent-during-ebusy");
			const leftovers = await listTempArtifacts(dstDir);
			expect(leftovers.some((name) => name.startsWith(".openscreen-backup-"))).toBe(true);
			expect(leftovers.some((name) => name.startsWith(".openscreen-copy-"))).toBe(false);
			expect(await fs.readFile(path.join(dstDir, leftovers[0]), "utf8")).toBe("original-msix");
		} finally {
			consoleErrorSpy.mockRestore();
		}
	});
});
