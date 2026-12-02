// Single source of truth for "where is each asset's transcript?".
//
// Transcription runs locally (whisper.cpp), so by default the user does not
// have to go and ask for it: every asset that lands in the document —
// imported from the Media tab, or auto-added from a screen recording — is
// queued here and transcribed in the background. Local is not offline, though:
// the first run downloads the Whisper model from huggingface.co, which is why
// the background pass sits behind the `autoTranscribe` preference (issue
// #1419). With it off, only an explicit ask — `request`, the panes' "Transcribe
// now", the MCP tool — starts a run. The transcript itself still
// lives on the document (`document.transcripts[]`); this store only owns the
// JOB: queued / running / failed, plus the phase for the spinner. Nothing
// derives "is there a transcript?" from here — that answer comes from the
// document, and the two are folded together by `deriveAssetStatus`.
//
// Loop safety, which is the whole difficulty of an auto pass whose result
// mutates the document it reacts to:
//
//   - `sync` only ever enqueues an asset that has NO transcript, NO job entry
//     (queued / running / failed alike) and NO persisted failure. A finished
//     run leaves a transcript on the document, a failed one leaves a `failed`
//     entry here, so neither can be picked up twice.
//   - the job entry is deleted only AFTER the save has resolved, i.e. after
//     the document already carries the transcript.
//   - the pump is a single sequential loop (whisper-server is one process and
//     audio extraction is memory-hungry), guarded by a module-level promise,
//     and it drops any job a run left behind rather than spinning on it.

import { useEffect, useMemo } from "react";
import { toast } from "sonner";
import { create } from "zustand";
import { toastText as translateToast } from "@/i18n/toastText";
import { loadUserPreferences, saveUserPreferences } from "@/lib/userPreferences";
import { transcribeAsset } from "../document/transcribe";
import { applyTranscriptionResult } from "../document/transcript";
import type { AxcutDocument } from "../schema";
import {
	type AssetTranscriptionView,
	assetCanCarrySpeech,
	classifyTranscriptionError,
	deriveAssetStatus,
	findAssetTranscript,
	isAbortError,
	isPermanentFailure,
	resolveTranscriptGate,
	type TranscriptGate,
	type TranscriptionFailure,
	type TranscriptionPhase,
	type TranscriptionProgress,
	transcriptionFailureHintKey,
	transcriptRelevantAssetIds,
	withTranscriptionFailure,
} from "../transcription/status";
import { useProjectStore } from "./projectStore";
import {
	projectTranscriptImportPending,
	transcriptImportPending,
	waitForProjectTranscriptImports,
	waitForTranscriptImport,
	writeWhenDocumentQuiet,
} from "./transcriptImport";

export interface TranscriptionJob {
	status: "queued" | "running" | "failed";
	/** Set when a run picks the job up. Identifies THIS attempt, so a run that
	 *  finishes after the user asked for another one cannot clear its successor. */
	runId?: number;
	phase?: TranscriptionPhase;
	/** Chunk progress while transcribing; absent until the first chunk lands. */
	progress?: TranscriptionProgress;
	/**
	 * Which device the engine bound, and how fast it is going. Both arrive with
	 * the first landed chunk and are refreshed by every chunk after it; both stay
	 * absent against a helper binary too old to report timing at all.
	 */
	backend?: string;
	rtf?: number;
	downloadedBytes?: number;
	totalBytes?: number;
	/** `"auto"` unless the user forced a language from the media card. */
	language: string;
	failure?: TranscriptionFailure;
	/** User-triggered runs get a toast on success; the background pass stays quiet. */
	manual: boolean;
}

interface TranscriptionState {
	/** Project the jobs belong to — switching projects drops them all. */
	projectId: string | null;
	jobs: Record<string, TranscriptionJob>;
	/**
	 * Whether `sync` runs the background pass. Seeded from the saved preference and kept
	 * here, not re-read from storage, so a write that failed cannot quietly turn it back on.
	 */
	autoTranscribe: boolean;

