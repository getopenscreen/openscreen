// P4 — media-links registry: a project-independent record of which webcam
// recording and/or cursor-telemetry sidecar go with a given screen-recording
// video file, keyed by a lightweight content fingerprint rather than by path.
//
// The existing sidecar conventions (`<name>.session.json` next to a screen
// recording, `<path>.cursor.json` next to a video) only work while the file
// stays exactly where it was recorded. This registry lets OpenScreen re-find
// the same links after the screen video has been imported into a different
// project from a different location — the caller (electron/ipc/handlers.ts)
// tries the cheap path-adjacency sidecars first and falls back to this
// registry, backfilling an entry once it resolves so future lookups survive
// a later move even if the original sidecar doesn't travel with the file.
//
// ponytail: the fingerprint is deliberately NOT a full-file hash — recordings
// can be an hour of 4K footage, and re-reading gigabytes on every asset-add
// would make importing feel broken. Size + a head/tail byte sample is enough
// to survive move/rename/copy, which is the only scenario this needs to
// solve (not detecting a re-encoded duplicate). Only the hash of each sample is
// stored: the samples are compared for equality and nothing else, and keeping
// their bytes cost about 175 KB of JSON per recording, re-read on every lookup.

import { createHash } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";
import type { CursorCaptureMode } from "../../src/lib/recordingSession";
import { renameWithRetry } from "../atomic-rename";

// ponytail: `baseDir` is passed in by every caller (RECORDINGS_DIR in
// electron/ipc/handlers.ts) rather than imported here, so this module has no
// dependency on Electron and can be unit-tested with a plain temp directory —
// same rationale as DocumentService's constructor-injected `projectsRoot`.

const REGISTRY_FILE_NAME = "media-links.registry.v2.json";
// Where earlier versions keep the raw samples. Read, never written: an app that
// cannot parse the hashes would drop those entries on its next write, so going
// back a version must find its own file as it left it.
const LEGACY_REGISTRY_FILE_NAME = "media-links.registry.json";
const SAMPLE_BYTES = 64 * 1024;

export interface MediaFingerprint {
	sizeBytes: number;
	headSha256: string;
	tailSha256: string;
}

export interface MediaLinkEntry {
	lastKnownPath: string;
	fingerprint: MediaFingerprint;
	webcamVideoPath?: string;
	webcamOffsetMs?: number;
	cursorTelemetryPath?: string;
	cursorCaptureMode?: CursorCaptureMode;
	updatedAt: string;
}

interface MediaLinksRegistryFile {
	version: 2;
	entries: MediaLinkEntry[];
}

const EMPTY_REGISTRY: MediaLinksRegistryFile = { version: 2, entries: [] };

function registryPath(baseDir: string): string {
	return path.join(baseDir, REGISTRY_FILE_NAME);
}

async function readSample(handle: fs.FileHandle, size: number, position: number): Promise<Buffer> {
	const buf = Buffer.alloc(size);
	if (size === 0) return buf;
	await handle.read(buf, 0, size, position);
	return buf;
}

function sha256(sample: Buffer): string {
	return createHash("sha256").update(sample).digest("hex");
}

/**
 * Reads at most `SAMPLE_BYTES` from the head and `SAMPLE_BYTES` from the tail
 * of the file — never the file body — so this stays fast regardless of
 * recording length.
 */
export async function computeFingerprint(filePath: string): Promise<MediaFingerprint> {
	const stat = await fs.stat(filePath);
	const handle = await fs.open(filePath, "r");
	try {
		const headSize = Math.min(SAMPLE_BYTES, stat.size);
		const head = await readSample(handle, headSize, 0);
		const tailSize = Math.min(SAMPLE_BYTES, stat.size);
		const tail = await readSample(handle, tailSize, Math.max(0, stat.size - tailSize));
		return {
			sizeBytes: stat.size,
			headSha256: sha256(head),
			tailSha256: sha256(tail),
		};
	} finally {
		await handle.close();
	}
}

export function fingerprintsMatch(a: MediaFingerprint, b: MediaFingerprint): boolean {
	return (
		a.sizeBytes === b.sizeBytes && a.headSha256 === b.headSha256 && a.tailSha256 === b.tailSha256
	);
}

/**
 * Entries of the legacy file carry the samples themselves as base64. Hashing
 * those gives the same value as hashing the file, so they keep matching.
 */
function storedSampleHash(hash: unknown, legacyBase64: unknown): string | null {
	if (typeof hash === "string") return hash;
	if (typeof legacyBase64 === "string") return sha256(Buffer.from(legacyBase64, "base64"));
	return null;
}

