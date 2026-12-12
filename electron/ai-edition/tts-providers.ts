// Typed REST (`fetch`) clients for Gemini TTS, ElevenLabs (TTS + Audio Isolation),
// and HeyGen Avatar Video v3, plus local sherpa-onnx (Kokoro / Piper) catalog
// and installation-status helpers.
//
// No `@google/genai` or third-party SDK dependencies: uses standard Node/Electron
// `fetch` directly against documented REST endpoints and never logs API keys.

import { existsSync, readdirSync } from "node:fs";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import {
	type AudioProviderId,
	GEMINI_PREBUILT_VOICES,
	getLocalTtsModelSpec,
	type HeygenAspectRatio,
	type LocalTtsProviderId,
} from "./audio-provider-registry";

const GEMINI_API_ORIGIN = "https://generativelanguage.googleapis.com";
const ELEVENLABS_API_ORIGIN = "https://api.elevenlabs.io";
const HEYGEN_API_ORIGIN = "https://api.heygen.com";

export interface VoiceOption {
	id: string;
	name: string;
	language?: string;
	gender?: string;
	accent?: string;
	description?: string;
	previewUrl?: string;
	source?: "prebuilt" | "custom" | "local";
}

export interface HeygenAvatarOption {
	avatarId: string;
	name: string;
	gender?: string;
	previewImageUrl?: string;
	previewVideoUrl?: string;
	defaultVoiceId?: string;
}

export interface LocalTtsModelStatus {
	providerId: LocalTtsProviderId;
	modelId: string;
	installed: boolean;
	modelDir: string;
	sizeMb: number;
}

export interface AudioConnectionTestResult {
	ok: boolean;
	providerId: AudioProviderId;
	detail?: string;
	error?: string;
	count?: number;
}

export interface SynthesizedSpeechResult {
	audioBuffer: Buffer;
	mimeType: string;
}

export interface HeygenVideoStatusResult {
	videoId: string;
	status: string;
	videoUrl?: string;
	thumbnailUrl?: string;
	durationSec?: number;
	error?: string;
}

async function parseErrorMessage(response: Response): Promise<string> {
	const raw = await response.text().catch(() => "");
	if (!raw) return `HTTP ${response.status}`;
	try {
		const parsed = JSON.parse(raw) as {
			error?: { message?: string } | string;
			detail?: { message?: string } | string;
			message?: string;
		};
		if (typeof parsed.error === "string" && parsed.error) {
			return `HTTP ${response.status}: ${parsed.error}`;
		}
		if (parsed.error && typeof parsed.error === "object" && parsed.error.message) {
			return `HTTP ${response.status}: ${parsed.error.message}`;
		}
		if (typeof parsed.detail === "string" && parsed.detail) {
			return `HTTP ${response.status}: ${parsed.detail}`;
		}
		if (parsed.detail && typeof parsed.detail === "object" && parsed.detail.message) {
			return `HTTP ${response.status}: ${parsed.detail.message}`;
		}
		if (parsed.message) {
			return `HTTP ${response.status}: ${parsed.message}`;
		}
	} catch {
		// Fall through to plain text summary.
	}
	return `HTTP ${response.status}: ${raw.slice(0, 200)}`;
}

async function fetchJson<T>(url: string, init: RequestInit): Promise<T> {
	const response = await fetch(url, init);
	if (!response.ok) {
		throw new Error(await parseErrorMessage(response));
	}
	return (await response.json()) as T;
}

async function fetchBuffer(
	url: string,
	init: RequestInit,
	fallbackMimeType: string,
): Promise<SynthesizedSpeechResult> {
	const response = await fetch(url, init);
	if (!response.ok) {
		throw new Error(await parseErrorMessage(response));
	}
	const arrayBuffer = await response.arrayBuffer();
	const contentType = response.headers.get("content-type")?.split(";")[0]?.trim();
	return {
		audioBuffer: Buffer.from(arrayBuffer),
		mimeType: contentType || fallbackMimeType,
	};
}

// ─── Gemini TTS (v1beta/interactions & v1beta/voices) ─────────────────────────

