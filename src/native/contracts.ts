import type {
	AudioProviderId,
	CloudAudioProviderId,
	HeygenAspectRatio,
	LocalTtsProviderId,
	TtsProviderId,
	VoiceEnhancementBackend,
} from "../../electron/ai-edition/audio-provider-registry";
import type { ChatExecutionStep } from "../lib/ai-edition/chatExecution";
import type { StylePreset, StylePresetAppearance } from "../lib/ai-edition/stylePresets";

export const NATIVE_BRIDGE_CHANNEL = "native-bridge:invoke";
export const NATIVE_BRIDGE_VERSION = 1;

export type NativePlatform = "darwin" | "win32" | "linux";
export type CursorProviderKind = "native" | "none";
export type NativeCursorType =
	| "arrow"
	| "text"
	| "pointer"
	| "crosshair"
	| "open-hand"
	| "closed-hand"
	| "resize-ew"
	| "resize-ns"
	| "resize-nesw"
	| "resize-nwse"
	| "move"
	| "not-allowed"
	| "wait"
	| "app-starting"
	| "help"
	| "up-arrow";

export interface CursorTelemetryPoint {
	timeMs: number;
	cx: number;
	cy: number;
	visible?: boolean;
}

export interface CursorRecordingSample extends CursorTelemetryPoint {
	assetId?: string | null;
	visible?: boolean;
	cursorType?: NativeCursorType | null;
	/** The full interaction contract the sidecar may carry; matches the renderer's
	 * CursorTelemetryPoint. The old narrow override ("move" | "click" | "mouseup")
	 * legitimized coercing every other click kind to "move" at parse time. */
	interactionType?: "move" | "click" | "double-click" | "right-click" | "middle-click" | "mouseup";
}

export interface NativeCursorAsset {
	id: string;
	platform: NativePlatform;
	imageDataUrl: string;
	width: number;
	height: number;
	hotspotX: number;
	hotspotY: number;
	scaleFactor?: number;
	cursorType?: NativeCursorType | null;
}

export interface CursorRecordingData {
	version: number;
	provider: CursorProviderKind;
	samples: CursorRecordingSample[];
	assets: NativeCursorAsset[];
}

export interface CursorCapabilities {
	telemetry: boolean;
	systemAssets: boolean;
	provider: CursorProviderKind;
}

export interface SystemCapabilities {
	bridgeVersion: typeof NATIVE_BRIDGE_VERSION;
	platform: NativePlatform;
	cursor: CursorCapabilities;
	project: {
		currentContext: boolean;
	};
}

export interface ProjectContext {
	currentProjectPath: string | null;
	currentVideoPath: string | null;
}

export interface ProjectPathResult {
	success: boolean;
	path?: string;
	message?: string;
	canceled?: boolean;
	error?: string;
}

export interface ProjectFileResult {
	success: boolean;
	path?: string;
	project?: unknown;
	/** Set when the file is a stored project's own file: load that project, never save it back. */
	storedProjectId?: string;
	message?: string;
	canceled?: boolean;
	error?: string;
}

// ---- Compositor view domain (Option A embed) -----------------------------
// Drives a native D3D11 compositor preview window embedded in the main app
// window. The Rust napi-rs addon (`compositor_view.node`) lives at
// `electron/native/compositor-view/` and is built OUT OF SCOPE for the TS
// layer; the service falls back to a safe no-op when the addon is absent so
// the renderer keeps running. Defined here (not in the addon .d.ts) so the
// renderer, the IPC contract, and the main-side service all import from a
// single TS source — never from the native `.d.ts`.

export interface CompositorViewRect {
	/** Device pixels, relative to the parent window's client area. */
	x: number;
	y: number;
	width: number;
	height: number;
}

export type CompositorParamValue = boolean | number | string;

export interface CompositorViewResult {
	id: number;
}

/** Which backend the native compositor runs on.
 *
 *  `"cpu"` = WARP rasterisation with software decode and encode, selected automatically
 *  when no usable D3D11 GPU is present. Output is identical to the GPU path — the effects
 *  all render — but the preview runs at roughly 8 fps with everything on and exports take
 *  minutes rather than seconds, so it is worth telling the user about.
 *
 *  `"none"` = no native compositor at all (addon absent: pure-web dev, jsdom). NOT a
 *  degraded-GPU signal — never warn on it. */
