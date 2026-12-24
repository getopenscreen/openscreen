import { describe, expect, it, vi } from "vitest";
import { RecordingCompletion } from "./mcp/recording-completion";
import { QuitCoordinator, type RecordingQuitChoice } from "./quit-coordinator";
import { createQuitRecordingController } from "./quit-recording";

const SAVED_RESULT = {
	projectId: "proj_take",
	videoPath: "/recordings/take.mp4",
	durationSec: 8,
	autoZooms: 1,
};

function setup(overrides: {
	recording?: boolean;
	choice?: RecordingQuitChoice;
	saveError?: Error;
	quitAfterSaveFailure?: boolean;
}) {
	const order: string[] = [];
	let recording = overrides.recording ?? true;
	const deps = {
		isRecordingActive: vi.fn(() => recording),
		confirmQuitDuringRecording: vi.fn(async () => {
			order.push("confirm");
			return overrides.choice ?? "cancel";
		}),
		stopRecordingAndSave: vi.fn(async () => {
			order.push("save");
			if (overrides.saveError) throw overrides.saveError;
		}),
		confirmQuitAfterSaveFailure: vi.fn(async () => {
			order.push("save-failed-confirm");
			return overrides.quitAfterSaveFailure ?? false;
		}),
		quit: vi.fn(() => {
			order.push("quit");
		}),
		logError: vi.fn(),
	};
	const coordinator = new QuitCoordinator(deps);
	const quitEvent = () => ({ preventDefault: vi.fn() });
	/** Let the coordinator's async run settle. */
	const settle = () => new Promise((resolve) => setImmediate(resolve));
	const setRecording = (next: boolean) => {
		recording = next;
	};
	return { coordinator, deps, order, quitEvent, settle, setRecording };
}

