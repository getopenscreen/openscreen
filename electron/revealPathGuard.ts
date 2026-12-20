// Path checks for the IPC handlers that show a file to the user ("Show in folder",
// "Save a raw copy"). The renderer picks the path, so the main process decides whether that
// path is one the app has any business showing.
//
// Kept out of `ipc/handlers.ts` and `main.ts` so it can be unit-tested: both have side effects
// at import time.

import fs from "node:fs/promises";
import path from "node:path";

export interface RevealPathOptions {
	/** Folders the app owns: recordings, projects. Anything inside them is allowed. */
	allowedDirs: readonly string[];
	/** Files the user picked or a project declared (`approveFilePath` in `ipc/handlers.ts`). */
	approvedPaths: ReadonlySet<string>;
	/** Overridable for tests; Windows compares paths without regard to case. */
	platform?: NodeJS.Platform;
}

/** Media a "Save a raw copy" may hand out: recordings, imported audio, and stills. */
const RAW_COPY_EXTENSIONS = new Set([
	".mp4",
	".mov",
	".m4v",
	".webm",
	".mkv",
	".avi",
	".wmv",
	".mp3",
	".wav",
	".m4a",
	".aac",
	".flac",
	".ogg",
	".oga",
	".opus",
	".png",
	".jpg",
	".jpeg",
	".webp",
	".gif",
]);

/** Cap input length before scanning path segments (Linux PATH_MAX is 4096). */
const MAX_REVEAL_PATH_LENGTH = 4096;

/** `\\server\share` and `//server/share`, also `\\?\` device paths: a network or device path. */
export function isUncPath(filePath: string): boolean {
	return filePath.startsWith("\\\\") || filePath.startsWith("//");
}

function fold(value: string, platform: NodeJS.Platform): string {
	return platform === "win32" ? value.toLowerCase() : value;
}

function isWithin(candidate: string, dir: string, platform: NodeJS.Platform): boolean {
	const relative = path.relative(fold(dir, platform), fold(candidate, platform));
	if (relative === "") return true;
	if (path.isAbsolute(relative)) return false;
	return relative !== ".." && !relative.startsWith(`..${path.sep}`);
}

function resolveAbsolute(value: unknown): string | null {
	if (typeof value !== "string") return null;
	const trimmed = value.trim();
	if (trimmed === "" || trimmed.length > MAX_REVEAL_PATH_LENGTH || trimmed.includes("\0")) {
		return null;
	}
	if (isUncPath(trimmed) || !path.isAbsolute(trimmed)) return null;
	const resolved = path.resolve(trimmed);
	if (resolved.length > MAX_REVEAL_PATH_LENGTH) return null;
	return resolved;
}

/**
 * The resolved path when it may be shown to the user, otherwise null: a non-string, an empty or
 * relative path, a network path, or any path outside the app's folders and approved files.
 */
export function validateRevealPath(filePath: unknown, options: RevealPathOptions): string | null {
	const resolved = resolveAbsolute(filePath);
	if (!resolved) return null;
	const platform = options.platform ?? process.platform;
	const folded = fold(resolved, platform);
	for (const approved of options.approvedPaths) {
		if (fold(approved, platform) === folded) return resolved;
	}
	for (const dir of options.allowedDirs) {
		if (isWithin(resolved, path.resolve(dir), platform)) return resolved;
	}
	return null;
}

/**
 * Whether a folder may be opened: one of the app's own folders (or inside one), or the folder
 * holding an approved file. Used when the file itself has gone and its folder is the fallback.
 */
export function validateRevealDirectory(
	dirPath: unknown,
	options: RevealPathOptions,
): string | null {
	const resolved = resolveAbsolute(dirPath);
	if (!resolved) return null;
	const platform = options.platform ?? process.platform;
	const folded = fold(resolved, platform);
	for (const approved of options.approvedPaths) {
		if (fold(path.dirname(approved), platform) === folded) return resolved;
	}
	for (const dir of options.allowedDirs) {
		if (isWithin(resolved, path.resolve(dir), platform)) return resolved;
	}
	return null;
}

export function isAllowedRawCopyExtension(filePath: string): boolean {
	return RAW_COPY_EXTENSIONS.has(path.extname(filePath).toLowerCase());
}

async function realPathOrNull(target: string): Promise<string | null> {
	try {
		return await fs.realpath(target);
	} catch {
		return null;
	}
}

/** Yields each path prefix below the filesystem root, shallowest first (including `resolved`). */
function* iterPathPrefixes(resolved: string): Generator<string> {
	const root = path.parse(resolved).root;
	let index = root.length;
	while (index < resolved.length) {
		while (index < resolved.length && resolved[index] === path.sep) index++;
		if (index >= resolved.length) break;
		let end = resolved.indexOf(path.sep, index);
		if (end === -1) end = resolved.length;
		yield resolved.slice(0, end);
		index = end + 1;
	}
}

