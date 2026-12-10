import fs from "node:fs/promises";
import path from "node:path";
import { normalizeProjectMedia } from "../../src/lib/recordingSession";

const RECORDING_SESSION_SUFFIX = ".session.json";
const MEDIA_LINKS_REGISTRY_FILE = "media-links.registry.json";

export interface RecordingLibraryItem {
	/** Absolute path to the video file on disk. */
	path: string;
	/** Canonicalized path used for matching against project assets. */
	normalizedPath: string;
	/** Basename of the recording file. */
	fileName: string;
	/** File size in bytes. */
	sizeBytes: number;
	/** Actual recording timestamp from `.session.json` when available, otherwise `mtimeMs`. */
	recordedAtMs: number;
	/** File modification timestamp in milliseconds. */
	mtimeMs: number;
	/** Whether `recordedAtMs` came from `.session.json` metadata. */
	hasSessionMetadata: boolean;
	/** Whether a linked webcam companion file was detected. */
	hasCameraCompanion: boolean;
}

export type RecordingDirectoryErrorReason =
	| "not_allowed"
	| "not_found"
	| "not_directory"
	| "unreadable";

export type ListRecordingDirectoryResult =
	| {
			success: true;
			directory: string;
			items: RecordingLibraryItem[];
	  }
	| {
			success: false;
			directory: string;
			reason: RecordingDirectoryErrorReason;
			message: string;
	  };

interface SessionRecord {
	screenPathNorm?: string;
	screenBaseName: string;
	webcamPathNorm?: string;
	webcamBaseName?: string;
	createdAtMs?: number;
}

export function normalizeComparePath(
	filePath: string,
	platform: NodeJS.Platform = process.platform,
): string {
	const resolved = path.resolve(filePath);
	return platform === "win32" ? resolved.toLowerCase() : resolved;
}

export async function canonicalizeComparePath(
	filePath: string,
	platform: NodeJS.Platform = process.platform,
): Promise<string> {
	const resolved = path.resolve(filePath);
	try {
		const real = await fs.realpath(resolved);
		return platform === "win32" ? real.toLowerCase() : real;
	} catch {
		return platform === "win32" ? resolved.toLowerCase() : resolved;
	}
}

export async function isDirectoryApproved(
	requestedDir: string,
	approvedDirs: Iterable<string>,
	platform: NodeJS.Platform = process.platform,
): Promise<boolean> {
	if (!requestedDir.trim()) return false;
	const target = await canonicalizeComparePath(requestedDir, platform);
	const targetResolved = normalizeComparePath(requestedDir, platform);
	for (const candidate of approvedDirs) {
		if (!candidate) continue;
		const approvedResolved = normalizeComparePath(candidate, platform);
		if (approvedResolved === targetResolved) return true;
		const approvedCanonical = await canonicalizeComparePath(candidate, platform);
		if (approvedCanonical === target) return true;
	}
	return false;
}

function isWithinCanonicalDir(
	targetPath: string,
	baseDir: string,
	platform: NodeJS.Platform,
): boolean {
	const sep = platform === "win32" ? "\\" : "/";
	const normalizedBase = baseDir.endsWith(sep) ? baseDir.slice(0, -1) : baseDir;
	return targetPath === normalizedBase || targetPath.startsWith(`${normalizedBase}${sep}`);
}

function isWebcamCompanionName(fileName: string): boolean {
	const stem = path.parse(fileName).name.toLowerCase();
	return stem.endsWith("-webcam");
}

async function readSessionRecord(
	manifestPath: string,
	platform: NodeJS.Platform,
): Promise<SessionRecord | null> {
	try {
		const raw = JSON.parse(await fs.readFile(manifestPath, "utf-8")) as Record<string, unknown>;
		const media = normalizeProjectMedia(raw);
		if (!media) return null;
		const createdAtMs =
			typeof raw.createdAt === "number" && Number.isFinite(raw.createdAt) && raw.createdAt > 0
				? raw.createdAt
				: undefined;
		const screenPathNorm = await canonicalizeComparePath(media.screenVideoPath, platform);
		const webcamPathNorm = media.webcamVideoPath
			? await canonicalizeComparePath(media.webcamVideoPath, platform)
			: undefined;
		return {
			screenPathNorm,
			screenBaseName: path.basename(media.screenVideoPath),
			webcamPathNorm,
			webcamBaseName: media.webcamVideoPath ? path.basename(media.webcamVideoPath) : undefined,
			createdAtMs,
		};
	} catch {
		return null;
	}
}