interface GeminiVoicesPayload {
	voices?: Array<{
		id?: string;
		display_name?: string;
		language_code?: string;
		accent?: string;
		gender?: string;
		description?: string;
		type?: string;
	}>;
}

interface GeminiInteractionPayload {
	output_audio?: {
		data?: string;
		mime_type?: string;
	};
	outputs?: Array<{
		type?: string;
		data?: string;
		mime_type?: string;
	}>;
}

export async function listGeminiVoices(
	apiKey: string,
	options: { languageCode?: string; search?: string; pageSize?: number; signal?: AbortSignal } = {},
): Promise<VoiceOption[]> {
	const params = new URLSearchParams();
	params.set("page_size", String(options.pageSize ?? 200));
	if (options.languageCode) params.set("language_code", options.languageCode);
	if (options.search) params.set("search", options.search);

	const payload = await fetchJson<GeminiVoicesPayload>(
		`${GEMINI_API_ORIGIN}/v1beta/voices?${params.toString()}`,
		{
			method: "GET",
			headers: {
				Accept: "application/json",
				"x-api-key": apiKey,
			},
			signal: options.signal,
		},
	);

	const listed = (payload.voices ?? [])
		.filter((v): v is NonNullable<typeof v> & { id: string } => Boolean(v.id))
		.map((v) => ({
			id: v.id,
			name: v.display_name || v.id,
			language: v.language_code,
			gender: v.gender,
			accent: v.accent,
			description: v.description,
			source: (v.type === "prebuilt" ? "prebuilt" : "custom") as "prebuilt" | "custom",
		}));

	if (listed.length > 0) return listed;

	return GEMINI_PREBUILT_VOICES.map((v) => ({
		id: v.id,
		name: `${v.name} (${v.tone})`,
		description: v.tone,
		source: "prebuilt" as const,
	}));
}

export async function testGeminiTtsConnection(
	apiKey: string,
	signal?: AbortSignal,
): Promise<AudioConnectionTestResult> {
	try {
		const payload = await fetchJson<GeminiVoicesPayload>(
			`${GEMINI_API_ORIGIN}/v1beta/voices?page_size=1`,
			{
				method: "GET",
				headers: {
					Accept: "application/json",
					"x-api-key": apiKey,
				},
				signal,
			},
		);
		const count = payload.voices?.length ?? 0;
		return {
			ok: true,
			providerId: "google",
			count,
			detail: count > 0 ? "Gemini Voices API reachable" : "Gemini API key verified",
		};
	} catch (error) {
		return {
			ok: false,
			providerId: "google",
			error: error instanceof Error ? error.message : String(error),
		};
	}
}

export async function synthesizeGeminiSpeech(params: {
	apiKey: string;
	text: string;
	model?: string;
	voiceId?: string;
	style?: string;
	sampleRate?: number;
	signal?: AbortSignal;
}): Promise<SynthesizedSpeechResult> {
	const model = params.model || "gemini-3.8-flash-tts";
	const voice = params.voiceId || "Kore";
	const annotations = params.style?.trim()
		? [{ type: "speech_metadata", style: params.style.trim() }]
		: undefined;

	const payload = await fetchJson<GeminiInteractionPayload>(
		`${GEMINI_API_ORIGIN}/v1beta/interactions`,
		{
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Accept: "application/json",
				"x-api-key": params.apiKey,
			},
			body: JSON.stringify({
				model,
				input: [
					{
						type: "user_input",
						content: [
							{
								type: "text",
								text: params.text,
								...(annotations ? { annotations } : {}),
							},
						],
					},
				],
				response_format: {
					type: "audio",
					mime_type: "audio/wav",
					...(params.sampleRate ? { sample_rate: params.sampleRate } : {}),
				},
				generation_config: {
					speech_config: [{ voice }],
				},
			}),
			signal: params.signal,
		},
	);

	const audioItem =
		payload.output_audio ??
		payload.outputs?.find((item) => item.type === "audio" || Boolean(item.data));
	if (!audioItem?.data) {
		throw new Error("Gemini TTS response contained no audio payload.");
	}
	return {
		audioBuffer: Buffer.from(audioItem.data, "base64"),
		mimeType: audioItem.mime_type || "audio/wav",
	};
}

