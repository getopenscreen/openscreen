// Voice Studio enhancement, multi-provider TTS, and HeyGen Avatar MCP tools.
//
// Exposed over both the in-app HTTP MCP server and `openscreen mcp` (stdio + app-channel).
// Never returns raw API keys: credentials remain inside the main-process vault and are only
// queried via typed backend synthesis/listing services.

import { z } from "zod";
import {
	patchAudioTrack,
	placeAudioTrackInDocument,
} from "../../src/lib/ai-edition/document/audioTracks";
import { createId } from "../../src/lib/ai-edition/document/ids";
import { hostAsset } from "../../src/lib/ai-edition/document/insertion";
import { resequenceClips } from "../../src/lib/ai-edition/document/timeline";
import { insertDocumentWord } from "../../src/lib/ai-edition/document/transcript";
import {
	type AxcutAsset,
	type AxcutClip,
	type AxcutDocument,
	createAudioTrack,
} from "../../src/lib/ai-edition/schema";
import type { VoiceTreatmentMode } from "../../src/lib/ai-edition/voiceTreatment";
import type {
	AiEditionAudioSnapshot,
	AiEditionAudioVoicesResult,
	AiEditionHeygenAvatarsResult,
	AiEditionHeygenGeneratePayload,
	AiEditionHeygenGenerateResult,
	AiEditionTtsSynthesizePayload,
	AiEditionTtsSynthesizeResult,
} from "../../src/native/contracts";
import type { AgentToolExecution } from "../ai-edition/agent-tools";
import type { AudioConfigStore } from "../ai-edition/audio-config-store";
import {
	AUDIO_PROVIDER_IDS,
	type AudioProviderId,
	CLOUD_AUDIO_PROVIDER_IDS,
	type CloudAudioProviderId,
	getAudioProviderDefinition,
	isCloudAudioProviderId,
	isLocalTtsProviderId,
} from "../ai-edition/audio-provider-registry";
import type { LlmConfigStore } from "../ai-edition/llm-config-store";
import {
	getLocalTtsModelStatus,
	listElevenLabsVoices,
	listGeminiVoices,
	listHeyGenAvatars,
	listHeyGenVoices,
	listLocalTtsVoices,
} from "../ai-edition/tts-providers";
import { synthesizeHeyGenAvatar } from "../media/heygenService";
import { synthesizeTts } from "../media/ttsService";
import {
	type ElevenLabsIsolateFn,
	availableVoiceTreatments as getAvailableVoiceTreatments,
	processVoiceTreatment,
} from "../media/voiceTreatment";

export const LIST_VOICE_PROVIDERS_TOOL = "listVoiceProviders";
export const ENHANCE_VOICE_TOOL = "enhanceVoice";
export const GENERATE_SPEECH_TOOL = "generateSpeech";

export const VOICE_EDIT_TOOLS: ReadonlySet<string> = new Set([
	ENHANCE_VOICE_TOOL,
	GENERATE_SPEECH_TOOL,
]);

export const listVoiceProvidersArgs = z.object({
	provider: z
		.enum(AUDIO_PROVIDER_IDS)
		.optional()
		.describe(
			"Optional provider id to inspect voices/avatars for (google, elevenlabs, kokoro, piper, heygen).",
		),
	language: z
		.string()
		.optional()
		.describe("Optional BCP-47 language filter (for example en, fr, es, ja)."),
	search: z
		.string()
		.optional()
		.describe("Optional case-insensitive filter across voice/avatar names, ids, and accents."),
});

export const enhanceVoiceArgs = z.object({
	assetId: z
		.string()
		.min(1)
		.optional()
		.describe("Video or voiceover asset id to enhance. Defaults to the primary recording asset."),
	mode: z
		.enum(["fast", "quality", "enhance", "elevenlabs-isolation", "original"])
		.describe(
			"Voice treatment mode: local ('fast', 'quality', 'enhance'), cloud ('elevenlabs-isolation'), or 'original' to remove treatment.",
		),
	confirmMixedAudio: z
		.boolean()
		.optional()
		.describe(
			"Required for video assets: confirms the recording's audio stream is voice-only before applying treatment.",
		),
	confirmCloudUpload: z
		.boolean()
		.optional()
		.describe(
			"Required when mode is 'elevenlabs-isolation': confirms uploading the voice track to ElevenLabs Audio Isolation.",
		),
});