async function readRegistryWebcamPaths(
	registryDirs: readonly string[],
	platform: NodeJS.Platform,
): Promise<Set<string>> {
	const excluded = new Set<string>();
	const seenDirs = new Set<string>();
	for (const dir of registryDirs) {
		const key = normalizeComparePath(dir, platform);
		if (seenDirs.has(key)) continue;
		seenDirs.add(key);
		const filePath = path.join(dir, MEDIA_LINKS_REGISTRY_FILE);
		try {
			const parsed = JSON.parse(await fs.readFile(filePath, "utf-8")) as {
				entries?: Array<{ webcamVideoPath?: unknown }>;
			};
			if (!Array.isArray(parsed.entries)) continue;
			for (const entry of parsed.entries) {
				if (typeof entry?.webcamVideoPath !== "string" || !entry.webcamVideoPath.trim()) continue;
				excluded.add(normalizeComparePath(entry.webcamVideoPath, platform));
				excluded.add(await canonicalizeComparePath(entry.webcamVideoPath, platform));
			}
		} catch {
			// Registry file absent or malformed — safe to ignore.
		}
	}
	return excluded;
}

function classifyFsError(error: unknown): {
	reason: RecordingDirectoryErrorReason;
	message: string;
} {
	const code = (error as NodeJS.ErrnoException | undefined)?.code;
	const message = error instanceof Error ? error.message : String(error);
	if (code === "ENOENT") {
		return { reason: "not_found", message };
	}
	if (code === "ENOTDIR") {
		return { reason: "not_directory", message };
	}
	return { reason: "unreadable", message };
}

export interface ListRecordingDirectoryOptions {
	allowedExtensions: ReadonlySet<string>;
	registryBaseDirs?: readonly string[];
	/** Canonical containment roots permitted for symlink targets (defaults to the listed dir). */
	allowedTargetDirs?: readonly string[];
	platform?: NodeJS.Platform;
}

