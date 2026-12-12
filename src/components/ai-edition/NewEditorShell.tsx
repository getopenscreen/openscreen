import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { toFileUrl } from "@/components/video-editor/projectPersistence";
import { useEditorDialogActions } from "@/contexts/EditorDialogsContext";
import { useScopedT } from "@/contexts/I18nContext";
import { useShortcuts } from "@/contexts/ShortcutsContext";
import {
	AUDIO_ROW_EXPANSION_PX,
	computeAudioRowCount,
} from "@/lib/ai-edition/document/audioTracks";
import { createId } from "@/lib/ai-edition/document/ids";
import { hostAsset } from "@/lib/ai-edition/document/insertion";
import {
	documentAfterProbedDuration,
	PLACEHOLDER_DURATION_SEC,
} from "@/lib/ai-edition/document/timeline";
import {
	type InsertSide,
	insertDocumentWord,
	removeDocumentWords,
	setDocumentWordText,
} from "@/lib/ai-edition/document/transcript";
import { isModalOpen } from "@/lib/ai-edition/modalGuard";
import type {
	AxcutAsset,
	AxcutAudioTrack,
	AxcutClip,
	AxcutDocument,
	AxcutShaderEffectRange,
} from "@/lib/ai-edition/schema";
import { withPastedShaderEffect } from "@/lib/ai-edition/shaderEffects";
import { useMcpDocumentHost } from "@/lib/ai-edition/store/mcpDocumentHost";
import {
	DOCUMENT_SAVES_WAIT_TIMEOUT_MS,
	saveWithDeadline,
	useProjectStore,
} from "@/lib/ai-edition/store/projectStore";
import { applySettingsPatch } from "@/lib/ai-edition/store/settingsPatch";
import {
	useAssetTranscriptions,
	useAutoTranscription,
	useTimelineTranscriptGate,
	useTranscriptionStore,
} from "@/lib/ai-edition/store/transcriptionStore";
import { useUndoRedoShortcuts } from "@/lib/ai-edition/store/undo";
import { future as redoStack, past as undoStack } from "@/lib/ai-edition/store/undoStack";
import { useChatPromptBus } from "@/lib/ai-edition/store/useChatPromptBus";
import {
	type SequentialTimelineOps,
	useSequentialTimelineOps,
} from "@/lib/ai-edition/store/useSequentialTimelineOps";
import { useTimeline } from "@/lib/ai-edition/store/useTimeline";
import { isGeneratedAssetId } from "@/lib/ai-edition/timeline/clip-parts";
import { mergeCloseCuts } from "@/lib/ai-edition/timeline/cut-breath";
import { newRegionDurationSec } from "@/lib/ai-edition/timeline/newRegionDuration";
import { REGION_ROW_STEP_PX } from "@/lib/ai-edition/timeline/regionTracks";
import {
	dropTrimPillsByIds,
	trimAppliesToClip,
	ventilateTimelineSpanToTrims,
} from "@/lib/ai-edition/timeline/trim-mapping";
import {
	locateVirtualPosition,
	totalVirtualDuration,
} from "@/lib/ai-edition/timeline/virtual-preview";
import { firstTimelineBusyView } from "@/lib/ai-edition/transcription/status";
import { type CommitVoiceTreatment, voicePlaybackPath } from "@/lib/ai-edition/voiceTreatment";
import { matchesShortcut } from "@/lib/shortcuts";
import { nativeBridgeClient } from "@/native";
import type {
	AiEditionAudioSnapshot,
	AiEditionProjectSummary,
	AiEditionRecordingsDisposal,
} from "@/native/contracts";
import { resolveVisibleClips } from "@/native/sceneDescription";
import { useNativePlaybackSync } from "@/native/useNativePlaybackSync";
import { ExportDialog } from "./ExportDialog";
import { importProjectFile } from "./importProjectFile";
import {
	insertionsEnabled,
	isTtsInsertionAvailable,
	setTtsInsertionAvailable,
} from "./insertionsEnabled";
import { ChatStripPanel } from "./LeftPanel";
import { ManageRecordingsModal } from "./ManageRecordingsModal";
import {
	EditClipModal,
	NewProjectModal,
	OpenProjectModal,
	type StartingPoint,
	UnsavedChangesModal,
	type UnsavedChoice,
} from "./Modals";
import { Preview } from "./Preview";
import {
	importPendingRecording,
	isSeedingNativeRecording,
	maybeSaveFreshRecordingAutoZooms,
} from "./recordingImport";
import { AddAudioLayerDialog } from "./v4/AddAudioLayerDialog";
import v4 from "./v4/EditorShellV4.module.css";
import { type EditorMode, EditorTopBar } from "./v4/EditorTopBar";
import { type Facet, FloatingInspector } from "./v4/FloatingInspector";
import { MediaStage } from "./v4/MediaStage";
import { RecStage } from "./v4/RecStage";
import { V4Timeline } from "./v4/V4Timeline";

interface SeekTarget {
	timeSec: number;
	isSource?: boolean;
	requestId: number;
	preservePlayback?: boolean;
}

/**
 * Renders nothing. Exists purely so the per-frame `currentTimeSec` subscription
 * that feeds the native transport lives in a LEAF instead of in the shell.
 *
 * `currentTimeSec` is rewritten on every animation frame during playback
 * (VirtualPreview's rAF tick → onTimeChange → setCurrentTime). Reading it
 * directly in NewEditorShell re-rendered the entire editor — timeline, clips,
 * waveforms, inspector, preview — 60×/s, which is what made the playhead and
 * the transcript cue point stutter: the whole tree had to commit before the
 * playhead's own DOM node moved. Everything that genuinely needs the live
 * playhead now subscribes to it where it is actually rendered (PlayheadOverlay,
 * TransportBar, Preview, TranscriptPane, NativeCompositorOverlay, and this
 * component); the shell itself reads it imperatively via getState() in the
 * handlers that need it. The store write cadence is unchanged — `currentTimeSec`
 * is still the source of truth, still updated every frame.
 */
// Stable empty list: a fresh `[]` each render would churn the preview's audio
// element set on every playhead tick.
const NO_AUDIO_TRACKS: AxcutAudioTrack[] = [];

function NativePlaybackSync({
	visibleClips,
	clips,
	playUneditedTimeline,
}: {
	visibleClips: AxcutClip[];
	clips: AxcutClip[];
	playUneditedTimeline: boolean;
}) {
	const playing = useProjectStore((s) => s.playing);
	const currentTimeSec = useProjectStore((s) => s.currentTimeSec);
	// The native stream follows the edited timeline except while a voiceover records.
	// `currentTimeSec` always stays on the raw ruler, including during playback.
	useNativePlaybackSync(
		playing,
		currentTimeSec,
		playUneditedTimeline ? clips : visibleClips,
		clips,
	);
	return null;
}

export const DEFAULT_TIMELINE_HEIGHT_PX = 392;
export const MIN_TIMELINE_HEIGHT_PX = 160;
export const MAX_TIMELINE_HEIGHT_PX = 560;
/** The Effects lane's height (`.tlLane`: 24px and a 5px margin), added while the project has an
 *  effect: the lane only shows then (`V4Timeline`). */
export const EFFECT_LANE_EXPANSION_PX = 29;

async function runVoiceTreatmentWrite(
	...args: Parameters<CommitVoiceTreatment>
): ReturnType<CommitVoiceTreatment> {
	const [projectId, expected, treatment, resetAudio] = args;
	const { document, projectId: currentId, saveDocument } = useProjectStore.getState();
	const asset = document?.assets.find((item) => item.id === expected.id);
	if (
		!document ||
		!asset ||
		currentId !== projectId ||
		asset.originalPath !== expected.originalPath ||
		asset.voiceTreatment?.path !== expected.voiceTreatment?.path
	)
		return false;
	const next = {
		...document,
		assets: document.assets.map((item) =>
			item.id === asset.id ? { ...item, voiceTreatment: treatment } : item,
		),
	};
	const abandon = new AbortController();
	const saved = await saveWithDeadline(
		saveDocument(
			resetAudio ? applySettingsPatch(next, { audioGainDb: 0, recordingMuted: false }) : next,
			{ history: true, protectLiveEdits: true, signal: abandon.signal },
		),
	);
	// This runs on the shared timeline queue, so a save that never answers would hold every
	// later edit. Past the deadline the write is abandoned instead: the edits behind it run
	// on the document without the treatment, and a late answer installs nothing over them.
	if (saved === "timeout") abandon.abort();
	// A write without an acknowledgement may already have reached disk.
	return saved === true ? true : "uncertain";
}

export function queueVoiceTreatmentWrite(
	enqueue: SequentialTimelineOps["enqueue"],
	...args: Parameters<CommitVoiceTreatment>
): ReturnType<CommitVoiceTreatment> {
	return new Promise((resolve, reject) => {
		let started = false;
		let expired = false;
		// Bounds the wait behind other edits. Once the write starts, its own deadline answers,
		// so the panel hears "saved" only when the store holds the treatment.
		const deadline = setTimeout(() => {
			if (started) return;
			expired = true;
			resolve(false);
		}, DOCUMENT_SAVES_WAIT_TIMEOUT_MS);
		void enqueue(async () => {
			// The caller may already have discarded the unused derivative.
			if (expired) return;
			started = true;
			resolve(await runVoiceTreatmentWrite(...args));
		})
			.catch(reject)
			.finally(() => clearTimeout(deadline));
	});
}

/**
 * What one `loadedmetadata` event does, from the front of the write queue.
 *
 * Exported because it is only reachable from outside the component: the event
 * arrives through Preview, PreviewCanvas, VirtualPreview and a real `<video>`
 * decoding real media, which no test environment here provides. The decision
 * itself lives in `documentAfterProbedDuration`, and is tested next to it.
 *
 * Every store read is at call time, not from a closure. By the time this runs the
 * document may have moved on, and `originatingProjectId` is what says whether it
 * moved to a different project.
 */
export async function runLoadedMetadataWrite(
	durationSec: number,
	assetId: string,
	originatingProjectId: string | undefined,
	deps: {
		/** Defaults to the real auto-zoom pass; injected in tests. */
		autoZoom?: (document: AxcutDocument) => Promise<unknown>;
		saveTimeoutMs?: number;
	} = {},
): Promise<void> {
	// ponytail: WebM recordings from MediaRecorder report NaN/Infinity until the
	// main-process EBML fix lands. Seed against a placeholder so the timeline never
	// gets stuck empty; `documentAfterProbedDuration` is what refuses to write it over
	// a length something already measured. Auto-zoom is not fooled by it either --
	// `hasProbedDurationForPendingAsset` asks the CLIPS, not the asset, and a clip
	// still sitting at the placeholder reads as waiting.
	const finite = Number.isFinite(durationSec) && durationSec > 0;
	const knownSec = finite ? durationSec : PLACEHOLDER_DURATION_SEC;
	const state = useProjectStore.getState();
	// The handoff can publish the asset before it saves the native duration.
	// Let that seed finish before falling back to an unmeasured length.
	if (!finite && isSeedingNativeRecording(state.document, assetId)) return;
	// The placeholder exists so the FIRST clip is not empty, nothing more. Once a
	// timeline is there, a length nothing measured has nothing to fold in -- and
	// re-applying it to a clip already sitting at it means a `history: false` write on
	// every metadata event for the same unmeasured take.
	const next =
		finite || state.document?.timeline.clips.length === 0
			? documentAfterProbedDuration(state.document, assetId, knownSec, originatingProjectId)
			: null;
	if (next) {
		// `history: false`: this is the probed duration being folded into the document
		// on load, not something the user did — an undo landing on it would empty their
		// timeline. Auto-zoom below is a later, undoable suggestion.
		//
		// Awaited so the queue can serialise it, but bounded: `saveDocument` awaits the
		// bridge with no deadline of its own and never rejects, so a main process that
		// stops answering would hold this queue slot — and every edit behind it — for
		// the life of the renderer. The abandoned write is safe to let go of.
		await saveWithDeadline(state.saveDocument(next, { history: false }), deps.saveTimeoutMs);
	}
	// Re-checked rather than assumed: the await above is exactly when a project
	// switch lands, and the check inside the decision spoke only for the document as
	// it was before it. Handing the auto-zoom pass another project's document would
	// not write zooms into it — `canApplyFreshRecordingAutoZooms` refuses a document
	// that does not hold the pending recording — but the passes before that check DO
	// clear the pending flag on what they are given, so the take that was actually
	// imported would silently lose its auto-zoom. A closed project ends the step for
	// the same reason: there is nothing left this event belongs to.
	const settled = useProjectStore.getState().document;
	if (!settled || settled.project.id !== originatingProjectId) return;
	// A document with no assets has no take to suggest zooms for. The auto-zoom pass
	// would refuse it anyway; not calling it keeps "nothing to do" meaning nothing.
	if (settled.assets.length === 0) return;
	await (deps.autoZoom ?? maybeSaveFreshRecordingAutoZooms)(settled);
}