describe("QuitCoordinator (#1785)", () => {
	it("lets the quit proceed untouched when nothing is recording", () => {
		const { coordinator, deps, quitEvent } = setup({ recording: false });
		const event = quitEvent();

		expect(coordinator.handleBeforeQuit(event)).toBe(true);
		expect(event.preventDefault).not.toHaveBeenCalled();
		expect(deps.confirmQuitDuringRecording).not.toHaveBeenCalled();
	});

	it("holds the quit and stays when the user cancels, then asks again next time", async () => {
		const { coordinator, deps, quitEvent, settle } = setup({ choice: "cancel" });
		const first = quitEvent();

		expect(coordinator.handleBeforeQuit(first)).toBe(false);
		expect(first.preventDefault).toHaveBeenCalledOnce();
		await settle();
		expect(deps.quit).not.toHaveBeenCalled();
		expect(deps.stopRecordingAndSave).not.toHaveBeenCalled();

		const second = quitEvent();
		expect(coordinator.handleBeforeQuit(second)).toBe(false);
		await settle();
		expect(deps.confirmQuitDuringRecording).toHaveBeenCalledTimes(2);
		expect(deps.quit).not.toHaveBeenCalled();
	});

	it("quits without saving when the user discards, and lets the re-entered quit through", async () => {
		const { coordinator, deps, order, quitEvent, settle } = setup({ choice: "discard" });

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(order).toEqual(["confirm", "quit"]);
		expect(deps.stopRecordingAndSave).not.toHaveBeenCalled();

		// The approved quit re-enters before-quit (and the STT deferral re-enters it
		// again): neither may ask a second time.
		const reentered = quitEvent();
		expect(coordinator.handleBeforeQuit(reentered)).toBe(true);
		expect(reentered.preventDefault).not.toHaveBeenCalled();
		expect(deps.confirmQuitDuringRecording).toHaveBeenCalledOnce();
	});

	it("stops and saves the take before quitting, holding repeated quits until saving finishes", async () => {
		const { coordinator, deps, order, quitEvent, settle } = setup({ choice: "save" });
		let resolveSave: (() => void) | undefined;
		deps.stopRecordingAndSave.mockImplementation(
			() =>
				new Promise<void>((resolve) => {
					order.push("save");
					resolveSave = resolve;
				}),
		);

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(order).toEqual(["confirm", "save"]);
		expect(deps.quit).not.toHaveBeenCalled();

		const secondQuit = quitEvent();
		expect(coordinator.handleBeforeQuit(secondQuit)).toBe(false);
		expect(secondQuit.preventDefault).toHaveBeenCalledOnce();
		expect(deps.confirmQuitDuringRecording).toHaveBeenCalledOnce();
		expect(deps.quit).not.toHaveBeenCalled();

		if (!resolveSave) {
			throw new Error("Expected stopRecordingAndSave to be called");
		}
		resolveSave();
		await settle();
		expect(order).toEqual(["confirm", "save", "quit"]);
	});

	it("stays when saving fails and the user does not quit anyway", async () => {
		const { coordinator, deps, order, quitEvent, settle } = setup({
			choice: "save",
			saveError: new Error("disk full"),
			quitAfterSaveFailure: false,
		});

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(order).toEqual(["confirm", "save", "save-failed-confirm"]);
		expect(deps.quit).not.toHaveBeenCalled();
	});

	it("quits after a save failure only when the user confirms losing the take", async () => {
		const { coordinator, order, quitEvent, settle } = setup({
			choice: "save",
			saveError: new Error("disk full"),
			quitAfterSaveFailure: true,
		});

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(order).toEqual(["confirm", "save", "save-failed-confirm", "quit"]);
	});

	it("holds repeated quits while the save-failure dialog is open even after recording becomes inactive", async () => {
		const { coordinator, deps, order, quitEvent, settle, setRecording } = setup({
			choice: "save",
		});
		deps.stopRecordingAndSave.mockImplementation(async () => {
			order.push("save");
			// Matches RecordingCompletion.failed(): active state clears before the waiter rejects.
			setRecording(false);
			throw new Error("disk full");
		});
		let answerFailure: ((quitAnyway: boolean) => void) | undefined;
		deps.confirmQuitAfterSaveFailure.mockImplementation(
			() =>
				new Promise<boolean>((resolve) => {
					order.push("save-failed-confirm");
					answerFailure = resolve;
				}),
		);
		// Re-enter synchronously when quit() runs, mirroring Electron's app.quit().
		deps.quit.mockImplementation(() => {
			order.push("quit");
			const reentered = quitEvent();
			expect(coordinator.handleBeforeQuit(reentered)).toBe(true);
			expect(reentered.preventDefault).not.toHaveBeenCalled();
		});

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(order).toEqual(["confirm", "save", "save-failed-confirm"]);
		expect(deps.isRecordingActive()).toBe(false);

		const repeated = quitEvent();
		expect(coordinator.handleBeforeQuit(repeated)).toBe(false);
		expect(repeated.preventDefault).toHaveBeenCalledOnce();
		expect(deps.confirmQuitDuringRecording).toHaveBeenCalledOnce();
		expect(deps.confirmQuitAfterSaveFailure).toHaveBeenCalledOnce();
		expect(deps.quit).not.toHaveBeenCalled();

		if (!answerFailure) {
			throw new Error("Expected confirmQuitAfterSaveFailure to be called");
		}
		answerFailure(true);
		await settle();
		expect(order).toEqual(["confirm", "save", "save-failed-confirm", "quit"]);
	});

	it("holds repeated quits while the confirmation is open, without a second dialog", async () => {
		const { coordinator, deps, quitEvent, settle } = setup({ choice: "save" });
		let answer: ((choice: RecordingQuitChoice) => void) | undefined;
		deps.confirmQuitDuringRecording.mockImplementation(
			() =>
				new Promise<RecordingQuitChoice>((resolve) => {
					answer = resolve;
				}),
		);

		const first = quitEvent();
		const second = quitEvent();
		expect(coordinator.handleBeforeQuit(first)).toBe(false);
		expect(coordinator.handleBeforeQuit(second)).toBe(false);
		expect(first.preventDefault).toHaveBeenCalledOnce();
		expect(second.preventDefault).toHaveBeenCalledOnce();
		expect(deps.confirmQuitDuringRecording).toHaveBeenCalledOnce();

		if (!answer) {
			throw new Error("Expected confirmQuitDuringRecording to be called");
		}
		answer("cancel");
		await settle();
		expect(deps.quit).not.toHaveBeenCalled();
	});

	it("stays when the confirmation itself fails, and can be asked again", async () => {
		const { coordinator, deps, quitEvent, settle } = setup({ choice: "discard" });
		deps.confirmQuitDuringRecording.mockRejectedValueOnce(new Error("no window"));

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(deps.quit).not.toHaveBeenCalled();
		expect(deps.logError).toHaveBeenCalled();

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
		await settle();
		expect(deps.quit).toHaveBeenCalledOnce();
	});
});