export async function listRecordingDirectory(
	dirPath: string,
	options: ListRecordingDirectoryOptions,
): Promise<ListRecordingDirectoryResult> {
	const platform = options.platform ?? process.platform;
	const resolvedDir = path.resolve(dirPath);

	let dirStat: Awaited<ReturnType<typeof fs.stat>>;
	try {
		dirStat = await fs.stat(resolvedDir);
	} catch (error) {
		const classified = classifyFsError(error);
		return {
			success: false,
			directory: resolvedDir,
			reason: classified.reason,
			message: classified.message,
		};
	}

	if (!dirStat.isDirectory()) {
		return {
			success: false,
			directory: resolvedDir,
			reason: "not_directory",
			message: "Path is not a directory",
		};
	}

	let entries: Array<{ name: string; isFile: () => boolean; isSymbolicLink: () => boolean }>;
	try {
		entries = await fs.readdir(resolvedDir, { withFileTypes: true });
	} catch (error) {
		const classified = classifyFsError(error);
		return {
			success: false,
			directory: resolvedDir,
			reason: classified.reason,
			message: classified.message,
		};
	}

	const sessionPaths: string[] = [];
	const videoCandidates: Array<{ fileName: string; fullPath: string }> = [];

	for (const entry of entries) {
		if (!entry.isFile() && !entry.isSymbolicLink()) continue;
		const fullPath = path.join(resolvedDir, entry.name);
		if (entry.name.toLowerCase().endsWith(RECORDING_SESSION_SUFFIX)) {
			sessionPaths.push(fullPath);
			continue;
		}
		const ext = path.extname(entry.name).toLowerCase();
		if (options.allowedExtensions.has(ext)) {
			videoCandidates.push({ fileName: entry.name, fullPath });
		}
	}

	const excludedWebcamPaths = await readRegistryWebcamPaths(
		[resolvedDir, ...(options.registryBaseDirs ?? [])],
		platform,
	);
	const videoCandidateNames = new Set(
		videoCandidates.map((candidate) =>
			platform === "win32" ? candidate.fileName.toLowerCase() : candidate.fileName,
		),
	);
	const excludedWebcamNames = new Set<string>();
	const sessionByScreenPath = new Map<string, SessionRecord>();
	const sessionByManifestStem = new Map<string, SessionRecord>();

	for (const manifestPath of sessionPaths) {
		const record = await readSessionRecord(manifestPath, platform);
		if (!record) continue;
		if (record.screenPathNorm) {
			sessionByScreenPath.set(record.screenPathNorm, record);
		}
		const manifestName = path.basename(manifestPath);
		const manifestStem = manifestName.slice(0, -RECORDING_SESSION_SUFFIX.length).toLowerCase();
		sessionByManifestStem.set(manifestStem, record);

		if (record.webcamPathNorm) {
			excludedWebcamPaths.add(record.webcamPathNorm);
		}
		// Only apply basename fallback for relocated companion webcams when the
		// session's own screen recording is also present beside the manifest here.
		const screenNameKey =
			platform === "win32" ? record.screenBaseName.toLowerCase() : record.screenBaseName;
		if (record.webcamBaseName && videoCandidateNames.has(screenNameKey)) {
			excludedWebcamNames.add(
				platform === "win32" ? record.webcamBaseName.toLowerCase() : record.webcamBaseName,
			);
		}
	}

	const canonicalAllowedBases = await Promise.all(
		[resolvedDir, ...(options.allowedTargetDirs ?? [])].map((dir) =>
			canonicalizeComparePath(dir, platform),
		),
	);

	const items: RecordingLibraryItem[] = [];
	for (const candidate of videoCandidates) {
		if (isWebcamCompanionName(candidate.fileName)) continue;
		const nameKey = platform === "win32" ? candidate.fileName.toLowerCase() : candidate.fileName;
		if (excludedWebcamNames.has(nameKey)) continue;

		let stat: Awaited<ReturnType<typeof fs.stat>>;
		let realTargetPath: string;
		try {
			realTargetPath = await fs.realpath(candidate.fullPath);
			stat = await fs.stat(realTargetPath);
		} catch {
			// File disappeared, broken symlink, or became unreadable mid-scan.
			continue;
		}
		if (!stat.isFile()) continue;

		// Reject symlinks whose real target does not have an allowed video extension
		// or escapes the browsed directory / approved read locations.
		const targetExt = path.extname(realTargetPath).toLowerCase();
		if (!options.allowedExtensions.has(targetExt)) continue;

		const resolvedPath = path.resolve(candidate.fullPath);
		const normalizedPath = platform === "win32" ? realTargetPath.toLowerCase() : realTargetPath;
		if (
			!canonicalAllowedBases.some((base) => isWithinCanonicalDir(normalizedPath, base, platform))
		) {
			continue;
		}
		const resolvedKey = normalizeComparePath(resolvedPath, platform);
		if (excludedWebcamPaths.has(normalizedPath) || excludedWebcamPaths.has(resolvedKey)) {
			continue;
		}

		const stem = path.parse(candidate.fileName).name.toLowerCase();
		const siblingSession = sessionByManifestStem.get(stem);
		const matchedSibling =
			siblingSession &&
			(siblingSession.screenBaseName === candidate.fileName ||
				(platform === "win32" &&
					siblingSession.screenBaseName.toLowerCase() === candidate.fileName.toLowerCase()))
				? siblingSession
				: undefined;
		const session = sessionByScreenPath.get(normalizedPath) ?? matchedSibling;

		const hasSessionMetadata = session?.createdAtMs !== undefined;
		const recordedAtMs = session?.createdAtMs ?? stat.mtimeMs;

		items.push({
			path: resolvedPath,
			normalizedPath,
			fileName: candidate.fileName,
			sizeBytes: stat.size,
			recordedAtMs,
			mtimeMs: stat.mtimeMs,
			hasSessionMetadata,
			hasCameraCompanion: Boolean(session?.webcamPathNorm),
		});
	}

	items.sort((a, b) => {
		if (b.recordedAtMs !== a.recordedAtMs) return b.recordedAtMs - a.recordedAtMs;
		return a.fileName.localeCompare(b.fileName);
	});

	return {
		success: true,
		directory: resolvedDir,
		items,
	};
}
