// Agent chat service. Sessions are cached by project and persisted locally; the
// agentic loop itself lives in `deep-agent/service.ts` and is a port of
// axcut's AxcutDeepAgentService (LangGraph stateful thread via
// `createDeepAgent`). The IPC bridge streams `text` deltas + `toolStart` /
// `toolEnd` lifecycle + `error` events into the renderer through the
// ChatEventSink.

import { randomUUID } from "node:crypto";
import { HumanMessage, SystemMessage } from "@langchain/core/messages";
import type { ChatExecutionStep, ToolExecutionStep } from "../../src/lib/ai-edition/chatExecution";
import {
	type AxcutTimelineOperation,
	applyTimelineOperation,
} from "../../src/lib/ai-edition/document/operations";
import {
	type AxcutDocument,
	createEmptyDocument,
	documentSchema,
} from "../../src/lib/ai-edition/schema";
import type {
	ShaderEffectChecker,
	ShaderEffectImageStore,
} from "../../src/lib/ai-edition/shaderEffects";
import type { StylePreset } from "../../src/lib/ai-edition/stylePresets";
import type {
	AgentTurnUsage,
	AiEditionChatMessage,
	AiEditionChatResult,
	AiEditionToolCallSummary,
	SegmentationSupport,
} from "../../src/native/contracts";
import {
	applyCompaction,
	budgetSnapshot,
	buildCompactionPrompt,
	COMPACTION_SYSTEM_PROMPT,
	compactionReducesHistory,
	compactionSplitIndex,
	DEFAULT_BUDGET_TOKENS,
} from "./chat-compaction";
import { createExecutionTracker } from "./chat-execution";
import { ChatPersistence } from "./chat-persistence";
import type { CursorTelemetryReader } from "./deep-agent/service";
import type { DocumentService } from "./document-service";
import type { LlmConfigStore } from "./llm-config-store";
import { PROVIDER_DEFINITIONS } from "./provider-registry";

const sessionsByProject = new Map<string, Map<string, ChatSession>>();
let persistence: ChatPersistence | null = null;

/** Called once in the main process. Reconfiguration simulates a restart in tests. */
export function configureChatPersistence(projectsRoot: string): void {
	persistence = new ChatPersistence(projectsRoot);
	sessionsByProject.clear();
	messageCheckpointsBySession.clear();
}

function persistProject(projectId: string): void {
	const sessions = sessionsByProject.get(projectId);
	// No cache entry means the project was deleted, possibly mid-turn: writing
	// now would recreate the history its deletion just removed.
	if (!persistence || !sessions) return;
	// Off the event loop and best effort: the cache stays the source of truth
	// while the app runs, and a chat file must never fail a chat turn.
	persistence.write(projectId, [...sessions.values()]).catch((error) => {
		console.warn(`[ai-edition] could not save chat history for ${projectId}:`, error);
	});
}

/** Projects whose sidecar removal is still queued: their file holds deleted sessions. */
const deletingProjects = new Set<string>();

export function deleteProjectChat(projectId: string): Promise<void> {
	sessionsByProject.delete(projectId);
	for (const key of messageCheckpointsBySession.keys()) {
		if (key.startsWith(projectId + "::")) messageCheckpointsBySession.delete(key);
	}
	if (!persistence) return Promise.resolve();
	deletingProjects.add(projectId);
	return persistence.delete(projectId).finally(() => deletingProjects.delete(projectId));
}

/** Lets queued chat-history writes reach the disk before the app exits. */
export function flushChatPersistence(): Promise<void> {
	return persistence?.flush() ?? Promise.resolve();
}

// ponytail: per-message checkpoints, stored as an ordered list per session
// (insertion order == the session's message order). Each entry captures the
// document *right before* the agent runs that user message — same restore
// semantics as axcut's per-user-message checkpoint. The renderer surfaces a
// ↩ button on every user message that has a checkpoint.
interface MessageCheckpoint {
	userMessageId: string;
	document: AxcutDocument;
	createdAt: string;
}
const messageCheckpointsBySession = new Map<string, MessageCheckpoint[]>();

function sessionKey(projectId: string, sessionId: string): string {
	return `${projectId}::${sessionId}`;
}

function checkpointsForSession(projectId: string, sessionId: string): MessageCheckpoint[] {
	return messageCheckpointsBySession.get(sessionKey(projectId, sessionId)) ?? [];
}