	/** Reconcile the queue with a document. Idempotent; safe to call on every document change. */
	sync: (document: AxcutDocument | null) => void;
	/** Transcribe (or re-transcribe) one asset now. Resolves once the run settles. */
	request: (assetId: string, language?: string) => Promise<void>;
	/**
	 * What the panes' "Transcribe now" button asks for: every asset the timeline
	 * plays that still has no transcript. NOT just the primary asset — a project
	 * whose first (primary) media is a silent screen capture would otherwise
	 * leave that button unable to transcribe the talking clip next to it.
	 */
	requestTimelineTranscripts: () => Promise<void>;
	/**
	 * What a caller outside the editor asks for (the MCP `transcribe` tool): a transcript of
	 * this asset, without a second run beside the editor's own. Without `language`, an asset
	 * that has one is left alone and a job already queued or running is waited for; with
	 * it, the job is waited for only when it runs in that language, else a run is asked for.
	 * Resolves once the run settles.
	 */
	ensureTranscript: (assetId: string, language?: string) => Promise<void>;
	/**
	 * Turn the background pass on or off, and persist the choice. On: queue what the
	 * loaded document is missing right away rather than at its next change. Off: drop the
	 * background jobs not yet finished; a run the user asked for by hand keeps going.
	 */
	setAutoTranscribe: (enabled: boolean) => void;
	reset: () => void;
}

/** The local engine is only reachable through the preload bridge. */
function hasLocalSttEngine(): boolean {
	if (typeof window === "undefined") return false;
	return typeof window.electronAPI?.stt?.transcribe === "function";
}

/** This store's toasts all live in the `editor` namespace. */
const toastText = (key: string, vars?: Record<string, string | number>) =>
	translateToast("editor", key, vars);

