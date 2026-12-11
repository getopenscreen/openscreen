import fs from "node:fs/promises";
import path from "node:path";
import { documentSchema } from "../../../src/lib/ai-edition/schema";
import type {
	AiEditionAssetResult,
	AiEditionAudioConfigMutationResult,
	AiEditionAudioConfigPatch,
	AiEditionAudioConnectionTestResult,
	AiEditionAudioSnapshot,
	AiEditionAudioVoicesResult,
	AiEditionCaptionTranslateResult,
	AiEditionChatBudget,
	AiEditionChatCompactResult,
	AiEditionChatMessage,
	AiEditionChatResult,
	AiEditionChatRewindResult,
	AiEditionChatSession,
	AiEditionChatSessionSummary,
	AiEditionDeleteResult,
	AiEditionDocumentResult,
	AiEditionHeygenAvatarsResult,
	AiEditionHeygenGeneratePayload,
	AiEditionHeygenGenerateResult,
	AiEditionLlmConfig,
	AiEditionLlmDisconnectResult,
	AiEditionLlmSnapshot,
	AiEditionLocalTtsModelMutationResult,
	AiEditionLocalTtsModelsResult,
	AiEditionMcpStatus,
	AiEditionProjectRecordingsResult,
	AiEditionProjectSummary,
	AiEditionRecordingsDeleteResult,
	AiEditionRecordingsDisposal,
	AiEditionRecordingsListResult,
	AiEditionTtsSynthesizePayload,
	AiEditionTtsSynthesizeResult,
} from "../../../src/native/contracts";
import type { AudioConfigStore } from "../../ai-edition/audio-config-store";
import {
	type AudioProviderId,
	CLOUD_AUDIO_PROVIDER_IDS,
	type CloudAudioProviderId,
	getAudioProviderDefinition,
	isCloudAudioProviderId,
	isLocalTtsProviderId,
	type LocalTtsProviderId,
} from "../../ai-edition/audio-provider-registry";
import {
	type CaptionTranslateSegment,
	translateCaptionSegments,
} from "../../ai-edition/caption-translate";
import type { ChatEventSink } from "../../ai-edition/chat-service";
import type { DocumentService } from "../../ai-edition/document-service";
import type { LlmConfigStore, LlmCredential } from "../../ai-edition/llm-config-store";
import {
	listAnthropicModels,
	listGoogleModels,
	listMistralModels,
	listOpenAiCompatibleModels,
	listOpenRouterModels,
	probeMiniMaxModels,
} from "../../ai-edition/llm-provider-auth";
import {
	findProjectRecordings,
	listRecordings,
	openProjectRecordingKeys,
	type RecordingSet,
	removeRecordingSets,
	resolveRecordingIds,
} from "../../ai-edition/project-recordings";
import { PROVIDER_DEFINITIONS } from "../../ai-edition/provider-registry";
import {
	getLocalTtsModelStatus,
	listElevenLabsVoices,
	listGeminiVoices,
	listHeyGenAvatars,
	listHeyGenVoices,
	listLocalTtsVoices,
	testElevenLabsConnection,
	testGeminiTtsConnection,
	testHeyGenConnection,
} from "../../ai-edition/tts-providers";
import type { McpController } from "../../mcp/mcp-controller";
import { synthesizeHeyGenAvatar } from "../../media/heygenService";
import { forgetMediaLinks } from "../../media/mediaLinksRegistry";
import {
	ensureLocalTtsModel,
	listLocalTtsModels,
	removeLocalTtsModel,
} from "../../media/ttsModelManager";
import { synthesizeTts } from "../../media/ttsService";

async function fileExists(filePath: string): Promise<boolean> {
	return fs.access(filePath).then(
		() => true,
		() => false,
	);
}

