import fs from "node:fs";
import { describe, expect, it } from "vitest";

// main.ts boots Electron on import. Check the wiring between the quit handler,
// the normal HUD stop command and the independently tested completion tracker.
const source = fs.readFileSync(new URL("./main.ts", import.meta.url), "utf8");

describe("quitting during a macOS recording", () => {
	it("subscribes to project completion before asking the HUD to stop", () => {
		const start = source.indexOf("waitForRecordingOnQuit = () =>");
		expect(start).toBeGreaterThan(-1);
		const wait = source.slice(start, source.indexOf("\n\t\t};", start));
		expect(wait).toContain("if (!recordingCompletion.isActive()) return;");
		expect(wait).toContain("if (isRecording && mainWindow");
		expect(wait).toMatch(/recordingCompletion\.wait\([\s\S]*"stop-recording-from-tray"/);
	});

	it("prevents repeated quits and re-enters quit after a successful save", () => {
		const start = source.indexOf('app.on("before-quit"');
		const handler = source.slice(start, source.indexOf("updateCheckAbort?.abort()", start));
		expect(handler).toMatch(
			/if \(recordingQuitPending\) \{\s*event\.preventDefault\(\);\s*return;/,
		);
		expect(handler).toMatch(
			/if \(recording\) \{\s*event\.preventDefault\(\);\s*recordingQuitPending = true;\s*void recording\.then\(\s*\(\) => \{\s*recordingQuitPending = false;\s*app\.quit\(\);/,
		);
	});
});