export const useTranscriptionStore = create<TranscriptionState>((set, get) => ({
	projectId: null,
	jobs: {},
	autoTranscribe: loadUserPreferences().autoTranscribe,

	sync(document) {
		if (!document) {
			if (get().projectId !== null || Object.keys(get().jobs).length > 0) get().reset();
			return;
		}
		if (document.project.id !== get().projectId) {
			get().reset();
			set({ projectId: document.project.id });
		}

		const assetIds = new Set(document.assets.map((a) => a.id));
		const jobs = get().jobs;
		let next: Record<string, TranscriptionJob> | null = null;
		const patch = () => {
			if (!next) next = { ...jobs };
			return next;
		};

		// An asset the user removed takes its job with it (the run itself is
		// dropped by `runJob`, which re-reads the document before starting).
		for (const assetId of Object.keys(jobs)) {
			if (!assetIds.has(assetId)) delete patch()[assetId];
		}

		if (hasLocalSttEngine() && get().autoTranscribe) {
			for (const asset of document.assets) {
				if (jobs[asset.id] || transcriptImportPending(document.project.id, asset.id)) continue;
				if (findAssetTranscript(document, asset.id)) continue;
				if (asset.transcriptionFailure) continue;
				// Music is not speech, and finding that out costs a whole inference pass —
				// 35s at editor open for a four-minute bed. The manual regenerate in the
				// media stage stays available for anything this refuses.
				if (!assetCanCarrySpeech(document, asset.id)) continue;
				patch()[asset.id] = { status: "queued", language: "auto", manual: false };
			}
		}

		if (next) {
			set({ jobs: next });
			void pump();
		}
	},

	async request(assetId, language = "auto") {
		const importProject = useProjectStore.getState().document?.project.id;
		if (importProject && transcriptImportPending(importProject, assetId)) {
			// A reset while waiting (project closed, even if reopened since) voids this request.
			const generation = resetGeneration;
			await waitForTranscriptImport(importProject, assetId);
			if (generation !== resetGeneration) return;
			if (useProjectStore.getState().document?.project.id !== importProject) return;
		}
		// A manual run can be the first thing that happens in a project (the
		// auto pass is off without a local engine), so adopt the loaded project
		// before queueing — `runJob` refuses to write into a document the queue
		// doesn't belong to.
		const document = useProjectStore.getState().document;
		if (document && document.project.id !== get().projectId) get().sync(document);
		// Asking again for an asset that is mid-run (regenerate in another
		// language while the background pass is on it) supersedes that run
		// instead of queueing behind it and losing the language.
		if (activeRun?.assetId === assetId) abortActiveRun();
		const settled = waitForSettle(assetId);
		set((state) => ({
			jobs: { ...state.jobs, [assetId]: { status: "queued", language, manual: true } },
		}));
		void pump();
		return settled;
	},

	async requestTimelineTranscripts() {
		// Imports being saved count as transcripts: pick the missing ones once they land.
		const importProject = useProjectStore.getState().document?.project.id;
		if (importProject && projectTranscriptImportPending(importProject)) {
			// A reset while waiting (project closed, even if reopened since) voids this request.
			const generation = resetGeneration;
			await waitForProjectTranscriptImports(importProject);
			if (generation !== resetGeneration) return;
			if (useProjectStore.getState().document?.project.id !== importProject) return;
		}
		const document = useProjectStore.getState().document;
		if (!document) return;
		get().sync(document);
		const targets = transcriptRelevantAssetIds(document).filter((assetId) => {
			if (findAssetTranscript(document, assetId)) return false;
			// A media with no audio track can only fail again — asking for it here
			// would buy the user a run and an error toast for nothing. The per-asset
			// regenerate in the media stage stays available for the stubborn case.
			return !document.assets.find((a) => a.id === assetId)?.transcriptionFailure;
		});
		if (targets.length === 0) return;
		await Promise.all(
			targets.map((assetId) => {
				// Already queued or running: the background pass owns that run, so
				// wait for it instead of superseding it with an identical one.
				const job = get().jobs[assetId];
				if (job && job.status !== "failed") return waitForSettle(assetId);
				return get().request(assetId);
			}),
		);
	},

	async ensureTranscript(assetId, language) {
		// An import being saved may be the transcript this asks for: decide once it lands.
		const importProject = useProjectStore.getState().document?.project.id;
		if (
			language === undefined &&
			importProject &&
			transcriptImportPending(importProject, assetId)
		) {
			const generation = resetGeneration;
			await waitForTranscriptImport(importProject, assetId);
			if (generation !== resetGeneration) return;
			if (useProjectStore.getState().document?.project.id !== importProject) return;
		}
		const document = useProjectStore.getState().document;
		if (document && document.project.id !== get().projectId) get().sync(document);
		const job = get().jobs[assetId];
		if (job && job.status !== "failed" && (language === undefined || language === job.language)) {
			return waitForSettle(assetId);
		}
		if (language === undefined && findAssetTranscript(document, assetId)) return Promise.resolve();
		return get().request(assetId, language);
	},

	setAutoTranscribe(enabled) {
		set({ autoTranscribe: enabled });
		saveUserPreferences({ autoTranscribe: enabled });
		if (enabled) {
			get().sync(useProjectStore.getState().document);
			return;
		}
		// A failed job stays: it is the verdict the media card shows. So does a background job
		// someone is waiting on — the MCP tool adopts the editor's run instead of starting its
		// own, and it asked for that transcript as surely as a click would have.
		const background = Object.entries(get().jobs)
			.filter(([assetId, job]) => {
				return !job.manual && job.status !== "failed" && !settleWaiters.has(assetId);
			})
			.map(([assetId]) => assetId);
		if (background.length === 0) return;
		if (activeRun && background.includes(activeRun.assetId)) abortActiveRun();
		set((state) => {
			const jobs = { ...state.jobs };
			for (const assetId of background) delete jobs[assetId];
			return { jobs };
		});
	},

	reset() {
		resetGeneration += 1;
		abortActiveRun();
		const pending = Object.keys(get().jobs);
		set({ projectId: null, jobs: {} });
		for (const assetId of pending) flushSettleWaiters(assetId);
	},
}));

