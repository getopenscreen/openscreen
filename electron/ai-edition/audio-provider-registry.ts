// Declarative catalog for Voice Enhancement, Text-to-Speech (TTS), and Avatar
// Video providers. Static data only — no Electron or network dependencies so
// both main-process services and React settings UI can import it directly.

export type CloudAudioProviderId = "google" | "elevenlabs" | "heygen";
export type LocalTtsProviderId = "kokoro" | "piper";
export type TtsProviderId = "google" | "elevenlabs" | LocalTtsProviderId;
export type AudioProviderId = CloudAudioProviderId | LocalTtsProviderId;

export type AudioProviderCapability = "tts" | "voice-isolation" | "avatar-video";
export type VoiceEnhancementBackend = "local" | "elevenlabs-isolation";
export type HeygenAspectRatio = "16:9" | "9:16" | "1:1";

export interface AudioModelOption {
	id: string;
	label: string;
	description?: string;
}

export interface LocalTtsModelSpec {
	id: string;
	label: string;
	languages: string[];
	sizeMb: number;
	url: string;
	archiveFormat: "tar.bz2" | "tar.gz" | "onnx";
	defaultVoiceId: string;
	voices: Array<{
		id: string;
		name: string;
		language: string;
		gender?: "female" | "male" | "neutral";
	}>;
}

export interface AudioProviderDefinition {
	id: AudioProviderId;
	label: string;
	kind: "cloud" | "local";
	capabilities: readonly AudioProviderCapability[];
	authKind: "api-key" | "none";
	/** When set, shares the same stored credential slot in LlmConfigStore. */
	sharedLlmProviderId?: string;
	envKeys: readonly string[];
	defaultModel: string;
	defaultVoiceId?: string;
	models: readonly AudioModelOption[];
	localModels?: readonly LocalTtsModelSpec[];
	setupHint: string;
}

export interface VoiceEnhancementBackendOption {
	id: VoiceEnhancementBackend;
	label: string;
	kind: "local" | "cloud";
	requiredProviderId?: CloudAudioProviderId;
}

/** Curated 30 studio voices documented in Gemini 3.8 TTS guide. */
export const GEMINI_PREBUILT_VOICES: ReadonlyArray<{
	id: string;
	name: string;
	tone: string;
}> = [
	{ id: "Zephyr", name: "Zephyr", tone: "Bright" },
	{ id: "Puck", name: "Puck", tone: "Upbeat" },
	{ id: "Charon", name: "Charon", tone: "Informative" },
	{ id: "Kore", name: "Kore", tone: "Firm" },
	{ id: "Fenrir", name: "Fenrir", tone: "Excitable" },
	{ id: "Leda", name: "Leda", tone: "Youthful" },
	{ id: "Orus", name: "Orus", tone: "Firm" },
	{ id: "Aoede", name: "Aoede", tone: "Breezy" },
	{ id: "Callirrhoe", name: "Callirrhoe", tone: "Easy-going" },
	{ id: "Autonoe", name: "Autonoe", tone: "Bright" },
	{ id: "Enceladus", name: "Enceladus", tone: "Breathy" },
	{ id: "Iapetus", name: "Iapetus", tone: "Clear" },
	{ id: "Umbriel", name: "Umbriel", tone: "Easy-going" },
	{ id: "Algieba", name: "Algieba", tone: "Smooth" },
	{ id: "Despina", name: "Despina", tone: "Smooth" },
	{ id: "Erinome", name: "Erinome", tone: "Clear" },
	{ id: "Algenib", name: "Algenib", tone: "Gravelly" },
	{ id: "Rasalgethi", name: "Rasalgethi", tone: "Informative" },
	{ id: "Laomedeia", name: "Laomedeia", tone: "Upbeat" },
	{ id: "Achernar", name: "Achernar", tone: "Soft" },
	{ id: "Alnilam", name: "Alnilam", tone: "Firm" },
	{ id: "Schedar", name: "Schedar", tone: "Even" },
	{ id: "Gacrux", name: "Gacrux", tone: "Mature" },
	{ id: "Pulcherrima", name: "Pulcherrima", tone: "Forward" },
	{ id: "Achird", name: "Achird", tone: "Friendly" },
	{ id: "Zubenelgenubi", name: "Zubenelgenubi", tone: "Casual" },
	{ id: "Vindemiatrix", name: "Vindemiatrix", tone: "Gentle" },
	{ id: "Sadachbia", name: "Sadachbia", tone: "Lively" },
	{ id: "Sadaltager", name: "Sadaltager", tone: "Knowledgeable" },
	{ id: "Sulafat", name: "Sulafat", tone: "Warm" },
];