function normalizeEntry(candidate: unknown): MediaLinkEntry | null {
	if (!candidate || typeof candidate !== "object") return null;
	const raw = candidate as Partial<MediaLinkEntry>;
	const fp = raw.fingerprint as
		| (Partial<MediaFingerprint> & { headSampleBase64?: unknown; tailSampleBase64?: unknown })
		| undefined;
	if (typeof raw.lastKnownPath !== "string" || !fp || typeof fp.sizeBytes !== "number") {
		return null;
	}
	const headSha256 = storedSampleHash(fp.headSha256, fp.headSampleBase64);
	const tailSha256 = storedSampleHash(fp.tailSha256, fp.tailSampleBase64);
	if (headSha256 === null || tailSha256 === null) return null;
	return {
		lastKnownPath: raw.lastKnownPath,
		fingerprint: { sizeBytes: fp.sizeBytes, headSha256, tailSha256 },
		...(typeof raw.webcamVideoPath === "string" ? { webcamVideoPath: raw.webcamVideoPath } : {}),
		...(typeof raw.webcamOffsetMs === "number" ? { webcamOffsetMs: raw.webcamOffsetMs } : {}),
		...(typeof raw.cursorTelemetryPath === "string"
			? { cursorTelemetryPath: raw.cursorTelemetryPath }
			: {}),
		...(raw.cursorCaptureMode === "editable-overlay" || raw.cursorCaptureMode === "system"
			? { cursorCaptureMode: raw.cursorCaptureMode }
			: {}),
		updatedAt: typeof raw.updatedAt === "string" ? raw.updatedAt : new Date().toISOString(),
	};
}

/** The entries of one registry file, or null when it is missing or unreadable. */
async function readEntries(filePath: string): Promise<MediaLinkEntry[] | null> {
	try {
		const parsed = JSON.parse(await fs.readFile(filePath, "utf-8"));
		return Array.isArray(parsed?.entries)
			? parsed.entries
					.map((e: unknown) => normalizeEntry(e))
					.filter((e: MediaLinkEntry | null): e is MediaLinkEntry => e !== null)
			: [];
	} catch (error) {
		if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
			console.warn("[media-links] failed to read registry:", error);
		}
		return null;
	}
}

async function modifiedAt(filePath: string): Promise<number | null> {
	try {
		return (await fs.stat(filePath)).mtimeMs;
	} catch {
		return null;
	}
}

/**
 * One recording known to both files. The current entry wins, completed with the
 * links only the legacy one has. An earlier version may have followed the video
 * to a new place, and it does not touch `updatedAt` when it does, so the disk
 * decides: its path is taken when the current one is gone and it is there.
 */
async function mergeEntry(current: MediaLinkEntry, old: MediaLinkEntry): Promise<MediaLinkEntry> {
	const moved =
		current.lastKnownPath !== old.lastKnownPath &&
		(await modifiedAt(current.lastKnownPath)) === null &&
		(await modifiedAt(old.lastKnownPath)) !== null;
	return { ...old, ...current, lastKnownPath: (moved ? old : current).lastKnownPath };
}

/**
 * The current file, plus whatever only the legacy one knows. The legacy file is
 * opened just when it is the newer of the two: before the first write here, or
 * after an earlier version of the app ran again. Otherwise it costs one stat.
 */
async function readRegistry(baseDir: string): Promise<MediaLinksRegistryFile> {
	const target = registryPath(baseDir);
	const legacy = path.join(baseDir, LEGACY_REGISTRY_FILE_NAME);
	const current = await readEntries(target);
	const legacyTime = await modifiedAt(legacy);
	const legacyIsNewer =
		legacyTime !== null && (current === null || legacyTime > ((await modifiedAt(target)) ?? 0));
	if (!legacyIsNewer) {
		return current ? { version: 2, entries: current } : { ...EMPTY_REGISTRY };
	}
	const entries = [...(current ?? [])];
	for (const old of (await readEntries(legacy)) ?? []) {
		const index = entries.findIndex((e) => fingerprintsMatch(e.fingerprint, old.fingerprint));
		if (index < 0) entries.push(old);
		else entries[index] = await mergeEntry(entries[index], old);
	}
	return { version: 2, entries };
}

async function writeRegistry(baseDir: string, file: MediaLinksRegistryFile): Promise<void> {
	await fs.mkdir(baseDir, { recursive: true });
	const target = registryPath(baseDir);
	const tmpPath = `${target}.tmp-${process.pid}-${Date.now()}`;
	await fs.writeFile(tmpPath, JSON.stringify(file, null, 2), "utf-8");
	await renameWithRetry(tmpPath, target);
}