// ─── The pump ──────────────────────────────────────────────────────
// Module state, not store state: none of it is rendered, and keeping it out of
// the store means a re-render can never observe a half-started run.

let pumping: Promise<void> | null = null;
let resetGeneration = 0;
let activeRun: { assetId: string; controller: AbortController } | null = null;
const settleWaiters = new Map<string, Array<() => void>>();

function waitForSettle(assetId: string): Promise<void> {
	return new Promise((resolve) => {
		const waiters = settleWaiters.get(assetId);
		if (waiters) waiters.push(resolve);
		else settleWaiters.set(assetId, [resolve]);
	});
}

function flushSettleWaiters(assetId: string): void {
	const waiters = settleWaiters.get(assetId);
	if (!waiters) return;
	settleWaiters.delete(assetId);
	for (const resolve of waiters) resolve();
}

function abortActiveRun(): void {
	activeRun?.controller.abort();
	activeRun = null;
}

/**
 * Hand a queued job to a run: stamps it with the run's id, which every later
 * write checks. A `request` made mid-run replaces the entry with a fresh
 * (unstamped) one, and that stamp is what stops the outgoing run from
 * reporting its own status — or its deletion — over its successor.
 */
function claimJob(projectId: string, assetId: string, runId: number): boolean {
	let claimed = false;
	useTranscriptionStore.setState((state) => {
		if (state.projectId !== projectId) return state;
		const job = state.jobs[assetId];
		if (!job || job.status !== "queued") return state;
		claimed = true;
		return {
			jobs: {
				...state.jobs,
				[assetId]: {
					...job,
					runId,
					status: "running",
					phase: "extracting-audio",
					failure: undefined,
				},
			},
		};
	});
	return claimed;
}

/** Patch the job a run owns. No-op once that run has been superseded. */
function patchJob(assetId: string, runId: number, patch: Partial<TranscriptionJob>): void {
	useTranscriptionStore.setState((state) => {
		const job = state.jobs[assetId];
		if (!job || job.runId !== runId) return state;
		return { jobs: { ...state.jobs, [assetId]: { ...job, ...patch } } };
	});
}

/**
 * Give every still-queued job the verdict that just came back from the engine.
 * Waiters are flushed so a `requestTimelineTranscripts()` awaiting the batch
 * settles instead of hanging on runs that will never happen.
 */
function failRemainingQueue(projectId: string, failure: TranscriptionFailure): void {
	const queued = Object.entries(useTranscriptionStore.getState().jobs)
		.filter(([, job]) => job.status === "queued")
		.map(([assetId]) => assetId);
	if (queued.length === 0) return;
	useTranscriptionStore.setState((state) => {
		if (state.projectId !== projectId) return state;
		const jobs = { ...state.jobs };
		for (const assetId of queued) {
			const job = jobs[assetId];
			if (job?.status !== "queued") continue;
			jobs[assetId] = { ...job, status: "failed", phase: undefined, progress: undefined, failure };
		}
		return { jobs };
	});
	for (const assetId of queued) flushSettleWaiters(assetId);
}

/** True while `runId` is still the attempt the store is tracking for this asset. */
function isCurrentRun(assetId: string, runId: number): boolean {
	return useTranscriptionStore.getState().jobs[assetId]?.runId === runId;
}

/**
 * Remove a job once it has settled. With a `runId`, only the entry that run
 * owns. Waiters are flushed whenever the entry is gone: a caller superseded by
 * a newer request is waiting on that newer run, which flushes them in turn.
 */