export type CompositorBackend = "hardware" | "cpu" | "none";

export interface CompositorBackendResult {
	backend: CompositorBackend;
}

/** Whether this machine can segment the camera, and if not, what is missing.
 *
 *  `"ready"` — runtime and model both present.
 *  `"no-runtime"` — no ONNX Runtime library. Upstream publishes none for Intel Macs, and a dev
 *  checkout or a `--dir` build has none staged either.
 *  `"no-model"` — the runtime is there but the `.onnx` does not resolve.
 *  `"none"` — no usable native addon: none loaded at all (the pure-web/dev case), or one
 *  too old to answer the probe. Not a degraded machine, and not a verdict on the runtime.
 *
 *  Asked rather than guessed. Gating on `process.platform` was wrong in both directions: it hid
 *  the control on a Linux box that could segment, and showed it on an Intel Mac that never can. */
export type SegmentationSupport = "ready" | "no-runtime" | "no-model" | "none";

export interface SegmentationSupportResult {
	support: SegmentationSupport;
}

/** A self-describing preview frame returned by `readFrame` (native → renderer): pixels
 *  (`data`, RGBA8, `width * height * 4` bytes) plus their dimensions and a monotonic
 *  generation. The hook keeps `gen` and passes it back as `sinceGen`; an unchanged frame
 *  is never re-delivered, so the whole per-frame copy cost vanishes while nothing moves. */
export interface CompositorFramePacket {
	gen: number;
	width: number;
	height: number;
	data: Buffer;
	/** The footage in this frame: its TL, TR, BR, BL corners (x, y as fractions of the frame,
	 *  eight numbers), where a privacy blur's gimbal goes. Absent before anything is composed. */
	footage?: number[] | null;
	/** The footage maps from those corners by their homography (real camera), not bilinearly. */
	footageProjective?: boolean;
	/** Where the view was when it composed this frame: the active clip in the scene's clips and
	 *  the screen frame's time in its source file. Absent from an older addon. */
	clipIndex?: number;
	sourceTimeSec?: number;
}

/** What travels with a preview frame handed over as a shared GPU texture (Windows): all a
 *  {@link CompositorFramePacket} says but the pixels, plus the view the frame belongs to. The
 *  main process sends it alongside the texture, to `electronAPI.onCompositorFrame`. */
export interface CompositorSharedFrameMeta {
	viewId: number;
	gen: number;
	width: number;
	height: number;
	footage: number[] | null;
	footageProjective: boolean;
	/** See {@link CompositorFramePacket.clipIndex}. */
	clipIndex?: number;
	sourceTimeSec?: number;
}

/** `readFrame`'s answer for a frame sent as a shared texture. The texture reached
 *  `onCompositorFrame` before this reply did, so only the generation is news here. */
export interface CompositorSharedFrameReceipt extends CompositorSharedFrameMeta {
	shared: true;
}

/** Un clip de la timeline pour l'export multiclip natif (fichiers screen+webcam + trim). */
export interface CompositorClipInput {
	screenPath: string;
	/** Recording that owns the cursor sidecar when screenPath is a derivative. */
	cursorSourcePath?: string;
	webcamPath: string;
	sourceStartSec: number;
	sourceEndSec: number;
	/** temps source webcam = temps source screen − ceci. */
	webcamOffsetSec: number;
	/** `true` when this clip's screen asset has a decodable audio track the native
	 *  compositor should mix into the export. `false` skips audio decode/encode/mux
	 *  for this clip entirely (and the webcam path never carries audio by product
	 *  convention). Populated by `buildSceneDescription` and `buildNativeClipList`;
	 *  see the comment on the producer side for the exact rule. */
	hasAudio: boolean;
}

/** Bilan d'un export natif (mesure enveloppante §10 : frames, durée, fps). */
export interface CompositorExportResult {
	frames: number;
	wallS: number;
	fps: number;
	/** Durée de la vidéo exportée (secondes) — distincte de `wallS` (temps de rendu réel). */
	videoDurationS: number;
}