export const KOKORO_LOCAL_MODELS: readonly LocalTtsModelSpec[] = [
	{
		id: "kokoro-multi-lang-v1_0",
		label: "Kokoro Multilingual v1.0 (sherpa-onnx)",
		languages: ["en-US", "en-GB", "fr-FR", "es", "ja", "zh"],
		sizeMb: 330,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_0.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "af_heart",
		voices: [
			{ id: "af_heart", name: "Heart (EN-US)", language: "en-US", gender: "female" },
			{ id: "af_bella", name: "Bella (EN-US)", language: "en-US", gender: "female" },
			{ id: "am_adam", name: "Adam (EN-US)", language: "en-US", gender: "male" },
			{ id: "am_michael", name: "Michael (EN-US)", language: "en-US", gender: "male" },
			{ id: "bf_emma", name: "Emma (EN-GB)", language: "en-GB", gender: "female" },
			{ id: "bm_george", name: "George (EN-GB)", language: "en-GB", gender: "male" },
			{ id: "ff_siwis", name: "Siwis (FR-FR)", language: "fr-FR", gender: "female" },
		],
	},
	{
		id: "kokoro-en-v0_19",
		label: "Kokoro English v0.19 (sherpa-onnx)",
		languages: ["en-US", "en-GB"],
		sizeMb: 310,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-en-v0_19.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "af_bella",
		voices: [
			{ id: "af_bella", name: "Bella (EN-US)", language: "en-US", gender: "female" },
			{ id: "af_sarah", name: "Sarah (EN-US)", language: "en-US", gender: "female" },
			{ id: "am_adam", name: "Adam (EN-US)", language: "en-US", gender: "male" },
			{ id: "bf_emma", name: "Emma (EN-GB)", language: "en-GB", gender: "female" },
		],
	},
];

export const PIPER_LOCAL_MODELS: readonly LocalTtsModelSpec[] = [
	{
		id: "vits-piper-en_US-lessac-medium",
		label: "Piper English US · Lessac (Medium)",
		languages: ["en-US"],
		sizeMb: 64,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-en_US-lessac-medium.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "0",
		voices: [{ id: "0", name: "Lessac (EN-US)", language: "en-US", gender: "female" }],
	},
	{
		id: "vits-piper-fr_FR-siwis-medium",
		label: "Piper French · Siwis (Medium)",
		languages: ["fr-FR"],
		sizeMb: 64,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-fr_FR-siwis-medium.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "0",
		voices: [{ id: "0", name: "Siwis (FR-FR)", language: "fr-FR", gender: "female" }],
	},
	{
		id: "vits-piper-es_ES-davefx-medium",
		label: "Piper Spanish · Davefx (Medium)",
		languages: ["es-ES"],
		sizeMb: 64,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-es_ES-davefx-medium.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "0",
		voices: [{ id: "0", name: "Davefx (ES-ES)", language: "es-ES", gender: "male" }],
	},
	{
		id: "vits-piper-de_DE-thorsten-medium",
		label: "Piper German · Thorsten (Medium)",
		languages: ["de-DE"],
		sizeMb: 64,
		url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-de_DE-thorsten-medium.tar.bz2",
		archiveFormat: "tar.bz2",
		defaultVoiceId: "0",
		voices: [{ id: "0", name: "Thorsten (DE-DE)", language: "de-DE", gender: "male" }],
	},
];