// Single-process, single-user desktop app — an in-process promise chain per
// registry path is enough to keep concurrent writes from clobbering each
// other (keyed by baseDir so tests using different temp dirs don't serialize
// against each other).
const writeQueues = new Map<string, Promise<unknown>>();

function withWriteLock<T>(baseDir: string, fn: () => Promise<T>): Promise<T> {
	const queue = writeQueues.get(baseDir) ?? Promise.resolve();
	const result = queue.then(fn, fn);
	// The tail swallows the outcome so the NEXT writer runs either way; `result`
	// keeps the real one for the caller.
	const tail = result.then(
		() => undefined,
		() => undefined,
	);
	writeQueues.set(baseDir, tail);
	// Drop the key once the chain has drained — but only if nothing queued behind
	// us in the meantime, or we would strand a tail a later caller is already
	// chained on. The map is keyed by an arbitrary directory path, so without
	// this it grows for the life of the process; production has one key, a test
	// run has one per temp dir. `tail` never rejects, so this cannot leak either.
	void tail.then(() => {
		if (writeQueues.get(baseDir) === tail) writeQueues.delete(baseDir);
	});
	return result;
}

/**
 * Resolves once every write queued for `baseDir` — or for every directory, with
 * no argument — has drained.
 *
 * `findMediaLinksByFingerprint` refreshes a drifted path WITHOUT awaiting it, on
 * purpose (a lookup must not pay for a write it does not need). That leaves work
 * running after the call that started it returned, and nothing could wait for it:
 * a caller that then removed the directory raced the write, and a test that
 * asserted on the write's outcome was asserting on a coin flip. Both showed up as
 * intermittent failures in the full suite and passed in isolation, which is the
 * signature of exactly this.
 *
 * The queue tails never reject (see `withWriteLock`), so this never throws — it is
 * "the writes are done", not "the writes succeeded".
 */
export async function whenRegistryIdle(baseDir?: string): Promise<void> {
	for (;;) {
		const tails = baseDir ? [writeQueues.get(baseDir)] : [...writeQueues.values()];
		const pending = tails.filter((t): t is Promise<unknown> => t !== undefined);
		if (pending.length === 0) return;
		// A drained write can have queued another behind it, so loop rather than
		// await once. `withWriteLock` drops its own key when the chain goes idle,
		// which is what eventually empties the map and ends this.
		await Promise.all(pending);
	}
}

async function updateRegistry(
	baseDir: string,
	mutator: (file: MediaLinksRegistryFile) => MediaLinksRegistryFile,
): Promise<void> {
	await withWriteLock(baseDir, async () => {
		const current = await readRegistry(baseDir);
		await writeRegistry(baseDir, mutator(current));
	});
}

export interface MediaLinksToRegister {
	webcamVideoPath?: string;
	webcamOffsetMs?: number;
	cursorTelemetryPath?: string;
	cursorCaptureMode?: CursorCaptureMode;
}

/**
 * Registers (or refreshes) the links for `videoPath`. Safe to call whenever
 * a link is known-good — at recording time, or as an opportunistic backfill
 * after resolving a link via the legacy sidecar convention. `baseDir` is the
 * directory the registry file lives in (RECORDINGS_DIR in production).
 */
export async function registerMediaLinks(
	baseDir: string,
	videoPath: string,
	links: MediaLinksToRegister,
): Promise<void> {
	if (!links.webcamVideoPath && !links.cursorTelemetryPath) return;
	const fingerprint = await computeFingerprint(videoPath);
	await updateRegistry(baseDir, (file) => {
		const existingIndex = file.entries.findIndex((e) =>
			fingerprintsMatch(e.fingerprint, fingerprint),
		);
		const entry: MediaLinkEntry = {
			lastKnownPath: videoPath,
			fingerprint,
			...links,
			updatedAt: new Date().toISOString(),
		};
		const entries =
			existingIndex >= 0
				? file.entries.map((e, i) => (i === existingIndex ? { ...e, ...entry } : e))
				: [...file.entries, entry];
		return { version: 2, entries };
	});
}

/** Drops the entries of deleted recordings, matched by the path they were last seen at. */
export async function forgetMediaLinks(
	baseDir: string,
	deletedPaths: readonly string[],
): Promise<void> {
	if (deletedPaths.length === 0) return;
	const deleted = deletedPaths.map((p) => path.resolve(p));
	const isDeleted = (p: string) => deleted.some((d) => path.relative(d, path.resolve(p)) === "");
	await updateRegistry(baseDir, (file) => ({
		version: 2,
		entries: file.entries.filter((e) => !isDeleted(e.lastKnownPath)),
	}));
}

export interface MediaLinksLookup {
	webcamVideoPath?: string;
	webcamOffsetMs?: number;
	cursorTelemetryPath?: string;
	cursorCaptureMode?: CursorCaptureMode;
}