/** Taille/cadence/codec de sortie voulus. Tout omis → 1920x1080 / fps du 1er clip / h264. */
export interface CompositorExportParams {
	width?: number;
	height?: number;
	fps?: number;
	/** "h264" | "h265" — pas de vp9 (aucun équivalent matériel AMF côté natif). */
	codec?: string;
	/** Débit vidéo visé (bits/s), d'après la taille ET la cadence
	 *  (`calculateMp4ExportSettings`). Omis → 8 Mb/s à 1080p quelle que soit la cadence. */
	bitrate?: number;
}

/** Sortie GIF native (le seul chemin GIF de l'app).
 *  Tout omis → 854×480, 12 fps, boucle infinie, dithering Floyd-Steinberg :
 *  12 fps est la cadence historique de `gif.js` côté renderer, et le
 *  dithering empêche un fond en dégradé de se découper en bandes sur la
 *  palette de 256 couleurs. */
export interface CompositorExportGifParams {
	width?: number;
	height?: number;
	fps?: number;
	/** Nombre de lectures du GIF : `0` ou omis = en boucle, `1` = une fois, `n` = n fois. */
	loopCount?: number;
	/** Floyd-Steinberg error diffusion à la quantification. `true` par défaut. */
	dither?: boolean;
}

/** Bilan d'un export GIF natif. Mêmes champs que `CompositorExportResult`
 *  plus la taille du fichier sur disque (le format est petit, la
 *  taille est une mesure d'utilité). */
export interface CompositorExportGifResult {
	frames: number;
	wallS: number;
	fps: number;
	/** Durée du GIF exporté (s) — distincte de `wallS` (temps de rendu réel). */
	videoDurationS: number;
	/** Taille du fichier `.gif` final sur disque (octets), mesurée après
	 *  le drop de l'encodeur (donc après le flush du trailer GIF89a). */
	fileBytes: number;
}

// ---- AI Edition domain (Phase 1+) -----------------------------------------
// v3/v4 AxcutDocument projects live under userData/projects/<id>.openscreen
// (older builds used <id>.axcut, migrated on access). Project ids are
// uuid-prefixed strings (e.g. "proj_<uuid>"). Asset ids likewise.

export interface AiEditionProjectSummary {
	id: string;
	title: string;
	updatedAt: string;
	assetCount: number;
}

export interface AiEditionAssetResult {
	assetId: string;
	document: unknown;
}

export interface AiEditionDocumentResult {
	success: boolean;
	document?: unknown;
	error?: string;
}

/** What happens to the recordings a project owns when it is deleted. */
export type AiEditionRecordingsDisposal = "keep" | "trash" | "permanent";

export interface AiEditionDeleteResult extends AiEditionDocumentResult {
	/** The recordings could not go to the Trash; nothing was deleted, and a permanent delete may be offered. */
	trashFailed?: boolean;
}

export interface AiEditionProjectRecordingsResult {
	success: boolean;
	count: number;
	sizeBytes: number;
	/** Titles of the other projects that keep some of this project's recordings in use. */
	keptFor: string[];
	/** Project files that did not parse. While there are some, every recording is kept. */
	unreadable: number;
	error?: string;
}

/** A take in OpenScreen's recordings folders. */
export interface AiEditionRecording {
	/** Names the take in a delete. */
	id: string;
	stem: string;
	/** Every file of the take: the video, its cursor and session files, a camera track. */
	files: string[];
	sizeBytes: number;
	/** The oldest modification time among its files, in ms. */
	recordedAt: number;
	/** Titles of the projects that use it. */
	usedBy: string[];
	/** Used by the project open in the editor, unsaved edits included: never deletable. */
	inOpenProject: boolean;
}

export interface AiEditionRecordingsListResult {
	success: boolean;
	recordings: AiEditionRecording[];
	/** Project files that did not parse: any recording may be in use by one of them. */
	unreadable: number;
	error?: string;
}

export interface AiEditionRecordingsDeleteResult {
	success: boolean;
	/** The Trash refused; a permanent delete may be offered for what is left. */
	trashFailed?: boolean;
	error?: string;
}

export interface AiEditionLlmConfig {
	provider: string;
	model: string;
	baseUrl?: string;
	reasoningEffort?: string;
	/** P2.5 — when false, the agent must ask before running write tools.
	 * Undefined means enabled (edits allowed, protected by checkpoints). */
	allowAgentEdits?: boolean;
}

export type AiEditionLlmCredentialKind = "api-key" | "codex" | "github-device" | "github-pat";

