import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	type AxcutDocument,
	createEmptyDocument,
	documentSchema,
} from "../../src/lib/ai-edition/schema";
import { DocumentService } from "../ai-edition/document-service";
import {
	createOpenScreenMcpServer,
	createToolRunner,
	type McpApplyResult,
	type McpDocumentHost,
} from "./openscreen-mcp-server";
import {
	ENHANCE_VOICE_TOOL,
	GENERATE_SPEECH_TOOL,
	LIST_VOICE_PROVIDERS_TOOL,
	type VoiceMcpDeps,
} from "./voice-tools";

function fixtureDocument(projectId: string): AxcutDocument {
	const base = createEmptyDocument({
		title: projectId,
		projectId,
		createdAt: "2026-01-01T00:00:00.000Z",
	});
	return documentSchema.parse({
		...base,
		project: { ...base.project, primaryAssetId: "asset_1" },
		assets: [
			{
				id: "asset_1",
				kind: "video",
				label: "Rec",
				originalPath: "C:/tmp/rec.mp4",
				durationSec: 10,
				video: { width: 1920, height: 1080, fps: 30 },
			},
		],
		transcripts: [
			{
				assetId: "asset_1",
				language: "en",
				segments: [
					{
						id: "s1",
						kind: "speech",
						startSec: 0,
						endSec: 5,
						text: "Hello world",
						wordIds: ["w1", "w2"],
					},
				],
				words: [
					{ id: "w1", segmentId: "s1", startSec: 0, endSec: 2.5, text: "Hello" },
					{ id: "w2", segmentId: "s1", startSec: 2.5, endSec: 5, text: "world" },
				],
			},
		],
		timeline: {
			clips: [
				{
					id: "clip_1",
					assetId: "asset_1",
					sourceStartSec: 0,
					sourceEndSec: 10,
					timelineStartSec: 0,
					timelineEndSec: 10,
					wordRefs: [],
					origin: "user",
					reason: "",
				},
			],
			gaps: [],
			trimRanges: [],
			muteRanges: [],
			speedRanges: [],
			captionRanges: [],
		},
	});
}

class MemoryHost implements McpDocumentHost {
	document: AxcutDocument | null = null;
	revision = 1;
	async snapshot() {
		return this.document
			? { document: structuredClone(this.document), revision: this.revision }
			: null;
	}
	async apply(document: AxcutDocument): Promise<McpApplyResult> {
		this.document = document;
		this.revision += 1;
		return "applied";
	}
}

function makeVoiceDeps(): VoiceMcpDeps {
	return {
		getSnapshot: vi.fn().mockResolvedValue({
			config: {
				ttsProvider: "kokoro",
				ttsModel: "kokoro-multi-lang-v1_0",
				ttsVoiceId: "ff_siwis",
				localKokoroModelId: "kokoro-multi-lang-v1_0",
				localPiperModelId: "vits-piper-en_US-lessac-medium",
				voiceEnhancementBackend: "local",
				heygen: { avatarId: "av_anna", voiceId: "hv_1", aspectRatio: "16:9" },
			},
			connectedProviders: ["google", "elevenlabs", "heygen"],
			providerSummary: [
				{ providerId: "google", connected: true, sharedWithLlm: true },
				{ providerId: "elevenlabs", connected: true, sharedWithLlm: false },
				{ providerId: "heygen", connected: true, sharedWithLlm: false },
			],
			localModels: [
				{
					providerId: "kokoro",
					modelId: "kokoro-multi-lang-v1_0",
					installed: true,
					modelDir: "/models/tts/kokoro/kokoro-multi-lang-v1_0",
					sizeMb: 330,
				},
				{
					providerId: "piper",
					modelId: "vits-piper-en_US-lessac-medium",
					installed: false,
					modelDir: "/models/tts/piper/vits-piper-en_US-lessac-medium",
					sizeMb: 64,
				},
			],
		}),
		listVoices: vi.fn(async (providerId) => {
			if (providerId === "kokoro") {
				return {
					voices: [
						{ id: "ff_siwis", name: "Siwis (FR)", language: "fr-FR", source: "local" as const },
						{ id: "af_heart", name: "Heart (EN-US)", language: "en-US", source: "local" as const },
					],
				};
			}
			if (providerId === "elevenlabs") {
				return {
					voices: [
						{ id: "el_rachel", name: "Rachel", language: "en", source: "prebuilt" as const },
					],
				};
			}
			if (providerId === "google") {
				return {
					voices: [
						{ id: "Kore", name: "Kore (Firm)", language: "en-US", source: "prebuilt" as const },
					],
				};
			}
			return {
				voices: [
					{ id: "hv_1", name: "HeyGen Voice 1", language: "en", source: "prebuilt" as const },
				],
			};
		}),
		listHeygenAvatars: vi.fn().mockResolvedValue({
			avatars: [{ avatarId: "av_anna", name: "Anna Studio", defaultVoiceId: "hv_1" }],
		}),
		availableVoiceTreatments: () => ["fast", "quality", "enhance", "elevenlabs-isolation"],
		enhanceVoice: vi.fn().mockResolvedValue({ path: "C:/tmp/treated.mp4" }),
		synthesizeTts: vi.fn().mockResolvedValue({
			success: true,
			audioPath: "C:/tmp/voice-tts/kokoro_1234.wav",
			durationSec: 1.75,
			providerId: "kokoro",
			model: "kokoro-multi-lang-v1_0",
			voiceId: "ff_siwis",
			cached: false,
		}),
		generateHeygenAvatar: vi.fn().mockResolvedValue({
			success: true,
			videoPath: "C:/tmp/heygen/avatar_5678.mp4",
			durationSec: 2.2,
			videoId: "hg_1",
			cached: false,
		}),
		approveMedia: vi.fn(),
	};
}