export interface RelocatedMediaLookup extends MediaLinksLookup {
	screenVideoPath: string;
}

function portableBasename(filePath: string): string {
	return filePath.split(/[\\/]/).filter(Boolean).pop() ?? "";
}

/**
 * Resolves a stored media path that no longer exists on this machine through
 * the registry's last-known path. This is intentionally stricter than a plain
 * basename lookup: `sizeBytes` — the size the project recorded for that file —
 * must match the registered fingerprint, the candidate on disk must still match
 * that fingerprint size, and ambiguous matches are rejected rather than guessing
 * at the user's media.
 *
 * `sizeBytes` is not optional on purpose. A name-only match is worthless as a
 * safety check — `recording.mp4` is the least distinctive name a screen recorder
 * can produce — and repointing a project at unrelated footage (plus whatever
 * webcam that footage was recorded with) is worse than leaving it visibly
 * broken. A caller that has no recorded size has nothing to match on and must
 * not relink at all.
 */
export async function findRelocatedMediaByStoredPath(
	baseDir: string,
	stalePath: string,
	sizeBytes: number,
): Promise<RelocatedMediaLookup | null> {
	const basename = portableBasename(stalePath).toLowerCase();
	if (!basename) return null;
	if (!Number.isFinite(sizeBytes) || sizeBytes < 0) return null;

	const registry = await readRegistry(baseDir);
	const matches: MediaLinkEntry[] = [];

	for (const entry of registry.entries) {
		if (portableBasename(entry.lastKnownPath).toLowerCase() !== basename) continue;
		if (entry.fingerprint.sizeBytes !== sizeBytes) continue;
		try {
			const current = await fs.stat(entry.lastKnownPath);
			if (current.isFile() && current.size === entry.fingerprint.sizeBytes) matches.push(entry);
		} catch {
			// A stale registry entry is not a usable relocation candidate.
		}
	}

	if (matches.length !== 1) return null;
	const match = matches[0];
	return {
		screenVideoPath: match.lastKnownPath,
		...(match.webcamVideoPath ? { webcamVideoPath: match.webcamVideoPath } : {}),
		...(typeof match.webcamOffsetMs === "number" ? { webcamOffsetMs: match.webcamOffsetMs } : {}),
		...(match.cursorTelemetryPath ? { cursorTelemetryPath: match.cursorTelemetryPath } : {}),
		...(match.cursorCaptureMode ? { cursorCaptureMode: match.cursorCaptureMode } : {}),
	};
}

/**
 * Looks up `videoPath` in the registry by content fingerprint — used as the
 * fallback when the file has no (or a stale) sidecar sitting next to it,
 * e.g. because it was moved, renamed, or imported from elsewhere.
 */
export async function findMediaLinksByFingerprint(
	baseDir: string,
	videoPath: string,
): Promise<MediaLinksLookup | null> {
	const fingerprint = await computeFingerprint(videoPath);
	const registry = await readRegistry(baseDir);
	const match = registry.entries.find((e) => fingerprintsMatch(e.fingerprint, fingerprint));
	if (!match) return null;

	// Path drifted from what's on record — refresh it so the next lookup can
	// take a cheaper path if one becomes available again.
	//
	// ponytail: deliberately not awaited — a lookup must not pay for a write it
	// does not need — but `void` alone is not fire-and-forget, it is
	// fire-and-crash. Nothing was watching this promise, so any failure became an
	// unhandled rejection: in the main process that is a process-level event, and
	// under vitest it fails the whole run from outside every test (the CI symptom
	// was `mkdir ENOENT` when a suite's temp dir was removed while this write was
	// still queued, reported after 1628 passing tests). A refresh that cannot
	// happen is not worth interrupting anyone over — but it is worth a line.
	if (match.lastKnownPath !== videoPath) {
		void updateRegistry(baseDir, (file) => ({
			version: 2,
			entries: file.entries.map((e) =>
				fingerprintsMatch(e.fingerprint, fingerprint) ? { ...e, lastKnownPath: videoPath } : e,
			),
		})).catch((error) => {
			console.warn("[media-links] could not refresh the recorded path:", error);
		});
	}

	return {
		...(match.webcamVideoPath ? { webcamVideoPath: match.webcamVideoPath } : {}),
		...(typeof match.webcamOffsetMs === "number" ? { webcamOffsetMs: match.webcamOffsetMs } : {}),
		...(match.cursorTelemetryPath ? { cursorTelemetryPath: match.cursorTelemetryPath } : {}),
		...(match.cursorCaptureMode ? { cursorCaptureMode: match.cursorCaptureMode } : {}),
	};
}