function recordMessageCheckpoint(
	projectId: string,
	sessionId: string,
	userMessageId: string,
	document: AxcutDocument,
): void {
	const key = sessionKey(projectId, sessionId);
	const list = messageCheckpointsBySession.get(key) ?? [];
	list.push({
		userMessageId,
		document,
		createdAt: new Date().toISOString(),
	});
	messageCheckpointsBySession.set(key, list);
}

function findCheckpointForMessage(
	projectId: string,
	sessionId: string,
	userMessageId: string,
): MessageCheckpoint | null {
	return (
		checkpointsForSession(projectId, sessionId).find((c) => c.userMessageId === userMessageId) ??
		null
	);
}

// ponytail: drop every checkpoint at or after the given user message id.
// Called after a rewind truncates the message list, so future checkpoints
// stay aligned with the surviving messages.
function dropCheckpointsFrom(
	projectId: string,
	sessionId: string,
	fromUserMessageId: string,
): void {
	const key = sessionKey(projectId, sessionId);
	const list = messageCheckpointsBySession.get(key);
	if (!list) return;
	const cutIndex = list.findIndex((c) => c.userMessageId === fromUserMessageId);
	if (cutIndex === -1) {
		// ponytail: no checkpoint for the target means its lineage is already
		// gone. Drop the entire session's checkpoints rather than guess.
		messageCheckpointsBySession.delete(key);
		return;
	}
	messageCheckpointsBySession.set(
		key,
		list.filter((_c, i) => i < cutIndex),
	);
}

// ponytail: what compaction leaves behind. `coveredCount` counts the leading
// transcript messages the summary stands in for — the transcript itself is
// never rewritten, so the user keeps every message they wrote while the model
// gets the shortened list. Deleting the messages
// the renderer shows would be unrecoverable, and nothing in the UI would say
// it happened.
interface SessionCompaction {
	summary: AiEditionChatMessage;
	coveredCount: number;
}

export interface ChatSession {
	id: string;
	projectId: string;
	title: string;
	createdAt: string;
	messages: AiEditionChatMessage[];
	/** Main-process bookkeeping: the compaction boundary, not part of the
	 *  transcript. See `modelMessages`. */
	compaction?: SessionCompaction;
}

/** The message list compaction hands the model: summary first, then everything
 *  after the boundary. Identical to the transcript until a compaction lands. */
function modelMessages(session: ChatSession): AiEditionChatMessage[] {
	const state = session.compaction;
	if (!state) return session.messages;
	return [state.summary, ...session.messages.slice(state.coveredCount)];
}

// The model sees a sliding window of recent turns, not the whole session.
const MODEL_HISTORY_WINDOW = 20;

/**
 * Window `modelMessages` down to what we send. The summary is pinned to the
 * front rather than left to the window: the tail after a compaction is roughly
 * half the session, so at the token counts that trip compaction in the first
 * place a plain `slice(-N)` drops the very summary we just paid to produce.
 */
function modelHistory(session: ChatSession): AiEditionChatMessage[] {
	const messages = modelMessages(session);
	if (messages.length <= MODEL_HISTORY_WINDOW) return messages;
	const summary = session.compaction?.summary;
	if (!summary) return messages.slice(-MODEL_HISTORY_WINDOW);
	return [summary, ...messages.slice(1).slice(-(MODEL_HISTORY_WINDOW - 1))];
}

export interface ChatSessionSummary {
	id: string;
	projectId: string;
	title: string;
	createdAt: string;
	messageCount: number;
}

function toSummary(s: ChatSession): ChatSessionSummary {
	return {
		id: s.id,
		projectId: s.projectId,
		title: s.title,
		createdAt: s.createdAt,
		messageCount: s.messages.length,
	};
}

function getProjectSessions(projectId: string): Map<string, ChatSession> {
	let m = sessionsByProject.get(projectId);
	if (!m) {
		const stored = deletingProjects.has(projectId) ? [] : (persistence?.read(projectId) ?? []);
		m = new Map(stored.map((session) => [session.id, session]));
		sessionsByProject.set(projectId, m);
	}
	return m;
}

function defaultSessionTitle(index: number): string {
	return `Conversation ${index}`;
}

export function listSessions(projectId: string): ChatSessionSummary[] {
	const m = getProjectSessions(projectId);
	return Array.from(m.values())
		.map(toSummary)
		.sort((a, b) => a.createdAt.localeCompare(b.createdAt));
}