function dropJob(assetId: string, runId?: number): void {
	useTranscriptionStore.setState((state) => {
		const job = state.jobs[assetId];
		if (!job) return state;
		if (runId !== undefined && job.runId !== runId) return state;
		const jobs = { ...state.jobs };
		delete jobs[assetId];
		return { jobs };
	});
	if (useTranscriptionStore.getState().jobs[assetId] === undefined) flushSettleWaiters(assetId);
}

/**
 * Remember a deterministic failure on the asset so the next project open shows
 * "no audio" straight away instead of re-extracting the audio to rediscover it.
 * Best-effort: a save that loses a race with a user edit is not worth a toast.
 */
async function persistPermanentFailure(
	projectId: string,
	assetId: string,
	runId: number,
	failure: TranscriptionFailure,
	signal: AbortSignal,
): Promise<void> {
	if (!isPermanentFailure(failure.kind)) return;
	// Behind the same barrier as every other background write: a snapshot read while
	// another save (a probe's duration fix, an import) is still out would erase it.
	const persisted = await writeWhenDocumentQuiet(
		projectId,
		async () => {
			if (!isCurrentRun(assetId, runId)) return true;
			const project = useProjectStore.getState();
			const doc = project.document;
			if (!doc || doc.project.id !== projectId) return true;
			if (!doc.assets.some((a) => a.id === assetId)) return true;
			// Best-effort bookkeeping: `saveDocument` reports its own failures and resolves
			// false rather than throwing, and a note on the asset is not worth a second
			// message on top of the one the user already got.
			return project.saveDocument(
				withTranscriptionFailure(doc, assetId, failure),
				// Bookkeeping, not an edit — it must not become an undo step.
				{ history: false },
			);
		},
		signal,
	);
	if (persisted === false) {
		console.warn("[transcription] could not persist the failure on the asset");
	}
}

let runSeq = 0;