describe("QuitRecordingController + RecordingCompletion (#1785)", () => {
	const settle = () => new Promise((resolve) => setImmediate(resolve));

	it("rejects Save & Quit and prompts on save failure when a stopped take fails while the quit dialog is open", async () => {
		const recordingCompletion = new RecordingCompletion();
		recordingCompletion.started(101);
		recordingCompletion.saved(101, SAVED_RESULT.videoPath);

		const sendStopToHud = vi.fn(() => true);
		const quitRecording = createQuitRecordingController({
			isAppRecording: () => false,
			isPreparing: () => false,
			recordingCompletion,
			sendStopToHud,
			pollIntervalMs: 5,
		});

		let answerQuit: ((choice: RecordingQuitChoice) => void) | undefined;
		const confirmQuitAfterSaveFailure = vi.fn(async () => false);
		const quit = vi.fn();
		const coordinator = new QuitCoordinator({
			isRecordingActive: () => quitRecording.isActive(),
			beginQuitSession: () => quitRecording.beginQuit(),
			confirmQuitDuringRecording: () =>
				new Promise<RecordingQuitChoice>((resolve) => {
					answerQuit = resolve;
				}),
			confirmQuitAfterSaveFailure,
			quit,
			logError: vi.fn(),
		});

		const event = { preventDefault: vi.fn() };
		expect(coordinator.handleBeforeQuit(event)).toBe(false);
		expect(event.preventDefault).toHaveBeenCalledOnce();

		// The stopped take fails before the user answers the quit confirmation.
		recordingCompletion.failed(101, "The recording could not be prepared: disk full");
		expect(recordingCompletion.isActive()).toBe(false);

		answerQuit?.("save");
		await settle();

		expect(sendStopToHud).not.toHaveBeenCalled();
		expect(confirmQuitAfterSaveFailure).toHaveBeenCalledOnce();
		expect(confirmQuitAfterSaveFailure.mock.calls[0]?.[0]).toBeInstanceOf(Error);
		expect((confirmQuitAfterSaveFailure.mock.calls[0]?.[0] as Error).message).toContain(
			"disk full",
		);
		expect(quit).not.toHaveBeenCalled();
	});

	it("resolves Save & Quit when a stopped take completes with a verified save while the quit dialog is open", async () => {
		const recordingCompletion = new RecordingCompletion();
		recordingCompletion.started(202);
		recordingCompletion.saved(202, SAVED_RESULT.videoPath);

		const quitRecording = createQuitRecordingController({
			isAppRecording: () => false,
			isPreparing: () => false,
			recordingCompletion,
			sendStopToHud: vi.fn(() => true),
			pollIntervalMs: 5,
		});

		let answerQuit: ((choice: RecordingQuitChoice) => void) | undefined;
		const confirmQuitAfterSaveFailure = vi.fn(async () => false);
		const quit = vi.fn();
		const coordinator = new QuitCoordinator({
			isRecordingActive: () => quitRecording.isActive(),
			beginQuitSession: () => quitRecording.beginQuit(),
			confirmQuitDuringRecording: () =>
				new Promise<RecordingQuitChoice>((resolve) => {
					answerQuit = resolve;
				}),
			confirmQuitAfterSaveFailure,
			quit,
			logError: vi.fn(),
		});

		expect(coordinator.handleBeforeQuit({ preventDefault: vi.fn() })).toBe(false);

		// Verified completion finishes while the dialog is still up.
		recordingCompletion.completed(202, SAVED_RESULT);
		expect(recordingCompletion.isActive()).toBe(false);

		answerQuit?.("save");
		await settle();

		expect(confirmQuitAfterSaveFailure).not.toHaveBeenCalled();
		expect(quit).toHaveBeenCalledOnce();
	});

	it("queues stop during Windows startup preparation and resolves once startup hands off a saved take", async () => {
		const recordingCompletion = new RecordingCompletion();
		let appRecording = true;
		let preparing = true;
		let pendingStopOnStart = false;
		const sendStopToHud = vi.fn(() => true);

		const quitRecording = createQuitRecordingController({
			isAppRecording: () => appRecording,
			isPreparing: () => preparing,
			recordingCompletion,
			sendStopToHud,
			onStopRequestedDuringPrepare: () => {
				pendingStopOnStart = true;
			},
			onClearPendingStop: () => {
				pendingStopOnStart = false;
			},
			pollIntervalMs: 5,
		});

		const session = quitRecording.beginQuit();
		const savePromise = session.stopAndSave();

		expect(pendingStopOnStart).toBe(true);
		expect(sendStopToHud).toHaveBeenCalledOnce();

		// Helper finishes startup: transitions out of preparing and consumes the queued stop.
		preparing = false;
		recordingCompletion.started(303);
		if (pendingStopOnStart) {
			pendingStopOnStart = false;
			sendStopToHud();
		}
		expect(sendStopToHud).toHaveBeenCalledTimes(2);

		// HUD stops the take and hands off the verified project.
		appRecording = false;
		recordingCompletion.saved(303, SAVED_RESULT.videoPath);
		recordingCompletion.completed(303, SAVED_RESULT);

		await expect(savePromise).resolves.toBeUndefined();
		expect(pendingStopOnStart).toBe(false);
	});

	it("rejects Save & Quit if a preparing startup aborts before a take ever starts", async () => {
		const recordingCompletion = new RecordingCompletion();
		let appRecording = true;
		let preparing = true;

		const quitRecording = createQuitRecordingController({
			isAppRecording: () => appRecording,
			isPreparing: () => preparing,
			recordingCompletion,
			sendStopToHud: vi.fn(() => true),
			pollIntervalMs: 5,
		});

		const session = quitRecording.beginQuit();
		// Startup fails before recordingCompletion.started() runs.
		appRecording = false;
		preparing = false;

		await expect(session.stopAndSave()).rejects.toThrow("did not finish starting");
	});
});