export function createSession(projectId: string, title?: string): ChatSessionSummary {
	const m = getProjectSessions(projectId);
	const id = `sess_${randomUUID()}`;
	const now = new Date().toISOString();
	const session: ChatSession = {
		id,
		projectId,
		title: title?.trim() || defaultSessionTitle(m.size + 1),
		createdAt: now,
		messages: [],
	};
	m.set(id, session);
	persistProject(projectId);
	return toSummary(session);
}

export function selectSession(projectId: string, sessionId: string): ChatSession | null {
	const s = getProjectSessions(projectId).get(sessionId);
	if (!s) return null;
	// Return copies and expose a rewind id only while its checkpoint still exists.
	// The compaction boundary stays behind: it is main-process bookkeeping, and
	// every caller of this wants the transcript as the user sees it.
	return {
		id: s.id,
		projectId: s.projectId,
		title: s.title,
		createdAt: s.createdAt,
		messages: s.messages.map((message) => ({
			...message,
			checkpointId:
				message.checkpointId && findCheckpointForMessage(projectId, sessionId, message.checkpointId)
					? message.checkpointId
					: null,
		})),
	};
}

export function renameSession(
	projectId: string,
	sessionId: string,
	title: string,
): ChatSessionSummary | null {
	const s = getProjectSessions(projectId).get(sessionId);
	if (!s) return null;
	const trimmed = title.trim();
	if (trimmed && trimmed !== s.title) {
		s.title = trimmed;
		persistProject(projectId);
	}
	return toSummary(s);
}

export function deleteSession(projectId: string, sessionId: string): boolean {
	const m = getProjectSessions(projectId);
	if (!m.has(sessionId)) return false;
	m.delete(sessionId);
	messageCheckpointsBySession.delete(sessionKey(projectId, sessionId));
	persistProject(projectId);
	return true;
}

export interface ChatEventSink {
	usage?: (usage: AgentTurnUsage) => void;
	executionStep?: (step: ChatExecutionStep) => void;
	/** Streamed text delta from the model. */
	text?: (delta: string) => void;
	/** Streamed delta from the model's reasoning block (Anthropic/MiniMax
	 * thinking). Provider-agnostic — never called for providers that don't
	 * expose thinking. The chat panel streams these into a live "Thinking…"
	 * block so the reasoning phase doesn't feel like dead air. */
	thinking?: (delta: string) => void;
	/** A tool call is about to execute. */
	toolStart?: (name: string, args: unknown) => void;
	/** A tool call has finished. `ok=false` carries the model's error message. */
	toolEnd?: (name: string, ok: boolean, summary?: string) => void;
	/** The agent loop hit a fatal error (provider 4xx, network, parse). */
	error?: (message: string) => void;
	document?: (document: AxcutDocument) => void;
}

export interface ChatRunEnv {
	signal?: AbortSignal;
	/** Reads recorded cursor telemetry for an asset. Built in `electron/ipc/
	 *  handlers.ts`, where the path allow-list lives. */
	cursor?: CursorTelemetryReader;
	/** Whether this machine can cut out the camera background, asked of the compositor. */
	cameraSegmentation?: () => SegmentationSupport;
	/** The compositor's check of an agent-written effect's WGSL. */
	checkShaderEffect?: ShaderEffectChecker;
	/** The copy kept of the image an agent-written effect reads. */
	storeEffectImage?: ShaderEffectImageStore;
	/** The user's saved style presets (`StylePresetService.list`). */
	stylePresets?: () => Promise<StylePreset[]>;
	/** Runtime-only model retry override used by bounded measurement harnesses. */
	maxRetries?: number;
}

// ponytail: zero-config noop for sink callbacks that the caller did not provide.
const noop = () => undefined;

/** ponytail: zero-config sink that swallows every event. */
const NOOP_SINK: Required<ChatEventSink> = {
	usage: noop,
	executionStep: noop,
	text: noop,
	thinking: noop,
	toolStart: noop,
	toolEnd: noop,
	error: noop,
	document: noop,
};

