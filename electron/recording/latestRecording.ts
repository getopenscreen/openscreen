// Which file "Reveal Latest Recording" in the tray points at.
//
// A take is `recording-<timestamp>.<ext>` with its companions beside it (`.cursor.json`,
// `.session.json`, `recording-<timestamp>-webcam.<ext>`). Only the screen video counts, so a
// webcam track or a sidecar written a moment later never becomes "the latest recording".

import fs from "node:fs/promises";
import path from "node:path";

const SCREEN_VIDEO = /^recording-\d+\.(?:mp4|webm|mov|mkv)$/i;

/** The newest screen video in `recordingsDir`, or null when the folder holds none. */
export async function findLatestRecordingFile(recordingsDir: string): Promise<string | null> {
	let names: string[];
	try {
		names = await fs.readdir(recordingsDir);
	} catch {
		return null;
	}
	let latest: { filePath: string; mtimeMs: number } | null = null;
	for (const name of names) {
		if (!SCREEN_VIDEO.test(name)) continue;
		const filePath = path.join(recordingsDir, name);
		try {
			// lstat: a link named like a take is not a take, and its date is the target's.
			const stats = await fs.lstat(filePath);
			if (!stats.isFile()) continue;
			if (!latest || stats.mtimeMs > latest.mtimeMs) {
				latest = { filePath, mtimeMs: stats.mtimeMs };
			}
		} catch {
			// Removed between readdir and stat: not a candidate.
		}
	}
	return latest?.filePath ?? null;
}
