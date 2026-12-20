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

/** Extensions macOS treats as executable/launchable bundles (directories on disk). */
const MAC_BUNDLE_EXTENSIONS = new Set([
	".app",
	".workflow",
	".action",
	".scptd",
	".pkg",
	".mpkg",
	".prefpane",
	".saver",
	".qlgenerator",
	".plugin",
	".bundle",
	".osax",
	".xpc",
	".kext",
	".framework",
]);

/** On macOS, `shell.openPath` launches bundle directories instead of opening them in Finder. */
export function isMacBundleDirectory(dirPath: string): boolean {
	return MAC_BUNDLE_EXTENSIONS.has(path.extname(path.basename(dirPath)).toLowerCase());
}

/** Cap input length before scanning path segments (Linux PATH_MAX is 4096). */
const MAX_REVEAL_PATH_LENGTH = 4096;

/** Standard POSIX symlink hop cap (SYMLOOP_MAX) to reject loops and deep indirection. */
const MAX_SYMLINK_HOPS = 40;

/**
 * `\\server\share`, `//server/share`, mixed-slash `\/` and `/\`, and device paths (`\\?\`, `\/?\`):
 * Windows normalizes both slash directions identically before SMB authentication.
 */
export function isUncPath(filePath: string): boolean {
	return /^[\\/]{2}/.test(filePath);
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
	if (resolved.length > MAX_REVEAL_PATH_LENGTH || isUncPath(resolved)) return null;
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

type SafeWalkResult =
	| { status: "unsafe" }
	| { status: "missing"; realPath: string; traversedSymlink: boolean }
	| { status: "ok"; realPath: string; leafIsSymlink: boolean };

function errnoCode(error: unknown): string {
	return (error as NodeJS.ErrnoException)?.code ?? "";
}

function splitSegments(part: string, platform: NodeJS.Platform): string[] {
	return (platform === "win32" ? part.split(/[\\/]+/) : part.split(/\/+/)).filter(Boolean);
}

function isDriveRelative(target: string): boolean {
	return /^[a-zA-Z]:(?![\\/])/.test(target);
}

/**
 * Walks `resolved` from the filesystem root one component at a time using only `lstat` and
 * `readlink`. Because `current` is kept symlink-free at every iteration, `lstat(candidate)`
 * never causes the OS kernel to traverse a symlink chain before each hop is checked for UNC
 * targets. Stops immediately on the first missing component (`ENOENT`/`ENOTDIR`).
 */
async function walkSafeRealPath(
	resolved: string,
	platform: NodeJS.Platform,
	stopAtLeafSymlink = false,
): Promise<SafeWalkResult> {
	if (resolved.length > MAX_REVEAL_PATH_LENGTH || isUncPath(resolved)) {
		return { status: "unsafe" };
	}
	const root = path.parse(resolved).root;
	let current = root;
	// Reversed stack so pop() is O(1) and prepending symlink target segments is O(k).
	const stack = splitSegments(resolved.slice(root.length), platform).reverse();
	let hops = 0;
	let leafIsSymlink = false;

	while (stack.length > 0) {
		const segment = stack.pop();
		if (!segment || segment === ".") continue;
		if (segment === "..") {
			current = path.dirname(current);
			continue;
		}
		const hasTrailingSep =
			current.endsWith("/") || (platform === "win32" && current.endsWith("\\"));
		const candidate = hasTrailingSep ? `${current}${segment}` : `${current}${path.sep}${segment}`;
		if (candidate.length > MAX_REVEAL_PATH_LENGTH) return { status: "unsafe" };

		let stats: Awaited<ReturnType<typeof fs.lstat>>;
		try {
			stats = await fs.lstat(candidate);
		} catch (error) {
			const code = errnoCode(error);
			if (code === "ENOENT" || code === "ENOTDIR") {
				return { status: "missing", realPath: current, traversedSymlink: hops > 0 };
			}
			return { status: "unsafe" };
		}

		if (stats.isSymbolicLink()) {
			const isLeaf = stack.length === 0;
			if (isLeaf) leafIsSymlink = true;
			if (isLeaf && stopAtLeafSymlink) {
				return { status: "ok", realPath: candidate, leafIsSymlink: true };
			}
			if (++hops > MAX_SYMLINK_HOPS) return { status: "unsafe" };
			const linkTarget = await fs.readlink(candidate).catch(() => null);
			if (
				!linkTarget ||
				linkTarget.trim() === "" ||
				linkTarget.length > MAX_REVEAL_PATH_LENGTH ||
				isUncPath(linkTarget) ||
				// On Windows, reject root-relative (`\foo`, `\??\UNC\...`) and drive-relative (`C:foo`)
				// targets because their drive/object root differs from the symlink's volume.
				(platform === "win32" && (/^[\\/]/.test(linkTarget) || isDriveRelative(linkTarget)))
			) {
				return { status: "unsafe" };
			}
			let targetRest = linkTarget;
			if (path.isAbsolute(linkTarget)) {
				const targetRoot = path.parse(linkTarget).root;
				current = targetRoot;
				targetRest = linkTarget.slice(targetRoot.length);
			}
			const targetSegments = splitSegments(targetRest, platform);
			if (stack.length + targetSegments.length > MAX_REVEAL_PATH_LENGTH) {
				return { status: "unsafe" };
			}
			for (let i = targetSegments.length - 1; i >= 0; i--) {
				stack.push(targetSegments[i]);
			}
			continue;
		}

		current = candidate;
	}

	if (isUncPath(current)) return { status: "unsafe" };
	return { status: "ok", realPath: current, leafIsSymlink };
}

/**
 * Inspects each ancestor and symlink hop with `lstat` + `readlink` (neither follows a chain) so
 * a symlink or chain pointing to a network share (`\\server\share` or `//server/share`) is
 * rejected before any lookup traverses it and triggers SMB authentication on Windows.
 */
export async function hasUncSymlinkAncestor(
	target: string,
	platform: NodeJS.Platform = process.platform,
): Promise<boolean> {
	if (target.length > MAX_REVEAL_PATH_LENGTH) return true;
	const resolved = path.resolve(target);
	const walked = await walkSafeRealPath(resolved, platform, false);
	return walked.status === "unsafe";
}

/**
 * The lexical checks above look at the string only. A symlink or junction inside an allowed
 * folder passes them and still leads anywhere: to another user's file, or to a network share
 * whose open makes Windows send credentials to it. So, walking component by component from root:
 *  - every symlink hop is expanded with `readlink` before any `lstat` traverses it, refusing
 *    network targets, drive-relative targets, or cycles;
 *  - a symlink leaf is refused unless it is the directory of an explicitly approved output path;
 *  - the real location (every folder on the way resolved) must not be a network path;
 *  - unless the user approved this exact path, the real location must lie inside the real
 *    location of an allowed folder.
 * Something that does not exist is returned as it is, for the caller to report as missing.
 */
async function confirmReal(
	lexical: string,
	options: RevealPathOptions,
	approvedFolders: (approved: string) => string,
	allowApprovedLeafSymlink: boolean,
): Promise<string | null> {
	const platform = options.platform ?? process.platform;
	const folded = fold(lexical, platform);
	let isExplicitlyApproved = false;
	for (const approved of options.approvedPaths) {
		if (fold(approvedFolders(approved), platform) === folded) {
			isExplicitlyApproved = true;
			break;
		}
	}
	const resolvedAllowedDirs = options.allowedDirs.map((dir) => path.resolve(dir));
	const isAllowedDirRoot =
		allowApprovedLeafSymlink && resolvedAllowedDirs.some((dir) => fold(dir, platform) === folded);
	const allowLeafSymlink = allowApprovedLeafSymlink && (isExplicitlyApproved || isAllowedDirRoot);
	const walked = await walkSafeRealPath(lexical, platform, !allowLeafSymlink);
	const isWithinAnyAllowedDir = async (realTarget: string): Promise<boolean> => {
		for (const resolvedDir of resolvedAllowedDirs) {
			const walkedDir = await walkSafeRealPath(resolvedDir, platform, false);
			if (walkedDir.status === "ok" && isWithin(realTarget, walkedDir.realPath, platform)) {
				return true;
			}
		}
		return false;
	};
	if (walked.status === "unsafe") return null;
	if (walked.status === "missing") {
		if (
			!isExplicitlyApproved &&
			walked.traversedSymlink &&
			!(await isWithinAnyAllowedDir(walked.realPath))
		) {
			return null;
		}
		return lexical;
	}
	if (walked.leafIsSymlink) {
		if (allowLeafSymlink) {
			// Folder fallback for an approved export saved through a local directory link or a
			// symlinked allowed root: return the verified real local directory for `openPath`.
			return walked.realPath;
		}
		return null;
	}
	if (isExplicitlyApproved) return lexical;
	if (await isWithinAnyAllowedDir(walked.realPath)) return lexical;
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
	return confirmReal(lexical, options, (approved) => approved, false);
}

/** The same for a folder that is about to be opened. */
export async function resolveRealRevealDirectory(
	dirPath: unknown,
	options: RevealPathOptions,
): Promise<string | null> {
	const lexical = validateRevealDirectory(dirPath, options);
	if (!lexical) return null;
	return confirmReal(lexical, options, (approved) => path.dirname(approved), true);
}
