// Quitting mid-take used to drop the recording on the floor: `before-quit` only
// deferred for the Whisper helper, so Cmd+Q during a take closed the app without
// stopping capture or writing the project file (#1785). This coordinator sits in
// front of that deferral. While a take is recording (or still being saved), the
// first quit is held and the user picks: stop, save and quit; quit and lose the
// take; or cancel and keep recording. Only an approved quit re-enters
// `app.quit()`, where the existing shutdown deferral takes over.

export type RecordingQuitChoice = "save" | "discard" | "cancel";

export interface QuitEvent {
	preventDefault(): void;
}

export interface QuitCoordinatorDeps {
	/** A take is recording, starting, or stopped but not yet saved to a project. */
	isRecordingActive: () => boolean;
	confirmQuitDuringRecording: () => Promise<RecordingQuitChoice>;
	/** Stop the take and resolve once its project file is on disk. Rejects if saving fails. */
	stopRecordingAndSave: () => Promise<void>;
	/** Saving failed: true quits anyway and loses the take, false stays in the app. */
	confirmQuitAfterSaveFailure: (error: unknown) => Promise<boolean>;
	quit: () => void;
	logError?: (message: string, error: unknown) => void;
}

export class QuitCoordinator {
	private approved = false;
	private inFlight: Promise<void> | null = null;

	constructor(private readonly deps: QuitCoordinatorDeps) {}

	/**
	 * The `before-quit` gate. Returns true when the quit may proceed (nothing is
	 * recording, or the user already approved leaving); otherwise holds this quit
	 * and starts the confirmation. A second quit while the dialog or the save is
	 * still running is held too, without stacking another dialog.
	 */
	handleBeforeQuit(event: QuitEvent): boolean {
		if (this.approved || !this.deps.isRecordingActive()) return true;
		event.preventDefault();
		if (!this.inFlight) {
			this.inFlight = this.run().finally(() => {
				this.inFlight = null;
			});
		}
		return false;
	}

	private async run(): Promise<void> {
		let choice: RecordingQuitChoice;
		try {
			choice = await this.deps.confirmQuitDuringRecording();
		} catch (error) {
			// No answer, no quit: the take is still running and the user can ask again.
			this.deps.logError?.("[quit] recording confirmation failed", error);
			return;
		}
		if (choice === "cancel") return;
		if (choice === "discard") {
			this.approveAndQuit();
			return;
		}
		try {
			await this.deps.stopRecordingAndSave();
		} catch (error) {
			this.deps.logError?.("[quit] saving the recording before quit failed", error);
			let quitAnyway = false;
			try {
				quitAnyway = await this.deps.confirmQuitAfterSaveFailure(error);
			} catch (dialogError) {
				this.deps.logError?.("[quit] save-failure confirmation failed", dialogError);
			}
			if (!quitAnyway) return;
		}
		this.approveAndQuit();
	}

	private approveAndQuit(): void {
		this.approved = true;
		this.deps.quit();
	}
}
