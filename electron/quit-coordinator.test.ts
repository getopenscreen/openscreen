import { describe, expect, it, vi } from "vitest";
import { QuitCoordinator, type RecordingQuitChoice } from "./quit-coordinator";

function setup(overrides: {
	recording?: boolean;
	choice?: RecordingQuitChoice;
	saveError?: Error;
	quitAfterSaveFailure?: boolean;
}) {
	const order: string[] = [];
	const deps = {
		isRecordingActive: vi.fn(() => overrides.recording ?? true),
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
	return { coordinator, deps, order, quitEvent, settle };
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

	it("stops and saves the take before quitting when the user saves", async () => {
		const { coordinator, order, quitEvent, settle } = setup({ choice: "save" });

		expect(coordinator.handleBeforeQuit(quitEvent())).toBe(false);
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