export const AUDIO_PROVIDER_DEFINITIONS: readonly AudioProviderDefinition[] = [
	{
		id: "kokoro",
		label: "Kokoro (Local)",
		kind: "local",
		capabilities: ["tts"],
		authKind: "none",
		envKeys: [],
		defaultModel: "kokoro-multi-lang-v1_0",
		defaultVoiceId: "af_heart",
		models: KOKORO_LOCAL_MODELS.map((m) => ({
			id: m.id,
			label: m.label,
			description: `~${m.sizeMb} MB · sherpa-onnx`,
		})),
		localModels: KOKORO_LOCAL_MODELS,
		setupHint: "Free offline multilingual neural TTS via sherpa-onnx. Downloaded on demand.",
	},
	{
		id: "piper",
		label: "Piper (Local)",
		kind: "local",
		capabilities: ["tts"],
		authKind: "none",
		envKeys: [],
		defaultModel: "vits-piper-en_US-lessac-medium",
		defaultVoiceId: "0",
		models: PIPER_LOCAL_MODELS.map((m) => ({
			id: m.id,
			label: m.label,
			description: `~${m.sizeMb} MB · sherpa-onnx`,
		})),
		localModels: PIPER_LOCAL_MODELS,
		setupHint: "Fast lightweight VITS offline TTS via sherpa-onnx. Downloaded on demand.",
	},
	{
		id: "google",
		label: "Gemini TTS",
		kind: "cloud",
		capabilities: ["tts"],
		authKind: "api-key",
		sharedLlmProviderId: "google",
		envKeys: [
			"GOOGLE_GENERATIVE_AI_API_KEY",
			"GEMINI_API_KEY",
			"GOOGLE_API_KEY",
			"GEMINI_LLM_API_KEY",
			"GOOGLE_LLM_API_KEY",
		],
		defaultModel: "gemini-3.8-flash-tts",
		defaultVoiceId: "Kore",
		models: [
			{
				id: "gemini-3.8-flash-tts",
				label: "Gemini 3.8 Flash TTS",
				description: "Highest fidelity, expressive acting and multi-speaker dialogue",
			},
			{
				id: "gemini-3.8-flash-lite-tts",
				label: "Gemini 3.8 Flash-Lite TTS",
				description: "Fast, cost-efficient single-speaker synthesis",
			},
		],
		setupHint: "Shares your Gemini API key if already connected above.",
	},
	{
		id: "elevenlabs",
		label: "ElevenLabs",
		kind: "cloud",
		capabilities: ["tts", "voice-isolation"],
		authKind: "api-key",
		envKeys: ["ELEVENLABS_API_KEY", "XI_API_KEY"],
		defaultModel: "eleven_multilingual_v2",
		defaultVoiceId: "",
		models: [
			{
				id: "eleven_multilingual_v2",
				label: "Eleven Multilingual v2",
				description: "Rich multilingual voice synthesis",
			},
			{
				id: "eleven_flash_v2_5",
				label: "Eleven Flash v2.5",
				description: "Low-latency synthesis",
			},
			{
				id: "eleven_turbo_v2_5",
				label: "Eleven Turbo v2.5",
				description: "Balanced quality and speed",
			},
		],
		setupHint: "Use ELEVENLABS_API_KEY or paste an ElevenLabs API key (TTS + Audio Isolation).",
	},
	{
		id: "heygen",
		label: "HeyGen Avatar",
		kind: "cloud",
		capabilities: ["avatar-video"],
		authKind: "api-key",
		envKeys: ["HEYGEN_API_KEY"],
		defaultModel: "heygen-v3",
		defaultVoiceId: "",
		models: [
			{
				id: "heygen-v3",
				label: "HeyGen Video v3",
				description: "Talking avatar & lip-sync video insertion",
			},
		],
		setupHint: "Use HEYGEN_API_KEY or paste a HeyGen API key for avatar clip generation.",
	},
];

export const VOICE_ENHANCEMENT_BACKENDS: readonly VoiceEnhancementBackendOption[] = [
	{
		id: "local",
		label: "Local Studio (RNNoise / DPDFNet2 / Sidon)",
		kind: "local",
	},
	{
		id: "elevenlabs-isolation",
		label: "ElevenLabs Audio Isolation (Cloud)",
		kind: "cloud",
		requiredProviderId: "elevenlabs",
	},
];

export const HEYGEN_ASPECT_RATIOS: readonly HeygenAspectRatio[] = ["16:9", "9:16", "1:1"];

export const CLOUD_AUDIO_PROVIDER_IDS: readonly CloudAudioProviderId[] = [
	"google",
	"elevenlabs",
	"heygen",
];

export const AUDIO_PROVIDER_IDS = ["google", "elevenlabs", "kokoro", "piper", "heygen"] as const;

export const TTS_PROVIDER_IDS: readonly TtsProviderId[] = [
	"kokoro",
	"piper",
	"google",
	"elevenlabs",
];

export function isCloudAudioProviderId(id: string): id is CloudAudioProviderId {
	return (CLOUD_AUDIO_PROVIDER_IDS as readonly string[]).includes(id);
}

export function isTtsProviderId(id: string): id is TtsProviderId {
	return (TTS_PROVIDER_IDS as readonly string[]).includes(id);
}

export function isLocalTtsProviderId(id: string): id is LocalTtsProviderId {
	return id === "kokoro" || id === "piper";
}

export function getAudioProviderDefinition(id: string): AudioProviderDefinition | undefined {
	return AUDIO_PROVIDER_DEFINITIONS.find((def) => def.id === id);
}

export function getLocalTtsModelSpec(
	providerId: LocalTtsProviderId,
	modelId?: string,
): LocalTtsModelSpec {
	const models = providerId === "kokoro" ? KOKORO_LOCAL_MODELS : PIPER_LOCAL_MODELS;
	return models.find((model) => model.id === modelId) ?? models[0];
}