export async function runChat(
	projectId: string,
	sessionId: string,
	message: string,
	llmConfig: LlmConfigStore,
	documentInput?: unknown,
	sink: ChatEventSink = {},
	/** Runtime capabilities the pure chat path cannot build for itself. Optional
	 *  and last so the three existing call sites are unchanged — but note that a
	 *  production caller which forgets to pass `cursor` gets an agent that answers
	 *  "I could not look" every time, which is honest and unhelpful. */
	env: ChatRunEnv = {},
): Promise<AiEditionChatResult> {
	const emit: Required<ChatEventSink> = { ...NOOP_SINK, ...sink };
	const config = llmConfig.getConfig();
	if (!config) {
		return {
			success: false,
			error: "No LLM provider configured. Open Settings → AI to configure.",
		};
	}

	const def = PROVIDER_DEFINITIONS.find((d) => d.id === config.provider);
	if (!def) {
		return { success: false, error: `Unknown provider: ${config.provider}` };
	}

	const credential = llmConfig.getCredential(def.id, def.envKeys);
	const apiKey = credential?.value ?? null;
	if (!apiKey && def.authKind === "api-key") {
		return {
			success: false,
			error: `No API key for ${def.label}. Add one in Settings → AI.`,
		};
	}

	const sessions = getProjectSessions(projectId);
	let session = sessions.get(sessionId);
	if (!session) {
		// ponytail: tolerate a stale/missing session id by recreating one. The
		// renderer should keep these in sync, but a missing session should
		// never break the chat run path.
		const summary = createSession(projectId, defaultSessionTitle(sessions.size + 1));
		session = sessions.get(summary.id);
	}
	if (!session) {
		return { success: false, error: "Chat session unavailable." };
	}

	// Tools only run against a valid document snapshot; a missing or invalid
	// snapshot degrades to text-only chat instead of failing the turn.
	let workingDocument: AxcutDocument | null = null;
	if (documentInput !== undefined && documentInput !== null) {
		const parsed = documentSchema.safeParse(documentInput);
		if (parsed.success) workingDocument = parsed.data;
	}

	const userMessage: AiEditionChatMessage = {
		id: randomUUID(),
		role: "user",
		content: message,
		createdAt: new Date().toISOString(),
	};

	// ponytail: snapshot the document *right before* this user message
	// triggers a turn — same restore semantics as axcut's per-message
	// checkpoint. We hold a stable `workingDocument` ref so this snapshot
	// reflects what the user saw when they hit Send.
	const documentForCheckpoint: AxcutDocument | null = workingDocument
		? structuredClone(workingDocument)
		: null;
	if (documentForCheckpoint) {
		recordMessageCheckpoint(projectId, session.id, userMessage.id, documentForCheckpoint);
	}
	userMessage.checkpointId = documentForCheckpoint ? userMessage.id : null;

	session.messages.push(userMessage);
	persistProject(projectId);

	const editsAllowed = config.allowAgentEdits !== false;

	// ponytail: NO automatic compaction here. A turn used to first check the
	// history against a guessed 80k-token budget and, past 70% of it, block on
	// a whole extra summarizer call before the user's request was even sent.
	// The app cannot ask a provider how big its context window is, so that
	// budget was a number someone picked — wrong by an order of magnitude for a
	// 1M-token Gemini, and silently discarding context the model could have
	// held. Compaction is now only ever what the user asked for by pressing the
	// button. See chat-compaction.ts.

	const history = modelHistory(session).map((m) => ({
		role: m.role as "user" | "assistant" | "system",
		content: m.content,
	}));

	const appliedToolCalls: AiEditionToolCallSummary[] = [];

	const originatingSession = session;
	const isOriginValid = () =>
		sessionsByProject.get(projectId) === sessions &&
		sessions.get(originatingSession.id) === originatingSession &&
		originatingSession.messages.includes(userMessage);
	let pendingSave: ReturnType<typeof setTimeout> | undefined;
	const execution = createExecutionTracker((step) => {
		if (!isOriginValid()) return;
		userMessage.executionSteps = execution.snapshot();
		emit.executionStep(step);
		// A start is written at once: restart recovery can only stop a step it can read.
		if (step.kind === "tool" && step.status === "running") persistProject(projectId);
		else if (!pendingSave)
			pendingSave = setTimeout(() => {
				pendingSave = undefined;
				if (isOriginValid()) persistProject(projectId);
			}, 200);
	});
	let acceptingEvents = true;
	const canEmit = () => acceptingEvents && !env.signal?.aborted;
	const agentSink = {
		executionStep: (step: ToolExecutionStep) => {
			if (acceptingEvents && isOriginValid()) execution.tool(step);
		},
		document: (document: AxcutDocument) => {
			if (editsAllowed && canEmit()) emit.document(document);
		},
		text: (delta: string) => {
			if (canEmit()) emit.text(delta);
		},
		thinking: (delta: string) => {
			if (canEmit()) {
				emit.thinking(delta);
				execution.thinking(delta);
			}
		},
		usage: (usage: AgentTurnUsage) => {
			if (canEmit()) emit.usage(usage);
		},
		toolStart: (name: string, args: unknown) => {
			if (canEmit()) emit.toolStart(name, args);
		},
		toolEnd: (name: string, ok: boolean, summary?: string) => {
			if (!canEmit()) return;
			emit.toolEnd(name, ok, summary);
			if (ok && summary) {
				appliedToolCalls.push({ name, summary });
			}
		},
		error: (message: string) => {
			if (canEmit()) emit.error(message);
		},
	};

	const { invokeOpenScreenAgent } = await import("./deep-agent/service");

	const startedAt = performance.now();
	const result = await invokeOpenScreenAgent({
		signal: env.signal,
		document: workingDocument ?? emptyDocumentForTextOnly(projectId),
		model: {
			provider: config.provider,
			model: config.model,
			apiKey: apiKey ?? undefined,
			baseUrl: config.baseUrl,
			reasoningEffort: config.reasoningEffort,
			maxRetries: env.maxRetries,
			sessionId,
		},
		history,
		userMessage: message,
		sink: agentSink,
		editsAllowed,
		cursor: env.cursor,
		cameraSegmentation: env.cameraSegmentation,
		checkShaderEffect: env.checkShaderEffect,
		storeEffectImage: env.storeEffectImage,
		stylePresets: env.stylePresets,
	});

	const executionSteps = execution.finish(Boolean(result.cancelled));
	if (pendingSave) clearTimeout(pendingSave);
	acceptingEvents = false;
	const durationMs = Math.max(0, Math.round(performance.now() - startedAt));

	// The project was deleted while the agent ran: its sessions are gone, so a
	// reply recorded now would be reported as sent and then never be seen again.
	if (sessionsByProject.get(projectId) !== sessions) {
		return { success: false, error: "The project was deleted while the agent was replying." };
	}

	// Bind the turn to the actual session and user message captured above, even
	// when the caller supplied a stale id or selected another session meanwhile.
	if (sessions.get(session.id) !== session) {
		return { success: false, error: "The chat session was deleted while the agent was replying." };
	}
	const originatingMessage = session.messages.find((entry) => entry.id === userMessage.id);
	// Rewind preserves message ids but replaces survivors with copies. Identity
	// also rejects a turn whose own user message was the rewind target.
	if (originatingMessage !== userMessage) {
		return { success: false, error: "The chat was rewound while the agent was replying." };
	}

	if (!result.text && !result.cancelled) {
		// ponytail: surface the deep-agent's diagnostic so the user can see
		// *why* the model produced no text (e.g. MiniMax streaming only
		// thinking blocks, or a non-text content shape that our extractor
		// missed). Falls back to the generic message when the agent didn't
		// provide a reason.
		originatingMessage.usage = result.usage;
		originatingMessage.durationMs = durationMs;
		persistProject(projectId);
		return {
			success: false,
			error: result.reason ?? "Empty response from model.",
			// The message is stored all the same, and can be rewound to retry it.
			userMessageId: userMessage.id,
			userMessageCheckpointId: userMessage.checkpointId ?? undefined,
			userMessage: originatingMessage,
		};
	}

	delete userMessage.executionSteps;
	const assistantMessage: AiEditionChatMessage = {
		executionSteps,
		id: randomUUID(),
		role: "assistant",
		content: result.text,
		stopped: result.cancelled || undefined,
		usage: result.usage,
		durationMs,
		createdAt: new Date().toISOString(),
		toolCalls: appliedToolCalls.length ? appliedToolCalls : undefined,
	};
	session.messages.push(assistantMessage);
	persistProject(projectId);

	return {
		success: true,
		assistantMessage,
		cancelled: result.cancelled,
		// Return the accumulated edits even on Stop. The panel applies this once
		// at the end of the turn, preserving one save and one undo step per turn.
		document: result.mutated && editsAllowed ? result.document : undefined,
		toolCalls: appliedToolCalls.length ? appliedToolCalls : undefined,
		userMessageCheckpointId: userMessage.checkpointId ?? undefined,
		userMessageId: userMessage.id,
	};
}