// ─── ElevenLabs (TTS + Voices + Audio Isolation) ─────────────────────────────

interface ElevenLabsVoicesPayload {
	voices?: Array<{
		voice_id?: string;
		name?: string;
		category?: string;
		preview_url?: string;
		description?: string;
		labels?: Record<string, string>;
	}>;
}

export async function listElevenLabsVoices(
	apiKey: string,
	signal?: AbortSignal,
): Promise<VoiceOption[]> {
	const payload = await fetchJson<ElevenLabsVoicesPayload>(`${ELEVENLABS_API_ORIGIN}/v1/voices`, {
		method: "GET",
		headers: {
			Accept: "application/json",
			"xi-api-key": apiKey,
		},
		signal,
	});
	return (payload.voices ?? [])
		.filter((v): v is NonNullable<typeof v> & { voice_id: string } => Boolean(v.voice_id))
		.map((v) => ({
			id: v.voice_id,
			name: v.name || v.voice_id,
			language: v.labels?.language,
			gender: v.labels?.gender,
			accent: v.labels?.accent,
			description: v.description || v.category,
			previewUrl: v.preview_url,
			source: (v.category === "cloned" || v.category === "generated" ? "custom" : "prebuilt") as
				| "custom"
				| "prebuilt",
		}))
		.sort((a, b) => a.name.localeCompare(b.name));
}

export async function testElevenLabsConnection(
	apiKey: string,
	signal?: AbortSignal,
): Promise<AudioConnectionTestResult> {
	try {
		const voices = await listElevenLabsVoices(apiKey, signal);
		return {
			ok: true,
			providerId: "elevenlabs",
			count: voices.length,
			detail: `${voices.length} voice(s) available`,
		};
	} catch (error) {
		return {
			ok: false,
			providerId: "elevenlabs",
			error: error instanceof Error ? error.message : String(error),
		};
	}
}

export async function synthesizeElevenLabsSpeech(params: {
	apiKey: string;
	text: string;
	voiceId: string;
	modelId?: string;
	outputFormat?: string;
	voiceSettings?: {
		stability?: number;
		similarity_boost?: number;
		style?: number;
		use_speaker_boost?: boolean;
	};
	signal?: AbortSignal;
}): Promise<SynthesizedSpeechResult> {
	const query = params.outputFormat
		? `?output_format=${encodeURIComponent(params.outputFormat)}`
		: "";
	return fetchBuffer(
		`${ELEVENLABS_API_ORIGIN}/v1/text-to-speech/${encodeURIComponent(params.voiceId)}${query}`,
		{
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				"xi-api-key": params.apiKey,
			},
			body: JSON.stringify({
				text: params.text,
				model_id: params.modelId || "eleven_multilingual_v2",
				...(params.voiceSettings ? { voice_settings: params.voiceSettings } : {}),
			}),
			signal: params.signal,
		},
		"audio/mpeg",
	);
}

export async function isolateAudioWithElevenLabs(params: {
	apiKey: string;
	audioBuffer: Buffer;
	fileName?: string;
	mimeType?: string;
	signal?: AbortSignal;
}): Promise<SynthesizedSpeechResult> {
	const form = new FormData();
	const bytes = new Uint8Array(params.audioBuffer);
	const blob = new Blob([bytes], { type: params.mimeType || "audio/wav" });
	form.append("audio", blob, params.fileName || "audio.wav");
	return fetchBuffer(
		`${ELEVENLABS_API_ORIGIN}/v1/audio-isolation`,
		{
			method: "POST",
			headers: {
				"xi-api-key": params.apiKey,
			},
			body: form,
			signal: params.signal,
		},
		"audio/mpeg",
	);
}

// ─── HeyGen Avatar Video (v2 Avatars/Voices + v3 Videos) ──────────────────────

