import fs from "node:fs/promises";
import path from "node:path";
import { normalizeRecordingSession } from "../../src/lib/recordingSession";

export const RECORDING_SESSION_SUFFIX = ".session.json";

export function getSessionManifestPathForVideo(videoPath: string): string {
	const { dir, name } = path.parse(videoPath);
	const baseName = name.endsWith("-webcam") ? name.slice(0, -"-webcam".length) : name;
	return path.join(dir, `${baseName}${RECORDING_SESSION_SUFFIX}`);
}

/** Imported videos may not have an OpenScreen manifest. Never infer their cursor mode. */
export async function recordingHasSystemCursor(videoPath: string): Promise<boolean> {
	try {
		const raw = await fs.readFile(getSessionManifestPathForVideo(videoPath), "utf8");
		const session = normalizeRecordingSession(JSON.parse(raw));
		return (
			session?.cursorCaptureMode === "system" &&
			path.resolve(session.screenVideoPath) === path.resolve(videoPath)
		);
	} catch {
		return false;
	}
}