export const generateSpeechArgs = z.object({
	text: z.string().min(1).describe("Exact words to synthesize."),
	mode: z
		.enum(["voiceover", "insert_at_word", "heygen_avatar"])
		.default("voiceover")
		.describe(
			"voiceover: place a synthesized audio track on the voiceover lane; insert_at_word: insert spoken clip beside a transcript word; heygen_avatar: generate a talking-head avatar video clip.",
		),
	startSec: z
		.number()
		.nonnegative()
		.optional()
		.describe("Raw timeline position in seconds for voiceover tracks or standalone avatar clips."),
	anchorAssetId: z
		.string()
		.min(1)
		.optional()
		.describe("Asset id owning anchorWordId when mode is 'insert_at_word'."),
	anchorWordId: z
		.string()
		.min(1)
		.optional()
		.describe("Transcript word id to insert beside when mode is 'insert_at_word'."),
	side: z
		.enum(["before", "after"])
		.optional()
		.describe("Insert before or after anchorWordId (default 'after')."),
	provider: z
		.enum(AUDIO_PROVIDER_IDS)
		.optional()
		.describe(
			"Override TTS/avatar provider (google, elevenlabs, kokoro, piper, heygen). Defaults to Settings.",
		),
	model: z.string().min(1).optional().describe("Optional model id override."),
	voiceId: z
		.string()
		.min(1)
		.optional()
		.describe("Optional voice id override from listVoiceProviders."),
	avatarId: z
		.string()
		.min(1)
		.optional()
		.describe("Optional HeyGen avatar id override from listVoiceProviders."),
	visualMode: z
		.enum(["freeze-frame", "heygen-avatar"])
		.optional()
		.describe("Visual style for 'insert_at_word' clips (default 'freeze-frame')."),
	style: z.string().optional().describe("Optional speaking style cue (supported by Gemini TTS)."),
	gainDb: z.number().min(-60).max(12).optional().describe("Optional track gain in dB (-60 to 12)."),
	fadeInMs: z
		.number()
		.int()
		.min(0)
		.max(5000)
		.optional()
		.describe("Optional fade-in in ms (0-5000)."),
	fadeOutMs: z
		.number()
		.int()
		.min(0)
		.max(5000)
		.optional()
		.describe("Optional fade-out in ms (0-5000)."),
	muteRecording: z
		.boolean()
		.optional()
		.describe(
			"For 'voiceover': mute the underlying recording audio while this voiceover plays (#1732).",
		),
});

export interface VoiceMcpDeps {
	getSnapshot: () => Promise<AiEditionAudioSnapshot>;
	listVoices: (
		providerId: AudioProviderId,
		modelId?: string,
	) => Promise<AiEditionAudioVoicesResult>;
	listHeygenAvatars: () => Promise<AiEditionHeygenAvatarsResult>;
	availableVoiceTreatments: () => VoiceTreatmentMode[];
	enhanceVoice: (params: {
		sourcePath: string;
		mode: VoiceTreatmentMode;
		video: boolean;
		projectId: string;
	}) => Promise<{ path: string }>;
	synthesizeTts: (payload: AiEditionTtsSynthesizePayload) => Promise<AiEditionTtsSynthesizeResult>;
	generateHeygenAvatar: (
		payload: AiEditionHeygenGeneratePayload,
	) => Promise<AiEditionHeygenGenerateResult>;
	approveMedia?: (filePath: string) => void;
}