export function NewEditorShell() {
	const te = useScopedT("editor");
	useMcpDocumentHost();
	const document = useProjectStore((s) => s.document);
	const projectId = useProjectStore((s) => s.projectId);
	const dirty = useProjectStore((s) => s.dirty);
	const createProject = useProjectStore((s) => s.createProject);
	const setCurrentTime = useProjectStore((s) => s.setCurrentTime);
	const setSourceDuration = useProjectStore((s) => s.setSourceDuration);
	const loadProject = useProjectStore((s) => s.loadProject);
	const saveDocument = useProjectStore((s) => s.saveDocument);
	// Single source of truth for transport state (was local useState here AND, separately
	// and unused, in VirtualPreview — two copies independently wired to the same <video>
	// events could disagree, see the "stops at clip end" fix history). Anything that needs
	// to know or drive playback reads/writes this store field now, not a component-local copy.
	const playing = useProjectStore((s) => s.playing);
	const setPlaying = useProjectStore((s) => s.setPlaying);

	const [seekTarget, setSeekTarget] = useState<SeekTarget | null>(null);
	const [videoElement, setVideoElement] = useState<HTMLVideoElement | null>(null);
	const voiceoverPausedRef = useRef(false);
	const voiceoverSeekEpochRef = useRef(0);
	const voiceoverActiveRef = useRef(false);
	const voiceoverSessionRef = useRef(0);
	const cancelPendingPlaybackRef = useRef<(() => void) | null>(null);
	// v4 shell: three modes (Media / Edit / Rec), a collapsible agent (chat)
	// column, and a floating facet inspector over the stage.
	const [mode, setMode] = useState<EditorMode>("edit");
	const [chatOpen, setChatOpen] = useState(false);
	const pendingChatPrompt = useChatPromptBus((s) => s.pending);
	useEffect(() => {
		if (pendingChatPrompt && !chatOpen) {
			setChatOpen(true);
		}
	}, [pendingChatPrompt, chatOpen]);
	const [chatWidthPx, setChatWidthPx] = useState(
		() => Number(localStorage.getItem("os-editor-chat-width")) || 392,
	);
	const [timelineBaseHeightPx, setTimelineBaseHeightPx] = useState(() => {
		const raw = localStorage.getItem("os-editor-timeline-height");
		// One-time migration: if legacy 308px default exists without the migration marker,
		// migrate it once to DEFAULT_TIMELINE_HEIGHT_PX so existing users see all lanes,
		// but allow them to intentionally choose 308px in the future.
		// Also migrate intermediate 344px default to DEFAULT_TIMELINE_HEIGHT_PX.
		const migrated = localStorage.getItem("os-editor-timeline-height-migrated");
		if (!migrated && (!raw || Number(raw) === 308 || Number(raw) === 344)) {
			localStorage.setItem("os-editor-timeline-height-migrated", "true");
			localStorage.setItem("os-editor-timeline-height", String(DEFAULT_TIMELINE_HEIGHT_PX));
			return DEFAULT_TIMELINE_HEIGHT_PX;
		}
		if (raw === "344") {
			localStorage.setItem("os-editor-timeline-height", String(DEFAULT_TIMELINE_HEIGHT_PX));
			return DEFAULT_TIMELINE_HEIGHT_PX;
		}
		const val = raw ? Number(raw) : 0;
		if (!val) {
			return DEFAULT_TIMELINE_HEIGHT_PX;
		}
		return Math.min(MAX_TIMELINE_HEIGHT_PX, Math.max(MIN_TIMELINE_HEIGHT_PX, val));
	});

	// The timeline height automatically expands by AUDIO_ROW_EXPANSION_PX (+29px)
	// whenever the project transitions between 1 and 2 stacked audio rows (e.g. voiceover + music).
	const audioRowCount = useMemo(
		() => computeAudioRowCount(document?.audioTracks ?? []),
		[document?.audioTracks],
	);
	const hasEffects = (document?.shaderEffectRanges?.length ?? 0) > 0;
	const extraAudioHeightPx = Math.max(0, audioRowCount - 1) * AUDIO_ROW_EXPANSION_PX;
	// The rendered annotation layout reports its live row count, including a drag preview.
	const [annotationRowCount, setAnnotationRowCount] = useState(1);
	const extraAnnotationHeightPx = (annotationRowCount - 1) * REGION_ROW_STEP_PX;
	const extraLaneHeightPx =
		extraAudioHeightPx + extraAnnotationHeightPx + (hasEffects ? EFFECT_LANE_EXPANSION_PX : 0);
	const timelineHeightPx = Math.min(
		MAX_TIMELINE_HEIGHT_PX,
		Math.max(MIN_TIMELINE_HEIGHT_PX, timelineBaseHeightPx + extraLaneHeightPx),
	);
	const [inspectorOpen, setInspectorOpen] = useState(true);
	const [facet, setFacet] = useState<Facet>("effects");
	const [openProjectOpen, setOpenProjectOpen] = useState(false);
	const [manageRecordingsOpen, setManageRecordingsOpen] = useState(false);
	const [newProjectOpen, setNewProjectOpen] = useState(false);
	// Crop + trim in/out both live in EditClipModal now (per-clip), reachable
	// from the timeline (double-click / pencil icon) and the inspector's
	// "Edit clip" rail button — a single shell-level instance instead of one
	// mounted per trigger site.
	const [editClipTarget, setEditClipTarget] = useState<AxcutClip | null>(null);
	const [exportOpen, setExportOpen] = useState(false);
	const [unsavedPrompt, setUnsavedPrompt] = useState<{
		action: "close" | "new" | "open" | "record";
		resolve: (choice: UnsavedChoice) => void;
	} | null>(null);
	const unsavedPromptRef = useRef<typeof unsavedPrompt>(null);
	const { shortcuts, isMac, openConfig: openShortcutsConfig } = useShortcuts();
	// The actions half of the dialog context, not the section: this component only ever *opens*
	// one, and subscribing it to the open state would re-render the whole editor — timeline,
	// preview, transport — twice per dialog interaction. Whether a dialog is open is a question
	// for `isModalOpen`, which answers for every modal rather than for this context's one.
	const { openDialog } = useEditorDialogActions();
	// Transcription is local and every transcript-driven feature (Smart cuts,
	// captions, the transcript pane) needs one, so the editor produces them by
	// itself instead of waiting for the user to find the button. This hook is
	// the ONLY place the background pass is driven from — see transcriptionStore.
	useAutoTranscription();
	const requestTimelineTranscripts = useTranscriptionStore((s) => s.requestTimelineTranscripts);
	// Resolved over the assets the TIMELINE plays, not over the primary asset: in
	// a recording project the primary asset is the screen capture, which is
	// routinely silent, and keying the transcript pane off it made the pane claim
	// "no audio track" for a project whose actual footage was mid-transcription.
	const transcriptGate = useTimelineTranscriptGate();
	// Per asset, for the transcript pane: only the block whose transcript is
	// actually being rewritten goes read-only. The gate answers "may a
	// transcript-dependent ACTION run?", which is a different question.
	const transcriptions = useAssetTranscriptions();
	const busyAssetIds = useMemo(
		() =>
			Object.values(transcriptions)
				.filter((v) => v.status === "running" || v.status === "queued")
				.map((v) => v.assetId),
		[transcriptions],
	);
	// For the pane-level busy label: timeline-scoped like the gate, so an
	// off-timeline job cannot relabel controls the gate keeps enabled.
	const timelineBusyView = useMemo(
		() => firstTimelineBusyView(document, transcriptions),
		[document, transcriptions],
	);
	const tl = useTimeline();
	// An undo only puts the restored document back in the store and marks it dirty,
	// so without this the reverted state never reached disk: close the window and the
	// edit the user just undid came back. `history: false` is load-bearing — a
	// recording save here would push the restored document straight back onto the
	// stack and clear the redo the undo had just created.
	const { runUndo, runRedo } = useUndoRedoShortcuts(() => {
		const doc = useProjectStore.getState().document;
		if (doc) void useProjectStore.getState().saveDocument(doc, { history: false });
	});
	const [copiedClipId, setCopiedClipId] = useState<string | null>(null);
	const [projectSummaries, setProjectSummaries] = useState<AiEditionProjectSummary[]>([]);
	const seekSeqRef = useRef(0);
	const initRef = useRef(false);

	// Dev-only: expose the project store so the browser preview harness can
	// seed a populated document for design QA. Tree-shaken out of prod builds.
	if (import.meta.env.DEV) {
		(window as unknown as { __osProjectStore?: typeof useProjectStore }).__osProjectStore =
			useProjectStore;
	}

	// ponytail: serialise timeline-edit saves so two rapid Backspaces
	// don't race each other's save and overwrite one another in the
	// store. The hook reads the doc inside the chain (after awaiting the
	// previous save) — see its source for the race this fixes.
	// Only `enqueue` now: the two trim handlers were the last callers of `apply`, and both
	// read the document inside the chain so a cut cannot be overwritten by a word edit
	// landing between the read and the save. The `add_trim_range` / `remove_trim_range` ops
	// stay for the agent, which addresses clips rather than moments.
	const { enqueue: enqueueTimelineWrite } = useSequentialTimelineOps({
		fallbackDocument: document,
		saveDocument,
	});
	const commitVoiceTreatment = useCallback<CommitVoiceTreatment>(
		(...args) => queueVoiceTreatmentWrite(enqueueTimelineWrite, ...args),
		[enqueueTimelineWrite],
	);

	const promptUnsaved = useCallback(
		(action: "close" | "new" | "open" | "record"): Promise<UnsavedChoice> => {
			// A native close can supersede an Open/New prompt, including its pending Save.
			// Settle that request before replacing the only dialog/resolver slot.
			unsavedPromptRef.current?.resolve("cancel");
			unsavedPromptRef.current = null;
			if (!useProjectStore.getState().dirty) {
				setUnsavedPrompt(null);
				return Promise.resolve("discard");
			}
			return new Promise<UnsavedChoice>((resolve) => {
				const prompt = { action, resolve };
				unsavedPromptRef.current = prompt;
				setUnsavedPrompt(prompt);
			});
		},
		[],
	);
	const projectRequestPendingRef = useRef(false);
	const requestProjectDialog = useCallback(
		async (action: "new" | "open") => {
			if (projectRequestPendingRef.current || isModalOpen()) return;
			projectRequestPendingRef.current = true;
			try {
				if ((await promptUnsaved(action)) === "cancel") return;
				// The prompt's Save action already waits for persistence and cancels on failure.
				if (action === "new") setNewProjectOpen(true);
				else setOpenProjectOpen(true);
			} finally {
				projectRequestPendingRef.current = false;
			}
		},
		[promptUnsaved],
	);

	const primaryAssetPath =
		document?.assets.find((a) => a.id === document.project.primaryAssetId)?.originalPath ?? null;
	void primaryAssetPath;
	const clips: AxcutClip[] = document?.timeline.clips ?? [];
	const visibleClips = useMemo(() => (document ? resolveVisibleClips(document) : []), [document]);
	const hasProject = Boolean(document);
	const hasAsset = projectId !== null && (document?.assets.length ?? 0) > 0;
	const project = document?.project
		? {
				id: document.project.id,
				title: document.project.title,
				updatedAt: new Date().toISOString(),
			}
		: null;

	// refresh project list when the Open Project modal is open
	useEffect(() => {
		if (!openProjectOpen) return;
		void (async () => {
			try {
				const next = await nativeBridgeClient.aiEdition.listProjects();
				setProjectSummaries(next);
			} catch {
				// ponytail: silent
			}
		})();
	}, [openProjectOpen]);

	// Auto-load project recording session on mount
	useEffect(() => {
		if (initRef.current) return;
		initRef.current = true;
		void (async () => {
			if (!window.electronAPI) return;
			try {
				if (await importPendingRecording((warning) => toast.warning(warning))) {
					toast.success("Recording added to a new project");
					return;
				}
			} catch (err) {
				toast.error("Could not auto-create project from recording", {
					description: err instanceof Error ? err.message : String(err),
				});
				return;
			}
			// ponytail: no recording waiting — restore the user's most recent
			// project. The browser-shim's listProjects returns the seeded
			// `browser-shim-projects` entries, so e2e tests can land directly in a
			// populated editor; for real Electron users this is the expected "open
			// last project on launch" UX — and, now that the recording hand-off is
			// consumed on import, it is also what reopening the editor after a
			// recording lands on: the project that recording went into, settings and
			// all, instead of a second project on the same file.
			try {
				const projects = await nativeBridgeClient.aiEdition.listProjects();
				console.info("[editor] listProjects returned", projects);
				if (projects.length > 0) {
					console.info("[editor] auto-loading project", projects[0].id);
					await loadProject(projects[0].id);
					const state = useProjectStore.getState();
					console.info(
						"[editor] post-loadProject status=",
						state.status,
						"error=",
						JSON.stringify(state.error),
						"doc=",
						state.document ? "loaded" : "null",
					);
				}
			} catch (e) {
				console.warn("[editor] auto-load failed", e);
			}
		})();
	}, [loadProject]);

	// Warn on close when dirty
	useEffect(() => {
		const onBeforeUnload = (e: BeforeUnloadEvent) => {
			if (useProjectStore.getState().dirty) {
				e.preventDefault();
				e.returnValue = "";
			}
		};
		window.addEventListener("beforeunload", onBeforeUnload);
		return () => window.removeEventListener("beforeunload", onBeforeUnload);
	}, []);

	// Electron close interception
	useEffect(() => {
		if (!window.electronAPI) return;

		// 1. Sync dirty state to Electron main process
		window.electronAPI.setHasUnsavedChanges(dirty);
	}, [dirty]);

	useEffect(() => {
		if (!window.electronAPI) return;

		// 2. Handle request-close-confirm from Electron
		const unsubCloseConfirm = window.electronAPI.onRequestCloseConfirm(() => {
			void (async () => {
				const choice = await promptUnsaved("close");
				if (choice === "discard") {
					window.electronAPI.sendCloseConfirmResponse("discard");
				} else if (choice === "save") {
					window.electronAPI.sendCloseConfirmResponse("save");
				} else {
					window.electronAPI.sendCloseConfirmResponse("cancel");
				}
			})();
		});

		// 3. Handle request-save-before-close from Electron
		const unsubSaveBeforeClose = window.electronAPI.onRequestSaveBeforeClose(async () => {
			const doc = useProjectStore.getState().document;
			// The store already toasted the reason; answering false is what keeps the
			// window open on top of it.
			if (doc) return await saveDocument(doc, { history: true });
			return true;
		});

		return () => {
			unsubCloseConfirm?.();
			unsubSaveBeforeClose?.();
		};
	}, [promptUnsaved, saveDocument]);

	const videoSources = useMemo(() => {
		if (!document) return [];
		// Every asset, insertions included — an insertion is a clip on an asset with a real
		// path. A file the save has not written yet simply fails to load, and the player
		// reports it the way it reports any unreadable source: the edit stands, the picture
		// catches up on the next save.
		return document.assets.map((asset) => {
			const path = voicePlaybackPath(asset);
			const local = !/^(https?|blob|data):/.test(path);
			// Real Electron assets are filesystem paths and go through toFileUrl.
			// In the browser preview an asset can already point at an http(s)/
			// blob/data URL served by Vite; toFileUrl would mangle those into a
			// broken file:// URL, so pass web URLs through untouched.
			return {
				id: asset.id,
				filePath: local ? path : undefined,
				src: local ? toFileUrl(path) : path,
				label: asset.label,
			};
		});
	}, [document]);

	const handleLoadedMetadata = useCallback(
		(durationSec: number, assetId: string) => {
			setSourceDuration(
				Number.isFinite(durationSec) && durationSec > 0 ? durationSec : PLACEHOLDER_DURATION_SEC,
			);
			// Read before queueing: this is the project the event belongs to.
			const originatingProjectId = useProjectStore.getState().document?.project.id;
			// On the shared write queue, and reading the document inside it. Folding a
			// probed duration in is a read-modify-write of the whole document, which is
			// what `useSequentialTimelineOps` exists for -- its header says anything that
			// reads the doc and saves it back belongs there. Off the queue, `getState()`
			// returns the PRE-edit document while a user's save is still in flight (the
			// store is only written once the bridge answers), and the full snapshot built
			// from it lands after theirs and takes their edit with it.
			//
			// The auto-zoom pass goes on the same queued task rather than after it, so a
			// fresh take's suggestions are serialised against user edits too.
			void enqueueTimelineWrite(() =>
				runLoadedMetadataWrite(durationSec, assetId, originatingProjectId),
			);
		},
		[setSourceDuration, enqueueTimelineWrite],
	);

	const canSeek = useCallback(() => !voiceoverPausedRef.current, []);
	/** Seek the preview unless a paused take owns its current picture. */
	const handleSeek = useCallback(
		(timeSec: number, preservePlayback?: boolean) => {
			// A paused take must resume against the same picture, not a scrubbed-to position.
			if (!canSeek()) return;
			setCurrentTime(timeSec);
			setSeekTarget({
				timeSec,
				isSource: false,
				requestId: ++seekSeqRef.current,
				// The preview owns queued playback while another source loads. Its new
				// video is initially paused, so the store is not the scrub's intent.
				preservePlayback,
			});
		},
		[setCurrentTime, canSeek],
	);

	const handleTimeChange = useCallback(
		(timeSec: number) => {
			setCurrentTime(timeSec);
		},
		[setCurrentTime],
	);

	// Same race as `useSequentialTimelineOps` — see that file's header. `insertClipAt` is a
	// read-modify-write of the whole document, so two adds in flight at once both read the
	// pre-insert doc and the second `saveDocument` clobbers the first, silently dropping a
	// clip. Two adds is one double-click on **Add to timeline** (the button has no pending
	// state) or two quick drags.
	//
	// It goes on that hook's queue rather than one of its own: a second queue serialises
	// adds against adds and nothing else, so an add still clobbers a trim landing at the
	// same moment. It can't route through `apply()` — inserting a clip is not an
	// AxcutTimelineOperation, it carries its own background duration probe — hence
	// `enqueue`, which is the same chain without that constraint.
	//
	// The append index is read INSIDE the chain for the same reason the doc is: off the
	// closure, `clips.length` stays frozen at the last render, so the second add lands
	// before the first instead of after it.
	const handleDropAsset = useCallback(
		(assetId: string) =>
			enqueueTimelineWrite(() => {
				const doc = useProjectStore.getState().document;
				// An audio asset has no video, so it must never become a clip (issue
				// #350) — it goes on the audio lane as a track. Adding it "to the
				// timeline" reuses its existing track if it already has one (importing
				// already placed one) so the same file can't stack up duplicate lanes.
				if (doc?.assets.find((a) => a.id === assetId)?.kind === "audio") {
					if (doc.audioTracks.some((t) => t.assetId === assetId)) return Promise.resolve();
					return tl.addAudioTrack(assetId).then(() => undefined);
				}
				const at = doc?.timeline.clips.length ?? 0;
				return tl.insertClipAt(assetId, at);
			}).catch((error) => {
				toast.error(te("mediaStage.couldNotAddAsset"), {
					description: error instanceof Error ? error.message : String(error),
				});
				throw error;
			}),
		[tl, te, enqueueTimelineWrite],
	);

	// Ref so the 'ended' listener below always sees the latest clips without tearing
	// down and re-registering the DOM listener on every document change. (The playhead
	// it also needs is read straight off the store at call time — see NativePlaybackSync
	// above for why nothing in this component subscribes to it.)
	const clipsForEndedRef = useRef(clips);
	clipsForEndedRef.current = clips;

	// ponytail: the transport bar (play/pause, prev/next, loop, fullscreen)
	// lives in the timeline header now, not under the preview canvas — it
	// needs the video element, so this state/these handlers moved up here
	// from Preview.tsx to be shared with Bottombar.
	useEffect(() => {
		const el = videoElement;
		if (!el) return;
		const onPlay = () => setPlaying(!el.paused);
		const onPause = () => setPlaying(!el.paused);
		// BUG corrigé : ce listener écoutait le même événement DOM natif 'ended' que le
		// onEnded interne de VirtualPreview.tsx, sans la moindre logique multi-clip — il
		// mettait TOUJOURS `playing` à false, y compris quand VirtualPreview venait
		// juste d'enchaîner sur le clip suivant (les deux listeners réagissent au même
		// événement, indépendamment). Deux endroits qui décident chacun de leur côté si
		// la lecture doit s'arrêter = exactement le genre de duplication qui casse selon
		// le chemin UX emprunté. On applique ici le même critère "y a-t-il un clip
		// suivant ?" que VirtualPreview — seul point de
		// vérité pour "y a-t-il encore de la timeline à jouer".
		const onEnded = () => {
			if (!el.paused) return;
			const playhead = useProjectStore.getState().currentTimeSec;
			const duration = totalVirtualDuration(clipsForEndedRef.current);
			const isAtEnd = duration > 0 && playhead >= duration - 0.1;
			const hasNextClip = clipsForEndedRef.current.some((c) => c.timelineStartSec > playhead + 0.1);
			if (isAtEnd && !hasNextClip) setPlaying(false);
		};
		el.addEventListener("play", onPlay);
		el.addEventListener("pause", onPause);
		el.addEventListener("ended", onEnded);
		setPlaying(!el.paused);
		return () => {
			el.removeEventListener("play", onPlay);
			el.removeEventListener("pause", onPause);
			el.removeEventListener("ended", onEnded);
		};
		// setPlaying is a stable Zustand action reference (never recreated), so listing it
		// here doesn't cause this effect to re-subscribe on every playhead tick.
	}, [videoElement, setPlaying]);

	const [audioSnapshot, setAudioSnapshot] = useState<AiEditionAudioSnapshot | null>(null);
	const [ttsVisualMode, setTtsVisualMode] = useState<"freeze-frame" | "heygen-avatar">(
		"freeze-frame",
	);

	useEffect(() => {
		let cancelled = false;
		const refreshAudioAvailability = async () => {
			try {
				const getter = nativeBridgeClient.aiEdition.audioGetSnapshot;
				if (!getter) return;
				const snap = await getter();
				if (cancelled) return;
				setAudioSnapshot(snap);
				const hasCloudTts =
					snap.connectedProviders.includes("google") ||
					snap.connectedProviders.includes("elevenlabs") ||
					snap.connectedProviders.includes("heygen");
				const hasLocalTts = snap.localModels.some((m) => m.installed);
				setTtsInsertionAvailable(hasCloudTts || hasLocalTts);
			} catch {
				// Ignore in test/shim environments without audio IPC.
			}
		};
		void refreshAudioAvailability();
		const onUpdated = () => void refreshAudioAvailability();
		window.addEventListener("openscreen:audio-config-updated", onUpdated);
		return () => {
			cancelled = true;
			window.removeEventListener("openscreen:audio-config-updated", onUpdated);
		};
	}, []);

	/** Toggle ordinary playback; paused takes resume through the recording bar. */
	const togglePlay = useCallback(() => {
		// Resume the microphone and picture together from the voiceover bar.
		if (voiceoverPausedRef.current) return;
		if (!videoElement) return;
		// What the transport shows, not `paused` alone: a load (the voice treatment swapping in)
		// pauses the element without a `pause` event on its way back to playing, and the button
		// still reads Pause over it. Clicked there, it is a Pause.
		if (videoElement.paused && !useProjectStore.getState().playing) {
			const playhead = useProjectStore.getState().currentTimeSec;
			const duration = totalVirtualDuration(clipsForEndedRef.current);
			const endPos = locateVirtualPosition(clipsForEndedRef.current, duration);
			const currentPos = locateVirtualPosition(clipsForEndedRef.current, playhead);
			const hasNextClip = clipsForEndedRef.current.some((c) => c.timelineStartSec > playhead + 0.1);
			const isAtEnd =
				duration > 0 &&
				playhead >= duration - 0.05 &&
				!hasNextClip &&
				currentPos?.clip.id === endPos?.clip.id;
			if (isAtEnd) {
				handleSeek(0, true);
				const startPos = locateVirtualPosition(clipsForEndedRef.current, 0);
				if (startPos && startPos.clip.assetId === endPos?.clip.assetId) {
					try {
						videoElement.currentTime = startPos.sourceTimeSec;
					} catch {
						// media metadata not ready yet
					}
				}
			}
			// Same catch as VirtualPreview's: `play()` rejects on the autoplay policy
			// or when a new load interrupts it, and the store's `playing` flag is
			// driven by the element's own play/pause listeners above — so a rejection
			// leaves nothing to reconcile, it just must not escape unhandled.
			void videoElement.play().catch(() => {
				// swallow: rejection just means playback never started
			});
		} else {
			// The resume such a load has queued goes too, or the new file would start the
			// picture again once it answers.
			cancelPendingPlaybackRef.current?.();
			videoElement.pause();
		}
	}, [videoElement, handleSeek]);

	// "Transcribe now" from the transcript pane. The run itself belongs to the
	// transcription store (it owns the queue, the toasts and the failure
	// bookkeeping) — all the shell adds is bringing the transcript into view
	// once it lands.
	const handleTranscribe = useCallback(async () => {
		const before = useProjectStore.getState().document?.transcripts.length ?? 0;
		await requestTimelineTranscripts();
		if ((useProjectStore.getState().document?.transcripts.length ?? 0) > before) {
			setMode("edit");
			setFacet("transcript");
			setInspectorOpen(true);
		}
	}, [requestTimelineTranscripts]);

	const handleBrowseProject = useCallback(async () => {
		try {
			const result = await window.electronAPI?.loadProjectFile();
			if (!result?.success || !result.project) return;
			const { projectId, legacy } = await importProjectFile(result.project, result.storedProjectId);
			await loadProject(projectId);
			toast.success(legacy ? "Legacy project migrated and loaded" : "Project opened");
		} catch (err) {
			toast.error("Could not load project", {
				description: err instanceof Error ? err.message : String(err),
			});
		}
	}, [loadProject]);

	// ponytail: transcript-pane → timeline skip ranges. The right pane's
	// contentEditable region converts user Backspace/Delete into a new
	// trimRange (NOT a destructive word removal — the source text stays
	// intact, the word is just hidden by the skip overlay). Mirrors
	// axcut's `queueAddTrimRange` / `queueRemoveTrimRange` callbacks in
	// apps/web/src/App.tsx. The serialised save + inside-the-chain doc
	// read is owned by `useSequentialTimelineOps` above.
	// transcript-pane → a cut, authored as a stretch of the RAW ruler (issue #560).
	//
	// The pane used to hand over the asset and clip the words belonged TO, which is how a
	// cut made on the voiceover lane came to be anchored on an audio fragment: it removed
	// nothing from playback or the export while the word turned red. A cut is a moment of
	// the programme, so the clips that carry it are resolved HERE, from the clips actually
	// under the span — `ventilateTimelineSpanToTrims`, the same primitive a zoom straddling
	// a boundary uses, so one gesture can become several rows and stay one pill.
	//
	// On `enqueueTimelineWrite`, not `applyTimelineOp`'s convenience or `tl.setTrimEntries`:
	// the latter reads `useProjectStore.getState().document` unqueued, so correcting a word
	// and immediately cutting the next one would let the word edit overwrite the cut. That
	// is exactly the failure this chain exists to prevent.
	const handleTrimTimelineSpan = useCallback(
		(startSec: number, endSec: number, reason: string) => {
			void enqueueTimelineWrite(async () => {
				const doc = useProjectStore.getState().document;
				if (!doc) return;
				const ranges = ventilateTimelineSpanToTrims(startSec, endSec, doc.timeline.clips);
				if (ranges.length === 0) {
					// No nearest-clip fallback. A span over a gap, or past the last clip, names
					// no film — cutting the closest thing instead would remove something the
					// user never pointed at.
					toast.error(te("errors.trimNoFilm"));
					return;
				}
				const rows = ranges.map((range) => {
					// No one-frame flash between this cut and one already on the same clip.
					const merged = mergeCloseCuts(
						{ startSec: range.sourceStartSec, endSec: range.sourceEndSec },
						doc.timeline.trimRanges.filter((t) =>
							trimAppliesToClip(t, { id: range.clipId, assetId: range.assetId }),
						),
						doc.assets.find((a) => a.id === range.assetId)?.video?.fps,
					);
					return {
						id: createId("trim"),
						assetId: range.assetId,
						clipId: range.clipId,
						...merged,
						reason,
						origin: "user" as const,
					};
				});
				await saveDocument(
					{
						...doc,
						timeline: { ...doc.timeline, trimRanges: [...doc.timeline.trimRanges, ...rows] },
					},
					{ history: true },
				);
			});
		},
		[enqueueTimelineWrite, saveDocument, te],
	);

	// Every row of the pill at once: a cut ventilated across a clip boundary is several
	// rows and one pill, and `dropTrimPillsByIds` resolves the rest of the group from any
	// member. Dropping half would leave the word still cut with nothing on screen to say so.
	const handleRemoveTrimRanges = useCallback(
		(trimIds: string[]) => {
			if (trimIds.length === 0) return;
			void enqueueTimelineWrite(async () => {
				const doc = useProjectStore.getState().document;
				if (!doc) return;
				const next = dropTrimPillsByIds(doc.timeline.trimRanges, doc.timeline.clips, trimIds);
				if (next.length === doc.timeline.trimRanges.length) return;
				await saveDocument(
					{ ...doc, timeline: { ...doc.timeline, trimRanges: next } },
					{ history: true },
				);
			});
		},
		[enqueueTimelineWrite, saveDocument],
	);

	const synthesizeSpeechMediaForWord = useCallback(
		async (
			doc: AxcutDocument,
			text: string,
			visualMode: "freeze-frame" | "heygen-avatar",
		): Promise<{ durationSec: number; tts: NonNullable<AxcutAsset["tts"]> } | null> => {
			const host = hostAsset(doc);
			const hostAssetPath = host?.originalPath;
			const synth = nativeBridgeClient.aiEdition.audioSynthesizeTts;
			if (!synth) return null;
			const ttsRes = await synth({ text, hostAssetPath });
			if (!ttsRes.success || !ttsRes.audioPath || !ttsRes.durationSec || !ttsRes.providerId) {
				toast.error(te("errors.ttsSynthesisFailed"), { description: ttsRes.error });
				return null;
			}
			let avatarVideoPath: string | undefined;
			let avatarDurationSec: number | undefined;
			if (visualMode === "heygen-avatar") {
				const genAvatar = nativeBridgeClient.aiEdition.audioGenerateHeygenAvatar;
				if (genAvatar) {
					const avatarRes = await genAvatar({ script: text, hostAssetPath });
					if (!avatarRes.success || !avatarRes.videoPath) {
						toast.error(te("errors.heygenFailed"), { description: avatarRes.error });
					} else {
						avatarVideoPath = avatarRes.videoPath;
						avatarDurationSec = avatarRes.durationSec;
					}
				}
			}
			return {
				durationSec: avatarDurationSec ?? ttsRes.durationSec,
				tts: {
					text,
					provider: ttsRes.providerId,
					model: ttsRes.model,
					voiceId: ttsRes.voiceId,
					visualMode: avatarVideoPath ? "heygen-avatar" : "freeze-frame",
					audioPath: ttsRes.audioPath,
					...(avatarVideoPath
						? {
								avatarId: audioSnapshot?.config.heygen.avatarId || undefined,
								avatarVideoPath,
							}
						: {}),
					generatedAt: new Date().toISOString(),
				},
			};
		},
		[audioSnapshot?.config.heygen.avatarId, te],
	);

	// transcript-pane → the word's own text. Unlike Backspace (which writes a trimRange and
	// cuts the media), this writes only `transcript.words[].text`: the captions follow, the
	// film is untouched. Queued on the SAME chain as the trims so correcting a word and
	// cutting the next one cannot overwrite each other's save.
	const handleSetWordText = useCallback(
		(assetId: string, wordId: string, text: string) => {
			void enqueueTimelineWrite(async () => {
				// Read inside the chain: the previous save has resolved by now, so the store
				// holds the document this edit has to be applied to.
				const doc = useProjectStore.getState().document;
				if (!doc) return;
				// Correcting a transcribed word is a shipped feature; retyping an INSERTED one
				// resizes generated media and asks the save for a new file of it, which is the
				// same thing the gate above refuses. A release build must not do either.
				if (!insertionsEnabled() && isGeneratedAssetId(assetId)) return;
				try {
					if (isGeneratedAssetId(assetId) && isTtsInsertionAvailable()) {
						const existing = doc.assets.find((a) => a.id === assetId);
						const visualMode =
							existing?.tts?.visualMode === "heygen-avatar" ? "heygen-avatar" : ttsVisualMode;
						const media = await synthesizeSpeechMediaForWord(doc, text, visualMode);
						if (!media) return;
						const latestDoc = useProjectStore.getState().document ?? doc;
						await saveDocument(
							setDocumentWordText(latestDoc, assetId, wordId, text, {
								durationSec: media.durationSec,
								tts: media.tts,
							}),
							{ history: true },
						);
						return;
					}
					await saveDocument(setDocumentWordText(doc, assetId, wordId, text), { history: true });
				} catch (err) {
					// The word or its transcript vanished under the edit (a regeneration landed
					// mid-typing). Nothing to retry — say so rather than dropping it silently.
					toast.error(te("errors.wordEditFailed"), {
						description: err instanceof Error ? err.message : String(err),
					});
				}
			});
		},
		[enqueueTimelineWrite, saveDocument, synthesizeSpeechMediaForWord, te, ttsVisualMode],
	);

	// transcript-pane → a word nobody said. Uses active TTS (+ optional HeyGen avatar) when a
	// provider is ready, or falls back to the deterministic dev stand-in otherwise.
	const handleInsertWord = useCallback(
		(assetId: string, anchorWordId: string, side: InsertSide, text: string) => {
			if (!insertionsEnabled()) return;
			void enqueueTimelineWrite(async () => {
				const doc = useProjectStore.getState().document;
				if (!doc) return;
				try {
					if (isTtsInsertionAvailable()) {
						const media = await synthesizeSpeechMediaForWord(doc, text, ttsVisualMode);
						if (!media) return;
						const latestDoc = useProjectStore.getState().document ?? doc;
						await saveDocument(
							insertDocumentWord(latestDoc, assetId, anchorWordId, side, text, {
								durationSec: media.durationSec,
								tts: media.tts,
							}),
							{ history: true },
						);
						return;
					}
					await saveDocument(insertDocumentWord(doc, assetId, anchorWordId, side, text), {
						history: true,
					});
				} catch (err) {
					toast.error(te("errors.wordInsertFailed"), {
						description: err instanceof Error ? err.message : String(err),
					});
				}
			});
		},
		[enqueueTimelineWrite, saveDocument, synthesizeSpeechMediaForWord, te, ttsVisualMode],
	);

	const handleRegenerateSpeechWord = useCallback(
		(assetId: string, wordId: string, overrideVisualMode?: "freeze-frame" | "heygen-avatar") => {
			if (!insertionsEnabled()) return;
			void enqueueTimelineWrite(async () => {
				const doc = useProjectStore.getState().document;
				if (!doc) return;
				const word = doc.transcripts
					.find((t) => t.assetId === assetId)
					?.words.find((w) => w.id === wordId);
				if (!word) return;
				const existing = doc.assets.find((a) => a.id === assetId);
				const nextVisualMode =
					overrideVisualMode ??
					(existing?.tts?.visualMode === "heygen-avatar" ? "heygen-avatar" : ttsVisualMode);
				try {
					const media = await synthesizeSpeechMediaForWord(doc, word.text, nextVisualMode);
					if (!media) return;
					const latestDoc = useProjectStore.getState().document ?? doc;
					await saveDocument(
						setDocumentWordText(latestDoc, assetId, wordId, word.text, {
							durationSec: media.durationSec,
							tts: media.tts,
						}),
						{ history: true },
					);
				} catch (err) {
					toast.error(te("errors.ttsSynthesisFailed"), {
						description: err instanceof Error ? err.message : String(err),
					});
				}
			});
		},
		[enqueueTimelineWrite, saveDocument, synthesizeSpeechMediaForWord, te, ttsVisualMode],
	);

	// Deleting inserted words. One save for the whole set, so a Backspace over several of
	// them is one Ctrl+Z, and the document layer refuses anything that was actually spoken.
	const handleRemoveWords = useCallback(
		(assetId: string, wordIds: string[]) => {
			void enqueueTimelineWrite(async () => {
				const doc = useProjectStore.getState().document;
				if (!doc || wordIds.length === 0) return;
				try {
					await saveDocument(removeDocumentWords(doc, assetId, wordIds), { history: true });
				} catch (err) {
					toast.error(te("errors.wordRemoveFailed"), {
						description: err instanceof Error ? err.message : String(err),
					});
				}
			});
		},
		[enqueueTimelineWrite, saveDocument, te],
	);

	const handleSelectProject = useCallback(
		async (id: string) => {
			try {
				await loadProject(id);
			} catch (err) {
				toast.error("Could not open project", {
					description: err instanceof Error ? err.message : String(err),
				});
			}
		},
		[loadProject],
	);

	// The dialog's starting point picks the tab the fresh project opens on:
	// "import" → Media (browse/drop assets), "screen-recording" → Rec (capture).
	const handleCreateProject = useCallback(
		async (title: string, startingPoint: StartingPoint) => {
			try {
				await createProject(title);
				setMode(startingPoint === "screen-recording" ? "rec" : "media");
			} catch (err) {
				toast.error("Could not create project", {
					description: err instanceof Error ? err.message : String(err),
				});
			}
		},
		[createProject],
	);

	// Recordings are kept unless the user opts in, and even then only the ones no other
	// project uses (`electron/ai-edition/project-recordings.ts`).
	const handleDeleteProject = useCallback(
		async (id: string, recordings: AiEditionRecordingsDisposal) => {
			try {
				const result = await nativeBridgeClient.aiEdition.delete(id, recordings);
				if (!result.success && result.trashFailed) return { trashFailed: true };
				if (!result.success) throw new Error(result.error ?? "Failed to delete project");
				setProjectSummaries((prev) => prev.filter((p) => p.id !== id));
				// Deleting the project that is open leaves the editor pointing at a file
				// that no longer exists — any save from there would recreate it.
				if (useProjectStore.getState().projectId === id) {
					useProjectStore.getState().clear();
				}
				toast.success("Project deleted");
			} catch (err) {
				toast.error("Could not delete project", {
					description: err instanceof Error ? err.message : String(err),
				});
			}
			return undefined;
		},
		[],
	);

	// The live document, read at call time: unsaved edits and a pending agent edit count.
	const handleListRecordings = useCallback(
		() => nativeBridgeClient.aiEdition.listRecordings(useProjectStore.getState().document),
		[],
	);

	const handleDeleteRecordings = useCallback(
		async (ids: string[], disposal: "trash" | "permanent") => {
			const result = await nativeBridgeClient.aiEdition
				.deleteRecordings(ids, disposal, useProjectStore.getState().document)
				.catch((err: unknown) => ({
					success: false,
					trashFailed: false,
					error: err instanceof Error ? err.message : String(err),
				}));
			if (result.success) toast.success(te("recordingsDialog.deleted"));
			else if (!result.trashFailed) {
				toast.error(te("recordingsDialog.deleteFailed"), { description: result.error });
			}
			return result;
		},
		[te],
	);

	const handleSave = useCallback(async () => {
		const doc = useProjectStore.getState().document;
		if (!doc) return;
		if (await saveDocument(doc, { history: true })) toast.success("Project saved");
	}, [saveDocument]);

	// Native File menu (electron/main.ts) → v4 actions. The menu is shown via
	// Menu.setApplicationMenu and dispatches these IPC events; the old editor
	// listened to them, but the v4 shell replaced it, leaving the File items
	// dead. Wire them to the same handlers the top-bar buttons use so the
	// File/Edit/View menu bar works again (the View items still use Electron roles).
	// The v4 editor has no separate "Save As" location, so it maps to Save.
	//
	// Edit > Undo/Redo are here too, and not roles: on macOS the menu's Cmd+Z key
	// equivalent is matched by AppKit before the key event reaches the renderer, so
	// this subscription is the ONLY thing that makes Ctrl+Z work there. See
	// `electron/edit-menu.ts`.
	useEffect(() => {
		const api = window.electronAPI;
		if (!api) return;
		const unsubscribers = [
			api.onMenuNewProject?.(() => void requestProjectDialog("new")),
			api.onMenuLoadProject?.(() => void requestProjectDialog("open")),
			api.onMenuSaveProject?.(() => void handleSave()),
			api.onMenuSaveProjectAs?.(() => void handleSave()),
			api.onMenuUndo?.(runUndo),
			api.onMenuRedo?.(runRedo),
		];
		return () => {
			for (const unsub of unsubscribers) unsub?.();
		};
	}, [handleSave, runUndo, runRedo, requestProjectDialog]);

	const handleRenameProject = useCallback(
		async (title: string) => {
			const doc = useProjectStore.getState().document;
			if (!doc) return;
			if (title === doc.project.title) return;
			await saveDocument({ ...doc, project: { ...doc.project, title } }, { history: true });
		},
		[saveDocument],
	);

	const handleConfirmUnsaved = useCallback(
		(choice: UnsavedChoice) => {
			if (!unsavedPrompt) return;
			const prompt = unsavedPrompt;
			const { action, resolve } = unsavedPrompt;
			const settle = (result: UnsavedChoice) => {
				if (unsavedPromptRef.current === prompt) unsavedPromptRef.current = null;
				resolve(result);
			};
			setUnsavedPrompt(null);
			// ponytail: resolve the action when the user picks save / discard.
			// The "continue with action" path is handled below in handleNewRecording /
			// the open-project branch. We resolve the promise once the work is done
			// (or cancelled).
			void (async () => {
				if (choice === "cancel") {
					settle("cancel");
					return;
				}
				if (choice === "save") {
					const doc = useProjectStore.getState().document;
					// A failed save cancels the action that prompted this dialog. The store has
					// already said why -- which is what the bare `catch {}` here used to swallow,
					// leaving the window refusing to close with nothing on screen explaining it.
					if (doc && !(await saveDocument(doc, { history: true, protectLiveEdits: true }))) {
						settle("cancel");
						return;
					}
				}
				if (unsavedPromptRef.current !== prompt) return;
				if (action === "record") {
					void window.electronAPI?.startNewRecording?.().catch((err) => {
						console.warn("[editor] failed to start a new recording:", err);
					});
				}
				settle(choice);
			})();
		},
		[saveDocument, unsavedPrompt],
	);

	const handleNewRecording = useCallback(async () => {
		const choice = await promptUnsaved("record");
		if (choice !== "cancel") {
			void window.electronAPI?.startNewRecording?.().catch((err) => {
				console.warn("[editor] failed to start a new recording:", err);
			});
		}
	}, [promptUnsaved]);

	const handleExport = useCallback(() => {
		if (!hasAsset) {
			toast.info("Add a video to the project before exporting.");
			return;
		}
		setExportOpen(true);
	}, [hasAsset]);

	const handleOpenSettings = useCallback(() => {
		openShortcutsConfig();
	}, [openShortcutsConfig]);

	// Both hand off to the main process rather than rendering anything here: the About box and
	// the update dialogs are native message boxes owned by a window (see showMessageBox in
	// electron/main.ts), which is what keeps them from opening behind the always-on-top HUD.
	// Errors are swallowed on purpose — the main process is the one that reports them, and a
	// rejection here would only surface as an unhandled promise in the renderer.
	const handleShowAbout = useCallback(() => {
		void window.electronAPI?.showAbout?.().catch(() => {
			// Swallowed: see above.
		});
	}, []);

	const handleCheckForUpdates = useCallback(() => {
		void window.electronAPI?.checkForUpdates?.().catch(() => {
			// Swallowed: see above.
		});
	}, []);

	// Voiceover recording (the one audio gesture that is not a file import). The
	// dialog owns the mic; the shell owns the transport and the placement.
	const [voiceoverFlow, setVoiceoverFlow] = useState<{ maxDurationSec: number } | null>(null);
	// The playhead as it was when RECORDING STARTED. Recording plays the video so
	// the user can narrate what they see, which means the live playhead has moved
	// on by the take's own length by the time the take ends — reading it then
	// placed every voiceover one full take-length to the right of where it was
	// spoken. Captured on the way in, used on the way out.
	const voiceoverStartSecRef = useRef(0);

	const openVoiceoverFlow = useCallback(() => {
		const doc = useProjectStore.getState().document;
		if (!doc) return;
		const total = doc.timeline.clips.reduce((max, c) => Math.max(max, c.timelineEndSec), 0);
		const playhead = useProjectStore.getState().currentTimeSec;
		voiceoverStartSecRef.current = playhead;
		// Recording stops itself at the end of the timeline: a take can never
		// outlive the video it was recorded over.
		setVoiceoverFlow({ maxDurationSec: Math.max(0.5, total - playhead) });
	}, []);

	// Silences the timeline's own audio tracks for the duration of a take — see
	// where it is passed to the preview.
	const [voiceoverRecording, setVoiceoverRecording] = useState(false);

	/** Anchor a new take at the playhead and start preview playback at normal speed. */
	const handleVoiceoverRecordingStart = useCallback(async () => {
		voiceoverSessionRef.current++;
		voiceoverActiveRef.current = true;
		voiceoverPausedRef.current = false;
		// Re-capture: the user may have scrubbed between opening the dialog and
		// hitting Record, and playback starts from wherever the playhead is now.
		const doc = useProjectStore.getState().document;
		const playhead = useProjectStore.getState().currentTimeSec;
		voiceoverStartSecRef.current = playhead;
		if (doc) {
			const total = doc.timeline.clips.reduce((max, c) => Math.max(max, c.timelineEndSec), 0);
			setVoiceoverFlow({ maxDurationSec: Math.max(0.5, total - playhead) });
		}
		setVoiceoverRecording(true);
		if (!videoElement) throw new Error("The preview is not ready.");
		videoElement.playbackRate = 1;
		if (videoElement.paused) await videoElement.play();
	}, [videoElement]);

	/** End the take, invalidate pending playback and restore timeline audio. */
	const handleVoiceoverRecordingStop = useCallback(() => {
		voiceoverSessionRef.current++;
		voiceoverActiveRef.current = false;
		voiceoverPausedRef.current = false;
		setVoiceoverRecording(false);
		cancelPendingPlaybackRef.current?.();
		videoElement?.pause();
	}, [videoElement]);

	/** Freeze the picture and invalidate queued scrubs without ending the take. */
	const handleVoiceoverRecordingPause = useCallback(() => {
		voiceoverPausedRef.current = true;
		voiceoverSeekEpochRef.current++;
		cancelPendingPlaybackRef.current?.();
		videoElement?.pause();
		// Keep voiceoverRecording true: the take still owns the unedited clock and mute.
	}, [videoElement]);

	/** Resume the picture before the microphone, unless Stop superseded this request. */
	const handleVoiceoverRecordingResume = useCallback(async () => {
		if (!voiceoverActiveRef.current) return;
		if (!videoElement) throw new Error("The preview is not ready.");
		const doc = useProjectStore.getState().document;
		const end =
			doc?.timeline.clips.reduce((max, clip) => Math.max(max, clip.timelineEndSec), 0) ?? 0;
		if (end > 0 && useProjectStore.getState().currentTimeSec >= end - 0.001) return false;
		const session = voiceoverSessionRef.current;
		await videoElement.play();
		if (session !== voiceoverSessionRef.current) {
			// A pending play() must not restart the picture after Stop/Cancel.
			if (!voiceoverActiveRef.current) videoElement.pause();
			return;
		}
		voiceoverPausedRef.current = false;
		return true;
	}, [videoElement]);

	/** Place saved audio at the original take anchor using active recording duration. */
	const handleVoiceoverReady = useCallback(
		async (assetId: string, durationSec: number) => {
			setVoiceoverFlow(null);
			const startSec = voiceoverStartSecRef.current;
			await tl.addAudioTrack(assetId, startSec, {
				kind: "voiceover",
				durationSec,
				spanSec: durationSec,
			});
		},
		[tl],
	);

	const pasteRegion = useCallback(async () => {
		const doc = useProjectStore.getState().document;
		if (!doc) return;
		const { pasteClipboard } = await import("@/lib/ai-edition/store/regionClipboard");
		const snapshot = pasteClipboard();
		if (!snapshot) return;
		if (snapshot.kind === "cameraFullscreen") {
			const { applyLayoutSpan } = await import("@/lib/ai-edition/document/layout");
			const time = useProjectStore.getState().currentTimeSec;
			const duration = (Number(snapshot.region.endMs) - Number(snapshot.region.startMs)) / 1000;
			await saveDocument(applyLayoutSpan(doc, time, time + duration, "camera-only"), {
				history: true,
			});
			return;
		}
		if (snapshot.kind === "layout") {
			const { isLayoutPreset } = await import("@/lib/layoutTypes");
			if (isLayoutPreset(snapshot.region.preset)) await tl.addLayoutChange(snapshot.region.preset);
			return;
		}

		// A copied trim is just a length: recreate one of that length at the
		// playhead, through the same call the toolbar's cut button uses (which
		// resolves the timeline span down to the carrying clip's source time).
		if (snapshot.kind === "trim") {
			await tl.addTrim(snapshot.region.durationSec);
			toast.success("Region pasted");
			return;
		}

		// Validate before building anything. The clipboard outlives the project, so
		// a track copied in one project and pasted in another would reference an
		// asset that only exists back where it came from — a pill that plays
		// nothing and exports nothing. Audio is the only kind carrying a reference
		// out of the document today; the next one belongs here too, rather than in
		// its own branch below.
		const referencedAssetId = (snapshot.region as { assetId?: unknown }).assetId;
		if (
			typeof referencedAssetId === "string" &&
			!doc.assets.some((a) => a.id === referencedAssetId)
		) {
			toast.error(te("regionClipboard.pasteAssetMissing"));
			return;
		}

		const { anchorRegionsWithDerivedMs } = await import("@/lib/ai-edition/timeline/timelineMap");
		const { createId } = await import("@/lib/ai-edition/document/ids");

		// Land it at the playhead, keeping the copied length.
		const timeMs = Math.round(useProjectStore.getState().currentTimeSec * 1000);
		const src = snapshot.region as { startMs: number; endMs: number };
		const prefix =
			snapshot.kind === "annotation"
				? "ann"
				: snapshot.kind === "shaderEffect"
					? "fxr"
					: snapshot.kind;

		// Audio re-ventilates through its own anchorer, which advances each
		// fragment's source offset — the generic one would copy the offset into
		// every fragment and restart the file at each cut.
		if (snapshot.kind === "audio") {
			const { placeAudioTrackInDocument } = await import("@/lib/ai-edition/document/audioTracks");
			const track = {
				...(snapshot.region as unknown as AxcutAudioTrack),
				id: createId("audio"),
				trackId: undefined,
				startMs: timeMs,
				endMs: timeMs + (Number(src.endMs) - Number(src.startMs)),
			};
			// Pasting onto an occupied lane queues behind what is there rather than doubling
			// the row — the same rule every other placement obeys (issue #560).
			const next = placeAudioTrackInDocument(doc, track, () => createId("audio"), "create");
			if (next === doc) return;
			await saveDocument(next, { history: true });
			toast.success("Region pasted");
			return;
		}
		const pasted = {
			...snapshot.region,
			id: createId(prefix),
			startMs: timeMs,
			endMs: timeMs + (Number(src.endMs) - Number(src.startMs)),
		};
		// Anchor to the clip(s) it covers, exactly like every add* does. Pasting
		// used to store a bare startMs/endMs, so the region survived until the
		// first clip reorder or trim and then drifted off its content — see
		// technical-documentation/architecture/timeline-model.md.
		const anchored = anchorRegionsWithDerivedMs(
			[pasted as unknown as { id: string; startMs: number; endMs: number }],
			doc.timeline.clips,
			() => createId(prefix),
		);

		if (snapshot.kind === "zoom") {
			await saveDocument(
				{
					...doc,
					zoomRanges: [...doc.zoomRanges, ...anchored] as typeof doc.zoomRanges,
				},
				{ history: true },
			);
		} else if (snapshot.kind === "annotation") {
			await saveDocument(
				{
					...doc,
					annotations: [...doc.annotations, ...anchored] as typeof doc.annotations,
				},
				{ history: true },
			);
		} else if (snapshot.kind === "shaderEffect") {
			// With its definition; refused onto another effect, as the agent's would be.
			const next = withPastedShaderEffect(
				doc,
				snapshot.definition,
				anchored as AxcutShaderEffectRange[],
				() => createId("fx"),
			);
			if (!next) {
				toast.error(te("regionClipboard.pasteEffectOverlap"));
				return;
			}
			await saveDocument(next, { history: true });
		} else {
			const key = "speedRegions";
			const legacy = (doc.legacyEditor as Record<string, unknown>) ?? {};
			const prev = (legacy[key] as unknown[]) ?? [];
			await saveDocument(
				{
					...doc,
					legacyEditor: { ...legacy, [key]: [...prev, ...anchored] },
				},
				{ history: true },
			);
		}
		toast.success("Region pasted");
		// `tl` belongs here now that the trim branch calls tl.addTrim: useTimeline
		// returns a fresh object each render, so memoizing on saveDocument alone
		// would paste through a callback holding a stale document.
	}, [saveDocument, tl, te]);

	// Copy the SELECTED pill. Reads the same arrays the lanes render, so what gets
	// copied is what the user is looking at — the old version dug into the raw
	// document with a ternary chain that mapped a trim to "zoom" and sent
	// cameraFullscreen down the speed branch, where neither could ever be found.
	const handleCopyRegion = useCallback(async () => {
		const sel = tl.selection;
		if (!sel) return;
		const { copyRegion } = await import("@/lib/ai-edition/store/regionClipboard");
		if (sel.kind === "layout") {
			const run = tl.layoutSegments.find((r) => r.ids.includes(sel.id));
			if (run) {
				copyRegion({ kind: "layout", region: { preset: run.member.preset } });
				setCopiedClipId(null);
			}
			return;
		}

		// A trim is stored in SOURCE time against a clip anchor, so there is no
		// row to clone — but there is nothing to clone either: what the user means
		// by copying a cut is its LENGTH. Paste then makes a fresh trim of that
		// length at the playhead, which is the same deal every other kind gets
		// (properties kept, position taken from the playhead).
		if (sel.kind === "trim") {
			const { coalescedTrimGroups } = await import("@/lib/ai-edition/timeline/trim-mapping");
			const group = coalescedTrimGroups(tl.trimRanges, tl.clips).find((g) =>
				g.ids.includes(sel.id),
			);
			if (!group) return;
			copyRegion({ kind: "trim", region: { durationSec: group.end - group.start } });
			setCopiedClipId(null);
			toast.success("Region copied");
			return;
		}

		// An audio track is stored as one fragment per clip it covers; the user
		// copied the PILL, so collapse it back before it goes on the clipboard.
		if (sel.kind === "audio") {
			const { collapseTracksToPills, trackGroupId } = await import(
				"@/lib/ai-edition/document/audioTracks"
			);
			const [pill] = collapseTracksToPills(
				tl.audioTracks.filter((t) => trackGroupId(t) === sel.id),
			);
			if (!pill) return;
			copyRegion({ kind: "audio", region: pill as unknown as Record<string, unknown> });
			setCopiedClipId(null);
			toast.success("Region copied");
			return;
		}

		// The pill on screen, not the fragment clicked: a region cut by a clip boundary is several.
		const { wholePillOf } = await import("@/lib/ai-edition/timeline/timelineMap");

		// An effect region goes with its definition (`RegionSnapshot`).
		if (sel.kind === "shaderEffect") {
			const region = wholePillOf(tl.shaderEffectRanges, sel.id);
			const definition = region && tl.shaderEffects.find((e) => e.id === region.effectId);
			if (!region || !definition) return;
			copyRegion({
				kind: "shaderEffect",
				region: region as unknown as Record<string, unknown>,
				definition,
			});
			setCopiedClipId(null);
			toast.success("Region copied");
			return;
		}
		const source =
			sel.kind === "zoom"
				? tl.zoomRegions
				: sel.kind === "annotation"
					? tl.annotationRegions
					: sel.kind === "speed"
						? tl.speedRegions
						: tl.cameraFullscreenRegions;
		const region = wholePillOf(
			source as Array<{ id: string; startMs: number; endMs: number }>,
			sel.id,
			{ annotations: sel.kind === "annotation" },
		);
		if (!region) return;
		copyRegion({ kind: sel.kind, region: region as unknown as Record<string, unknown> });
		// One clipboard wins at a time: a copied pill retires the copied clip.
		setCopiedClipId(null);
		toast.success("Region copied");
	}, [tl]);

	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			if (e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLInputElement) return;
			if (e.target instanceof HTMLElement && e.target.isContentEditable) return;
			// A modal owns the screen. Its own controls are buttons, not text fields, so the two
			// guards above let every editor shortcut through underneath it: Delete destroyed the
			// selected region behind the backdrop, Ctrl+O stacked a second `aria-modal` dialog on
			// top, and `?` stacked the shortcuts dialog. One question about the screen, not one
			// flag per dialog — the flag version knew only about the two dialogs whose open state
			// happened to live in a context, so Z/T/C kept adding regions under Export (#434).
			if (isModalOpen()) return;
			const ctrl = e.ctrlKey || e.metaKey;
			if (ctrl && e.key === "s") {
				e.preventDefault();
				void handleSave();
				return;
			}
			if (ctrl && e.key === "n") {
				e.preventDefault();
				void requestProjectDialog("new");
				return;
			}
			if (ctrl && e.key === "o") {
				e.preventDefault();
				void requestProjectDialog("open");
				return;
			}
			if (!hasProject && e.key !== "?") return;
			if (ctrl && (e.key === "z" || e.key.toLowerCase() === "y")) return;
			if (e.key === "?" || (e.shiftKey && e.key === "/")) {
				e.preventDefault();
				openShortcutsConfig();
				return;
			}

			const deleteSelection = () => {
				// F2.7 — a shift-click multi-selection deletes as one batch (one
				// undo snapshot); a single selection keeps the original path.
				if (tl.multiSelection.length > 1) {
					void tl.removeRegions(tl.multiSelection);
					return;
				}
				if (tl.selection) {
					void tl.removeRegion(tl.selection.kind, tl.selection.id);
					return;
				}
				// An audio track is selected through its OWN channel, not `selection`
				// (the two are mutually exclusive — see addAudioTrack), so it needs its
				// own branch here or Delete does nothing on the one lane that looks
				// exactly like every other.
				if (tl.selectedAudioTrackId) {
					void tl.removeAudioTrack(tl.selectedAudioTrackId);
				}
			};

			// F2.9 — configurable actions read the user's saved bindings instead
			// of hardcoded keys, so rebinding in the shortcuts dialog actually
			// changes runtime behavior.
			if (matchesShortcut(e, shortcuts.copySelected, isMac)) {
				// A pill and a clip can no longer both be selected (see selectRegion /
				// selectClip), so this reads the one the user actually picked instead
				// of preferring clips whatever was clicked last.
				if (tl.selection) {
					e.preventDefault();
					void handleCopyRegion();
					return;
				}
				if (tl.clipSelection) {
					e.preventDefault();
					setCopiedClipId(tl.clipSelection);
					// A copied clip retires the copied pill — see clearRegionClipboard.
					void import("@/lib/ai-edition/store/regionClipboard").then((m) =>
						m.clearRegionClipboard(),
					);
					return;
				}
			}
			if (ctrl && e.key.toLowerCase() === "x") {
				// F2.8 — cut: remember the region in the clipboard, then remove it.
				// Trims included now that copying one means copying its length.
				if (tl.selection) {
					e.preventDefault();
					const cut = tl.selection;
					void handleCopyRegion().then(() => tl.removeRegion(cut.kind, cut.id));
					return;
				}
			}
			if (matchesShortcut(e, shortcuts.paste, isMac)) {
				e.preventDefault();
				// Paste what was COPIED. It used to fall back to `tl.clipSelection`,
				// so a clip merely being selected hijacked the paste — and since
				// `copiedClipId` was never cleared, one Ctrl+C on a clip turned every
				// later Ctrl+V into a clip duplication for the rest of the session,
				// whatever the user copied afterwards.
				if (copiedClipId) {
					void tl.duplicateClip(copiedClipId);
					return;
				}
				void pasteRegion();
				return;
			}
			if (matchesShortcut(e, shortcuts.playPause, isMac)) {
				e.preventDefault();
				togglePlay();
				return;
			}
			if (matchesShortcut(e, shortcuts.deleteSelected, isMac)) {
				e.preventDefault();
				deleteSelection();
				return;
			}
			if (e.key === "Delete" || e.key === "Backspace") {
				e.preventDefault();
				deleteSelection();
				return;
			}
			// Same size on screen as the toolbar buttons produce — these shortcuts are
			// what the empty lanes advertise ("Press Z to add zoom"), so they are the
			// way most regions get created. Left on the flat default they came out
			// under two pixels on a 30-minute recording, hidden behind the playhead
			// they were created at. See timeline/newRegionDuration.
			if (matchesShortcut(e, shortcuts.addZoom, isMac)) {
				e.preventDefault();
				void tl.addZoom(newRegionDurationSec());
				return;
			}
			if (matchesShortcut(e, shortcuts.addTrim, isMac)) {
				e.preventDefault();
				void tl.addTrim(newRegionDurationSec());
				return;
			}
			if (matchesShortcut(e, shortcuts.addAnnotation, isMac)) {
				e.preventDefault();
				void tl.addAnnotation(newRegionDurationSec());
				return;
			}
			// Unlike its neighbours this opens a file picker rather than dropping a region at
			// the playhead — there is nothing to size, so it takes no duration (issue #350).
			if (matchesShortcut(e, shortcuts.addAudio, isMac)) {
				e.preventDefault();
				void tl.addAudio();
				return;
			}
			if (matchesShortcut(e, shortcuts.addVoiceover, isMac)) {
				e.preventDefault();
				openVoiceoverFlow();
				return;
			}
			if (matchesShortcut(e, shortcuts.addSpeed, isMac)) {
				e.preventDefault();
				void tl.addSpeed(newRegionDurationSec());
				return;
			}
			if (matchesShortcut(e, shortcuts.addCameraFullscreen, isMac)) {
				e.preventDefault();
				window.dispatchEvent(new Event("openscreen:change-layout"));
				return;
			}

			// Fixed (non-configurable) shortcuts advertised in the shortcuts dialog.
			if (e.key === "Tab") {
				const annotations = [...tl.annotationRegions].sort((a, b) => a.startMs - b.startMs);
				if (annotations.length > 0) {
					e.preventDefault();
					const direction = e.shiftKey ? -1 : 1;
					const currentId = tl.selection?.kind === "annotation" ? tl.selection.id : null;
					const currentIndex = currentId ? annotations.findIndex((a) => a.id === currentId) : -1;
					const nextIndex =
						currentIndex === -1
							? direction === 1
								? 0
								: annotations.length - 1
							: (currentIndex + direction + annotations.length) % annotations.length;
					tl.selectRegion("annotation", annotations[nextIndex].id);
				}
				return;
			}
			if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
				e.preventDefault();
				const frameStepSec = 1 / 60;
				const direction = e.key === "ArrowLeft" ? -1 : 1;
				const playhead = useProjectStore.getState().currentTimeSec;
				handleSeek(Math.max(0, playhead + direction * frameStepSec));
				return;
			}
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [
		hasProject,
		handleCopyRegion,
		handleSave,
		pasteRegion,
		tl,
		requestProjectDialog,
		copiedClipId,
		openShortcutsConfig,
		shortcuts,
		isMac,
		togglePlay,
		handleSeek,
		openVoiceoverFlow,
	]);

	const showTimeline = mode !== "rec";
	const timelineRow = mode === "media" ? "188px" : `${timelineHeightPx}px`;
	const bodyColumns = mode === "edit" && chatOpen ? `${chatWidthPx}px 1fr` : "1fr";

	// Drag the chat/stage divider (col-resize) or the timeline's top edge
	// (row-resize) to resize. Pointer-driven like V4Timeline's pill/nav/clip
	// drags — pointerdown arms a window-level pointermove/pointerup pair, no
	// drag library. Persisted to localStorage (a UI layout preference, not
	// project content, so it doesn't belong in the document/useEditorSettings
	// round-trip).
	const startChatResize = useCallback(
		(e: React.PointerEvent) => {
			e.preventDefault();
			const startX = e.clientX;
			const startWidth = chatWidthPx;
			let latest = startWidth;
			const move = (ev: PointerEvent) => {
				latest = Math.min(560, Math.max(280, startWidth + (ev.clientX - startX)));
				setChatWidthPx(latest);
			};
			const up = () => {
				window.removeEventListener("pointermove", move);
				window.removeEventListener("pointerup", up);
				localStorage.setItem("os-editor-chat-width", String(latest));
			};
			window.addEventListener("pointermove", move);
			window.addEventListener("pointerup", up);
		},
		[chatWidthPx],
	);

	const startTimelineResize = useCallback(
		(e: React.PointerEvent) => {
			e.preventDefault();
			const startY = e.clientY;
			const startBase = timelineBaseHeightPx;
			const startRendered = timelineHeightPx;
			let latestBase = startBase;
			const move = (ev: PointerEvent) => {
				// Dragging the handle up (negative clientY delta) enlarges the
				// timeline, since it sits below the handle.
				const renderedTarget = Math.min(
					MAX_TIMELINE_HEIGHT_PX,
					Math.max(MIN_TIMELINE_HEIGHT_PX, startRendered - (ev.clientY - startY)),
				);
				// Apply only the rendered-height delta, preserving the base when expansion hits the cap.
				latestBase = Math.min(
					MAX_TIMELINE_HEIGHT_PX,
					Math.max(MIN_TIMELINE_HEIGHT_PX, startBase + (renderedTarget - startRendered)),
				);
				setTimelineBaseHeightPx(latestBase);
			};
			const up = () => {
				window.removeEventListener("pointermove", move);
				window.removeEventListener("pointerup", up);
				localStorage.setItem("os-editor-timeline-height", String(latestBase));
			};
			window.addEventListener("pointermove", move);
			window.addEventListener("pointerup", up);
		},
		[timelineBaseHeightPx, timelineHeightPx],
	);

	const transcriptProps = {
		clips,
		audioTracks: document?.audioTracks ?? [],
		transcripts: document?.transcripts ?? [],
		assets: document?.assets ?? [],
		trimRanges: document?.timeline?.trimRanges ?? [],
		busyAssetIds,
		transcriptions,
		busyView: timelineBusyView,
		onSeek: handleSeek,
		onTrimTimelineSpan: handleTrimTimelineSpan,
		onRemoveTrimRanges: handleRemoveTrimRanges,
		onSetWordText: handleSetWordText,
		onInsertWord: handleInsertWord,
		onRemoveWords: handleRemoveWords,
		onRegenerateSpeechWord: handleRegenerateSpeechWord,
		heygenConnected: Boolean(
			audioSnapshot?.connectedProviders.includes("heygen") && audioSnapshot.config.heygen.avatarId,
		),
		ttsVisualMode,
		onTtsVisualModeChange: setTtsVisualMode,
		onTranscribe: handleTranscribe,
		canTranscribe: hasAsset,
		isTranscribing: transcriptGate.state === "pending",
		blocked:
			transcriptGate.state === "blocked" && transcriptGate.reason
				? { reason: transcriptGate.reason, message: transcriptGate.message }
				: undefined,
	};

	return (
		<div
			className={v4.app}
			style={{ gridTemplateRows: `58px 1fr ${showTimeline ? timelineRow : "0px"}` }}
		>
			<NativePlaybackSync
				visibleClips={visibleClips}
				clips={clips}
				playUneditedTimeline={voiceoverRecording}
			/>
			<EditorTopBar
				mode={mode}
				onModeChange={setMode}
				projectTitle={project?.title ?? null}
				dirty={dirty}
				canExport={hasAsset}
				// The stacks are plain arrays, not state; every push or pop comes with a document
				// write, which re-renders this shell, so reading them here is never stale.
				canUndo={undoStack.length > 0}
				canRedo={redoStack.length > 0}
				chatOpen={chatOpen}
				actions={{
					openProject: () => void requestProjectDialog("open"),
					manageRecordings: () => setManageRecordingsOpen(true),
					newProject: () => void requestProjectDialog("new"),
					save: () => void handleSave(),
					export: handleExport,
					openSettings: handleOpenSettings,
					renameProject: handleRenameProject,
					toggleChat: () => setChatOpen((v) => !v),
					openProviderSettings: () => openDialog("providers"),
					showAbout: handleShowAbout,
					checkForUpdates: handleCheckForUpdates,
					undo: runUndo,
					redo: runRedo,
				}}
			/>

			<div className={v4.body} style={{ gridTemplateColumns: bodyColumns }}>
				{mode === "edit" && chatOpen ? (
					<>
						<aside className={v4.agent} aria-label={te("shell.aiEditor")}>
							<ChatStripPanel />
						</aside>
						<div
							className={v4.chatResizeHandle}
							style={{ left: chatWidthPx }}
							role="separator"
							aria-orientation="vertical"
							aria-label={te("shell.resizeChatPanel")}
							onPointerDown={startChatResize}
						/>
					</>
				) : null}

				<section className={v4.stage} aria-label={te("shell.previewStage")}>
					{mode === "edit" ? (
						<>
							<div
								style={{
									position: "absolute",
									inset: 0,
									// Right padding reserves just enough room for the floating
									// inspector (facet rail ~74px, or the full panel ~320px when
									// open) so the video resizes into the remaining space instead
									// of sitting underneath it. Nothing floats over the other
									// edges — playback transport lives in the timeline header
									// (TransportBar, rendered from V4Timeline) instead of
									// overlaying the preview — so top/bottom/left only need a
									// thin margin off the stage's rounded corners, not a large
									// fixed chunk that dwarfs the card on smaller windows.
									//
									// Native compositor: the D3D overlay is an opaque, always-on-top
									// design lets the translucent panel float over the video, but the
									// preview is now a plain in-DOM <canvas> (no OS window/airspace
									// issue) — still reserve the inspector's real footprint (right:20 +
									// rail:50 + gap:10 + panel ≈ 80 + panel, +a small gap) so it doesn't
									// draw its own translucent panel flush against the canvas edge. The
									// panel's width is `--inspector-w` (see .stage), so the room follows it.
									padding: `16px ${inspectorOpen ? "calc(var(--inspector-w, 300px) + 100px)" : "74px"} 16px 16px`,
									boxSizing: "border-box",
								}}
							>
								<Preview
									hasProject={hasProject}
									onRecord={() => setMode("rec")}
									hasAsset={hasAsset}
									videoSources={videoSources}
									// While the timeline is empty the preview mounts this asset rather
									// than whichever one sorts first, so the clip `handleLoadedMetadata`
									// seeds comes from the video it is sized against.
									primaryAssetId={document?.project.primaryAssetId}
									// Imported audio tracks (issue #350). `videoSources` already
									// resolves a URL for every asset (audio included), so it doubles as
									// the audio source list; VirtualPreview looks each track up by assetId.
									// Nothing already on the timeline plays while a take is being
									// recorded. On speakers it bleeds straight into the microphone
									// and lands in the new take; even on headphones, narrating over
									// an earlier voiceover is not what the button offers. The video
									// itself keeps playing — that is what the user is narrating to.
									audioTracks={voiceoverRecording ? NO_AUDIO_TRACKS : tl.audioTracks}
									audioSources={videoSources}
									clips={clips}
									zoomRegions={tl.zoomRegions}
									speedRegions={tl.speedRegions}
									playUneditedTimeline={voiceoverRecording}
									cameraFullscreenRegions={tl.cameraFullscreenRegions}
									trimRanges={tl.trimRanges}
									selectedZoomRegionId={tl.selection?.kind === "zoom" ? tl.selection.id : null}
									onZoomFocusChange={tl.updateZoomFocusLive}
									onZoomFocusCommit={() => void tl.commitZoomFocus()}
									annotationRegions={tl.annotationRegions}
									selectedAnnotationId={
										tl.selection?.kind === "annotation" ? tl.selection.id : null
									}
									onSelectAnnotation={(id) => tl.selectRegion("annotation", id)}
									// Live seulement : appelé à chaque mouvement de souris pour que le
									// compositeur natif suive le geste. L'écriture disque se fait une fois,
									// au relâchement, via `onAnnotationCommit`.
									onAnnotationChange={tl.updateAnnotationLive}
									onAnnotationBlurDataChange={(id, blurData) =>
										tl.updateAnnotationLive(id, { blurData })
									}
									onAnnotationCommit={() => void tl.commitAnnotationChange()}
									seekTarget={seekTarget}
									onTimeChange={handleTimeChange}
									onSeek={handleSeek}
									onLoadedMetadata={handleLoadedMetadata}
									onVideoElement={setVideoElement}
									cancelPendingPlaybackRef={cancelPendingPlaybackRef}
									playing={playing}
								/>
							</div>
							<FloatingInspector
								commitVoiceTreatment={commitVoiceTreatment}
								facet={facet}
								open={inspectorOpen}
								tl={tl}
								onFacetChange={(f) => {
									setFacet(f);
									setInspectorOpen(true);
								}}
								onToggleOpen={() => setInspectorOpen((v) => !v)}
								clips={tl.clips}
								onEditClip={setEditClipTarget}
								transcriptProps={transcriptProps}
							/>
						</>
					) : mode === "media" ? (
						<MediaStage onAddToTimeline={handleDropAsset} />
					) : (
						<RecStage
							onStartRecording={() => void handleNewRecording()}
							onClose={() => setMode("edit")}
						/>
					)}
				</section>
			</div>

			{/* Timeline footer (hidden in Rec mode) — rebuilt from the v4 design. */}
			{showTimeline ? (
				<div
					style={{
						position: "relative",
						gridRow: 3,
						minHeight: 0,
						background: "var(--surface)",
						borderTop: "1px solid var(--shell-rule)",
					}}
				>
					{mode !== "media" ? (
						<div
							className={v4.timelineResizeHandle}
							role="separator"
							aria-orientation="horizontal"
							aria-label={te("shell.resizeTimeline")}
							onPointerDown={startTimelineResize}
						/>
					) : null}
					<V4Timeline
						onAnnotationRowCountChange={setAnnotationRowCount}
						tl={tl}
						setCurrentTime={handleSeek}
						canSeek={canSeek}
						seekEpochRef={voiceoverSeekEpochRef}
						variant={mode === "media" ? "media" : "edit"}
						onDropAsset={handleDropAsset}
						videoSources={videoSources}
						playing={playing}
						onTogglePlay={togglePlay}
						onAddVoiceover={openVoiceoverFlow}
						onEditClip={setEditClipTarget}
					/>
				</div>
			) : null}

			{/* Modals */}
			<OpenProjectModal
				open={openProjectOpen}
				onClose={() => setOpenProjectOpen(false)}
				projects={projectSummaries}
				activeProjectId={projectId}
				onSelect={handleSelectProject}
				onDelete={handleDeleteProject}
				loadRecordings={nativeBridgeClient.aiEdition.recordings}
				onBrowse={handleBrowseProject}
			/>
			<ManageRecordingsModal
				open={manageRecordingsOpen}
				onClose={() => setManageRecordingsOpen(false)}
				loadRecordings={handleListRecordings}
				deleteRecordings={handleDeleteRecordings}
				onReveal={(filePath) => void window.electronAPI?.revealInFolder?.(filePath)}
			/>
			<NewProjectModal
				open={newProjectOpen}
				onClose={() => setNewProjectOpen(false)}
				onCreate={handleCreateProject}
			/>
			<EditClipModal
				open={editClipTarget !== null}
				onClose={() => setEditClipTarget(null)}
				clip={editClipTarget}
				assetMeta={
					editClipTarget
						? {
								label:
									document?.assets.find((a) => a.id === editClipTarget.assetId)?.label ??
									editClipTarget.assetId,
								durationSec: document?.assets.find((a) => a.id === editClipTarget.assetId)
									?.durationSec,
							}
						: null
				}
				videoSources={videoSources}
				onApply={(sStart, sEnd, cropRegion, rotation) => {
					if (!editClipTarget) return;
					const clipId = editClipTarget.id;
					// One user action, one document, one save. This used to be two calls —
					// `updateClipSourceRange` then `updateClipCrop` — each building its next
					// document from the same pre-Apply one, so the second write clobbered the
					// first and one of the two edits vanished silently (#355). It goes on the
					// shared write queue for the same reason every other timeline edit does:
					// so it can't clobber, or be clobbered by, a save already in flight.
					void enqueueTimelineWrite(() =>
						tl.applyClipEdit(clipId, sStart, sEnd, cropRegion, rotation),
					);
					setEditClipTarget(null);
				}}
			/>
			<UnsavedChangesModal
				open={unsavedPrompt !== null}
				onClose={() => {
					unsavedPrompt?.resolve("cancel");
					if (unsavedPromptRef.current === unsavedPrompt) unsavedPromptRef.current = null;
					setUnsavedPrompt(null);
				}}
				action={unsavedPrompt?.action ?? "new"}
				onChoose={handleConfirmUnsaved}
			/>
			<ExportDialog open={exportOpen} onClose={() => setExportOpen(false)} document={document} />
			<AddAudioLayerDialog
				open={voiceoverFlow !== null}
				maxDurationSec={voiceoverFlow?.maxDurationSec ?? 0}
				onClose={() => {
					// Belt and braces: the recorder's own stop handler clears this, but a
					// flow that ends any other way must not leave the timeline muted.
					if (voiceoverActiveRef.current) handleVoiceoverRecordingStop();
					setVoiceoverFlow(null);
				}}
				onComplete={(assetId, durationSec) => {
					void handleVoiceoverReady(assetId, durationSec);
				}}
				onRecordingStart={handleVoiceoverRecordingStart}
				onRecordingStop={handleVoiceoverRecordingStop}
				onRecordingPause={handleVoiceoverRecordingPause}
				onRecordingResume={handleVoiceoverRecordingResume}
			/>
		</div>
	);
}