// ponytail: port of axcut's AxcutAgentRuntime.rewindToMessage. Restores the
// document snapshot taken right before the given user message, truncates the
// session's message list (exclusive of the rewound message), drops every
// checkpoint at or after that message id, and returns the rewound message
// content so the renderer can put it back in the composer.
//
// The renderer is responsible for applying the returned document — that
// mirrors axcut's exact "the assistant rewrites itself" flow, including
// the same projectId's local files going back to that state (we hit
// DocumentService in the IPC handler).
export function rewindToMessage(
	projectId: string,
	sessionId: string,
	messageId: string,
):
	| { success: true; prompt: string; document: AxcutDocument; messages: AiEditionChatMessage[] }
	| {
			success: false;
			error: string;
	  } {
	const session = getProjectSessions(projectId).get(sessionId);
	if (!session) return { success: false, error: "Chat session not found." };
	const messageIndex = session.messages.findIndex((m) => m.id === messageId);
	if (messageIndex === -1) {
		return { success: false, error: "Message not found in this session." };
	}
	const target = session.messages[messageIndex];
	if (target.role !== "user") {
		return { success: false, error: "Rewind must target a user message." };
	}
	if (!target.checkpointId) {
		return { success: false, error: "No checkpoint stored for this message." };
	}
	const cp = findCheckpointForMessage(projectId, sessionId, target.checkpointId);
	if (!cp) {
		return {
			success: false,
			error: "Checkpoint expired — start a fresh chat to recover state.",
		};
	}

	// The rewound message goes too: its text goes back to the composer, and left
	// in the history unanswered, the next turn would carry it out again.
	const survived = session.messages.slice(0, messageIndex).map((m) => ({
		...m,
		toolCalls: m.toolCalls ? [...m.toolCalls] : undefined,
	}));
	session.messages = survived;
	// ponytail: a rewind that cuts back past the compaction boundary leaves a
	// summary standing for messages this lineage no longer has. Drop it and let
	// the next turn re-derive one, same reasoning as the checkpoints below.
	if (session.compaction && session.compaction.coveredCount > survived.length) {
		session.compaction = undefined;
	}
	dropCheckpointsFrom(projectId, sessionId, target.checkpointId);
	for (const message of session.messages) {
		if (
			message.checkpointId &&
			!findCheckpointForMessage(projectId, sessionId, message.checkpointId)
		) {
			message.checkpointId = null;
		}
	}
	persistProject(projectId);

	return {
		success: true,
		prompt: target.content,
		document: cp.document,
		messages: selectSession(projectId, sessionId)?.messages ?? [],
	};
}

