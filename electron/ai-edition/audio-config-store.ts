// Persistent non-secret configuration for Voice Enhancement, TTS (cloud &
// local sherpa-onnx), and HeyGen Avatar video generation.
//
// Stored in `<userData>/audio-config.json` separately from `llm-config.json` so
// selecting an audio/TTS provider never disturbs the active chat LLM model.
// API keys remain encrypted in `LlmConfigStore` (`llm-credentials.enc`).

import { readFileSync } from "node:fs";
import fs from "node:fs/promises";
import path from "node:path";
import {
	getAudioProviderDefinition,
	getLocalTtsModelSpec,
	HEYGEN_ASPECT_RATIOS,
	type HeygenAspectRatio,
	isTtsProviderId,
	type TtsProviderId,
	type VoiceEnhancementBackend,
} from "./audio-provider-registry";

export interface HeygenDefaultsConfig {
	avatarId: string;
	voiceId: string;
	aspectRatio: HeygenAspectRatio;
}

export interface AudioConfig {
	ttsProvider: TtsProviderId;
	ttsModel: string;
	ttsVoiceId: string;
	localKokoroModelId: string;
	localPiperModelId: string;
	voiceEnhancementBackend: VoiceEnhancementBackend;
	heygen: HeygenDefaultsConfig;
}

export interface AudioConfigPatch {
	ttsProvider?: TtsProviderId;
	ttsModel?: string;
	ttsVoiceId?: string;
	localKokoroModelId?: string;
	localPiperModelId?: string;
	voiceEnhancementBackend?: VoiceEnhancementBackend;
	heygen?: Partial<HeygenDefaultsConfig>;
}

const kokoroDefault = getLocalTtsModelSpec("kokoro");
const piperDefault = getLocalTtsModelSpec("piper");

export const DEFAULT_AUDIO_CONFIG: AudioConfig = {
	ttsProvider: "kokoro",
	ttsModel: kokoroDefault.id,
	ttsVoiceId: kokoroDefault.defaultVoiceId,
	localKokoroModelId: kokoroDefault.id,
	localPiperModelId: piperDefault.id,
	voiceEnhancementBackend: "local",
	heygen: {
		avatarId: "",
		voiceId: "",
		aspectRatio: "16:9",
	},
};

function sanitizeString(value: unknown, fallback: string): string {
	return typeof value === "string" ? value.trim() : fallback;
}

function normalizeConfig(candidate: unknown): AudioConfig {
	const raw =
		candidate && typeof candidate === "object" && !Array.isArray(candidate)
			? (candidate as Record<string, unknown>)
			: {};
	const ttsProvider: TtsProviderId =
		typeof raw.ttsProvider === "string" && isTtsProviderId(raw.ttsProvider)
			? raw.ttsProvider
			: DEFAULT_AUDIO_CONFIG.ttsProvider;
	const def = getAudioProviderDefinition(ttsProvider);
	const localKokoroModelId = getLocalTtsModelSpec(
		"kokoro",
		typeof raw.localKokoroModelId === "string" ? raw.localKokoroModelId : undefined,
	).id;
	const localPiperModelId = getLocalTtsModelSpec(
		"piper",
		typeof raw.localPiperModelId === "string" ? raw.localPiperModelId : undefined,
	).id;

	const rawModel = sanitizeString(raw.ttsModel, "");
	const ttsModel =
		rawModel ||
		(ttsProvider === "kokoro"
			? localKokoroModelId
			: ttsProvider === "piper"
				? localPiperModelId
				: (def?.defaultModel ?? DEFAULT_AUDIO_CONFIG.ttsModel));

	const rawVoiceId = sanitizeString(raw.ttsVoiceId, "");
	const ttsVoiceId =
		rawVoiceId ||
		(ttsProvider === "kokoro"
			? getLocalTtsModelSpec("kokoro", ttsModel).defaultVoiceId
			: ttsProvider === "piper"
				? getLocalTtsModelSpec("piper", ttsModel).defaultVoiceId
				: (def?.defaultVoiceId ?? ""));

	const voiceEnhancementBackend: VoiceEnhancementBackend =
		raw.voiceEnhancementBackend === "elevenlabs-isolation" ? "elevenlabs-isolation" : "local";

	const rawHeygen =
		raw.heygen && typeof raw.heygen === "object" && !Array.isArray(raw.heygen)
			? (raw.heygen as Record<string, unknown>)
			: {};
	const aspectRatio: HeygenAspectRatio =
		typeof rawHeygen.aspectRatio === "string" &&
		(HEYGEN_ASPECT_RATIOS as readonly string[]).includes(rawHeygen.aspectRatio)
			? (rawHeygen.aspectRatio as HeygenAspectRatio)
			: DEFAULT_AUDIO_CONFIG.heygen.aspectRatio;

	return {
		ttsProvider,
		ttsModel,
		ttsVoiceId,
		localKokoroModelId,
		localPiperModelId,
		voiceEnhancementBackend,
		heygen: {
			avatarId: sanitizeString(rawHeygen.avatarId, ""),
			voiceId: sanitizeString(rawHeygen.voiceId, ""),
			aspectRatio,
		},
	};
}

export class AudioConfigStore {
	private readonly configPath: string;
	private config: AudioConfig;

	constructor(userDataPath: string) {
		this.configPath = path.join(userDataPath, "audio-config.json");
		this.config = this.readSync();
	}

	private readSync(): AudioConfig {
		try {
			const raw = readFileSync(this.configPath, "utf8");
			return normalizeConfig(JSON.parse(raw));
		} catch {
			return normalizeConfig({});
		}
	}

	async load(): Promise<void> {
		this.config = this.readSync();
	}

	getConfig(): AudioConfig {
		return {
			...this.config,
			heygen: { ...this.config.heygen },
		};
	}

	async setConfig(patch: AudioConfigPatch): Promise<AudioConfig> {
		const merged: Record<string, unknown> = {
			...this.config,
			...patch,
			heygen: {
				...this.config.heygen,
				...patch.heygen,
			},
		};
		// When switching TTS providers without explicitly specifying a model or voice,
		// avoid carrying over the previous provider's incompatible model/voice ids.
		if (patch.ttsProvider && patch.ttsProvider !== this.config.ttsProvider) {
			if (patch.ttsModel === undefined) {
				delete merged.ttsModel;
			}
			if (patch.ttsVoiceId === undefined) {
				delete merged.ttsVoiceId;
			}
		}
		this.config = normalizeConfig(merged);
		await fs.writeFile(this.configPath, JSON.stringify(this.config, null, 2), "utf8");
		return this.getConfig();
	}
}
