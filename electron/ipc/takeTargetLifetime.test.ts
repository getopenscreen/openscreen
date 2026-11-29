// The project an editor-started take belongs to lives in the main process, beside
// the recording session and never inside it: `pendingTakeTargetProjectId` in
// handlers.ts.
//
// Its lifetime IS the feature. It is armed by one channel, handed back beside the
// session, and retired by exactly four routes: the session slot emptied, a take
// that ends not-ready (unless the take is a Restart's discard), the HUD giving a
// take up before any recording exists, and a project file loading. None of that is
// reachable from a renderer unit test, and a desktop run costs a real capture on
// every platform, so the routes are pinned here.
//
// The scan is syntactic, like recordingStateRouting.test.ts: registerIpcHandlers
// needs all of Electron to run.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = path.dirname(fileURLToPath(import.meta.url));
const source = fs.readFileSync(path.join(here, "handlers.ts"), "utf8");

/** The text of the `ipcMain.handle` registered for `channel`, up to the next one. */
function handlerBody(channel: string): string {
	const start = source.indexOf(`"${channel}"`);
	expect(start, `no handler for ${channel}`).toBeGreaterThan(-1);
	const end = source.indexOf("ipcMain.handle(", start);
	return source.slice(start, end === -1 ? undefined : end);
}

const SENDER_GUARD =
	"if (event.sender !== getMainWindow()?.webContents) return { success: false };";

describe("the take target's lifetime", () => {
	it("arms one target per start, and none when the start names no project", () => {
		// Unconditional, with a `null` fallback: a take that did not come from an open
		// project can never inherit the target of the one before it. The MCP runner
		// reaches the same function with no argument, so it spends the target too.
		expect(source).toMatch(
			/pendingTakeTargetProjectId =\s*typeof targetProjectId === "string" && targetProjectId\.trim\(\)\s*\?\s*targetProjectId\.trim\(\)\s*:\s*null;/,
		);
	});

	it("takes a start only from the main window, and only as a string", () => {
		const body = handlerBody("start-new-recording");
		const guard = body.indexOf(SENDER_GUARD);
		expect(guard).toBeGreaterThan(-1);
		// Nothing is armed before the sender is known.
		expect(body.indexOf("{ targetProjectId }") === -1).toBe(true);
		expect(body.indexOf("startNewRecording(")).toBeGreaterThan(guard);
		// The shape of the payload decides nothing: only a string arms a target.
		expect(body).toContain('typeof requested === "string"');
	});

	it("hands the target back beside the session, never inside it", () => {
		const body = handlerBody("get-current-recording-session");
		const session = body.indexOf("session: currentRecordingSession");
		const target = body.indexOf(
			"...(pendingTakeTargetProjectId ? { targetProjectId: pendingTakeTargetProjectId } : {})",
		);
		expect(session).toBeGreaterThan(-1);
		// Present only when armed: an unarmed take spreads nothing.
		expect(target).toBeGreaterThan(session);

		// The manifests are read back as live sessions by `loadRecordedSessionForVideoPath`,
		// so a target on the session — or in `ProjectMedia` — would resurface later and
		// point an unrelated project's video at a stale one.
		const sessionSource = fs.readFileSync(
			path.join(here, "../../src/lib/recordingSession.ts"),
			"utf8",
		);
		const types = sessionSource.slice(
			sessionSource.indexOf("export interface ProjectMedia"),
			sessionSource.indexOf("export interface RecordedVideoAssetInput"),
		);
		expect(types).toContain("screenVideoPath");
		expect(types).not.toContain("targetProjectId");
	});

	it("retires it when the session slot is emptied", () => {
		// Route 1: the editor's import clears the slot once it has consumed the take.
		expect(source).toContain("if (!session) pendingTakeTargetProjectId = null;");
	});

	it("retires it on a discarded take, but not on the one a Restart threw away", () => {
		// Route 2. The clear sits inside the not-ready branch and before the completion
		// is told, so nothing can observe the take as over while its target is still armed.
		const body = handlerBody("recording-outcome");
		const notReady = body.indexOf('if (outcome.status !== "ready")');
		const clear = body.indexOf("if (!outcome.keepTarget) pendingTakeTargetProjectId = null;");
		const completed = body.indexOf("recordingCompletion.failed(");
		expect(notReady).toBeGreaterThan(-1);
		expect(clear).toBeGreaterThan(notReady);
		expect(completed).toBeGreaterThan(clear);

		// `keepTarget` is the one exception, and it belongs to the discard branch only:
		// a `ready` outcome has no target to keep, and accepting it there would let a
		// renderer pin a project to every later take. The schema is declared above the
		// handler, so this half reads the file rather than the handler's slice.
		const ready = source.indexOf('status: z.literal("ready")');
		const discarded = source.indexOf('status: z.enum(["failed", "cancelled"])');
		expect(ready).toBeGreaterThan(-1);
		expect(discarded).toBeGreaterThan(ready);
		expect(source.slice(ready, discarded)).not.toContain("keepTarget");
		expect(source.slice(discarded, source.indexOf("]);", discarded))).toContain(
			"keepTarget: z.boolean().optional()",
		);
	});

	it("retires it when the HUD gives up a take that never started", () => {
		// Route 3: no recording exists, so no outcome will ever say the take is over.
		const body = handlerBody("clear-take-target");
		const guard = body.indexOf(SENDER_GUARD);
		const clear = body.indexOf("pendingTakeTargetProjectId = null;");
		expect(guard).toBeGreaterThan(-1);
		expect(clear).toBeGreaterThan(guard);
	});

	it("retires it when the HUD hands over to Studio with no take running", () => {
		// Route 3b: opening Studio during a countdown or an open picker tears the HUD down
		// before a take exists, so no outcome will ever say the take is over. A take that
		// just ended publishes its session first, which is why the clear is conditional.
		const body = handlerBody("switch-to-editor");
		const guard = body.indexOf("if (!appRecording && !currentRecordingSession)");
		const clear = body.indexOf("pendingTakeTargetProjectId = null;");
		const open = body.indexOf("createEditorWindow(");
		expect(guard).toBeGreaterThan(-1);
		expect(clear).toBeGreaterThan(guard);
		expect(open).toBeGreaterThan(clear);
	});

	it.each([
		"load-project-file",
		"load-project-file-from-path",
		"load-current-project-file",
	])("retires it when %s publishes a session nothing armed it for", (channel) => {
		// Route 4. A project load is not a take; publishing its own session must not
		// leave an armed target lying beside it.
		const body = handlerBody(channel);
		const clear = body.indexOf("pendingTakeTargetProjectId = null;");
		const publish = body.indexOf("setCurrentRecordingSessionState(");
		expect(clear).toBeGreaterThan(-1);
		expect(publish).toBeGreaterThan(-1);
		expect(clear).toBeLessThan(publish);
	});
});
