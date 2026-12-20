// Hardened raw-file copy used by the "save-raw-copy" IPC handler. Kept free of `electron` imports
// so every staging, locking, no-replace, and MSIX EXDEV backup/restore branch can be unit-tested.

import { randomBytes } from "node:crypto";
import { constants as fsConstants } from "node:fs";
import fs from "node:fs/promises";
import path from "node:path";
import { hasUncSymlinkAncestor, isUncPath } from "./revealPathGuard";

export interface CopyRawMediaOptions {
	/** Source path already verified by `resolveRealRevealPath` and `isAllowedRawCopyExtension`. */
	source: string;
	/** Destination path chosen by the user via the native Save dialog. */
	destination: string;
	/** Overridable for tests; Windows compares paths without regard to case. */
	platform?: NodeJS.Platform;
	/** Base backoff delay (ms) for transient lock retries; overridable to 0 in tests. */
	retryBaseDelayMs?: number;
}

export type CopyRawMediaResult =
	| { success: true; path: string }
	| { success: false; error: string };

const RETRYABLE_FS_CODES = new Set(["EPERM", "EACCES", "EBUSY"]);
const HARDLINK_UNSUPPORTED_CODES = new Set([
	"EXDEV",
	"EPERM",
	"ENOTSUP",
	"ENOSYS",
	"EMLINK",
	"EINVAL",
]);
const COPY_BUFFER_BYTES = 64 * 1024;
const MAX_FS_RETRIES = 4;
const MAX_RENAME_RETRIES = 5;

function errnoCode(error: unknown): string {
	return (error as NodeJS.ErrnoException)?.code ?? "";
}

async function sleepBackoff(baseMs: number, attempt: number): Promise<void> {
	if (baseMs <= 0) return;
	await new Promise((resolve) => setTimeout(resolve, baseMs * 2 ** attempt));
}

async function unlinkWithRetry(target: string, retryBaseMs: number): Promise<boolean> {
	for (let attempt = 0; ; attempt++) {
		try {
			await fs.unlink(target);
			return true;
		} catch (unlinkError) {
			const code = errnoCode(unlinkError);
			if (code === "ENOENT") return true;
			if (attempt >= MAX_FS_RETRIES || !RETRYABLE_FS_CODES.has(code)) {
				console.warn(`Could not remove temporary copy file "${target}":`, unlinkError);
				return false;
			}
			await sleepBackoff(retryBaseMs, attempt);
		}
	}
}

async function unlinkOwnedFileWithRetry(
	target: string,
	ownerStat: Awaited<ReturnType<typeof fs.stat>>,
	retryBaseMs: number,
): Promise<boolean> {
	for (let attempt = 0; ; attempt++) {
		const current = await fs.lstat(target).catch(() => null);
		if (!current) return true;
		if (!isSameStatIdentity(ownerStat, current)) return false;
		try {
			await fs.unlink(target);
			return true;
		} catch (unlinkError) {
			const code = errnoCode(unlinkError);
			if (code === "ENOENT") return true;
			if (attempt >= MAX_FS_RETRIES || !RETRYABLE_FS_CODES.has(code)) {
				console.warn(`Could not remove partial copy file "${target}":`, unlinkError);
				return false;
			}
			await sleepBackoff(retryBaseMs, attempt);
		}
	}
}

async function copyFileWithRetry(
	from: string,
	to: string,
	mode: number,
	retryBaseMs: number,
): Promise<void> {
	for (let attempt = 0; ; attempt++) {
		try {
			await fs.copyFile(from, to, mode);
			return;
		} catch (copyError) {
			const code = errnoCode(copyError);
			if (attempt >= MAX_FS_RETRIES || !RETRYABLE_FS_CODES.has(code)) throw copyError;
			await sleepBackoff(retryBaseMs, attempt);
		}
	}
}

async function copyFromHandle(
	from: Awaited<ReturnType<typeof fs.open>>,
	to: Awaited<ReturnType<typeof fs.open>>,
): Promise<void> {
	const buffer = Buffer.allocUnsafe(COPY_BUFFER_BYTES);
	let offset = 0;
	for (;;) {
		const { bytesRead } = await from.read(buffer, 0, buffer.length, offset);
		if (bytesRead === 0) break;
		offset += bytesRead;
		let written = 0;
		while (written < bytesRead) {
			const result = await to.write(buffer, written, bytesRead - written);
			written += result.bytesWritten;
		}
	}
}

function isSameStatIdentity(
	a: Awaited<ReturnType<typeof fs.lstat>>,
	b: Awaited<ReturnType<typeof fs.lstat>>,
): boolean {
	return a.ino !== 0 && a.ino === b.ino && a.dev === b.dev;
}