export interface AiEditionServiceOptions {
	documents: DocumentService;
	deleteChatHistory?: (projectId: string) => Promise<void>;
	/**
	 * A factory, not an instance: building `LlmConfigStore` does two sync
	 * readFileSync plus a `safeStorage` decrypt, and on macOS that decrypt is
	 * backed by a Keychain item — so resolving it while wiring the bridge made
	 * every app launch prompt for Keychain access, including for users who never
	 * open the AI layer. The caller memoises, so this still yields one instance.
	 * Nothing here may call it at construction time; every use sits behind a
	 * method the renderer has to invoke first.
	 */
	llmConfig: () => LlmConfigStore;
	/** Lazily resolves the non-secret audio/TTS/avatar configuration store. */
	audioConfig?: () => AudioConfigStore;
	/** Root userData path used to inspect installed local sherpa-onnx TTS models. */
	userDataPath?: () => string;
	runChat: (
		projectId: string,
		sessionId: string,
		message: string,
		document?: unknown,
		sink?: ChatEventSink,
		signal?: AbortSignal,
	) => Promise<AiEditionChatResult>;
	rewindToMessage: (
		projectId: string,
		sessionId: string,
		messageId: string,
	) =>
		| {
				success: true;
				prompt: string;
				document: unknown;
				messages: AiEditionChatMessage[];
		  }
		| { success: false; error: string };
	compactNow: (projectId: string, sessionId: string) => Promise<AiEditionChatCompactResult | null>;
	getContextUsage: (
		projectId: string,
		sessionId: string,
	) => { usedTokens: number; budgetTokens: number; ratio: number; fillPercent: number } | null;
	// ponytail: legacy per-batch undo retired in favor of per-message rewind.
	// Kept on the surface for IPC compatibility; always returns success=false.
	undoLastToolBatch: (projectId: string, sessionId: string) => AiEditionChatResult;
	listSessions: (projectId: string) => AiEditionChatSessionSummary[];
	createSession: (projectId: string, title?: string) => AiEditionChatSessionSummary;
	selectSession: (projectId: string, sessionId: string) => AiEditionChatSession | null;
	renameSession: (
		projectId: string,
		sessionId: string,
		title: string,
	) => AiEditionChatSessionSummary | null;
	deleteSession: (projectId: string, sessionId: string) => boolean;
	/** The local MCP server. Absent where no server is wired (tests, headless CLI). */
	mcp?: McpController;
	/** OpenScreen's recordings folders. Absent: a project's recordings are always kept. */
	recordings?: {
		dirs: () => string[];
		/** Where `media-links.registry.json` lives. */
		registryDir: () => string;
		trashItem: (filePath: string) => Promise<void>;
	};
}

export class AiEditionService {
	constructor(private readonly options: AiEditionServiceOptions) {}

	private llmConfigInstance: LlmConfigStore | null = null;
	private audioConfigInstance: AudioConfigStore | null = null;

	/**
	 * Resolves the store on first use, then holds it — `llmGetSnapshot` alone
	 * reads it once per provider definition. See `AiEditionServiceOptions.llmConfig`.
	 */
	private get llmConfig(): LlmConfigStore {
		if (!this.llmConfigInstance) {
			this.llmConfigInstance = this.options.llmConfig();
		}
		return this.llmConfigInstance;
	}

	private get audioConfig(): AudioConfigStore {
		if (!this.audioConfigInstance) {
			if (!this.options.audioConfig) {
				throw new Error("Audio configuration store is not configured.");
			}
			this.audioConfigInstance = this.options.audioConfig();
		}
		return this.audioConfigInstance;
	}

	async listProjects(): Promise<AiEditionProjectSummary[]> {
		return this.options.documents.listProjects();
	}