interface HeygenAvatarsPayload {
	error?: string | null;
	data?: {
		avatars?: Array<{
			avatar_id?: string;
			avatar_name?: string;
			gender?: string;
			preview_image_url?: string;
			preview_video_url?: string;
			default_voice_id?: string;
		}>;
	};
}

interface HeygenVoicesPayload {
	error?: string | null;
	data?: {
		voices?: Array<{
			voice_id?: string;
			name?: string;
			language?: string;
			gender?: string;
			preview_audio_url?: string;
		}>;
	};
}

interface HeygenCreateVideoPayload {
	error?: { message?: string } | string | null;
	video_id?: string;
	data?: {
		video_id?: string;
	};
}

interface HeygenVideoStatusPayload {
	error?: { message?: string } | string | null;
	status?: string;
	video_url?: string;
	thumbnail_url?: string;
	duration?: number;
	data?: {
		video_id?: string;
		status?: string;
		video_url?: string;
		thumbnail_url?: string;
		duration?: number;
		error?: { message?: string } | string | null;
	};
}

export async function listHeyGenAvatars(
	apiKey: string,
	signal?: AbortSignal,
): Promise<HeygenAvatarOption[]> {
	const payload = await fetchJson<HeygenAvatarsPayload>(`${HEYGEN_API_ORIGIN}/v2/avatars`, {
		method: "GET",
		headers: {
			Accept: "application/json",
			"x-api-key": apiKey,
		},
		signal,
	});
	return (payload.data?.avatars ?? [])
		.filter((a): a is NonNullable<typeof a> & { avatar_id: string } => Boolean(a.avatar_id))
		.map((a) => ({
			avatarId: a.avatar_id,
			name: a.avatar_name || a.avatar_id,
			gender: a.gender,
			previewImageUrl: a.preview_image_url,
			previewVideoUrl: a.preview_video_url,
			defaultVoiceId: a.default_voice_id,
		}))
		.sort((a, b) => a.name.localeCompare(b.name));
}

export async function listHeyGenVoices(
	apiKey: string,
	signal?: AbortSignal,
): Promise<VoiceOption[]> {
	const payload = await fetchJson<HeygenVoicesPayload>(`${HEYGEN_API_ORIGIN}/v2/voices`, {
		method: "GET",
		headers: {
			Accept: "application/json",
			"x-api-key": apiKey,
		},
		signal,
	});
	return (payload.data?.voices ?? [])
		.filter((v): v is NonNullable<typeof v> & { voice_id: string } => Boolean(v.voice_id))
		.map((v) => ({
			id: v.voice_id,
			name: v.name || v.voice_id,
			language: v.language,
			gender: v.gender,
			previewUrl: v.preview_audio_url,
			source: "prebuilt" as const,
		}))
		.sort((a, b) => a.name.localeCompare(b.name));
}

export async function testHeyGenConnection(
	apiKey: string,
	signal?: AbortSignal,
): Promise<AudioConnectionTestResult> {
	try {
		const avatars = await listHeyGenAvatars(apiKey, signal);
		return {
			ok: true,
			providerId: "heygen",
			count: avatars.length,
			detail: `${avatars.length} avatar(s) available`,
		};
	} catch (error) {
		return {
			ok: false,
			providerId: "heygen",
			error: error instanceof Error ? error.message : String(error),
		};
	}
}

export async function createHeyGenAvatarVideo(params: {
	apiKey: string;
	avatarId: string;
	script?: string;
	voiceId?: string;
	audioUrl?: string;
	aspectRatio?: HeygenAspectRatio;
	background?: { value?: string; url?: string };
	signal?: AbortSignal;
}): Promise<{ videoId: string }> {
	if (!params.script && !params.audioUrl) {
		throw new Error("HeyGen video creation requires either a script or an audioUrl.");
	}
	const payload = await fetchJson<HeygenCreateVideoPayload>(`${HEYGEN_API_ORIGIN}/v3/videos`, {
		method: "POST",
		headers: {
			"Content-Type": "application/json",
			Accept: "application/json",
			"x-api-key": params.apiKey,
		},
		body: JSON.stringify({
			type: "avatar",
			avatar_id: params.avatarId,
			...(params.script ? { script: params.script } : {}),
			...(params.voiceId ? { voice_id: params.voiceId } : {}),
			...(params.audioUrl ? { audio_url: params.audioUrl } : {}),
			...(params.aspectRatio ? { aspect_ratio: params.aspectRatio } : {}),
			...(params.background ? { background: params.background } : {}),
		}),
		signal: params.signal,
	});
	const videoId = payload.data?.video_id ?? payload.video_id;
	if (!videoId) {
		throw new Error("HeyGen /v3/videos response contained no video_id.");
	}
	return { videoId };
}