export function createVoiceMcpDeps(options: {
	getAudioConfig: () => AudioConfigStore;
	getLlmConfig: () => LlmConfigStore;
	userDataPath: () => string;
	voiceTreatmentOutputRoot: () => string;
	hasElevenLabsKey: () => boolean;
	isolateWithElevenLabs?: ElevenLabsIsolateFn;
	approveMedia?: (filePath: string) => void;
}): VoiceMcpDeps {
	const resolveApiKey = (providerId: CloudAudioProviderId): string | null => {
		const def = getAudioProviderDefinition(providerId);
		if (!def) return null;
		return options.getLlmConfig().getApiKey(providerId, [...def.envKeys]);
	};

	const getSnapshot = async (): Promise<AiEditionAudioSnapshot> => {
		const config = options.getAudioConfig().getConfig();
		const llm = options.getLlmConfig();
		const connectedProviders: CloudAudioProviderId[] = [];
		const providerSummary = CLOUD_AUDIO_PROVIDER_IDS.map((providerId) => {
			const def = getAudioProviderDefinition(providerId);
			const connected = Boolean(def && llm.hasCredential(providerId, [...def.envKeys]));
			if (connected) connectedProviders.push(providerId);
			return {
				providerId,
				connected,
				sharedWithLlm: providerId === "google",
			};
		});
		const dataDir = options.userDataPath();
		return {
			config,
			connectedProviders,
			providerSummary,
			localModels: [
				getLocalTtsModelStatus(dataDir, "kokoro", config.localKokoroModelId),
				getLocalTtsModelStatus(dataDir, "piper", config.localPiperModelId),
			],
		};
	};

	const listVoices = async (
		providerId: AudioProviderId,
		modelId?: string,
	): Promise<AiEditionAudioVoicesResult> => {
		if (isLocalTtsProviderId(providerId)) {
			return { voices: listLocalTtsVoices(providerId, modelId) };
		}
		const apiKey = resolveApiKey(providerId);
		if (!apiKey) {
			return { voices: [], error: `API key for ${providerId} is not configured.` };
		}
		try {
			if (providerId === "google") return { voices: await listGeminiVoices(apiKey) };
			if (providerId === "elevenlabs") return { voices: await listElevenLabsVoices(apiKey) };
			return { voices: await listHeyGenVoices(apiKey) };
		} catch (error) {
			return { voices: [], error: error instanceof Error ? error.message : String(error) };
		}
	};

	const listHeygenAvatars = async (): Promise<AiEditionHeygenAvatarsResult> => {
		const apiKey = resolveApiKey("heygen");
		if (!apiKey) return { avatars: [], error: "HeyGen API key is not configured." };
		try {
			return { avatars: await listHeyGenAvatars(apiKey) };
		} catch (error) {
			return { avatars: [], error: error instanceof Error ? error.message : String(error) };
		}
	};

	return {
		getSnapshot,
		listVoices,
		listHeygenAvatars,
		availableVoiceTreatments: () =>
			getAvailableVoiceTreatments({ hasElevenLabsKey: options.hasElevenLabsKey }),
		enhanceVoice: async ({ sourcePath, mode, video, projectId }) => {
			const result = await processVoiceTreatment(
				{ id: createId("vt"), sourcePath, mode, preview: false, video, projectId },
				options.voiceTreatmentOutputRoot(),
				new AbortController().signal,
				{ isolateWithElevenLabs: options.isolateWithElevenLabs },
			);
			return { path: result.path };
		},
		synthesizeTts: async (payload) => {
			const config = options.getAudioConfig().getConfig();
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
			const apiKey = isCloudAudioProviderId(providerId) ? resolveApiKey(providerId) : null;
			try {
				const res = await synthesizeTts({
					text: payload.text,
					providerId,
					model,
					voiceId,
					style: payload.style,
					speed: payload.speed,
					apiKey,
					userDataPath: options.userDataPath(),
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
		},
		generateHeygenAvatar: async (payload) => {
			const config = options.getAudioConfig().getConfig();
			const apiKey = resolveApiKey("heygen");
			try {
				const res = await synthesizeHeyGenAvatar({
					avatarId: payload.avatarId || config.heygen.avatarId,
					voiceId: payload.voiceId ?? config.heygen.voiceId,
					aspectRatio: payload.aspectRatio ?? config.heygen.aspectRatio,
					script: payload.script,
					audioUrl: payload.audioUrl,
					apiKey,
					userDataPath: options.userDataPath(),
					hostAssetPath: payload.hostAssetPath,
				});
				return { success: true, ...res };
			} catch (error) {
				return {
					success: false,
					error: error instanceof Error ? error.message : String(error),
				};
			}
		},
		approveMedia: options.approveMedia,
	};
}

export const VOICE_TOOL_DEFS = [
	{
		name: LIST_VOICE_PROVIDERS_TOOL,
		description:
			"Inspect configured voice enhancement modes (local and ElevenLabs cloud), TTS providers (Gemini, ElevenLabs, offline Kokoro & Piper via sherpa-onnx), HeyGen avatars, active defaults, and filterable voice/avatar lists. Never exposes raw API keys.",
		inputSchema: listVoiceProvidersArgs,
		readOnly: true,
		destructive: false,
	},
	{
		name: ENHANCE_VOICE_TOOL,
		description:
			"Apply or remove non-destructive studio voice enhancement (fast, quality, enhance, elevenlabs-isolation, or original) on a video recording or voiceover asset. Preserves the original file so switching back to original or undoing restores it cleanly.",
		inputSchema: enhanceVoiceArgs,
		readOnly: false,
		destructive: false,
	},
	{
		name: GENERATE_SPEECH_TOOL,
		description:
			"Synthesize TTS voiceover audio or HeyGen avatar video using the user's configured provider (Gemini, ElevenLabs, local Kokoro/Piper, or HeyGen) and insert it onto the timeline (as a voiceover audio track with optional muteRecording, or beside a transcript word). Call getAudioReport afterwards to verify loudness and silences.",
		inputSchema: generateSpeechArgs,
		readOnly: false,
		destructive: false,
	},
] as const;

function failure(message: string): AgentToolExecution {
	return { ok: false, resultJson: JSON.stringify({ error: message }) };
}

function matchesSearch(
	fields: Array<string | undefined>,
	search?: string,
	language?: string,
	voiceLang?: string,
): boolean {
	if (language?.trim()) {
		const target = language.trim().toLowerCase();
		if (!voiceLang || !voiceLang.toLowerCase().includes(target)) return false;
	}
	if (search?.trim()) {
		const q = search.trim().toLowerCase();
		return fields.some((f) => f?.toLowerCase().includes(q));
	}
	return true;
}

export async function runListVoiceProviders(
	deps: VoiceMcpDeps,
	rawArgs: unknown,
): Promise<AgentToolExecution> {
	const parsed = listVoiceProvidersArgs.safeParse(rawArgs ?? {});
	if (!parsed.success) return failure(parsed.error.message);
	const { provider, language, search } = parsed.data;

	const [snapshot, availableModes] = await Promise.all([
		deps.getSnapshot(),
		Promise.resolve(deps.availableVoiceTreatments()),
	]);

	const targetProviders: AudioProviderId[] = provider
		? [provider]
		: ["google", "elevenlabs", "kokoro", "piper", "heygen"];

	const ttsCatalogIds = targetProviders.filter((id) => id !== "heygen");
	const ttsProviders = await Promise.all(
		ttsCatalogIds.map(async (id) => {
			const def = getAudioProviderDefinition(id);
			const isLocal = id === "kokoro" || id === "piper";
			const connected = isLocal
				? snapshot.localModels.some((m) => m.providerId === id && m.installed)
				: snapshot.connectedProviders.includes(id as "google" | "elevenlabs");
			const shouldListVoices = Boolean(provider === id || connected || isLocal);
			let voices: AiEditionAudioVoicesResult["voices"] = [];
			let voiceError: string | undefined;
			if (shouldListVoices) {
				try {
					const modelId =
						id === "kokoro"
							? snapshot.config.localKokoroModelId
							: id === "piper"
								? snapshot.config.localPiperModelId
								: snapshot.config.ttsProvider === id
									? snapshot.config.ttsModel
									: undefined;
					const res = await deps.listVoices(id, modelId);
					voices = res.voices.filter((v) =>
						matchesSearch([v.id, v.name, v.description, v.accent], search, language, v.language),
					);
					voiceError = res.error;
				} catch (error) {
					voiceError = error instanceof Error ? error.message : String(error);
				}
			}
			return {
				providerId: id,
				label: def?.label ?? id,
				kind: isLocal ? "local" : "cloud",
				connected,
				defaultModel: def?.defaultModel,
				defaultVoiceId: def?.defaultVoiceId,
				...(isLocal
					? {
							localModels: snapshot.localModels.filter((m) => m.providerId === id),
						}
					: {}),
				voices,
				...(voiceError ? { error: voiceError } : {}),
			};
		}),
	);

	const heygenConnected = snapshot.connectedProviders.includes("heygen");
	let heygenAvatars: AiEditionHeygenAvatarsResult["avatars"] = [];
	let heygenVoices: AiEditionAudioVoicesResult["voices"] = [];
	let heygenError: string | undefined;
	if (targetProviders.includes("heygen") && heygenConnected) {
		try {
			const [avRes, vRes] = await Promise.all([
				deps.listHeygenAvatars(),
				deps.listVoices("heygen"),
			]);
			heygenAvatars = avRes.avatars.filter((a) =>
				matchesSearch([a.avatarId, a.name, a.gender], search),
			);
			heygenVoices = vRes.voices.filter((v) =>
				matchesSearch([v.id, v.name], search, language, v.language),
			);
			heygenError = avRes.error ?? vRes.error;
		} catch (error) {
			heygenError = error instanceof Error ? error.message : String(error);
		}
	}

	return {
		ok: true,
		resultJson: JSON.stringify({
			activeConfig: snapshot.config,
			enhancement: {
				availableModes,
				defaultBackend: snapshot.config.voiceEnhancementBackend,
				cloudEnhancement: {
					elevenlabsConnected: snapshot.connectedProviders.includes("elevenlabs"),
				},
			},
			ttsProviders,
			...(targetProviders.includes("heygen")
				? {
						heygen: {
							connected: heygenConnected,
							defaults: snapshot.config.heygen,
							avatars: heygenAvatars,
							voices: heygenVoices,
							...(heygenError ? { error: heygenError } : {}),
						},
					}
				: {}),
		}),
	};
}

export async function runEnhanceVoice(
	document: AxcutDocument,
	deps: VoiceMcpDeps,
	rawArgs: unknown,
): Promise<AgentToolExecution> {
	const parsed = enhanceVoiceArgs.safeParse(rawArgs ?? {});
	if (!parsed.success) return failure(parsed.error.message);
	const { assetId, mode, confirmMixedAudio, confirmCloudUpload } = parsed.data;

	const targetId = assetId ?? document.project.primaryAssetId ?? document.assets[0]?.id;
	const asset = document.assets.find((a) => a.id === targetId);
	if (!asset) {
		return failure(
			`Unknown asset: ${targetId ?? "(none)"}. Available assets: ${document.assets.map((a) => a.id).join(", ") || "none"}.`,
		);
	}

	if (mode === "original") {
		if (!asset.voiceTreatment) {
			return {
				ok: true,
				resultJson: JSON.stringify({
					ok: true,
					assetId: asset.id,
					mode: "original",
					unchanged: true,
				}),
			};
		}
		const { voiceTreatment: _, ...rest } = asset;
		const nextDoc: AxcutDocument = {
			...document,
			assets: document.assets.map((a) => (a.id === asset.id ? rest : a)),
		};
		return {
			ok: true,
			document: nextDoc,
			resultJson: JSON.stringify({ ok: true, assetId: asset.id, mode: "original" }),
		};
	}

	const available = deps.availableVoiceTreatments();
	if (!available.includes(mode)) {
		return failure(
			mode === "elevenlabs-isolation"
				? "ElevenLabs Audio Isolation is unavailable: configure an ElevenLabs API key in Settings -> Voice & Audio."
				: `Voice treatment mode "${mode}" is unavailable in this build. Available: ${available.join(", ") || "none"}.`,
		);
	}

	if (mode === "elevenlabs-isolation" && confirmCloudUpload !== true) {
		return failure(
			"elevenlabs-isolation uploads voice audio to ElevenLabs. Ask the user for confirmation and call enhanceVoice again with confirmCloudUpload: true.",
		);
	}

	if (asset.kind === "video") {
		if (asset.hasSystemAudio === true) {
			return failure(
				"This recording contains system audio; select a voice-only audio asset or voiceover track instead.",
			);
		}
		if (confirmMixedAudio !== true && !asset.voiceTreatment) {
			return failure(
				"Video assets may contain mixed system audio. Confirm with the user that this track is voice-only, then call enhanceVoice again with confirmMixedAudio: true.",
			);
		}
	}

	const treated = await deps.enhanceVoice({
		sourcePath: asset.originalPath,
		mode,
		video: asset.kind === "video",
		projectId: document.project.id,
	});
	deps.approveMedia?.(treated.path);

	const nextDoc: AxcutDocument = {
		...document,
		assets: document.assets.map((a) =>
			a.id === asset.id ? { ...a, voiceTreatment: { mode, path: treated.path } } : a,
		),
	};

	return {
		ok: true,
		document: nextDoc,
		resultJson: JSON.stringify({
			ok: true,
			assetId: asset.id,
			mode,
			treatedPath: treated.path,
		}),
	};
}

export async function runGenerateSpeech(
	document: AxcutDocument,
	deps: VoiceMcpDeps,
	rawArgs: unknown,
): Promise<AgentToolExecution> {
	const parsed = generateSpeechArgs.safeParse(rawArgs ?? {});
	if (!parsed.success) return failure(parsed.error.message);
	const args = parsed.data;
	const text = args.text.trim();
	if (!text) return failure("text must not be empty.");

	const snapshot = await deps.getSnapshot();
	const host = hostAsset(document);

	const isWordInsert =
		args.mode === "insert_at_word" || (args.mode === "heygen_avatar" && Boolean(args.anchorWordId));

	if (isWordInsert) {
		if (!args.anchorWordId) {
			return failure("anchorWordId is required when mode is 'insert_at_word'.");
		}
		const targetAssetId =
			args.anchorAssetId ?? document.project.primaryAssetId ?? host?.id ?? document.assets[0]?.id;
		if (!targetAssetId) {
			return failure("Cannot insert speech: the project has no recording or transcript asset.");
		}
		const targetWord = document.transcripts
			.find((t) => t.assetId === targetAssetId)
			?.words.find((w) => w.id === args.anchorWordId);
		if (!targetWord) {
			return failure(
				`Word "${args.anchorWordId}" was not found in transcript for asset "${targetAssetId}".`,
			);
		}

		const resolvedVisualMode =
			args.mode === "heygen_avatar" ? "heygen-avatar" : (args.visualMode ?? "freeze-frame");
		const ttsProvider =
			args.provider && args.provider !== "heygen" ? args.provider : snapshot.config.ttsProvider;

		let ttsRes: AiEditionTtsSynthesizeResult | undefined;
		if (args.provider !== "heygen") {
			ttsRes = await deps.synthesizeTts({
				text,
				providerId: ttsProvider,
				model: args.model,
				voiceId: args.voiceId,
				style: args.style,
				hostAssetPath: host?.originalPath,
			});
			if (!ttsRes.success || !ttsRes.audioPath || !ttsRes.durationSec) {
				return failure(ttsRes.error || "TTS synthesis failed.");
			}
			deps.approveMedia?.(ttsRes.audioPath);
		}

		let avatarRes: AiEditionHeygenGenerateResult | undefined;
		const effectiveAvatarId = args.avatarId ?? snapshot.config.heygen.avatarId;
		if (resolvedVisualMode === "heygen-avatar") {
			avatarRes = await deps.generateHeygenAvatar({
				script: text,
				avatarId: effectiveAvatarId,
				voiceId: args.provider === "heygen" ? args.voiceId : snapshot.config.heygen.voiceId,
				aspectRatio: snapshot.config.heygen.aspectRatio,
				hostAssetPath: host?.originalPath,
			});
			if (!avatarRes.success || !avatarRes.videoPath) {
				return failure(avatarRes.error || "HeyGen avatar video generation failed.");
			}
			deps.approveMedia?.(avatarRes.videoPath);
		}

		const durationSec = avatarRes?.durationSec ?? ttsRes?.durationSec;
		if (!durationSec || durationSec <= 0) {
			return failure("Could not determine synthesized media duration.");
		}

		const ttsMeta: NonNullable<AxcutAsset["tts"]> = {
			text,
			provider: avatarRes && !ttsRes ? "heygen" : (ttsRes?.providerId ?? ttsProvider),
			model: ttsRes?.model,
			voiceId: ttsRes?.voiceId ?? args.voiceId,
			...(args.style ? { style: args.style } : {}),
			visualMode: avatarRes ? "heygen-avatar" : "freeze-frame",
			...(ttsRes?.audioPath ? { audioPath: ttsRes.audioPath } : {}),
			...(avatarRes?.videoPath
				? { avatarId: effectiveAvatarId || undefined, avatarVideoPath: avatarRes.videoPath }
				: {}),
			generatedAt: new Date().toISOString(),
		};

		const nextDoc = insertDocumentWord(
			document,
			targetAssetId,
			args.anchorWordId,
			args.side ?? "after",
			text,
			{ durationSec, tts: ttsMeta },
		);
		const insertedAsset = nextDoc.assets.find(
			(a) => !document.assets.some((prev) => prev.id === a.id),
		);
		if (insertedAsset) deps.approveMedia?.(insertedAsset.originalPath);

		return {
			ok: true,
			document: nextDoc,
			resultJson: JSON.stringify({
				ok: true,
				assetId: insertedAsset?.id,
				clipId: insertedAsset?.id,
				durationSec,
				provider: ttsMeta.provider,
				voiceId: ttsMeta.voiceId,
				...(ttsMeta.avatarId ? { avatarId: ttsMeta.avatarId } : {}),
				note: "Call getAudioReport to verify loudness (-14 LUFS) and silences.",
			}),
		};
	}

	if (args.mode === "heygen_avatar") {
		const effectiveAvatarId = args.avatarId ?? snapshot.config.heygen.avatarId;
		const avatarRes = await deps.generateHeygenAvatar({
			script: text,
			avatarId: effectiveAvatarId,
			voiceId: args.voiceId ?? snapshot.config.heygen.voiceId,
			aspectRatio: snapshot.config.heygen.aspectRatio,
			hostAssetPath: host?.originalPath,
		});
		if (!avatarRes.success || !avatarRes.videoPath) {
			return failure(avatarRes.error || "HeyGen avatar video generation failed.");
		}
		deps.approveMedia?.(avatarRes.videoPath);
		const durationSec = avatarRes.durationSec ?? Math.max(1, text.split(/\s+/).length / 2.5);
		const assetId = createId("asset");
		const clipId = createId("clip");
		const newAsset: AxcutAsset = {
			id: assetId,
			kind: "video",
			label: text.slice(0, 40),
			originalPath: avatarRes.videoPath,
			durationSec,
			video: host?.video,
			tts: {
				text,
				provider: "heygen",
				voiceId: args.voiceId ?? snapshot.config.heygen.voiceId,
				visualMode: "heygen-avatar",
				avatarId: effectiveAvatarId || undefined,
				avatarVideoPath: avatarRes.videoPath,
				generatedAt: new Date().toISOString(),
			},
			cameraTrack: null,
		};
		const newClip: AxcutClip = {
			id: clipId,
			assetId,
			sourceStartSec: 0,
			sourceEndSec: durationSec,
			timelineStartSec: 0,
			timelineEndSec: durationSec,
			wordRefs: [],
			origin: "agent",
			reason: "HeyGen avatar speech",
		};
		const ordered = [...document.timeline.clips].sort(
			(a, b) => a.timelineStartSec - b.timelineStartSec,
		);
		let insertIndex = ordered.length;
		if (args.startSec !== undefined) {
			const idx = ordered.findIndex((c) => c.timelineStartSec >= (args.startSec ?? 0));
			if (idx >= 0) insertIndex = idx;
		}
		const spliced = [...ordered.slice(0, insertIndex), newClip, ...ordered.slice(insertIndex)];
		const nextDoc: AxcutDocument = {
			...document,
			assets: [...document.assets, newAsset],
			timeline: { ...document.timeline, clips: resequenceClips(spliced) },
		};
		return {
			ok: true,
			document: nextDoc,
			resultJson: JSON.stringify({
				ok: true,
				assetId,
				clipId,
				durationSec,
				provider: "heygen",
				avatarId: effectiveAvatarId || undefined,
				voiceId: args.voiceId ?? snapshot.config.heygen.voiceId,
				note: "Call getAudioReport to verify loudness (-14 LUFS) and silences.",
			}),
		};
	}

	// Default mode: "voiceover" track added to audioTracks[]
	const ttsProvider =
		args.provider && args.provider !== "heygen" ? args.provider : snapshot.config.ttsProvider;
	const ttsRes = await deps.synthesizeTts({
		text,
		providerId: ttsProvider,
		model: args.model,
		voiceId: args.voiceId,
		style: args.style,
		hostAssetPath: host?.originalPath,
	});
	if (!ttsRes.success || !ttsRes.audioPath || !ttsRes.durationSec) {
		return failure(ttsRes.error || "TTS synthesis failed.");
	}
	deps.approveMedia?.(ttsRes.audioPath);

	const assetId = createId("asset");
	const newAsset: AxcutAsset = {
		id: assetId,
		kind: "audio",
		label: text.slice(0, 40),
		originalPath: ttsRes.audioPath,
		durationSec: ttsRes.durationSec,
		tts: {
			text,
			provider: ttsRes.providerId ?? ttsProvider,
			model: ttsRes.model,
			voiceId: ttsRes.voiceId,
			...(args.style ? { style: args.style } : {}),
			visualMode: "audio-only",
			audioPath: ttsRes.audioPath,
			generatedAt: new Date().toISOString(),
		},
		cameraTrack: null,
	};
	const timelineStartSec = args.startSec ?? 0;
	const track = createAudioTrack({
		assetId,
		durationSec: ttsRes.durationSec,
		kind: "voiceover",
		timelineStartSec,
		label: text.slice(0, 40),
		muteRecording: args.muteRecording,
	});
	const withAsset: AxcutDocument = {
		...document,
		assets: [...document.assets, newAsset],
	};
	let nextDoc = placeAudioTrackInDocument(withAsset, track, () => createId("audio"), "create");
	const placedTrack = nextDoc.audioTracks.find((t) => t.assetId === assetId);
	const audioId = placedTrack ? (placedTrack.trackId ?? placedTrack.id) : track.id;
	if (args.gainDb !== undefined || args.fadeInMs !== undefined || args.fadeOutMs !== undefined) {
		nextDoc = patchAudioTrack(nextDoc, audioId, {
			...(args.gainDb !== undefined ? { gainDb: args.gainDb } : {}),
			...(args.fadeInMs !== undefined ? { fadeInMs: args.fadeInMs } : {}),
			...(args.fadeOutMs !== undefined ? { fadeOutMs: args.fadeOutMs } : {}),
		});
	}

	return {
		ok: true,
		document: nextDoc,
		resultJson: JSON.stringify({
			ok: true,
			assetId,
			audioId,
			durationSec: ttsRes.durationSec,
			startSec: timelineStartSec,
			muteRecording: Boolean(args.muteRecording),
			provider: ttsRes.providerId ?? ttsProvider,
			model: ttsRes.model,
			voiceId: ttsRes.voiceId,
			note: "Call getAudioReport to verify loudness (-14 LUFS) and silences.",
		}),
	};
}