export interface AiEditionLlmSnapshot {
	config: AiEditionLlmConfig | null;
	connectedProviders: string[];
	availableProviders: Array<{ id: string; label: string; authKind: string }>;
	/** Per-provider credential metadata so the UI can show `Connect via OAuth` vs `Connect via API key`. */
	credentialSummary: Array<{
		providerId: string;
		connected: boolean;
		authKind: string;
		credentialKind: AiEditionLlmCredentialKind | null;
	}>;
}

export interface AiEditionLlmDisconnectResult {
	success: boolean;
	snapshot: AiEditionLlmSnapshot;
}

export interface AiEditionLlmProviderModelsResult {
	models: string[];
	error?: string;
}

export interface AiEditionHeygenDefaultsConfig {
	avatarId: string;
	voiceId: string;
	aspectRatio: HeygenAspectRatio;
}

export interface AiEditionAudioConfig {
	ttsProvider: TtsProviderId;
	ttsModel: string;
	ttsVoiceId: string;
	localKokoroModelId: string;
	localPiperModelId: string;
	voiceEnhancementBackend: VoiceEnhancementBackend;
	heygen: AiEditionHeygenDefaultsConfig;
}

export interface AiEditionAudioConfigPatch {
	ttsProvider?: TtsProviderId;
	ttsModel?: string;
	ttsVoiceId?: string;
	localKokoroModelId?: string;
	localPiperModelId?: string;
	voiceEnhancementBackend?: VoiceEnhancementBackend;
	heygen?: Partial<AiEditionHeygenDefaultsConfig>;
}

export interface AiEditionAudioProviderSummary {
	providerId: CloudAudioProviderId;
	connected: boolean;
	sharedWithLlm: boolean;
}

export interface AiEditionLocalTtsModelStatus {
	providerId: LocalTtsProviderId;
	modelId: string;
	installed: boolean;
	modelDir: string;
	sizeMb: number;
}

export interface AiEditionAudioSnapshot {
	config: AiEditionAudioConfig;
	connectedProviders: CloudAudioProviderId[];
	providerSummary: AiEditionAudioProviderSummary[];
	localModels: AiEditionLocalTtsModelStatus[];
}

export interface AiEditionAudioConfigMutationResult {
	success: boolean;
	snapshot?: AiEditionAudioSnapshot;
	error?: string;
}

export interface AiEditionVoiceOption {
	id: string;
	name: string;
	language?: string;
	gender?: string;
	accent?: string;
	description?: string;
	previewUrl?: string;
	source?: "prebuilt" | "custom" | "local";
}

export interface AiEditionHeygenAvatarOption {
	avatarId: string;
	name: string;
	gender?: string;
	previewImageUrl?: string;
	previewVideoUrl?: string;
	defaultVoiceId?: string;
}

export interface AiEditionAudioConnectionTestResult {
	ok: boolean;
	providerId: AudioProviderId;
	detail?: string;
	error?: string;
	count?: number;
}

export interface AiEditionAudioVoicesResult {
	voices: AiEditionVoiceOption[];
	error?: string;
}

export interface AiEditionHeygenAvatarsResult {
	avatars: AiEditionHeygenAvatarOption[];
	error?: string;
}

export interface AiEditionLocalTtsCatalogEntry {
	providerId: LocalTtsProviderId;
	modelId: string;
	label: string;
	languages: string[];
	sizeMb: number;
	installed: boolean;
	modelDir: string;
	voices: AiEditionVoiceOption[];
}

export interface AiEditionLocalTtsModelsResult {
	models: AiEditionLocalTtsCatalogEntry[];
}

export interface AiEditionLocalTtsModelMutationResult {
	success: boolean;
	snapshot?: AiEditionAudioSnapshot;
	error?: string;
}

export interface AiEditionTtsSynthesizePayload {
	text: string;
	providerId?: TtsProviderId;
	model?: string;
	voiceId?: string;
	style?: string;
	speed?: number;
	hostAssetPath?: string;
	autoDownloadLocalModel?: boolean;
}

export interface AiEditionTtsSynthesizeResult {
	success: boolean;
	audioPath?: string;
	durationSec?: number;
	providerId?: TtsProviderId;
	model?: string;
	voiceId?: string;
	cached?: boolean;
	error?: string;
}