// ponytail: renderer-initiated timeline operation. Reads the doc from disk,
// applies `op`, saves the result, and records a chat assistant message that
// summarises the change so the conversation history reflects the manual
// edit (axcut's `applyOperation` does the same).
//
// The renderer applies an optimistic copy to its local store before calling
// this; if the call fails we roll back to the previous document by re-reading
// the saved state, so the cache and disk stay aligned.
export interface TimelineOperationResult {
	document: AxcutDocument;
	summary: string;
}

export async function runTimelineOperation(
	projectId: string,
	sessionId: string,
	op: AxcutTimelineOperation,
	conversationMessage: string,
	documents: DocumentService,
): Promise<{ success: true; result: TimelineOperationResult } | { success: false; error: string }> {
	let session = getProjectSessions(projectId).get(sessionId);
	if (!session) {
		const summary = createSession(projectId);
		session = getProjectSessions(projectId).get(summary.id);
		if (!session) return { success: false, error: "Could not create session." };
	}

	let current: AxcutDocument;
	try {
		current = await documents.getProject(projectId);
	} catch (error) {
		return {
			success: false,
			error: error instanceof Error ? error.message : String(error),
		};
	}

	const applied = applyTimelineOperation(current, op);

	let saved: AxcutDocument;
	try {
		saved = await documents.saveProject(applied.document);
	} catch (error) {
		return {
			success: false,
			error: error instanceof Error ? error.message : String(error),
		};
	}

	if (conversationMessage.trim() && session) {
		const assistantMessage: AiEditionChatMessage = {
			id: `msg_${randomUUID()}`,
			role: "assistant",
			content: conversationMessage.trim(),
			createdAt: new Date().toISOString(),
		};
		session.messages.push(assistantMessage);
		persistProject(projectId);
	}

	return {
		success: true,
		result: {
			document: saved,
			summary: applied.summary,
		},
	};
}