export async function getHeyGenVideoStatus(params: {
	apiKey: string;
	videoId: string;
	signal?: AbortSignal;
}): Promise<HeygenVideoStatusResult> {
	const payload = await fetchJson<HeygenVideoStatusPayload>(
		`${HEYGEN_API_ORIGIN}/v3/videos/${encodeURIComponent(params.videoId)}`,
		{
			method: "GET",
			headers: {
				Accept: "application/json",
				"x-api-key": params.apiKey,
			},
			signal: params.signal,
		},
	);
	const data = payload.data ?? payload;
	const rawError = payload.data?.error ?? payload.error;
	const errorText =
		typeof rawError === "string"
			? rawError
			: rawError && typeof rawError === "object"
				? rawError.message
				: undefined;
	return {
		videoId: params.videoId,
		status: data.status || "unknown",
		videoUrl: data.video_url,
		thumbnailUrl: data.thumbnail_url,
		durationSec: typeof data.duration === "number" ? data.duration : undefined,
		...(errorText ? { error: errorText } : {}),
	};
}

export async function pollHeyGenVideo(params: {
	apiKey: string;
	videoId: string;
	intervalMs?: number;
	timeoutMs?: number;
	signal?: AbortSignal;
}): Promise<HeygenVideoStatusResult> {
	const intervalMs = params.intervalMs ?? 3000;
	const timeoutMs = params.timeoutMs ?? 300_000;
	const startedAt = Date.now();
	while (true) {
		params.signal?.throwIfAborted();
		const status = await getHeyGenVideoStatus({
			apiKey: params.apiKey,
			videoId: params.videoId,
			signal: params.signal,
		});
		if (status.status === "completed") return status;
		if (status.status === "failed" || status.status === "cancelled") {
			throw new Error(status.error || `HeyGen video ${params.videoId} ${status.status}`);
		}
		if (Date.now() - startedAt >= timeoutMs) {
			throw new Error(`HeyGen video ${params.videoId} timed out after ${timeoutMs} ms`);
		}
		await delay(intervalMs, undefined, { signal: params.signal });
	}
}

// ─── Local TTS (Kokoro & Piper via sherpa-onnx) ──────────────────────────────

export function localTtsModelDir(
	userDataPath: string,
	providerId: LocalTtsProviderId,
	modelId: string,
): string {
	return path.join(userDataPath, "models", "tts", providerId, modelId);
}

export function isLocalTtsModelInstalled(modelDir: string): boolean {
	if (!existsSync(modelDir)) return false;
	try {
		const entries = readdirSync(modelDir);
		return entries.some((name) => name.endsWith(".onnx"));
	} catch {
		return false;
	}
}

export function getLocalTtsModelStatus(
	userDataPath: string,
	providerId: LocalTtsProviderId,
	modelId?: string,
): LocalTtsModelStatus {
	const spec = getLocalTtsModelSpec(providerId, modelId);
	const modelDir = localTtsModelDir(userDataPath, providerId, spec.id);
	return {
		providerId,
		modelId: spec.id,
		installed: isLocalTtsModelInstalled(modelDir),
		modelDir,
		sizeMb: spec.sizeMb,
	};
}

export function listLocalTtsVoices(
	providerId: LocalTtsProviderId,
	modelId?: string,
): VoiceOption[] {
	const spec = getLocalTtsModelSpec(providerId, modelId);
	return spec.voices.map((v) => ({
		id: v.id,
		name: v.name,
		language: v.language,
		gender: v.gender,
		source: "local" as const,
	}));
}