export interface AiEditionHeygenGeneratePayload {
	script?: string;
	audioUrl?: string;
	avatarId?: string;
	voiceId?: string;
	aspectRatio?: HeygenAspectRatio;
	hostAssetPath?: string;
}

export interface AiEditionHeygenGenerateResult {
	success: boolean;
	videoPath?: string;
	durationSec?: number;
	videoId?: string;
	cached?: boolean;
	error?: string;
}

/** The local MCP server that offers the agent's tools to external MCP clients. */
export interface AiEditionMcpStatus {
	enabled: boolean;
	port: number;
	/** Whether clients may run the tools that change the project. Off by default. */
	allowEdits: boolean;
	running: boolean;
	/** `http://127.0.0.1:<port>/mcp` — what a client is pointed at. */
	url: string;
	/** Bearer token a client must send. Only filled in while the server is enabled. */
	token: string | null;
	/** Why the server is enabled but not running (port taken, keychain unavailable…). */
	error: string | null;
}

/**
 * Main → editor window: the MCP server reading or writing the live document.
 * The editor answers every request on `AI_EDITION_MCP_RESPONSE_CHANNEL`.
 */
export type AiEditionMcpHostRequest =
	| { requestId: string; op: "snapshot" }
	| { requestId: string; op: "apply"; document: unknown; expectedRevision: number }
	| {
			requestId: string;
			op: "transcribe";
			projectId: string;
			assetId: string;
			/** Absent: keep a transcript the asset has. */
			language?: string;
	  };

/**
 * How the editor's own transcription of an asset ended, for the MCP `transcribe` tool.
 * `unavailable`: the editor no longer holds that project, or the run was dropped.
 */
export type AiEditionMcpTranscription =
	| { status: "transcribed"; language: string; words: number }
	| { status: "failed"; failure: { kind: string; message: string } }
	| { status: "unavailable" };

export interface AiEditionMcpHostSnapshot {
	document: unknown;
	revision: number;
}

export type AiEditionMcpApplyResult = "applied" | "conflict" | "save-failed" | "no-live-document";

export interface AiEditionMcpHostResponse {
	requestId: string;
	result: AiEditionMcpHostSnapshot | null | AiEditionMcpApplyResult | AiEditionMcpTranscription;
}

/** Editor → main: `true` when an editor starts answering MCP requests, `false` when it stops. */
export const AI_EDITION_MCP_HOST_CHANNEL = "ai-edition.mcp-host";
export const AI_EDITION_MCP_REQUEST_CHANNEL = "ai-edition.mcp-request";
export const AI_EDITION_MCP_RESPONSE_CHANNEL = "ai-edition.mcp-response";
/** Editor → main: the id of the project the editor holds, or `null` when it holds none. */
export const AI_EDITION_OPEN_PROJECT_CHANNEL = "ai-edition.open-project";

/** One executed agent tool call, rendered as a compact "applied: …" line in
 * the chat panel (P1.7). */
export interface AiEditionToolCallSummary {
	name: string;
	summary: string;
}

/** Usage reported by observable model calls in one agent turn, not HTTP billing. */
export interface AgentTurnUsage {
	inputTokens: number;
	outputTokens: number;
	totalTokens: number;
	modelCallCount: number;
	countedCallCount: number;
	status: "complete" | "partial" | "unavailable";
	cachedInputTokens?: number;
	cacheCreationInputTokens?: number;
	reasoningOutputTokens?: number;
}

export interface AiEditionChatMessage {
	executionSteps?: ChatExecutionStep[];
	stopped?: boolean;
	/** Elapsed agent turn time, measured in the main process. Absent on older messages. */
	durationMs?: number;
	usage?: AgentTurnUsage;
	id: string;
	role: "user" | "assistant";
	content: string;
	createdAt: string;
	toolCalls?: AiEditionToolCallSummary[];
	/**
	 * id of the rewind-able document snapshot taken right before
	 * the user message triggered its chat turn. Non-null = the per-message
	 * ↩ button is shown. Matches axcut's Message.checkpointId.
	 */
	checkpointId?: string | null;
}