// ponytail: port of axcut's compactSession — manual compaction from a button
// press. Returns the latest session snapshot + the inserted summary message
// id, so the renderer can highlight it.
export async function compactSessionNow(
	projectId: string,
	sessionId: string,
	llmConfig: LlmConfigStore,
): Promise<{ summaryMessageId: string | null; summary: string; session: ChatSession } | null> {
	const session = getProjectSessions(projectId).get(sessionId);
	if (!session) return null;
	const config = llmConfig.getConfig();
	if (!config) return null;
	const def = PROVIDER_DEFINITIONS.find((d) => d.id === config.provider);
	if (!def) return null;
	const credential = llmConfig.getCredential(def.id, def.envKeys);
	const apiKey = credential?.value ?? "";

	// Pressing the button IS the decision — nothing here second-guesses it
	// against a budget. It only declines when there is genuinely nothing to
	// fold (fewer than 4 messages), which is the one refusal left.
	const plan = planCompaction(session);
	if (!plan) return null;

	const ok = await tryCompactSession({
		session,
		plan,
		apiKey,
		provider: config.provider,
		model: config.model,
		baseUrl: config.baseUrl,
		reasoningEffort: config.reasoningEffort,
		sessionId,
		throwOnError: true,
	});
	if (!ok) return null;
	persistProject(projectId);
	return {
		summaryMessageId: ok.summaryMessageId,
		summary: ok.summary,
		session: selectSession(projectId, sessionId) as ChatSession,
	};
}

// ponytail: port of axcut's getContextUsage. Returns the current session's
// token estimate + window budget so the renderer can fill the "% context"
// pill with real numbers (no probe — char-based heuristic matching the
// in-call compaction one).
export function getSessionContextUsage(
	projectId: string,
	sessionId: string,
	budgetTokens: number = DEFAULT_BUDGET_TOKENS,
): { usedTokens: number; budgetTokens: number; ratio: number; fillPercent: number } | null {
	const session = getProjectSessions(projectId).get(sessionId);
	if (!session) return null;
	// Measured on what the model is given, not on the transcript -- after a
	// compaction those differ, and the number that matters is the one that
	// fills the context window.
	//
	// `modelHistory`, NOT `modelMessages`: the model gets a 20-message window, so on
	// a 40-message session `modelMessages` reports double what is sent, and pressing
	// Compact halves the reported number while what actually reaches the provider
	// barely moves. That is the same class of wrong number this pill exists to avoid.
	const snap = budgetSnapshot(modelHistory(session), budgetTokens);
	const fillPercent = Math.min(100, Math.round(snap.ratio * 100));
	return {
		usedTokens: snap.usedTokens,
		budgetTokens: snap.budgetTokens,
		ratio: snap.ratio,
		fillPercent,
	};
}

// ponytail: when no document snapshot exists the agent has no edit surface.
// We still hand it an empty (schema-valid) document so the LangGraph thread
// can run, and the model simply won't call write tools against it.
function emptyDocumentForTextOnly(projectId: string): AxcutDocument {
	return createEmptyDocument({ title: "Untitled project", projectId });
}

// --- Compaction (P3.7) ---------------------------------------------------

export interface SessionBudgetSnapshot {
	usedTokens: number;
	budgetTokens: number;
	ratio: number;
	fillPercent: number;
}

export function getSessionBudget(
	projectId: string,
	sessionId: string,
	budgetTokens: number = DEFAULT_BUDGET_TOKENS,
): SessionBudgetSnapshot | null {
	const s = getProjectSessions(projectId).get(sessionId);
	if (!s) return null;
	// Same window the model is actually sent — see `getSessionContextUsage`.
	const snap = budgetSnapshot(modelHistory(s), budgetTokens);
	return {
		usedTokens: snap.usedTokens,
		budgetTokens: snap.budgetTokens,
		ratio: snap.ratio,
		fillPercent: Math.min(100, Math.round(snap.ratio * 100)),
	};
}

/**
 * Force a compaction on the given session. Returns the inserted "Earlier
 * context" message id, or `null` if there isn't enough history yet.
 */
