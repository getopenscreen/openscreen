// The keystroke overlay installs a low-level keyboard hook that observes every
// key typed during a take. It is off by default and opt-in per setting, and the
// helper must only install the hook when asked. The argv behaviour is pinned in
// windowsNativeRecordingSession.test.ts; this file covers the wiring that needs
// the whole Electron runtime and the native C++ branch.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const read = (...segs: string[]) => fs.readFileSync(path.join(root, ...segs), "utf8");

const handlers = read("electron/ipc/handlers.ts");
const cpp = read("electron/native/wgc-capture/src/cursor-sampler.cpp");
const defaults = read("electron/app-settings.ts");
const types = read("electron/ipc/handlers.ts");

function fnBody(source: string, name: string): string {
	const start = source.indexOf(`async function ${name}(`);
	expect(start, `no ${name}`).toBeGreaterThan(-1);
	const end = source.indexOf("\n}\n", start);
	return source.slice(start, end === -1 ? undefined : end);
}

describe("keystroke overlay is opt-in", () => {
	it("defaults off in both preference stores", () => {
		expect(defaults).toMatch(/keystrokeOverlayEnabled: false/);
		// handlers.ts carries the mirrored RecordingPrefs default.
		expect(types).toMatch(/keystrokeOverlayEnabled: false/);
	});

	it("only starts the overlay and hook when the option is on", () => {
		const register = handlers.slice(handlers.indexOf("const setAppRecording"));
		const gate = register.slice(0, register.indexOf("const appSettings"));
		expect(gate).toContain("recordingPrefs.get().keystrokeOverlayEnabled");
		// Protection must really apply, else badges (passwords included) land in the video.
		expect(gate).toContain("!keystrokeOverlayBlocker()");
		expect(gate).toContain("showKeystrokeOverlay");
		expect(gate).toContain("startKeystrokeKeyCapture");
		// Stop always tears down, even if the toggle was switched off mid-take.
		expect(gate).toContain("hideKeystrokeOverlay");
		expect(gate).toContain("stopKeystrokeKeyCapture");
	});

	it("gates the cursor session's key callback on the live option, pause state and press time", () => {
		const body = fnBody(handlers, "startCursorRecording");
		expect(body).toContain("if (!keystrokeKeysEnabled || keystrokeOverlayPaused) return;");
		// Keys pressed during a pause can be emitted a tick after Resume; their press
		// time (stamped in the hook) rejects them even though the flag is clear.
		const pressTimeGuard = body.indexOf("event.pressedAtMs <= keystrokeResumedAtMonoMs");
		const broadcast = body.indexOf("broadcastKeystroke(event.vk, event.modifiers)");
		expect(pressTimeGuard, "no press-time guard").toBeGreaterThan(-1);
		expect(broadcast, "no key broadcast").toBeGreaterThan(-1);
		expect(pressTimeGuard).toBeLessThan(broadcast);
		// Buffered lines from a previous take must be rejected before broadcasting.
		const generationGuard = body.indexOf("if (keyGeneration !== cursorKeyGeneration) return;");
		expect(generationGuard, "no take generation guard").toBeGreaterThan(-1);
		expect(generationGuard).toBeLessThan(broadcast);
		// The guard only works if the token actually advances per take: start
		// assigns a new one, and stop invalidates the old one before awaiting teardown.
		expect(body).toContain("const keyGeneration = ++cursorKeyGeneration;");
		const stopBody = fnBody(handlers, "stopCursorRecording");
		const invalidate = stopBody.indexOf("cursorKeyGeneration += 1;");
		const stopAwait = stopBody.indexOf("await cursorRecordingSession.stop()");
		expect(invalidate, "stop does not invalidate the token").toBeGreaterThan(-1);
		expect(stopAwait, "no session stop").toBeGreaterThan(-1);
		expect(invalidate).toBeLessThan(stopAwait);
		expect(body).toContain("captureKeys: keystrokeKeysEnabled");
	});

	it("stamps press time in the hook on a monotonic clock and emits it on the key line", () => {
		expect(cpp).toContain("int64_t pressedAtMs");
		// Press time uses GetTickCount64 (same basis as os.uptime() in the parent),
		// not the wall clock the rest of the helper's lines use.
		expect(cpp).toContain("GetTickCount64()");
		const push = cpp.slice(cpp.indexOf("g_keyQueue.push_back"));
		expect(push.slice(0, push.indexOf(";"))).toContain("pressedAt");
		expect(cpp).toContain('\\"pressedAtMs\\":');
	});

	it("keeps a pause that arrived during browser startup", () => {
		const reset = handlers.slice(handlers.indexOf("const setAppRecording"));
		const resetBody = reset.slice(0, reset.indexOf("if (!recording && !preparing)"));
		expect(resetBody).toContain("if (preparing || !recording)");
		const showGate = reset.slice(reset.indexOf('if (process.platform === "win32")'));
		expect(showGate).toContain("if (!keystrokeOverlayPaused)");
		expect(showGate.indexOf("if (!keystrokeOverlayPaused)")).toBeLessThan(
			showGate.indexOf("void showKeystrokeOverlay("),
		);
		expect(showGate.indexOf("if (!keystrokeOverlayPaused)")).toBeLessThan(
			showGate.indexOf("void startKeystrokeKeyCapture()"),
		);
	});

	it("drops key-only capture events while the take is paused", () => {
		const body = fnBody(handlers, "startKeystrokeKeyCapture");
		const pauseGuard = body.indexOf("if (keystrokeOverlayPaused) return;");
		const broadcast = body.indexOf("broadcastKeystroke(event.vk, event.modifiers)");
		expect(pauseGuard, "no pause guard").toBeGreaterThan(-1);
		expect(broadcast, "no key broadcast").toBeGreaterThan(-1);
		expect(pauseGuard).toBeLessThan(broadcast);
	});

	it("suspends the overlay and keyboard-only capture on pause, and restores them on resume", () => {
		const pause = handlers.slice(
			handlers.indexOf('ipcMain.handle("pause-native-windows-recording"'),
		);
		const pauseBody = pause.slice(
			0,
			pause.indexOf('ipcMain.handle("resume-native-windows-recording"'),
		);
		expect(pauseBody).toContain("nativeWindowsIsPaused = true;");
		expect(pauseBody).toContain("suspendKeystrokeOverlay();");
		const resume = handlers.slice(
			handlers.indexOf('ipcMain.handle("resume-native-windows-recording"'),
		);
		const resumeBody = resume.slice(
			0,
			resume.indexOf('ipcMain.handle("stop-native-windows-recording"'),
		);
		expect(resumeBody).toContain("nativeWindowsIsPaused = false;");
		expect(resumeBody).toContain("resumeKeystrokeOverlay();");

		const suspend = handlers.slice(handlers.indexOf("const suspendKeystrokeOverlay"));
		const suspendBody = suspend.slice(0, suspend.indexOf("const resumeKeystrokeOverlay"));
		expect(suspendBody).toContain("keystrokeOverlayPaused = true;");
		expect(suspendBody).toContain("hideKeystrokeOverlay();");
		// Stopping the helper invalidates key lines already queued in its pipe, so a
		// key pressed during pause cannot paint after Resume.
		expect(suspendBody).toContain("stopKeystrokeKeyCapture()");

		const resumeHelper = suspend.slice(suspend.indexOf("const resumeKeystrokeOverlay"));
		const resumeHelperBody = resumeHelper.slice(0, resumeHelper.indexOf("// Browser-capture"));
		expect(resumeHelperBody).toContain(
			"keystrokeResumedAtMonoMs = Math.round(os.uptime() * 1000);",
		);
		expect(resumeHelperBody).toContain("keystrokeOverlayPaused = false;");
		expect(resumeHelperBody).toContain("!appRecording || !keystrokeKeysEnabled");
		expect(resumeHelperBody).toContain("showKeystrokeOverlay");
		expect(resumeHelperBody).toContain("startKeystrokeKeyCapture()");
	});

	it("applies the same pause handling to browser capture", () => {
		expect(handlers).toContain('ipcMain.handle("set-keystroke-overlay-paused"');
		const browserPause = handlers.slice(
			handlers.indexOf('ipcMain.handle("set-keystroke-overlay-paused"'),
		);
		const browserPauseBody = browserPause.slice(0, browserPause.indexOf("});"));
		expect(browserPauseBody).toContain("suspendKeystrokeOverlay()");
		expect(browserPauseBody).toContain("resumeKeystrokeOverlay()");

		const preload = read("electron/preload.ts");
		expect(preload).toContain('ipcRenderer.invoke("set-keystroke-overlay-paused", paused)');
		const renderer = read("src/hooks/useScreenRecorder.ts");
		expect(renderer).toContain("window.electronAPI.setKeystrokeOverlayPaused?.(true)");
		expect(renderer).toContain("window.electronAPI.setKeystrokeOverlayPaused?.(false)");
	});

	it("tears down an active overlay and key-only capture when the option turns off mid-take", () => {
		const onChange = handlers.slice(
			handlers.indexOf("const recordingPrefs = registerRecordingPrefsHandlers("),
		);
		const segment = onChange.slice(
			0,
			onChange.indexOf("keystrokeKeysEnabled = recordingPrefs.get()"),
		);
		expect(segment).toContain("previous.keystrokeOverlayEnabled && !next.keystrokeOverlayEnabled");
		expect(segment).toContain("hideKeystrokeOverlay()");
		expect(segment).toContain("stopKeystrokeKeyCapture()");
	});

	it("seeds and updates the module-level gate from the durable prefs and protection", () => {
		expect(handlers).toContain(
			"keystrokeKeysEnabled = recordingPrefs.get().keystrokeOverlayEnabled && !keystrokeOverlayBlocker()",
		);
		expect(handlers).toContain(
			"keystrokeKeysEnabled = next.keystrokeOverlayEnabled && !keystrokeOverlayBlocker()",
		);
	});

	// The --keys argv is pinned by behaviour in windowsNativeRecordingSession.test.ts,
	// not here: source-text assertions pass for wrong code and break on reformat.
	it("exposes the protection pre-flight check to the Record-mode row", () => {
		expect(handlers).toContain('ipcMain.handle("get-keystroke-overlay-availability"');
	});

	it("installs the native keyboard hook only with --keys", () => {
		expect(cpp).toContain('std::string(argv[3]) == "--keys"');
		// The hook call must be inside the opt-in branch, not unconditional.
		const optIn = cpp.indexOf("if (captureKeys)");
		const hook = cpp.indexOf("SetWindowsHookEx(WH_KEYBOARD_LL");
		expect(optIn, "no captureKeys branch").toBeGreaterThan(-1);
		expect(hook, "no keyboard hook").toBeGreaterThan(-1);
		expect(hook).toBeGreaterThan(optIn);
	});
});