/**
 * Copies `options.source` to `options.destination` without trusting path symlinks, without
 * overwriting the recording itself, and without silently clobbering concurrent writes.
 *
 * - Reads directly from an opened source handle (`O_NOFOLLOW` where supported, plus `dev`/`ino`
 *   verification) so a mid-copy swap cannot redirect the copy.
 * - Stages inside the canonical `realDestDir` so all commit operations stay on the verified dir.
 * - When `destination` did not exist initially, commits atomically via `fs.link` (`EEXIST`-safe),
 *   falling back to freeing staging first and opening with `O_CREAT | O_EXCL` on filesystems that
 *   do not support hard links (e.g. FAT32/exFAT).
 * - When `destination` existed initially, aborts if it is modified, replaced, or deleted during
 *   staging, revalidating before every rename retry and backing up before the MSIX `EXDEV` copy
 *   fallback (#1255). Restore uses `COPYFILE_EXCL` so a concurrent save is never overwritten.
 */
export async function copyRawMediaFile(options: CopyRawMediaOptions): Promise<CopyRawMediaResult> {
	const platform = options.platform ?? process.platform;
	const retryBaseMs = options.retryBaseDelayMs ?? 10;
	const rawDestination = options.destination.trim();
	if (rawDestination === "" || rawDestination.includes("\0")) {
		return { success: false, error: "Invalid destination path" };
	}
	if (isUncPath(rawDestination)) {
		return { success: false, error: "A network location cannot be used" };
	}
	const destination = path.resolve(rawDestination);
	const destDir = path.dirname(destination);
	const baseName = path.basename(destination);
	if (!baseName) {
		return { success: false, error: "Invalid destination path" };
	}
	if (isUncPath(destination) || (await hasUncSymlinkAncestor(destination, platform))) {
		return { success: false, error: "A network location cannot be used" };
	}
	let realDestDir: string;
	try {
		realDestDir = await fs.realpath(destDir);
	} catch {
		return { success: false, error: "Destination folder could not be accessed" };
	}
	if (isUncPath(realDestDir)) {
		return { success: false, error: "A network location cannot be used" };
	}
	const commitDest = path.join(realDestDir, baseName);

	const preStat = await fs.lstat(options.source).catch(() => null);
	if (!preStat?.isFile()) {
		return { success: false, error: "File not found" };
	}

	const openFlags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);
	const staged = path.join(
		realDestDir,
		`.openscreen-copy-${process.pid}-${randomBytes(6).toString("hex")}.tmp`,
	);
	let srcHandle: Awaited<ReturnType<typeof fs.open>> | null = null;
	let dstHandle: Awaited<ReturnType<typeof fs.open>> | null = null;
	// Cleared only when `staged` is renamed into place or confirmed unlinked, so `finally`
	// always retries cleanup after any alternate commit path if an earlier unlink failed.
	let stagedNeedsCleanup = false;

	try {
		srcHandle = await fs.open(options.source, openFlags);
		const srcStat = await srcHandle.stat();
		if (!srcStat.isFile() || (preStat.ino !== 0 && !isSameStatIdentity(preStat, srcStat))) {
			return { success: false, error: "File path is not allowed" };
		}
		const realSource = await fs.realpath(options.source);
		const realDestination = await fs.realpath(commitDest).catch(() => commitDest);
		const initialDest = await fs.lstat(commitDest).catch(() => null);
		const replaced = initialDest?.isFile() ? initialDest : undefined;
		const sameRealPath =
			platform === "win32"
				? realDestination.toLowerCase() === realSource.toLowerCase()
				: realDestination === realSource;
		if (sameRealPath || (replaced && isSameStatIdentity(srcStat, replaced))) {
			return { success: false, error: "The copy cannot replace the recording itself" };
		}

		// Preserve source privacy (e.g. 0600 stays private under umask 022), strip execute bits, and
		// keep owner-write so staging works for read-only sources.
		const createMode = replaced ? 0o600 : (srcStat.mode & 0o666) | 0o200;
		dstHandle = await fs.open(
			staged,
			fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL,
			createMode,
		);
		stagedNeedsCleanup = true;
		await copyFromHandle(srcHandle, dstHandle);
		await dstHandle.close();
		dstHandle = null;

		if (replaced && platform !== "win32") {
			await fs
				.chown(staged, replaced.uid, replaced.gid)
				.catch(() => fs.chown(staged, -1, replaced.gid))
				.catch(() => undefined);
			await fs.chmod(staged, replaced.mode & 0o777).catch(() => undefined);
		}

		if (!initialDest) {
			let linked = false;
			try {
				await fs.link(staged, commitDest);
				linked = true;
			} catch (linkError) {
				const code = errnoCode(linkError);
				if (code === "EEXIST") {
					return { success: false, error: "Destination file changed while saving" };
				}
				if (!HARDLINK_UNSUPPORTED_CODES.has(code)) throw linkError;
			}
			if (linked) {
				if (await unlinkWithRetry(staged, retryBaseMs)) stagedNeedsCleanup = false;
				return { success: true, path: destination };
			}
			// Free staging first so filesystems without hard links (e.g. FAT32/exFAT) never need
			// room for two full copies simultaneously.
			if (await unlinkWithRetry(staged, retryBaseMs)) stagedNeedsCleanup = false;
			let exclHandle: Awaited<ReturnType<typeof fs.open>> | null = null;
			let exclStat: Awaited<ReturnType<typeof fs.stat>> | null = null;
			try {
				exclHandle = await fs.open(
					commitDest,
					fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL,
					createMode,
				);
				exclStat = await exclHandle.stat();
				await copyFromHandle(srcHandle, exclHandle);
				await exclHandle.close();
				exclHandle = null;
				return { success: true, path: destination };
			} catch (exclError) {
				await exclHandle?.close().catch(() => undefined);
				if (exclStat && exclStat.ino !== 0) {
					// Ownership-aware cleanup: reverify dev/ino before every unlink attempt
					// (Node exposes no fd-relative unlinkat; never delete a concurrent replacement).
					await unlinkOwnedFileWithRetry(commitDest, exclStat, retryBaseMs);
				} else if (exclStat) {
					console.warn(
						`Could not verify ownership to clean up partial raw copy at "${commitDest}"`,
					);
				}
				if (errnoCode(exclError) === "EEXIST") {
					return { success: false, error: "Destination file changed while saving" };
				}
				throw exclError;
			}
		}

		const isDestinationChanged = (
			current: Awaited<ReturnType<typeof fs.lstat>> | null,
		): boolean => {
			if (!current) return true;
			return (
				current.isFile() !== initialDest.isFile() ||
				current.isSymbolicLink() !== initialDest.isSymbolicLink() ||
				(initialDest.ino !== 0 && !isSameStatIdentity(initialDest, current)) ||
				current.mtimeMs !== initialDest.mtimeMs ||
				current.size !== initialDest.size
			);
		};

		// Revalidate before each rename retry (Node exposes no atomic replace-only-if-unchanged
		// rename, so this narrows the retry window without making the final step atomic).
		for (let attempt = 0; ; attempt++) {
			if (isDestinationChanged(await fs.lstat(commitDest).catch(() => null))) {
				return { success: false, error: "Destination file changed while saving" };
			}
			try {
				await fs.rename(staged, commitDest);
				stagedNeedsCleanup = false;
				return { success: true, path: destination };
			} catch (renameError) {
				const code = errnoCode(renameError);
				if (code === "EXDEV" && staged.toLowerCase() !== commitDest.toLowerCase()) {
					// MSIX same-directory EXDEV fallback (#1255): back up the existing file first so a
					// mid-copy failure can restore it without overwriting a concurrent replacement.
					const beforeExdev = await fs.lstat(commitDest).catch(() => null);
					if (isDestinationChanged(beforeExdev)) {
						return { success: false, error: "Destination file changed while saving" };
					}
					if (!beforeExdev?.isFile()) {
						throw renameError;
					}
					const backupPath = path.join(
						realDestDir,
						`.openscreen-backup-${process.pid}-${randomBytes(6).toString("hex")}.tmp`,
					);
					try {
						await copyFileWithRetry(commitDest, backupPath, fsConstants.COPYFILE_EXCL, retryBaseMs);
					} catch (backupError) {
						if (errnoCode(backupError) !== "EEXIST") {
							await unlinkWithRetry(backupPath, retryBaseMs);
						}
						throw backupError;
					}
					if (isDestinationChanged(await fs.lstat(commitDest).catch(() => null))) {
						await unlinkWithRetry(backupPath, retryBaseMs);
						return { success: false, error: "Destination file changed while saving" };
					}
					const recoverExdevBackup = async () => {
						// Free staging first so restoring the backup has room even after ENOSPC.
						if (await unlinkWithRetry(staged, retryBaseMs)) stagedNeedsCleanup = false;
						try {
							await copyFileWithRetry(
								backupPath,
								commitDest,
								fsConstants.COPYFILE_EXCL,
								retryBaseMs,
							);
							await unlinkWithRetry(backupPath, retryBaseMs);
						} catch (restoreError) {
							console.error(
								`Could not safely restore destination without overwriting; backup kept at "${backupPath}":`,
								restoreError,
							);
						}
					};
					for (let copyAttempt = 0; ; copyAttempt++) {
						try {
							await fs.copyFile(staged, commitDest, 0);
							break;
						} catch (copyError) {
							const copyCode = errnoCode(copyError);
							if (copyAttempt < MAX_FS_RETRIES && RETRYABLE_FS_CODES.has(copyCode)) {
								await sleepBackoff(retryBaseMs, copyAttempt);
								if (isDestinationChanged(await fs.lstat(commitDest).catch(() => null))) {
									await recoverExdevBackup();
									return { success: false, error: "Destination file changed while saving" };
								}
								continue;
							}
							await recoverExdevBackup();
							throw copyError;
						}
					}
					await unlinkWithRetry(backupPath, retryBaseMs);
					return { success: true, path: destination };
				}
				if (attempt >= MAX_RENAME_RETRIES || !RETRYABLE_FS_CODES.has(code)) throw renameError;
				await sleepBackoff(retryBaseMs, attempt);
			}
		}
	} catch (error) {
		console.error("Failed to save a raw copy:", error);
		return { success: false, error: String(error) };
	} finally {
		await dstHandle?.close().catch(() => undefined);
		await srcHandle?.close().catch(() => undefined);
		if (stagedNeedsCleanup) {
			await unlinkWithRetry(staged, retryBaseMs);
		}
	}
}