export async function compactSession(
	projectId: string,
	sessionId: string,
	llmConfig: LlmConfigStore,
): Promise<{ summaryMessageId: string | null; summary: string } | null> {
	const session = getProjectSessions(projectId).get(sessionId);
	if (!session) return null;
	const config = llmConfig.getConfig();
	if (!config) return null;
	const def = PROVIDER_DEFINITIONS.find((d) => d.id === config.provider);
	const credential = def ? llmConfig.getCredential(def.id, def.envKeys) : null;
	const apiKey = credential?.value ?? "";

	const plan = planCompaction(session);
	if (!plan) return { summaryMessageId: null, summary: "" };

	const ok = await tryCompactSession({
		session,
		plan,
		apiKey,
		provider: config.provider,
		model: config.model,
		baseUrl: config.baseUrl,
		reasoningEffort: config.reasoningEffort,
		sessionId,
	});
	if (ok) persistProject(projectId);
	return ok;
}

interface CompactionPlan {
	/** What the model currently gets — the input compaction shortens. */
	payload: AiEditionChatMessage[];
	/** Boundary inside `payload`. */
	splitIndex: number;
	/** The same boundary expressed as a count of transcript messages. */
	coveredCount: number;
}

/**
 * Where a compaction would cut, measured against the payload rather than the
 * transcript — compaction never rewrites the transcript, so the split index
 * has to be an index into the list it will actually be applied to.
 *
 * A second compaction folds the previous summary into the new one: it sits at
 * `payload[0]`, so it is part of the prefix being summarized.
 */
function planCompaction(session: ChatSession): CompactionPlan | null {
	const payload = modelMessages(session);
	const splitIndex = compactionSplitIndex(payload);
	if (splitIndex === null || splitIndex <= 0) return null;
	// Payload index → transcript index. With a summary in front, payload[i]
	// is transcript message `coveredCount + i - 1`.
	const offset = session.compaction ? session.compaction.coveredCount - 1 : 0;
	return { payload, splitIndex, coveredCount: splitIndex + offset };
}

/**
 * Summarize the older half of the model payload and record the boundary on the
 * session. The transcript is left alone — `session.messages` is what the
 * renderer shows, and compaction is a fact about the model's input.
 */
async function tryCompactSession(opts: {
	session: ChatSession;
	plan: CompactionPlan;
	apiKey: string;
	provider: string;
	model: string;
	baseUrl?: string;
	reasoningEffort?: string;
	sessionId?: string;
	throwOnError?: boolean;
}): Promise<{ summaryMessageId: string | null; summary: string } | null> {
	const { session, plan, apiKey, provider, model, baseUrl, reasoningEffort, sessionId } = opts;
	const oldMessages = plan.payload.slice(0, plan.splitIndex);
	if (oldMessages.length === 0) return null;

	const prompt = buildCompactionPrompt(oldMessages);
	let summary = "";
	try {
		const { createOpenScreenChatModel, messageContentToText } = await import(
			"./deep-agent/chat-model"
		);
		const chatModel = await createOpenScreenChatModel({
			provider,
			model,
			apiKey,
			baseUrl,
			reasoningEffort,
			sessionId,
		});
		const result = await chatModel.invoke([
			new SystemMessage(COMPACTION_SYSTEM_PROMPT),
			new HumanMessage(prompt),
		]);
		summary = messageContentToText(result.content);
		if (!summary) {
			return null;
		}
	} catch (error) {
		// A button press must reach the renderer's failure toast; `null` means
		// there was not enough history, not that the provider could not be reached.
		if (opts.throwOnError) throw error;
		// ponytail: a failed summarize must not break the chat turn — leave
		// the session as-is and let the next turn try again.
		return null;
	}

	const compacted = applyCompaction(
		plan.payload,
		plan.splitIndex,
		summary,
		new Date().toISOString(),
	);
	const summaryMessage = compacted[0];
	if (!summaryMessage) return null;
	if (!compactionReducesHistory(plan.payload, compacted)) {
		// The model handed back a summary at least as long as the messages it
		// replaced: adopting it would grow the payload. Refuse it and leave the
		// session alone. (There is no "stop trying" flag any more — nothing
		// retries on its own, so the only next attempt is another button press,
		// which is the user asking again knowingly.)
		return null;
	}
	session.compaction = { summary: summaryMessage, coveredCount: plan.coveredCount };
	return {
		summaryMessageId: summaryMessage.id,
		summary,
	};
}
