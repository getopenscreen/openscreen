/// <reference types="vite-plugin-electron/electron-env" />

declare namespace NodeJS {
	interface ProcessEnv {
		/**
		 * The built directory structure
		 *
		 * ```tree
		 * ├─┬─┬ dist
		 * │ │ └── index.html
		 * │ │
		 * │ ├─┬ dist-electron
		 * │ │ ├── main.js
		 * │ │ └── preload.js
		 * │
		 * ```
		 */
		APP_ROOT: string;
		/** /dist/ or /public/ */
		VITE_PUBLIC: string;
	}
}

// Used in Renderer process, expose in `preload.ts`
interface Window {
	electronAPI: {
		guide: {
			startSession: (
				recordingId: import("../src/guide/contracts").GuideRecordingIdInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			readSession: (
				recordingId: import("../src/guide/contracts").GuideRecordingIdInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			addMarker: (input: import("../src/guide/contracts").AddGuideMarkerInput) => Promise<
				import("../src/guide/contracts").GuideIpcResult<{
					session: import("../src/guide/contracts").GuideSession;
					event: import("../src/guide/contracts").GuideEvent;
				}>
			>;
			capturePointerMarker: () => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").CaptureGuidePointerMarkerResult
				>
			>;
			onMarkerCaptured: (
				callback: (payload: import("../src/guide/contracts").GuideMarkerCapturedPayload) => void,
			) => () => void;
			finalizeEvents: (
				input: import("../src/guide/contracts").FinalizeGuideEventsInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			writeSnapshot: (
				input: import("../src/guide/contracts").WriteGuideSnapshotInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			runOcr: (
				input: import("../src/guide/contracts").RunGuideOcrInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			generateDraft: (
				input: import("../src/guide/contracts").GenerateGuideDraftInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			getAiSettings: () => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideAiSettings
				>
			>;
			saveAiSettings: (
				input: import("../src/guide/contracts").SaveGuideAiSettingsInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideAiSettings
				>
			>;
			saveGuide: (
				input: import("../src/guide/contracts").SaveGuideInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").GuideSession
				>
			>;
			exportMarkdown: (
				input: import("../src/guide/contracts").ExportGuideInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").ExportGuideResult
				>
			>;
			exportHtml: (
				input: import("../src/guide/contracts").ExportGuideInput,
			) => Promise<
				import("../src/guide/contracts").GuideIpcResult<
					import("../src/guide/contracts").ExportGuideResult
				>
			>;
			discardSession: (input: import("../src/guide/contracts").DiscardGuideSessionInput) => Promise<
				import("../src/guide/contracts").GuideIpcResult<{
					discarded: true;
				}>
			>;
		};

		cancelPendingExit: () => void;

		triggerScreenshotRegionShortcut: () => void;

		onScreenshotRegionShortcut: (callback: () => void) => () => void;
		onScreenshotRegionSelectionStart: (callback: () => void) => () => void;
		onScreenshotRegionShortcutBlocked: (callback: () => void) => () => void;
		onScreenshotRegionShortcutDiscard: (callback: () => void) => () => void;

		setRecordingUiExclusion: (active: boolean) => Promise<{ success: boolean }>;
		invokeNativeBridge: <TData = unknown>(
			request: import("../src/native/contracts").NativeBridgeRequest,
		) => Promise<import("../src/native/contracts").NativeBridgeResponse<TData>>;
		/** Export bench only (--bench=): tells main the run is over so it can quit. */
		benchFinished?: () => Promise<void>;
		/** Clipboard write via main (issue #738): Electron denies the renderer's
		 *  navigator.clipboard.writeText, so Copy message crosses to main's
		 *  clipboard module. Optional: shim/web contexts have no bridge. */
		copyToClipboard?: (text: string) => Promise<void>;
		/** Native (D3D) export progress — frames encoded so far, pushed at ~10 Hz max while
		 *  `compositor.export`/`compositor.exportMulti` runs. Distinct from `exportOnFrameAck`,
		 *  the OLD web/CPU pipeline's per-frame ack, not a progress signal. */
		onNativeExportProgress?: (callback: (frames: number, exportId?: string) => void) => () => void;
		/** Preview frames the main process hands over as shared GPU textures (Windows). The
		 *  listener draws `frame` and closes it; one listener at a time. Returns the
		 *  unsubscribe. Optional: shim/web contexts have no bridge. */
		onCompositorFrame?: (
			listener: (
				frame: VideoFrame,
				meta: import("../src/native/contracts").CompositorSharedFrameMeta,
			) => void,
		) => () => void;
		reportRecordingOutcome?: (
			outcome: import("../src/lib/recordingSession").RecordingOutcome,
		) => Promise<{ success: boolean }>;

		getSources: (opts: Electron.SourcesOptions) => Promise<ProcessedDesktopSource[]>;
		switchToEditor: () => Promise<void>;
		switchToHud: () => Promise<void>;
		startNewRecording: () => Promise<{ success: boolean; error?: string }>;
		openSourceSelector: () => Promise<{
			opened: boolean;
			reason?: string;
		}>;
		/** Sources are picked in Apple's system picker (macOS 15.2+), not in an app list. */
		usesSystemSourcePicker?: () => Promise<boolean>;
		/** Name of the last source picked in Apple's picker, for display only: it is not selected. */
		getLastPickedSource?: () => Promise<string | null>;
		prepareCameraPreviewCapture?: () => Promise<number | undefined>;
		restoreCameraPreviewCapture?: (token: number) => Promise<void>;
		onCameraPreviewAvailability?: (callback: (available: boolean) => void) => () => void;
		configureCameraPreview?: (enabled: boolean, visible: boolean) => Promise<void>;
		sendCameraPreviewFrame?: (jpeg: string, aspectRatio: number) => Promise<void>;
		resizeCameraPreview?: (width: number) => Promise<void>;
		hideCameraPreview?: () => Promise<void>;
		onCameraPreviewFrame?: (callback: (jpeg: string) => void) => () => void;
		onCameraPreviewHidden?: (callback: () => void) => () => void;
		openNotes: () => Promise<{
			opened: boolean;
			reason?: string;
		}>;
		selectSource: (
			source: ProcessedDesktopSource,
			options?: { persist?: boolean },
		) => Promise<ProcessedDesktopSource | null>;
		getSelectedSource: () => Promise<ProcessedDesktopSource | null>;
		onSelectedSourceChanged: (
			callback: (source: ProcessedDesktopSource | null) => void,
		) => () => void;
		getRecordingPrefs: () => Promise<import("./ipc/handlers").RecordingPrefs>;
		setRecordingPrefs: (
			prefs: Partial<import("./ipc/handlers").RecordingPrefs>,
		) => Promise<import("./ipc/handlers").RecordingPrefs>;
		onRecordingPrefsChanged: (
			callback: (prefs: import("./ipc/handlers").RecordingPrefs) => void,
		) => () => void;
		onSourceSelectorClosed: (callback: () => void) => () => void;
		onAutoStartRecording: (callback: () => void) => () => void;
		onAiEditionChatEvent: (
			callback: (event: import("../src/native/contracts").AiEditionChatEvent) => void,
		) => () => void;
		/** Optional: absent in the browser shim and in tests that stub electronAPI. */
		onAiEditionMcpRequest?: (
			callback: (
				request: import("../src/native/contracts").AiEditionMcpHostRequest,
			) => Promise<import("../src/native/contracts").AiEditionMcpHostResponse["result"]>,
		) => () => void;
		/** Optional for the same reason. */
		setAiEditionOpenProject?: (projectId: string | null) => void;
		requestCameraAccess: () => Promise<{
			success: boolean;
			granted: boolean;
			status: string;
			error?: string;
		}>;
		/** macOS privacy permissions; see electron/permissions/macPermissions.ts. */
		permissions: {
			get: () => Promise<import("./permissions/macPermissions").PermissionsSnapshot>;
			request: (kind: import("./permissions/macPermissions").PermissionKind) => Promise<void>;
			openSettings: (kind: import("./permissions/macPermissions").PermissionKind) => Promise<void>;
			relaunch: () => Promise<void>;
			close: () => Promise<void>;
		};
		requestNativeMacCursorAccess: () => Promise<{
			success: boolean;
			granted: boolean;
			// "not-determined" is the only genuine denial; the rest mean the helper
			// never got to ask. See macNativeCursorRecordingSession.ts.
			status: "granted" | "not-determined" | "missing-helper" | "error" | "exited" | "timeout";
			accessibilityTrusted: boolean;
			error?: string;
		}>;
		assetBaseUrl: string;
		storeRecordedVideo: (
			videoData: ArrayBuffer,
			fileName: string,
		) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			error?: string;
		}>;
		storeRecordedSession: (
			payload: import("../src/lib/recordingSession").StoreRecordedSessionInput,
		) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			error?: string;
		}>;
		openRecordingStream: (fileName: string) => Promise<{ success: boolean; error?: string }>;
		appendRecordingChunk: (
			fileName: string,
			chunk: ArrayBuffer,
		) => Promise<{ success: boolean; error?: string }>;
		closeRecordingStream: (fileName: string) => Promise<{ success: boolean; error?: string }>;
		getRecordedVideoPath: () => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			error?: string;
		}>;
		setRecordingState: (
			recording: boolean,
			recordingId?: number,
			cursorCaptureMode?: import("../src/lib/recordingSession").CursorCaptureMode,
			reserveOnly?: boolean,
		) => Promise<{ success: boolean; error?: string }>;
		isNativeWindowsCaptureAvailable: () => Promise<{
			success: boolean;
			available: boolean;
			helperPath?: string;
			reason?: string;
			error?: string;
		}>;
		isNativeMacCaptureAvailable: () => Promise<{
			success: boolean;
			available: boolean;
			helperPath?: string;
			reason?: "unsupported-platform" | "missing-helper" | string;
			error?: string;
		}>;
		startNativeWindowsRecording: (
			request: import("../src/lib/nativeWindowsRecording").NativeWindowsRecordingRequest,
		) => Promise<import("../src/lib/nativeWindowsRecording").NativeWindowsRecordingStartResult>;
		stopNativeWindowsRecording: (discard?: boolean) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			discarded?: boolean;
			error?: string;
			/**
			 * A camera was recorded but produced nothing usable, so the session was
			 * saved without it. Still a success — the screen video is intact.
			 */
			webcamDropped?: boolean;
		}>;
		pauseNativeWindowsRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		resumeNativeWindowsRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		startNativeMacRecording: (
			request: import("../src/lib/nativeMacRecording").NativeMacRecordingRequest,
		) => Promise<import("../src/lib/nativeMacRecording").NativeMacRecordingStartResult>;
		onNativeMacPresenterOverlayChanged: (
			callback: (
				event: import("../src/lib/nativeMacRecording").NativeMacPresenterOverlayEvent,
			) => void,
		) => () => void;
		onNativeMacSystemAudioUnavailable: (callback: () => void) => () => void;
		pauseNativeMacRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		resumeNativeMacRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		stopNativeMacRecording: (discard?: boolean) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			discarded?: boolean;
			/** The take ended before it was stopped, but its recording was kept. */
			warning?: string;
			/** The stop failed and the recording was recovered from what was on disk. */
			recovered?: boolean;
			error?: string;
		}>;
		attachNativeMacWebcamRecording: (payload: {
			screenVideoPath: string;
			recordingId: number;
			webcam: import("../src/lib/recordingSession").RecordedVideoAssetInput;
			cursorCaptureMode?: import("../src/lib/recordingSession").CursorCaptureMode;
			durationMs?: number;
			webcamOffsetMs?: number;
		}) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			error?: string;
		}>;
		isNativeLinuxCaptureAvailable: () => Promise<{
			success: boolean;
			available: boolean;
			backend?: "x11" | "pipewire";
			helperPath?: string;
			reason?: "unsupported-platform" | "missing-helper" | string;
			error?: string;
		}>;
		/**
		 * Raises the compositor's picker and holds the grant until the recording
		 * actually starts, so a countdown can run AFTER the user has chosen.
		 *
		 * Best-effort: a `success: false` means "start normally", never "fail".
		 */
		prepareNativeLinuxRecording: (
			request: import("../src/lib/nativeLinuxRecording").NativeLinuxRecordingRequest,
		) => Promise<{
			success: boolean;
			recordingId?: number;
			sourceKind?: "monitor" | "window" | "virtual" | null;
			reason?: string;
			error?: string;
		}>;
		/** Drops a prepared session when the countdown was abandoned. */
		cancelNativeLinuxPrepare: () => Promise<{ success: boolean }>;
		startNativeLinuxRecording: (
			request: import("../src/lib/nativeLinuxRecording").NativeLinuxRecordingRequest,
		) => Promise<import("../src/lib/nativeLinuxRecording").NativeLinuxRecordingStartResult>;
		pauseNativeLinuxRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		resumeNativeLinuxRecording: () => Promise<{
			success: boolean;
			error?: string;
		}>;
		stopNativeLinuxRecording: (discard?: boolean) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			discarded?: boolean;
			error?: string;
		}>;
		attachNativeLinuxWebcamRecording: (payload: {
			screenVideoPath: string;
			recordingId: number;
			webcam: import("../src/lib/recordingSession").RecordedVideoAssetInput;
			cursorCaptureMode?: import("../src/lib/recordingSession").CursorCaptureMode;
			durationMs?: number;
			webcamOffsetMs?: number;
		}) => Promise<{
			success: boolean;
			path?: string;
			session?: import("../src/lib/recordingSession").RecordingSession;
			message?: string;
			error?: string;
		}>;
		discardCursorTelemetry: (recordingId: number) => Promise<void>;
		getCursorTelemetry: (videoPath?: string) => Promise<{
			success: boolean;
			samples: CursorTelemetryPoint[];
			clicks: number[];
			message?: string;
			error?: string;
		}>;
		onStopRecordingFromTray: (callback: () => void) => () => void;
		openExternalUrl: (url: string) => Promise<{ success: boolean; error?: string }>;
		openRepoPage: () => Promise<void>;
		starPromptExportFinished: () => Promise<{ offer: boolean; store: boolean }>;
		dismissStarPrompt: () => Promise<void>;
		openStoreReview: () => Promise<{ success: boolean }>;
		pickExportSavePath: (
			fileName: string,
			exportFolder?: string,
		) => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			canceled?: boolean;
			error?: string;
		}>;
		writeExportToPath: (
			videoData: ArrayBuffer,
			filePath: string,
		) => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			error?: string;
		}>;
		openVideoFilePicker: () => Promise<{
			success: boolean;
			path?: string;
			// Browser-mode shim only: a blob: URL has no meaningful basename, so
			// the shim carries the picked File's real name here for the label. A
			// picked image carries its own name too: `path` is the still made from it.
			name?: string;
			canceled?: boolean;
			message?: string;
		}>;
		// Import an external audio file from the timeline toolbar (issue #350).
		openAudioFilePicker: () => Promise<{
			success: boolean;
			path?: string;
			name?: string;
			canceled?: boolean;
			message?: string;
		}>;
		// Persist an in-editor voiceover take (raw MediaRecorder bytes) under the
		// recordings dir, so it outlives the session like every other asset.
		saveRecordedVoiceover: (data: ArrayBuffer) => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			error?: string;
		}>;
		// Stage one of the two bundled click-sound samples where the compositor can read it
		// by path. Only the two names the app ships are accepted, so nothing is sanitised here.
		stageClickSoundHit: (
			name: string,
			data: ArrayBuffer,
		) => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			error?: string;
		}>;
		setCurrentVideoPath: (path: string) => Promise<{ success: boolean }>;
		setCurrentRecordingSession: (
			session: import("../src/lib/recordingSession").RecordingSession | null,
		) => Promise<{
			success: boolean;
			session?: import("../src/lib/recordingSession").RecordingSession;
		}>;
		getCurrentVideoPath: () => Promise<{ success: boolean; path?: string }>;
		getCurrentRecordingSession: () => Promise<{
			success: boolean;
			session?: RecordingSession | null;
			canceled?: boolean;
			/** Why this recording ended before it was stopped, when it did. */
			warning?: string;
		}>;
		findRecordingCamera: (videoPath: string) => Promise<{
			success: boolean;
			webcamVideoPath?: string;
			offsetMs?: number;
			error?: string;
		}>;
		readBinaryFile: (filePath: string) => Promise<{
			success: boolean;
			data?: ArrayBuffer;
			path?: string;
			message?: string;
			error?: string;
		}>;
		getReadableFileInfo: (filePath: string) => Promise<{
			success: boolean;
			size?: number;
			mtimeMs?: number;
			path?: string;
			message?: string;
			error?: string;
		}>;
		getAudioPeaks: (
			filePath: string,
			durationSec: number,
		) => Promise<import("./media/audioPeaks").AudioPeaksResult>;
		readFileChunk: (
			filePath: string,
			offset: number,
			length: number,
		) => Promise<{
			success: boolean;
			data?: ArrayBuffer;
			bytesRead?: number;
			message?: string;
			error?: string;
		}>;
		preparePreviewAudioTrack: (filePath: string) => Promise<{
			success: boolean;
			path?: string | null;
			message?: string;
			error?: string;
		}>;
		getLoudnessGain: (filePath: string) => Promise<{
			success: boolean;
			gainDb: number;
			message?: string;
		}>;
		clearCurrentVideoPath: () => Promise<{ success: boolean }>;
		saveProjectFile: (
			projectData: unknown,
			suggestedName?: string,
			existingProjectPath?: string,
		) => Promise<{
			success: boolean;
			path?: string;
			message?: string;
			canceled?: boolean;
			error?: string;
		}>;
		loadProjectFile: (projectFolder?: string) => Promise<{
			success: boolean;
			path?: string;
			project?: unknown;
			storedProjectId?: string;
			message?: string;
			canceled?: boolean;
			error?: string;
		}>;
		loadCurrentProjectFile: () => Promise<{
			success: boolean;
			path?: string;
			project?: unknown;
			message?: string;
			canceled?: boolean;
			error?: string;
		}>;
		getPathForFile: (file: File) => string;
		loadProjectFileFromPath: (filePath: string) => Promise<{
			success: boolean;
			path?: string;
			project?: unknown;
			storedProjectId?: string;
			message?: string;
			canceled?: boolean;
			error?: string;
		}>;
		onMenuNewProject: (callback: () => void) => () => void;
		onMenuImportVideo: (callback: () => void) => () => void;
		onMenuLoadProject: (callback: () => void) => () => void;
		onMenuSaveProject: (callback: () => void) => () => void;
		onMenuSaveProjectAs: (callback: () => void) => () => void;
		/** Edit > Undo / Redo. On macOS the menu is the only route Cmd+Z has to the
		 *  renderer at all — see `electron/edit-menu.ts`. */
		onMenuUndo: (callback: () => void) => () => void;
		onMenuRedo: (callback: () => void) => () => void;
		/** Edit > Cut / Copy / Paste / Select All over the image, the same route and
		 *  the same macOS caveat as Undo/Redo. Never fires while the caret is in a
		 *  text field, where the key keeps its text meaning. */
		onMenuCut: (callback: () => void) => () => void;
		onMenuCopy: (callback: () => void) => () => void;
		onMenuPaste: (callback: () => void) => () => void;
		onMenuSelectAll: (callback: () => void) => () => void;
		quitApp: () => void;
		setTitleBarOverlay: (color: string, symbolColor: string) => void;
		getPlatform: () => string;
		getSystemVersion: () => string;
		getAppInfo: () => Promise<{ version: string; canCheckForUpdates: boolean }>;
		checkForUpdates: () => Promise<void>;
		showAbout: () => Promise<void>;
		saveDiagnostics: () => Promise<void>;
		canCheckForUpdatesNow: () => Promise<boolean>;
		getUpdateBadge: () => Promise<import("./background-update").UpdateBadge | null>;
		onUpdateBadgeChanged: (
			callback: (badge: import("./background-update").UpdateBadge | null) => void,
		) => () => void;
		applyUpdate: () => Promise<void>;
		revealInFolder: (
			filePath: string,
		) => Promise<{ success: boolean; error?: string; message?: string }>;
		/** Whether a take can start: refused, with the message to show, when the recordings folder
		 *  cannot be reached or its disk is nearly full. */
		checkRecordingStorage: () => Promise<{ success: true } | { success: false; error: string }>;
		getRecordingsDir: () => Promise<{ path: string; isDefault: boolean }>;
		/** Opens the native folder picker; the main process never takes a path from the renderer. */
		chooseRecordingsDir: () => Promise<
			{ success: true; path: string } | { success: false; canceled?: boolean; message?: string }
		>;
		resetRecordingsDir: () => Promise<
			{ success: true; path: string } | { success: false; message?: string }
		>;
		getShortcuts: () => Promise<Record<string, unknown> | null>;
		saveShortcuts: (shortcuts: unknown) => Promise<{ success: boolean; error?: string }>;
		updateGlobalShortcut: (binding: {
			key: string;
			ctrl?: boolean;
			shift?: boolean;
			alt?: boolean;
		}) => Promise<{ success: boolean }>;
		/** False where the session grants no global shortcut (GNOME Wayland). */
		isGlobalShortcutAvailable: () => Promise<boolean>;
		hudOverlayHide: () => void;
		hudOverlayClose: () => void;
		setHudOverlayIgnoreMouseEvents: (ignore: boolean) => void;
		/** Window-relative cursor position, pushed while the HUD is click-through and
		 *  therefore receiving no pointer events of its own. Returns an unsubscribe. */
		onHudOverlayCursor: (callback: (x: number, y: number) => void) => () => void;
		/** Pins the overlay's current position as the origin for `dragHudOverlayTo`. */
		beginHudOverlayDrag: () => void;
		/** Total pointer travel since `beginHudOverlayDrag`, not a per-frame delta. */
		dragHudOverlayTo: (deltaX: number, deltaY: number) => void;
		endHudOverlayDrag: () => void;
		/** Resizes the overlay and reports the visible stack's rect inside the requested
		 *  size (window-relative); positioning decisions are made on that rect. */
		setHudOverlaySize: (
			width: number,
			height: number,
			content: { x: number; y: number; width: number; height: number },
		) => void;
		/** The visible stack's rect changed without a resize (a popover opened, the bar
		 *  grew into its reserve); the overlay is re-clamped by it. */
		setHudOverlayContent: (content: {
			x: number;
			y: number;
			width: number;
			height: number;
		}) => void;
		showCountdownOverlay: (value: number, runId: number) => Promise<void>;
		setCountdownOverlayValue: (value: number, runId: number) => Promise<void>;
		hideCountdownOverlay: (runId: number) => Promise<void>;
		onCountdownOverlayValue: (
			callback: (value: number | null, runId: number) => void,
		) => () => void;
		/** The overlay painted a frame without the digit; a Linux hide waits for this. */
		notifyCountdownOverlayCleared: (runId: number) => void;
		setMicrophoneExpanded: (expanded: boolean) => void;
		setHasUnsavedChanges: (hasChanges: boolean) => void;
		onRequestSaveBeforeClose: (callback: () => Promise<boolean> | boolean) => () => void;
		onRequestCloseConfirm: (callback: () => void) => () => void;
		sendCloseConfirmResponse: (choice: "save" | "discard" | "cancel") => void;
		stt: {
			transcribe: (
				request: import("./stt/transcriptionContract").SttTranscribeRequest,
			) => Promise<import("./stt/transcriptionContract").SttTranscribeResponse>;
			cancel: () => Promise<void>;
			onStatus: (
				callback: (event: import("./stt/transcriptionContract").SttStatusEvent) => void,
			) => () => void;
		};
		// CLI mode (hidden runner windows; see electron/cli/)
		cliGetRequest: () => Promise<import("../src/lib/cliContracts").CliRequest>;
		cliProgress: (progress: import("../src/lib/cliContracts").CliProgressEvent) => void;
		cliLog: (level: "info" | "error", message: string) => void;
		cliDone: (result: import("../src/lib/cliContracts").CliDoneResult) => Promise<void>;
		cliExportFileSize: (file: import("../src/lib/cliContracts").CliExportFile) => Promise<number>;
		/** At most 64 MiB a call; shorter than asked at the end of the file. */
		cliExportFileRead: (
			file: import("../src/lib/cliContracts").CliExportFile,
			offset: number,
			length: number,
		) => Promise<ArrayBuffer>;
		/** Writes into the export's output, which only exists once committed. */
		cliExportFileWrite: (data: Uint8Array, position: number) => Promise<void>;
		cliExportFileCommit: () => Promise<void>;
		onCliStopRecording: (callback: () => void) => () => void;
		setLocale: (locale: string) => Promise<void>;
		saveDiagnostic: (payload: {
			error: string;
			stack?: string;
			projectState: unknown;
			logs: string[];
		}) => Promise<{ success: boolean; path?: string; canceled?: boolean; error?: string }>;
	};
}

interface ProcessedDesktopSource {
	id: string;
	name: string;
	display_id: string;
	thumbnail: string | null;
	appIcon: string | null;
}

interface CursorTelemetryPoint {
	timeMs: number;
	cx: number;
	cy: number;
}