export interface AiEditionChatResult {
	cancelled?: boolean;
	userMessage?: AiEditionChatMessage;
	success: boolean;
	assistantMessage?: AiEditionChatMessage;
	/** Updated document when the agent ran write tools during this turn. */
	document?: unknown;
	toolCalls?: AiEditionToolCallSummary[];
	error?: string;
	/** Document checkpoint id recorded for the user message that triggered this turn (axcut parity). */
	userMessageCheckpointId?: string;
	/** Id the session stored the user's message under, once it did. The panel shows the message
	 *  before that under a local id, which a rewind cannot name. */
	userMessageId?: string;
}

export interface AiEditionChatRewindResult {
	success: true;
	document: unknown;
	messages: AiEditionChatMessage[];
	/** The user message content of the rewound turn, prefilled back into the composer. */
	prompt: string;
}

export interface AiEditionChatSessionSummary {
	id: string;
	projectId: string;
	title: string;
	createdAt: string;
	messageCount: number;
}

export interface AiEditionChatSession {
	id: string;
	projectId: string;
	title: string;
	createdAt: string;
	messages: AiEditionChatMessage[];
}

export interface AiEditionChatBudget {
	usedTokens: number;
	budgetTokens: number;
	ratio: number;
	/** Ratio * 100, clamped to 0..100 — what the "% context" pill shows. */
	fillPercent: number;
}

export interface AiEditionChatCompactResult {
	session: AiEditionChatSession;
	summaryMessageId: string | null;
	summary: string;
}

/**
 * Result of a caption translation run. `segments` maps TRANSCRIPT SEGMENT ID →
 * translated text; it is written into the document's caption translation layer,
 * never back onto the transcript. Partial maps are valid — a run that fails
 * halfway still returns what it managed to translate.
 */
export interface AiEditionCaptionTranslateResult {
	success: boolean;
	segments: Record<string, string>;
	/** Model that produced the translation, for provenance in the UI. */
	model?: string;
	error?: string;
}

// ---- Style presets domain -------------------------------------------------
// One `<name>.openscreenpreset` file per preset in Documents/OpenScreen Presets. The
// shape and its validation live in src/lib/ai-edition/stylePresets.ts, shared with main.

export type { StylePreset, StylePresetAppearance };

export interface StylePresetDeleteResult {
	success: true;
}

export interface StylePresetRevealResult {
	success: true;
}

export type NativeBridgeErrorCode =
	| "CANCELLED"
	| "INVALID_REQUEST"
	| "UNSUPPORTED_ACTION"
	| "NOT_FOUND"
	/** A style preset create/rename collided with an existing name (case-insensitive). */
	| "NAME_TAKEN"
	| "UNAVAILABLE"
	| "INTERNAL_ERROR";

export interface NativeBridgeError {
	code: NativeBridgeErrorCode;
	message: string;
	retryable: boolean;
}

export interface NativeBridgeMeta {
	version: typeof NATIVE_BRIDGE_VERSION;
	requestId: string;
	timestampMs: number;
}

export interface NativeBridgeSuccess<TData> {
	ok: true;
	data: TData;
	meta: NativeBridgeMeta;
}

export interface NativeBridgeFailure {
	ok: false;
	error: NativeBridgeError;
	meta: NativeBridgeMeta;
}

export type NativeBridgeResponse<TData = unknown> =
	| NativeBridgeSuccess<TData>
	| NativeBridgeFailure;

type EmptyPayload = Record<string, never>;