	async get(projectId: string): Promise<AiEditionDocumentResult> {
		try {
			const document = await this.options.documents.getProject(projectId);
			return { success: true, document };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async create(title?: string): Promise<AiEditionDocumentResult> {
		try {
			const document = await this.options.documents.createProject(title ?? "");
			return { success: true, document };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async save(document: unknown): Promise<AiEditionDocumentResult> {
		try {
			const parsed = documentSchema.parse(document);
			const saved = await this.options.documents.saveProject(parsed);
			return { success: true, document: saved };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async projectRecordings(projectId: string): Promise<AiEditionProjectRecordingsResult> {
		const recordings = this.options.recordings;
		if (!recordings) return { success: true, count: 0, sizeBytes: 0, keptFor: [], unreadable: 0 };
		try {
			const { owned, keptFor, unreadable } = await findProjectRecordings(
				projectId,
				await this.options.documents.readAllProjectsReport(),
				recordings.dirs(),
			);
			return {
				success: true,
				count: owned.length,
				sizeBytes: owned.reduce((sum, set) => sum + set.sizeBytes, 0),
				keptFor,
				unreadable,
			};
		} catch (error) {
			return {
				success: false,
				count: 0,
				sizeBytes: 0,
				keptFor: [],
				unreadable: 0,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	/** `openDocument` is the editor's live document, unsaved edits included. */
	async listRecordings(openDocument: unknown = null): Promise<AiEditionRecordingsListResult> {
		const recordings = this.options.recordings;
		if (!recordings) return { success: true, recordings: [], unreadable: 0 };
		try {
			const open = openDocument == null ? null : documentSchema.parse(openDocument);
			const { takes, unreadable } = await listRecordings(
				await this.options.documents.readAllProjectsReport(),
				recordings.dirs(),
				open,
			);
			return { success: true, recordings: takes, unreadable };
		} catch (error) {
			return {
				success: false,
				recordings: [],
				unreadable: 0,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	/**
	 * Deletes takes whether or not a saved project uses them: the dialog asked the user first.
	 * The open project's takes are refused, the whole request with them: the preview holds them.
	 */
	async deleteRecordings(
		ids: string[],
		disposal: Exclude<AiEditionRecordingsDisposal, "keep">,
		openDocument: unknown = null,
	): Promise<AiEditionRecordingsDeleteResult> {
		const recordings = this.options.recordings;
		if (!recordings) return { success: false, error: "No recordings folder" };
		let sets: Awaited<ReturnType<typeof resolveRecordingIds>> = [];
		let refused = false;
		try {
			const open = openDocument == null ? null : documentSchema.parse(openDocument);
			const locked = await openProjectRecordingKeys(
				open,
				(await this.options.documents.readAllProjectsReport()).documents,
				recordings.dirs(),
			);
			sets = await resolveRecordingIds(ids, recordings.dirs(), locked);
			for (const set of sets) {
				// The editor may have opened another project since the request started: its takes
				// stay, so the check runs again right before each removal.
				refused = true;
				await this.refuseIfNowOpen(set, open?.project.id ?? null, recordings.dirs());
				refused = false;
				await removeRecordingSets([set], disposal, recordings.trashItem);
			}
		} catch (error) {
			return {
				success: false,
				trashFailed: disposal === "trash" && sets.length > 0 && !refused,
				error: error instanceof Error ? error.message : String(error),
			};
		} finally {
			// Forget only what is gone: a failed delete leaves files whose links still matter.
			const gone: string[] = [];
			for (const file of sets.flatMap((set) => set.files)) {
				if (!(await fileExists(file))) gone.push(file);
			}
			await forgetMediaLinks(recordings.registryDir(), gone).catch((error) =>
				console.warn("[ai-edition] could not update media links:", error),
			);
		}
		return { success: true };
	}

	/** Throws when the project open in the editor now, if not `startedWith`, uses `set`. */
	private async refuseIfNowOpen(
		set: RecordingSet,
		startedWith: string | null,
		dirs: string[],
	): Promise<void> {
		const openId = await this.options.documents.projectOpenInEditor();
		if (openId === null || openId === startedWith) return;
		// A project the editor holds but that cannot be read may use any take: refuse.
		const now = await this.options.documents.getProject(openId);
		const locked = await openProjectRecordingKeys(now, [], dirs);
		await resolveRecordingIds([path.join(set.dir, set.stem)], dirs, locked);
	}

	async deleteProject(
		projectId: string,
		disposal: AiEditionRecordingsDisposal = "keep",
	): Promise<AiEditionDeleteResult> {
		const recordings = this.options.recordings;
		// The recordings go before the project: a project whose files could not be removed is
		// kept, so the user can retry, instead of leaving takes that nothing points at any more.
		if (disposal !== "keep" && recordings) {
			let removing = false;
			try {
				const { owned, unreadable } = await findProjectRecordings(
					projectId,
					await this.options.documents.readAllProjectsReport(),
					recordings.dirs(),
				);
				// A project file broke since the dialog asked: deleting the project alone would
				// quietly drop the recordings the user chose to remove, so delete nothing.
				if (unreadable > 0) {
					return {
						success: false,
						error: `${unreadable} project file(s) could not be read, so recordings they may use were not deleted`,
					};
				}
				// The project file is moved aside before any recording goes, so a project that
				// cannot be deleted never ends up pointing at recordings that are gone.
				await this.options.documents.deleteProjectAfter(projectId, async () => {
					removing = true;
					await removeRecordingSets(owned, disposal, recordings.trashItem);
					removing = false;
				});
				await forgetMediaLinks(
					recordings.registryDir(),
					owned.flatMap((set) => set.files),
				).catch((error) => console.warn("[ai-edition] could not update media links:", error));
			} catch (error) {
				return {
					success: false,
					// Only the Trash refusing earns the offer to delete permanently, not a failed scan.
					trashFailed: removing && disposal === "trash",
					error: error instanceof Error ? error.message : String(error),
				};
			}
		} else {
			try {
				await this.options.documents.deleteProject(projectId);
			} catch (error) {
				return {
					success: false,
					error: error instanceof Error ? error.message : String(error),
				};
			}
		}
		try {
			await this.options.deleteChatHistory?.(projectId);
		} catch (error) {
			// The project is already gone: a chat file left behind is orphaned data,
			// not a failed delete.
			console.warn(`[ai-edition] could not remove chat history for ${projectId}:`, error);
		}
		return { success: true };
	}

	async addAsset(
		projectId: string,
		path: string,
		label?: string,
		kind?: "video" | "audio",
		hasSystemAudio?: boolean,
	): Promise<AiEditionAssetResult> {
		const document = await this.options.documents.addAsset(projectId, {
			path,
			label,
			kind,
			...(hasSystemAudio ? { hasSystemAudio } : {}),
		});
		// The just-added asset is always the last one; primaryAssetId is only a
		// fallback for the video case and would point at the wrong asset for an
		// audio import (which never claims primary), so prefer the tail.
		const assetId = document.assets.at(-1)?.id ?? document.project.primaryAssetId ?? "";
		return { assetId, document };
	}

	async removeAsset(projectId: string, assetId: string): Promise<AiEditionAssetResult> {
		const document = await this.options.documents.removeAsset(projectId, assetId);
		return { assetId, document };
	}

	async llmGetSnapshot(): Promise<AiEditionLlmSnapshot> {
		const config = this.llmConfig.getConfig();
		const credentialSummary: AiEditionLlmSnapshot["credentialSummary"] = [];
		const connectedProviders: string[] = [];
		for (const def of PROVIDER_DEFINITIONS) {
			const resolved = this.llmConfig.getCredential(def.id, def.envKeys);
			const connected = Boolean(resolved);
			if (connected) connectedProviders.push(def.id);
			credentialSummary.push({
				providerId: def.id,
				connected,
				authKind: def.authKind,
				credentialKind: resolved ? resolved.entry.kind : null,
			});
		}
		return {
			config,
			connectedProviders,
			availableProviders: PROVIDER_DEFINITIONS.map((d) => ({
				id: d.id,
				label: d.label,
				authKind: d.authKind,
			})),
			credentialSummary,
		};
	}

	async llmSetConfig(config: AiEditionLlmConfig): Promise<AiEditionDocumentResult> {
		try {
			await this.llmConfig.setConfig(config);
			return { success: true };
		} catch (error) {
			return { success: false, error: error instanceof Error ? error.message : String(error) };
		}
	}

	async llmSetApiKey(providerId: string, apiKey: string): Promise<AiEditionDocumentResult> {
		try {
			const entry: LlmCredential = { kind: "api-key", apiKey };
			await this.llmConfig.setCredential(providerId, entry);
			return { success: true };
		} catch (error) {
			return { success: false, error: error instanceof Error ? error.message : String(error) };
		}
	}

	async llmRemoveApiKey(providerId: string): Promise<AiEditionDocumentResult> {
		try {
			await this.llmConfig.removeCredential(providerId);
			return { success: true };
		} catch (error) {
			return { success: false, error: error instanceof Error ? error.message : String(error) };
		}
	}

	async llmDisconnect(providerId: string): Promise<AiEditionLlmDisconnectResult> {
		await this.llmConfig.removeCredential(providerId);
		const active = this.llmConfig.getConfig();
		if (active?.provider === providerId) {
			await this.llmConfig.setConfig({
				provider: "",
				model: "",
			});
		}
		return { success: true, snapshot: await this.llmGetSnapshot() };
	}

	async llmListProviderModels(providerId: string): Promise<{ models: string[]; error?: string }> {
		try {
			const def = PROVIDER_DEFINITIONS.find((d) => d.id === providerId);
			if (!def) return { models: [], error: `Unknown provider ${providerId}` };
			const cred = this.llmConfig.getCredential(providerId, def.envKeys);
			if (!cred) return { models: [], error: "Not connected" };
			const config = this.llmConfig.getConfig();
			const baseUrl = (config?.provider === providerId ? config.baseUrl : undefined) ?? def.baseUrl;

			if (providerId === "anthropic") {
				return { models: await listAnthropicModels(cred.value) };
			}
			if (providerId === "google") {
				return { models: await listGoogleModels(cred.value) };
			}
			if (providerId === "mistral") {
				return { models: await listMistralModels(cred.value) };
			}
			if (providerId === "openrouter") {
				return { models: await listOpenRouterModels() };
			}
			if (providerId === "minimax" || providerId === "minimax-token-plan") {
				return { models: await probeMiniMaxModels(cred.value, baseUrl) };
			}
			if (providerId === "openai" || providerId === "openai-compatible") {
				if (!baseUrl) return { models: [], error: "Missing base URL" };
				return { models: await listOpenAiCompatibleModels(baseUrl, cred.value) };
			}
			return { models: [], error: `Provider ${providerId} does not expose a dynamic model list` };
		} catch (error) {
			return { models: [], error: error instanceof Error ? error.message : String(error) };
		}
	}

	private resolveAudioApiKey(providerId: CloudAudioProviderId): string | null {
		const def = getAudioProviderDefinition(providerId);
		if (!def) return null;
		return this.llmConfig.getApiKey(providerId, [...def.envKeys]);
	}

	async audioGetSnapshot(): Promise<AiEditionAudioSnapshot> {
		const config = this.audioConfig.getConfig();
		const connectedProviders: CloudAudioProviderId[] = [];
		const providerSummary = CLOUD_AUDIO_PROVIDER_IDS.map((providerId) => {
			const def = getAudioProviderDefinition(providerId);
			const connected = Boolean(def && this.llmConfig.hasCredential(providerId, [...def.envKeys]));
			if (connected) connectedProviders.push(providerId);
			return {
				providerId,
				connected,
				sharedWithLlm: providerId === "google",
			};
		});
		const dataDir = this.options.userDataPath?.() ?? "";
		const localModels = [
			getLocalTtsModelStatus(dataDir, "kokoro", config.localKokoroModelId),
			getLocalTtsModelStatus(dataDir, "piper", config.localPiperModelId),
		];
		return {
			config,
			connectedProviders,
			providerSummary,
			localModels,
		};
	}

	async audioSetConfig(
		patch: AiEditionAudioConfigPatch,
	): Promise<AiEditionAudioConfigMutationResult> {
		try {
			await this.audioConfig.setConfig(patch);
			return { success: true, snapshot: await this.audioGetSnapshot() };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioSetApiKey(
		providerId: CloudAudioProviderId,
		apiKey: string,
	): Promise<AiEditionAudioConfigMutationResult> {
		if (!isCloudAudioProviderId(providerId)) {
			return { success: false, error: `Unknown audio provider ${providerId}` };
		}
		try {
			await this.llmConfig.setCredential(providerId, { kind: "api-key", apiKey });
			return { success: true, snapshot: await this.audioGetSnapshot() };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioRemoveApiKey(
		providerId: CloudAudioProviderId,
	): Promise<AiEditionAudioConfigMutationResult> {
		if (!isCloudAudioProviderId(providerId)) {
			return { success: false, error: `Unknown audio provider ${providerId}` };
		}
		try {
			await this.llmConfig.removeCredential(providerId);
			if (
				providerId === "elevenlabs" &&
				this.audioConfig.getConfig().voiceEnhancementBackend === "elevenlabs-isolation"
			) {
				await this.audioConfig.setConfig({ voiceEnhancementBackend: "local" });
			}
			return { success: true, snapshot: await this.audioGetSnapshot() };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioTestConnection(
		providerId: AudioProviderId,
	): Promise<AiEditionAudioConnectionTestResult> {
		if (isLocalTtsProviderId(providerId)) {
			const config = this.audioConfig.getConfig();
			const modelId =
				providerId === "kokoro" ? config.localKokoroModelId : config.localPiperModelId;
			const status = getLocalTtsModelStatus(
				this.options.userDataPath?.() ?? "",
				providerId,
				modelId,
			);
			return {
				ok: true,
				providerId,
				detail: status.installed
					? `Model ${status.modelId} installed locally`
					: `Model ${status.modelId} ready to download (~${status.sizeMb} MB)`,
			};
		}
		if (!isCloudAudioProviderId(providerId)) {
			return { ok: false, providerId, error: `Unknown audio provider ${providerId}` };
		}
		const apiKey = this.resolveAudioApiKey(providerId);
		if (!apiKey) {
			return { ok: false, providerId, error: "Not connected" };
		}
		if (providerId === "google") return testGeminiTtsConnection(apiKey);
		if (providerId === "elevenlabs") return testElevenLabsConnection(apiKey);
		return testHeyGenConnection(apiKey);
	}

	async audioListVoices(
		providerId: AudioProviderId,
		modelId?: string,
	): Promise<AiEditionAudioVoicesResult> {
		try {
			if (isLocalTtsProviderId(providerId)) {
				const config = this.audioConfig.getConfig();
				const resolvedModelId =
					modelId ||
					(providerId === "kokoro" ? config.localKokoroModelId : config.localPiperModelId);
				return { voices: listLocalTtsVoices(providerId, resolvedModelId) };
			}
			if (!isCloudAudioProviderId(providerId)) {
				return { voices: [], error: `Unknown audio provider ${providerId}` };
			}
			const apiKey = this.resolveAudioApiKey(providerId);
			if (!apiKey) {
				return { voices: [], error: "Not connected" };
			}
			if (providerId === "google") {
				return { voices: await listGeminiVoices(apiKey) };
			}
			if (providerId === "elevenlabs") {
				return { voices: await listElevenLabsVoices(apiKey) };
			}
			return { voices: await listHeyGenVoices(apiKey) };
		} catch (error) {
			return {
				voices: [],
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioListHeygenAvatars(): Promise<AiEditionHeygenAvatarsResult> {
		try {
			const apiKey = this.resolveAudioApiKey("heygen");
			if (!apiKey) {
				return { avatars: [], error: "Not connected" };
			}
			return { avatars: await listHeyGenAvatars(apiKey) };
		} catch (error) {
			return {
				avatars: [],
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioListLocalTtsModels(): Promise<AiEditionLocalTtsModelsResult> {
		const dataDir = this.options.userDataPath?.() ?? "";
		return { models: listLocalTtsModels(dataDir) };
	}

	async audioDownloadLocalTtsModel(
		providerId: LocalTtsProviderId,
		modelId?: string,
	): Promise<AiEditionLocalTtsModelMutationResult> {
		if (!isLocalTtsProviderId(providerId)) {
			return { success: false, error: `Unknown local TTS provider ${providerId}` };
		}
		const dataDir = this.options.userDataPath?.();
		if (!dataDir) {
			return { success: false, error: "User data directory is unavailable." };
		}
		try {
			await ensureLocalTtsModel({ userDataPath: dataDir, providerId, modelId });
			return { success: true, snapshot: await this.audioGetSnapshot() };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioRemoveLocalTtsModel(
		providerId: LocalTtsProviderId,
		modelId?: string,
	): Promise<AiEditionLocalTtsModelMutationResult> {
		if (!isLocalTtsProviderId(providerId)) {
			return { success: false, error: `Unknown local TTS provider ${providerId}` };
		}
		const dataDir = this.options.userDataPath?.();
		if (!dataDir) {
			return { success: false, error: "User data directory is unavailable." };
		}
		try {
			await removeLocalTtsModel(dataDir, providerId, modelId);
			return { success: true, snapshot: await this.audioGetSnapshot() };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioSynthesizeTts(
		payload: AiEditionTtsSynthesizePayload,
	): Promise<AiEditionTtsSynthesizeResult> {
		const config = this.audioConfig.getConfig();
		const providerId = payload.providerId ?? config.ttsProvider;
		const model =
			payload.model ??
			(providerId === config.ttsProvider
				? config.ttsModel
				: providerId === "kokoro"
					? config.localKokoroModelId
					: providerId === "piper"
						? config.localPiperModelId
						: getAudioProviderDefinition(providerId)?.defaultModel);
		const voiceId =
			payload.voiceId ??
			(providerId === config.ttsProvider
				? config.ttsVoiceId
				: getAudioProviderDefinition(providerId)?.defaultVoiceId);
		const apiKey = isCloudAudioProviderId(providerId) ? this.resolveAudioApiKey(providerId) : null;
		try {
			const res = await synthesizeTts({
				text: payload.text,
				providerId,
				model,
				voiceId,
				style: payload.style,
				speed: payload.speed,
				apiKey,
				userDataPath: this.options.userDataPath?.(),
				hostAssetPath: payload.hostAssetPath,
				autoDownloadLocalModel: payload.autoDownloadLocalModel,
			});
			return { success: true, ...res };
		} catch (error) {
			return {
				success: false,
				providerId,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	async audioGenerateHeygenAvatar(
		payload: AiEditionHeygenGeneratePayload,
	): Promise<AiEditionHeygenGenerateResult> {
		const config = this.audioConfig.getConfig();
		const apiKey = this.resolveAudioApiKey("heygen");
		try {
			const res = await synthesizeHeyGenAvatar({
				avatarId: payload.avatarId || config.heygen.avatarId,
				voiceId: payload.voiceId ?? config.heygen.voiceId,
				aspectRatio: payload.aspectRatio ?? config.heygen.aspectRatio,
				script: payload.script,
				audioUrl: payload.audioUrl,
				apiKey,
				userDataPath: this.options.userDataPath?.(),
				hostAssetPath: payload.hostAssetPath,
			});
			return { success: true, ...res };
		} catch (error) {
			return {
				success: false,
				error: error instanceof Error ? error.message : String(error),
			};
		}
	}

	private get mcp(): McpController {
		if (!this.options.mcp) throw new Error("The MCP server is not available in this build.");
		return this.options.mcp;
	}

	mcpGetStatus(): Promise<AiEditionMcpStatus> {
		return this.mcp.getStatus();
	}

	mcpSetEnabled(enabled: boolean): Promise<AiEditionMcpStatus> {
		return this.mcp.setEnabled(enabled);
	}

	mcpSetPort(port: number): Promise<AiEditionMcpStatus> {
		return this.mcp.setPort(port);
	}

	mcpSetAllowEdits(allowEdits: boolean): Promise<AiEditionMcpStatus> {
		return this.mcp.setAllowEdits(allowEdits);
	}

	mcpRegenerateToken(): Promise<AiEditionMcpStatus> {
		return this.mcp.regenerateToken();
	}

	async chatRun(
		projectId: string,
		sessionId: string,
		message: string,
		document?: unknown,
		sink?: ChatEventSink,
		signal?: AbortSignal,
	): Promise<AiEditionChatResult> {
		return this.options.runChat(projectId, sessionId, message, document, sink, signal);
	}

	chatUndoLastBatch(_projectId: string, _sessionId: string): AiEditionChatResult {
		return { success: false, error: "Per-tool-batch undo retired in favor of per-message rewind." };
	}

	chatRewindToMessage(
		projectId: string,
		sessionId: string,
		messageId: string,
	): AiEditionChatRewindResult | { success: false; error: string } {
		return this.options.rewindToMessage(projectId, sessionId, messageId);
	}

	chatContextUsage(projectId: string, sessionId: string): AiEditionChatBudget | null {
		return this.options.getContextUsage(projectId, sessionId);
	}

	chatCompactNow(projectId: string, sessionId: string): Promise<AiEditionChatCompactResult | null> {
		return this.options.compactNow(projectId, sessionId);
	}

	chatListSessions(projectId: string): AiEditionChatSessionSummary[] {
		return this.options.listSessions(projectId);
	}

	chatCreateSession(projectId: string, title?: string): AiEditionChatSessionSummary {
		return this.options.createSession(projectId, title);
	}

	chatSelectSession(projectId: string, sessionId: string): AiEditionChatSession | null {
		return this.options.selectSession(projectId, sessionId);
	}

	chatRenameSession(
		projectId: string,
		sessionId: string,
		title: string,
	): AiEditionChatSessionSummary | null {
		return this.options.renameSession(projectId, sessionId, title);
	}

	chatDeleteSession(projectId: string, sessionId: string): { success: boolean } {
		return { success: this.options.deleteSession(projectId, sessionId) };
	}

	chatMessages(projectId: string, sessionId: string): AiEditionChatMessage[] {
		const session = this.options.selectSession(projectId, sessionId);
		return session?.messages ?? [];
	}

	chatBudget(projectId: string, sessionId: string): AiEditionChatBudget | null {
		const usage = this.options.getContextUsage(projectId, sessionId);
		if (!usage) return null;
		return {
			usedTokens: usage.usedTokens,
			budgetTokens: usage.budgetTokens,
			ratio: usage.ratio,
			fillPercent: usage.fillPercent,
		};
	}

	async chatCompact(
		projectId: string,
		sessionId: string,
	): Promise<AiEditionChatCompactResult | null> {
		const result = await this.options.compactNow(projectId, sessionId);
		if (!result) return null;
		return result;
	}

	/**
	 * Translate transcript segments for the caption layer, using whichever
	 * provider/model the chat is already configured with. Returns a plain
	 * `segmentId → text` map: the caller writes it into the document's caption
	 * translation layer, so nothing here can touch the transcript SSOT.
	 */
	async captionsTranslate(input: {
		segments: CaptionTranslateSegment[];
		targetLanguage: string;
		sourceLanguage?: string;
	}): Promise<AiEditionCaptionTranslateResult> {
		const config = this.llmConfig.getConfig();
		if (!config) {
			return {
				success: false,
				segments: {},
				error: "No AI provider is configured. Connect one in the agent settings first.",
			};
		}
		const def = PROVIDER_DEFINITIONS.find((d) => d.id === config.provider);
		const credential = def ? this.llmConfig.getCredential(def.id, def.envKeys) : null;
		const result = await translateCaptionSegments({
			segments: input.segments,
			targetLanguage: input.targetLanguage,
			sourceLanguage: input.sourceLanguage,
			provider: config.provider,
			model: config.model,
			apiKey: credential?.value ?? "",
			baseUrl: config.baseUrl,
			reasoningEffort: config.reasoningEffort,
		});
		return { ...result, model: config.model };
	}
}