async function runJob(assetId: string, job: TranscriptionJob): Promise<void> {
	const projectId = useTranscriptionStore.getState().projectId;
	const doc = useProjectStore.getState().document;
	if (
		!projectId ||
		!doc ||
		doc.project.id !== projectId ||
		!doc.assets.some((a) => a.id === assetId)
	) {
		// Nothing this run could legally write to. Drop it rather than leave it
		// queued — `drain` would otherwise pick the same job forever.
		dropJob(assetId);
		return;
	}

	const runId = ++runSeq;
	if (!claimJob(projectId, assetId, runId)) return;
	const controller = new AbortController();
	activeRun = { assetId, controller };

	try {
		const transcript = await transcribeAsset(doc, assetId, {
			language: job.language,
			signal: controller.signal,
			// `TranscribeStatus` and `TranscriptionPhase` are the same vocabulary on
			// purpose (see status.ts), so this no longer needs a cast. `progress`
			// only arrives during "transcribing"; carrying it through undefined the
			// rest of the time is what lets the UI fall back to a spinner instead
			// of a bar frozen at 0%.
			onStatus: (status) =>
				patchJob(assetId, runId, {
					phase: status.phase,
					progress:
						status.completedSec !== undefined && status.totalSec !== undefined
							? { completedSec: status.completedSec, totalSec: status.totalSec }
							: undefined,
					// Omitted rather than set to undefined when absent: `patchJob` spreads
					// this object over the job, so a key that is present-but-undefined
					// would blank out what the last chunk reported. The phases before the
					// first chunk (audio extraction, the model download) carry neither.
					...(status.backend !== undefined ? { backend: status.backend } : {}),
					...(status.rtf !== undefined ? { rtf: status.rtf } : {}),
					...(status.downloadedBytes !== undefined
						? { downloadedBytes: status.downloadedBytes }
						: {}),
					...(status.totalBytes !== undefined ? { totalBytes: status.totalBytes } : {}),
				}),
		});
		if (controller.signal.aborted) {
			dropJob(assetId, runId);
			return;
		}
		// The user may have switched projects while whisper was working — writing
		// the transcript now would attach it to the document that is loaded today.
		// The read and the save happen with no import reserved and no other save in
		// flight: a probe saving its own snapshot meanwhile would erase this transcript.
		const written = await writeWhenDocumentQuiet(
			projectId,
			async () => {
				if (!isCurrentRun(assetId, runId)) return "superseded" as const;
				const current = useProjectStore.getState().document;
				if (!current || current.project.id !== projectId) return "gone" as const;
				// A run REPLACES the asset's transcript, so any word the user had corrected by
				// hand would go with it. Carry those corrections onto the new words first —
				// strictly, so nothing is invented (see `carryOverWordEdits`). What could not be
				// carried is lost; telling the user so is the UI's job, and there is no surface
				// for it yet. The same save clears the verdict remembered on the asset.
				const landed = applyTranscriptionResult(current, transcript);
				if (landed.dropped > 0) {
					console.warn(
						`[transcription] ${landed.dropped} word correction(s) on asset ${assetId} could not be carried over to the new transcript.`,
					);
				}
				// `history: false`: a transcript landing from a background job is not an edit
				// the user made, and making it the target of the next Ctrl+Z would both surprise
				// them and throw the transcript away.
				const saved = await useProjectStore
					.getState()
					.saveDocument(landed.document, { history: false });
				return saved ? ("saved" as const) : ("unsaved" as const);
			},
			controller.signal,
		);
		if (written === "unsaved") {
			// Not an engine failure: the run is kept as a failed job the user can retry, and the
			// rest of the queue carries on. `saveDocument` has reported a disk error itself.
			if (isCurrentRun(assetId, runId)) {
				patchJob(assetId, runId, {
					status: "failed",
					phase: undefined,
					progress: undefined,
					failure: { kind: "error", message: "The transcript could not be saved." },
				});
				flushSettleWaiters(assetId);
			}
			return;
		}
		if (written !== "saved") {
			// Superseded or aborted: the newer run or the abort owns the job. A save that
			// outlives its deadline does not land here: the write keeps waiting for it.
			const orphaned =
				written === "gone" ||
				(written === undefined && !controller.signal.aborted && isCurrentRun(assetId, runId));
			if (orphaned) dropJob(assetId, runId);
			return;
		}
		dropJob(assetId, runId);
		if (job.manual) toast.success(toastText("mediaStage.transcriptReady"));
	} catch (error) {
		if (isAbortError(error) || controller.signal.aborted) {
			dropJob(assetId, runId);
			return;
		}
		if (!isCurrentRun(assetId, runId)) return; // superseded by a newer request
		const failure = classifyTranscriptionError(error);
		// The UI shows a translated hint or a trimmed message; the full detail
		// (channel, path, ffmpeg stderr) belongs here.
		console.warn(`[transcription] asset ${assetId} failed:`, error);
		patchJob(assetId, runId, { status: "failed", phase: undefined, progress: undefined, failure });
		flushSettleWaiters(assetId);
		await persistPermanentFailure(projectId, assetId, runId, failure, controller.signal);
		if (controller.signal.aborted || !isCurrentRun(assetId, runId)) return;
		// A transient failure is about the ENGINE, not about this media: the model
		// download died, whisper-server didn't come up. Marching the rest of the
		// queue into the same wall would spend a full retry budget per asset and
		// stack one identical toast per asset. Fail them with the same verdict
		// instead — the gate then reads "failed" (not "queued forever"), and one
		// manual retry re-runs them all once the engine is back. A file the OS would
		// not let ffmpeg read is the exception: that verdict is about this file's
		// folder, and stamping it on media elsewhere would send the user looking at
		// the wrong permission.
		if (failure.kind === "error" && !failure.unreadableMedia) {
			failRemainingQueue(projectId, failure);
		}
		// A silent recording is an expected outcome, not an incident: the media card
		// and every gated button already say so, so the background pass stays quiet.
		// A run the user asked for by hand still gets an answer — but an
		// informational one, because "this file has no audio" is the answer. Issue
		// #628 got a red "Transcription failed" quoting ffmpeg's stderr instead.
		if (isPermanentFailure(failure.kind)) {
			if (job.manual) toast.info(toastText("mediaStage.noAudioTrackHint"));
		} else {
			const hintKey = transcriptionFailureHintKey(failure);
			toast.error(toastText("mediaStage.transcriptionFailed"), {
				description: hintKey ? toastText(hintKey) : failure.message,
			});
		}
	} finally {
		if (activeRun?.controller === controller) activeRun = null;
	}
}

