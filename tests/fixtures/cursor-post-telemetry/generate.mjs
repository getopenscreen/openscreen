import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const [fixtureDir, profileDir] = process.argv.slice(2);
if (!fixtureDir || !profileDir) {
	throw new Error("Usage: node generate.mjs <fixture-directory> <isolated-user-data-directory>");
}
const mediaDir = resolve(fixtureDir);
const projectsDir = resolve(profileDir, "projects");
mkdirSync(mediaDir, { recursive: true });
mkdirSync(projectsDir, { recursive: true });

const media = join(mediaDir, "post-telemetry.mp4");
execFileSync("ffmpeg", [
	"-n", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=480x270:rate=30",
	"-t", "4", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart", media,
], { stdio: "inherit" });

const samples = Array.from({ length: 61 }, (_, frame) => ({
	timeMs: (frame * 1000) / 30,
	cx: frame < 57 ? 0.1 : 0.9,
	cy: 0.5,
	cursorType: "arrow",
	visible: true,
}));
writeFileSync(media + ".cursor.json", JSON.stringify({ samples }), { flag: "wx" });

const clip = (id, sourceStartSec, sourceEndSec, timelineStartSec, timelineEndSec) => ({
	id, assetId: "asset_cursor", sourceStartSec, sourceEndSec, timelineStartSec, timelineEndSec,
	wordRefs: [], origin: "system", reason: "",
});
const earlier = clip("clip_earlier", 0, 2.4, 0, 2.4);
const later = clip("clip_later", 2.5, 3.5, 2.4, 3.4);
for (const [variant, clips] of [["cut", [earlier, later]], ["control", [earlier]]]) {
	const id = "cursor_post_telemetry_" + variant;
	const date = "2026-07-01T00:00:00.000Z";
	const doc = {
		schemaVersion: 5,
		project: {
			id, title: "Cursor after telemetry (" + variant + ")", createdAt: date,
			updatedAt: date, primaryAssetId: "asset_cursor",
		},
		assets: [{
			id: "asset_cursor", kind: "video", label: "post-telemetry.mp4", originalPath: media,
			durationSec: 4, video: { codec: "h264", width: 480, height: 270, fps: 30 },
			cameraTrack: null,
		}],
		transcript: null, transcripts: [],
		timeline: { clips, gaps: [], trimRanges: [], muteRanges: [], speedRanges: [], captionRanges: [] },
		annotations: [], zoomRanges: [],
		legacyEditor: { cursorShow: true, cursorSmoothing: 0.5, cursorAutoHide: false },
		agent: { pendingQuestions: [], suggestions: [], lastAppliedOperations: [] },
		preview: { strategy: "seek", revision: 0 },
		export: { preset: "final-balanced", lastJobId: null },
		history: { revisions: [] },
	};
	writeFileSync(join(projectsDir, id + ".openscreen"), JSON.stringify(doc), { flag: "wx" });
}