function errnoCode(error: unknown): string {
	return (error as NodeJS.ErrnoException)?.code ?? "";
}

/**
 * Inspects each ancestor with `lstat` + `readlink` (neither follows a link) so a symlink pointing
 * to a network share (`\\server\share` or `//server/share`) is rejected before any lookup
 * traverses it and triggers SMB authentication on Windows.
 */
export async function hasUncSymlinkAncestor(target: string): Promise<boolean> {
	if (target.length > MAX_REVEAL_PATH_LENGTH) return true;
	const resolved = path.resolve(target);
	if (resolved.length > MAX_REVEAL_PATH_LENGTH || isUncPath(resolved)) return true;
	for (const prefix of iterPathPrefixes(resolved)) {
		let stats: Awaited<ReturnType<typeof fs.lstat>>;
		try {
			stats = await fs.lstat(prefix);
		} catch (error) {
			const code = errnoCode(error);
			if (code === "ENOENT" || code === "ENOTDIR") return false;
			return true;
		}
		if (stats.isSymbolicLink()) {
			const linkTarget = await fs.readlink(prefix).catch(() => null);
			if (!linkTarget || isUncPath(linkTarget)) return true;
		}
	}
	return false;
}

/**
 * The lexical checks above look at the string only. A symlink or junction inside an allowed
 * folder passes them and still leads anywhere: to another user's file, or to a network share
 * whose open makes Windows send credentials to it. So, before traversing any path component:
 *  - every ancestor is checked with `lstat` + `readlink`, refusing links to network paths
 *    before `realpath` or a deeper `lstat` could follow them;
 *  - the leaf itself, or any link strictly inside an allowed folder, is refused;
 *  - the real location (every folder on the way resolved) must not be a network path;
 *  - unless the user approved this exact path, the real location must lie inside the real
 *    location of an allowed folder.
 * Something that does not exist is returned as it is, for the caller to report as missing.
 */
async function confirmReal(
	lexical: string,
	options: RevealPathOptions,
	approvedFolders: (approved: string) => string,
): Promise<string | null> {
	const platform = options.platform ?? process.platform;
	const folded = fold(lexical, platform);
	const resolvedAllowedDirs = options.allowedDirs.map((dir) => path.resolve(dir));
	for (const prefix of iterPathPrefixes(lexical)) {
		let prefixStats: Awaited<ReturnType<typeof fs.lstat>>;
		try {
			prefixStats = await fs.lstat(prefix);
		} catch (error) {
			const code = errnoCode(error);
			if (code === "ENOENT" || code === "ENOTDIR") return lexical;
			return null;
		}
		if (prefixStats.isSymbolicLink()) {
			const linkTarget = await fs.readlink(prefix).catch(() => null);
			if (!linkTarget || isUncPath(linkTarget)) return null;
			const foldedPrefix = fold(prefix, platform);
			if (foldedPrefix === folded) return null;
			for (const resolvedDir of resolvedAllowedDirs) {
				if (
					isWithin(prefix, resolvedDir, platform) &&
					foldedPrefix !== fold(resolvedDir, platform)
				) {
					return null;
				}
			}
		}
	}
	let stats: Awaited<ReturnType<typeof fs.lstat>>;
	try {
		stats = await fs.lstat(lexical);
	} catch {
		return lexical;
	}
	if (stats.isSymbolicLink()) return null;
	const real = await realPathOrNull(lexical);
	if (!real || isUncPath(real)) return null;
	for (const approved of options.approvedPaths) {
		if (fold(approvedFolders(approved), platform) === folded) return lexical;
	}
	for (const resolvedDir of resolvedAllowedDirs) {
		const realDir = await realPathOrNull(resolvedDir);
		if (realDir && isWithin(real, realDir, platform)) return lexical;
	}
	return null;
}

/**
 * `validateRevealPath` plus the checks on what the path really is. Use this one before
 * touching the file system; the synchronous one is for the string alone.
 */
export async function resolveRealRevealPath(
	filePath: unknown,
	options: RevealPathOptions,
): Promise<string | null> {
	const lexical = validateRevealPath(filePath, options);
	if (!lexical) return null;
	return confirmReal(lexical, options, (approved) => approved);
}

/** The same for a folder that is about to be opened. */
export async function resolveRealRevealDirectory(
	dirPath: unknown,
	options: RevealPathOptions,
): Promise<string | null> {
	const lexical = validateRevealDirectory(dirPath, options);
	if (!lexical) return null;
	return confirmReal(lexical, options, (approved) => path.dirname(approved));
}