function nextQueuedJob(): [string, TranscriptionJob] | null {
	const { jobs } = useTranscriptionStore.getState();
	for (const [assetId, job] of Object.entries(jobs)) {
		if (job.status === "queued") return [assetId, job];
	}
	return null;
}

async function drain(): Promise<void> {
	for (;;) {
		const next = nextQueuedJob();
		if (!next) return;
		const [assetId, job] = next;
		await runJob(assetId, job);
		// Belt and braces: a run that neither settled nor failed its job would
		// make this loop spin. Drop it and move on.
		if (useTranscriptionStore.getState().jobs[assetId] === job) {
			console.warn("[transcription] job left queued after a run, dropping:", assetId);
			dropJob(assetId);
		}
	}
}

function pump(): Promise<void> {
	if (pumping) return pumping;
	pumping = drain().finally(() => {
		pumping = null;
	});
	return pumping;
}

/** Test/diagnostic helper: resolves once the queue has drained. */
export function whenTranscriptionIdle(): Promise<void> {
	return pumping ?? Promise.resolve();
}

// ─── React bindings ────────────────────────────────────────────────

/**
 * Mount once (the editor shell does). Keeps the queue reconciled with whatever
 * document is loaded — a new project, an imported asset, a removed one.
 */
export function useAutoTranscription(): void {
	const document = useProjectStore((s) => s.document);
	const sync = useTranscriptionStore((s) => s.sync);
	useEffect(() => {
		sync(document);
	}, [document, sync]);
}

/**
 * Per-asset transcription state, keyed by asset id — one subscription for a
 * whole media list instead of a hook per row (which a `.map()` can't have).
 *
 * There is deliberately no single-asset variant: every consumer either lists
 * media (this) or asks about a transcript-dependent action, and the answer for
 * an action is `useTimelineTranscriptGate` — resolved over the assets the
 * timeline plays, never over one asset picked as representative.
 */
export function useAssetTranscriptions(): Record<string, AssetTranscriptionView> {
	const document = useProjectStore((s) => s.document);
	const jobs = useTranscriptionStore((s) => s.jobs);
	return useMemo(() => {
		const views: Record<string, AssetTranscriptionView> = {};
		for (const asset of document?.assets ?? []) {
			views[asset.id] = deriveAssetStatus({
				assetId: asset.id,
				job: jobs[asset.id],
				transcript: findAssetTranscript(document, asset.id),
				persistedFailure: asset.transcriptionFailure,
			});
		}
		return views;
	}, [document, jobs]);
}

/**
 * Gate for the transcript-dependent timeline actions (Smart cuts): resolved
 * over the assets the timeline actually plays.
 */
export function useTimelineTranscriptGate(): TranscriptGate {
	const document = useProjectStore((s) => s.document);
	const jobs = useTranscriptionStore((s) => s.jobs);
	return useMemo(() => {
		const views = transcriptRelevantAssetIds(document).map((assetId) =>
			deriveAssetStatus({
				assetId,
				job: jobs[assetId],
				transcript: findAssetTranscript(document, assetId),
				persistedFailure:
					document?.assets.find((a) => a.id === assetId)?.transcriptionFailure ?? null,
			}),
		);
		return resolveTranscriptGate(views);
	}, [document, jobs]);
}