function parseText(result: CallToolResult) {
	const part = result.content[0];
	return JSON.parse(part?.type === "text" ? part.text : "{}");
}

let dir: string;
let projects: DocumentService;

beforeEach(() => {
	dir = mkdtempSync(path.join(os.tmpdir(), "openscreen-mcp-voice-"));
	projects = new DocumentService(path.join(dir, "projects"), dir);
});

afterEach(() => {
	rmSync(dir, { recursive: true, force: true });
});

async function connectServer(host: MemoryHost, voiceTools: VoiceMcpDeps, editsAllowed = true) {
	const deps = {
		transport: "http" as const,
		host,
		projects,
		editsAllowed: () => editsAllowed,
		voiceTools,
		version: "2.5.0",
	};
	const server = createOpenScreenMcpServer(deps, createToolRunner(deps));
	const client = new Client({ name: "test-client", version: "1.0.0" });
	const [cTransport, sTransport] = InMemoryTransport.createLinkedPair();
	await Promise.all([server.connect(sTransport), client.connect(cTransport)]);
	return client;
}

describe("MCP voiceTools (listVoiceProviders, enhanceVoice, generateSpeech)", () => {
	it("registers all 3 tools with readOnly/mutating annotations and never leaks API keys", async () => {
		const host = new MemoryHost();
		const voiceTools = makeVoiceDeps();
		const client = await connectServer(host, voiceTools);

		const { tools } = await client.listTools();
		const listTool = tools.find((t) => t.name === LIST_VOICE_PROVIDERS_TOOL);
		const enhanceTool = tools.find((t) => t.name === ENHANCE_VOICE_TOOL);
		const speechTool = tools.find((t) => t.name === GENERATE_SPEECH_TOOL);

		expect(listTool?.annotations?.readOnlyHint).toBe(true);
		expect(enhanceTool?.annotations?.readOnlyHint).toBe(false);
		expect(speechTool?.annotations?.readOnlyHint).toBe(false);

		const res = (await client.callTool({
			name: LIST_VOICE_PROVIDERS_TOOL,
			arguments: { provider: "kokoro", language: "fr" },
		})) as CallToolResult;
		expect(res.isError).not.toBe(true);
		const raw = res.content[0]?.type === "text" ? res.content[0].text : "";
		expect(raw).not.toMatch(/apiKey|AIza|el-secret|hg-secret/);
		const parsed = JSON.parse(raw);
		expect(parsed.enhancement.cloudEnhancement.elevenlabsConnected).toBe(true);
		expect(parsed.ttsProviders[0].voices.map((v: { id: string }) => v.id)).toEqual(["ff_siwis"]);
	});

	it("gates enhanceVoice with MCP edits consent, cloud upload confirmation, and closed-project checkpoints", async () => {
		const host = new MemoryHost();
		host.document = fixtureDocument("p_open");
		const voiceTools = makeVoiceDeps();

		const lockedClient = await connectServer(host, voiceTools, false);
		const locked = (await lockedClient.callTool({
			name: ENHANCE_VOICE_TOOL,
			arguments: { mode: "quality", confirmMixedAudio: true },
		})) as CallToolResult;
		expect(locked.isError).toBe(true);
		expect(JSON.stringify(locked)).toContain("consent_required");

		const client = await connectServer(host, voiceTools, true);
		const noCloudConfirm = (await client.callTool({
			name: ENHANCE_VOICE_TOOL,
			arguments: { mode: "elevenlabs-isolation", confirmMixedAudio: true },
		})) as CallToolResult;
		expect(noCloudConfirm.isError).toBe(true);
		expect(parseText(noCloudConfirm).error).toMatch(/confirmCloudUpload/i);

		const applied = (await client.callTool({
			name: ENHANCE_VOICE_TOOL,
			arguments: {
				mode: "elevenlabs-isolation",
				confirmMixedAudio: true,
				confirmCloudUpload: true,
			},
		})) as CallToolResult;
		expect(applied.isError).not.toBe(true);
		expect(host.document.assets[0].voiceTreatment).toEqual({
			mode: "elevenlabs-isolation",
			path: "C:/tmp/treated.mp4",
		});

		const removed = (await client.callTool({
			name: ENHANCE_VOICE_TOOL,
			arguments: { mode: "original" },
		})) as CallToolResult;
		expect(removed.isError).not.toBe(true);
		expect(host.document.assets[0].voiceTreatment).toBeUndefined();

		// Closed project requires checkpoint before enhanceVoice runs
		await projects.saveProject(fixtureDocument("p_closed"));
		const noCheckpoint = (await client.callTool({
			name: ENHANCE_VOICE_TOOL,
			arguments: { projectId: "p_closed", mode: "fast", confirmMixedAudio: true },
		})) as CallToolResult;
		expect(noCheckpoint.isError).toBe(true);
		expect(JSON.stringify(noCheckpoint)).toContain("createCheckpoint");
		expect(voiceTools.enhanceVoice).toHaveBeenCalledTimes(1);
	});

	it("generates voiceover tracks with muteRecording and inserts spoken ext:<wordId> clips", async () => {
		const host = new MemoryHost();
		host.document = fixtureDocument("p_speech");
		const voiceTools = makeVoiceDeps();
		const client = await connectServer(host, voiceTools, true);

		const voRes = (await client.callTool({
			name: GENERATE_SPEECH_TOOL,
			arguments: {
				text: "Bonjour OpenScreen",
				mode: "voiceover",
				startSec: 2,
				muteRecording: true,
				gainDb: -1.5,
			},
		})) as CallToolResult;
		expect(voRes.isError).not.toBe(true);
		const voData = parseText(voRes);
		expect(voData.audioId).toBeTruthy();
		expect(voData.muteRecording).toBe(true);
		expect(voData.note).toContain("getAudioReport");
		expect(host.document.audioTracks[0]).toMatchObject({
			kind: "voiceover",
			muteRecording: true,
			gainDb: -1.5,
		});

		const insertRes = (await client.callTool({
			name: GENERATE_SPEECH_TOOL,
			arguments: {
				text: "inserted phrase",
				mode: "insert_at_word",
				anchorWordId: "w1",
				side: "after",
				visualMode: "heygen-avatar",
			},
		})) as CallToolResult;
		expect(insertRes.isError).not.toBe(true);
		const insertData = parseText(insertRes);
		expect(insertData.clipId).toBe("ext:synth_1");
		expect(insertData.avatarId).toBe("av_anna");
		expect(host.document.assets.find((a) => a.id === "ext:synth_1")?.tts?.visualMode).toBe(
			"heygen-avatar",
		);
	});
});