export type NativeBridgeRequest =
	| {
			domain: "system";
			action: "getPlatform";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "system";
			action: "getAssetBasePath";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "system";
			action: "getCapabilities";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "getCurrentContext";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "saveProjectFile";
			payload: {
				projectData: unknown;
				suggestedName?: string;
				existingProjectPath?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "loadProjectFile";
			payload?: {
				/** Folder to pre-fill the open dialog with, usually the user's
				 * last-opened project folder from userPreferences. */
				projectFolder?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "loadCurrentProjectFile";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "loadProjectFileFromPath";
			payload: { path: string };
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "setCurrentVideoPath";
			payload: {
				path: string;
			};
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "getCurrentVideoPath";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "project";
			action: "clearCurrentVideoPath";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "cursor";
			action: "getCapabilities";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "cursor";
			action: "getTelemetry";
			payload?: {
				videoPath?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "cursor";
			action: "getRecordingData";
			payload?: {
				videoPath?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.listProjects";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.get";
			payload: { projectId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.create";
			payload: { title?: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.save";
			payload: { document: unknown };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.delete";
			payload: { projectId: string; recordings?: AiEditionRecordingsDisposal };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.recordings";
			payload: { projectId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "recordings.list";
			/** The editor's live document: its takes are marked as not deletable. */
			payload?: { openDocument?: unknown };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "recordings.delete";
			payload: {
				ids: string[];
				disposal: Exclude<AiEditionRecordingsDisposal, "keep">;
				/** The editor's live document: a delete naming one of its takes is refused. */
				openDocument?: unknown;
			};
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.addAsset";
			payload: {
				projectId: string;
				path: string;
				label?: string;
				kind?: "video" | "audio";
				hasSystemAudio?: boolean;
			};
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "document.removeAsset";
			payload: { projectId: string; assetId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.getSnapshot";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.setConfig";
			payload: { config: AiEditionLlmConfig };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.setApiKey";
			payload: { providerId: string; apiKey: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.removeApiKey";
			payload: { providerId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.disconnect";
			payload: { providerId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "llm.listProviderModels";
			payload: { providerId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.getSnapshot";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.setConfig";
			payload: { patch: AiEditionAudioConfigPatch };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.setApiKey";
			payload: { providerId: CloudAudioProviderId; apiKey: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.removeApiKey";
			payload: { providerId: CloudAudioProviderId };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.testConnection";
			payload: { providerId: AudioProviderId };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.listVoices";
			payload: { providerId: AudioProviderId; modelId?: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.listHeygenAvatars";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.listLocalTtsModels";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.downloadLocalTtsModel";
			payload: { providerId: LocalTtsProviderId; modelId?: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.removeLocalTtsModel";
			payload: { providerId: LocalTtsProviderId; modelId?: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.synthesizeTts";
			payload: AiEditionTtsSynthesizePayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "audio.generateHeygenAvatar";
			payload: AiEditionHeygenGeneratePayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "mcp.getStatus";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "mcp.setEnabled";
			payload: { enabled: boolean };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "mcp.setPort";
			payload: { port: number };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "mcp.setAllowEdits";
			payload: { allowEdits: boolean };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "mcp.regenerateToken";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.run";
			payload: {
				runId: string;
				projectId: string;
				sessionId: string;
				message: string;
				/** Current AxcutDocument snapshot — enables the agent tool loop.
				 * When omitted the chat runs text-only (no tools). */
				document?: unknown;
			};
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.cancel";
			payload: { projectId: string; sessionId: string; runId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.undoLastBatch";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.listSessions";
			payload: { projectId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.createSession";
			payload: { projectId: string; title?: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.selectSession";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.renameSession";
			payload: { projectId: string; sessionId: string; title: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.deleteSession";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.budget";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.compact";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.rewind";
			payload: { projectId: string; sessionId: string; messageId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.contextUsage";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "chat.compactNow";
			payload: { projectId: string; sessionId: string };
			requestId?: string;
	  }
	| {
			domain: "aiEdition";
			action: "captions.translate";
			/** `segments` are TRANSCRIPT segments, sent by id so the reply can be
			 *  re-keyed exactly. Stateless: no projectId, and nothing is written to
			 *  the document on the main side. */
			payload: {
				segments: Array<{ id: string; text: string }>;
				targetLanguage: string;
				sourceLanguage?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "createView";
			/** F3: optional real-recording sources (screen + webcam, two separate H264 files) +
			 *  cursor telemetry; omitted → the POC fixture. The compositor renders OFFSCREEN
			 *  at `rect.width`x`rect.height`; no HWND/native-window-handle is carried over IPC
			 *  anymore (the addon no longer parents a top-level window). `rect.x` / `rect.y`
			 *  are vestigial — kept on the wire so the existing `CompositorViewRect` shape
			 *  stays source-compatible. */
			payload: {
				rect: CompositorViewRect;
				screenPath?: string;
				webcamPath?: string;
				cursorPath?: string;
			};
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "probeBackend";
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "probeSegmentation";
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "checkShaderEffect";
			/** An effect's code and declared parameters, as the agent tools check them, and whether
			 *  it carries an image (absent: it does not). */
			payload: { code: string; params: Array<{ name: string; type: string }>; image?: boolean };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "segmentFrame";
			/** One camera frame, 256x144 RGBA8 — the segmentation model's input size. */
			payload: { rgba: Uint8Array };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "setRect";
			payload: { id: number; rect: CompositorViewRect };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "readFrame";
			/** Polled every rAF tick (target ~30fps) by the renderer's
			 *  `useNativeCompositorView` hook. `sinceGen` is the generation the hook
			 *  last painted; native returns a {@link CompositorFramePacket} only when a
			 *  newer frame exists, else `null` (view absent, no frame yet, or the hook
			 *  already holds the current generation — the idle path, no buffer copied).
			 *  The nested `data` Buffer survives IPC via Electron's structured clone. */
			payload: { id: number; sinceGen: number };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			/** Back to read-back frames: a shared frame reached the canvas as nothing, i.e.
			 *  Chromium could not open the texture. */
			action: "stopSharedFrames";
			payload: { id: number };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "setParam";
			payload: { id: number; key: string; value: CompositorParamValue };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "setPlaying";
			payload: { id: number; playing: boolean };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "destroyView";
			payload: { id: number };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "exportMulti";
			payload: {
				exportId?: string;
				clips: CompositorClipInput[];
				outPath?: string;
				sceneJson?: string;
				params?: CompositorExportParams;
			};
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "presentTime";
			payload: { id: number; seconds: number };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "setScene";
			payload: { id: number; sceneJson: string };
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "setActiveClip";
			payload: {
				id: number;
				screenPath: string;
				webcamPath: string;
				webcamOffsetSec: number;
				/** Index in the sorted SceneDescription.clips stream (disambiguates shared assets). */
				clipIndex: number;
				/** Current screen-source time within the active clip's source window. */
				sourceTimeSec: number;
			};
			requestId?: string;
	  }
	| {
			domain: "compositor";
			action: "exportGif";
			/** Même payload que `exportMulti` : GIF et MP4 sont le même rendu
			 *  (`walk_composited_timeline` côté Rust) et ne diffèrent que par
			 *  l'encodeur. La scène porte fond / layout / webcam / curseur, donc
			 *  il n'y a aucune entrée spécifique au GIF. */
			payload: {
				exportId?: string;
				clips: CompositorClipInput[];
				outPath?: string;
				sceneJson?: string;
				params?: CompositorExportGifParams;
			};
			requestId?: string;
	  }
	| {
			domain: "compositor";
			/** Either format: the export ID names the job, MP4 or GIF. */
			action: "cancelExport";
			payload: { exportId: string };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "list";
			payload?: EmptyPayload;
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "create";
			payload: { name: string; appearance: StylePresetAppearance };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "rename";
			payload: { id: string; name: string };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "update";
			payload: { id: string; appearance: StylePresetAppearance };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "delete";
			payload: { id: string };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "setForNewProjects";
			/** `null` clears the mark: new projects then start from the last project's look. */
			payload: { id: string | null };
			requestId?: string;
	  }
	| {
			domain: "presets";
			action: "reveal";
			payload: { id: string };
			requestId?: string;
	  };

export type NativeBridgeEventName =
	| "project.contextChanged"
	| "cursor.providerChanged"
	| "cursor.telemetryLoaded"
	| "ai-edition.chat-event";

// streamed chat-progress event broadcast by runChat so the renderer
// can render text deltas + tool ops live instead of waiting for the final RPC
// return. Empty `assistant` slot + `kind: "error"` means the upstream
// provider failed and the toast was a side-channel; the renderer shows it
// inline so the chat doesn't appear to "echo back my question".
export type AiEditionChatEvent = { projectId: string; runId: string } & (
	| { kind: "executionStep"; sessionId: string; step: ChatExecutionStep }
	| { kind: "text"; sessionId: string; delta: string }
	| { kind: "thinking"; sessionId: string; delta: string }
	| { kind: "usage"; sessionId: string; usage: AgentTurnUsage }
	| { kind: "toolStart"; sessionId: string; name: string; args: unknown }
	| { kind: "toolEnd"; sessionId: string; name: string; ok: boolean; summary?: string }
	| { kind: "error"; sessionId: string; message: string }
	| { kind: "document"; sessionId: string; document: unknown }
);

export interface NativeBridgeEvent<TPayload = unknown> {
	name: NativeBridgeEventName;
	payload: TPayload;
	meta: NativeBridgeMeta;
}
