import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	createHeyGenAvatarVideo,
	getHeyGenVideoStatus,
	getLocalTtsModelStatus,
	isolateAudioWithElevenLabs,
	listElevenLabsVoices,
	listGeminiVoices,
	listHeyGenAvatars,
	listHeyGenVoices,
	listLocalTtsVoices,
	pollHeyGenVideo,
	synthesizeElevenLabsSpeech,
	synthesizeGeminiSpeech,
	testElevenLabsConnection,
	testGeminiTtsConnection,
	testHeyGenConnection,
} from "./tts-providers";

const ORIGINAL_FETCH = globalThis.fetch;

afterEach(() => {
	vi.restoreAllMocks();
	globalThis.fetch = ORIGINAL_FETCH;
});

describe("tts-providers REST clients", () => {
	it("calls Gemini v1beta/interactions with speech_metadata and decodes WAV audio", async () => {
		const wavBytes = Buffer.from("RIFFtestWAVE");
		const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
			new Response(
				JSON.stringify({
					output_audio: {
						data: wavBytes.toString("base64"),
						mime_type: "audio/wav",
					},
				}),
				{ status: 200, headers: { "Content-Type": "application/json" } },
			),
		);

		const result = await synthesizeGeminiSpeech({
			apiKey: "gem-key",
			text: "Hello OpenScreen!",
			model: "gemini-3.8-flash-tts",
			voiceId: "Kore",
			style: "cheerful and clear",
		});

		expect(result.mimeType).toBe("audio/wav");
		expect(result.audioBuffer.equals(wavBytes)).toBe(true);
		const [url, init] = fetchSpy.mock.calls[0] as [string, RequestInit];
		expect(url).toBe("https://generativelanguage.googleapis.com/v1beta/interactions");
		expect((init.headers as Record<string, string>)["x-api-key"]).toBe("gem-key");
		const body = JSON.parse(String(init.body));
		expect(body.model).toBe("gemini-3.8-flash-tts");
		expect(body.input[0].content[0].annotations[0]).toEqual({
			type: "speech_metadata",
			style: "cheerful and clear",
		});
		expect(body.response_format).toEqual({ type: "audio", mime_type: "audio/wav" });
		expect(body.generation_config.speech_config).toEqual([{ voice: "Kore" }]);
	});

	it("lists Gemini voices via GET /v1beta/voices and falls back to prebuilt voices when empty", async () => {
		vi.spyOn(globalThis, "fetch")
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({
						voices: [
							{ id: "Kore", display_name: "Kore", language_code: "en-US", type: "prebuilt" },
						],
					}),
					{ status: 200 },
				),
			)
			.mockResolvedValueOnce(new Response(JSON.stringify({ voices: [] }), { status: 200 }));

		const live = await listGeminiVoices("gem-key");
		expect(live).toHaveLength(1);
		expect(live[0]).toMatchObject({ id: "Kore", language: "en-US", source: "prebuilt" });

		const fallback = await listGeminiVoices("gem-key");
		expect(fallback.length).toBeGreaterThanOrEqual(30);
		expect(fallback.some((v) => v.id === "Puck")).toBe(true);
	});

	it("tests Gemini TTS connection without throwing on HTTP error", async () => {
		vi.spyOn(globalThis, "fetch").mockResolvedValue(
			new Response(JSON.stringify({ error: { message: "API key invalid" } }), { status: 401 }),
		);
		const res = await testGeminiTtsConnection("bad-key");
		expect(res.ok).toBe(false);
		expect(res.error).toContain("401");
		expect(res.error).not.toContain("bad-key");
	});

	it("supports ElevenLabs voices, TTS synthesis, and Audio Isolation with xi-api-key", async () => {
		const fetchSpy = vi
			.spyOn(globalThis, "fetch")
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({
						voices: [{ voice_id: "v1", name: "Rachel", labels: { language: "en" } }],
					}),
					{ status: 200 },
				),
			)
			.mockResolvedValueOnce(
				new Response(Buffer.from("mp3-tts"), {
					status: 200,
					headers: { "Content-Type": "audio/mpeg" },
				}),
			)
			.mockResolvedValueOnce(
				new Response(Buffer.from("mp3-clean"), {
					status: 200,
					headers: { "Content-Type": "audio/mpeg" },
				}),
			);

		const conn = await testElevenLabsConnection("el-key");
		expect(conn).toMatchObject({ ok: true, providerId: "elevenlabs", count: 1 });

		const tts = await synthesizeElevenLabsSpeech({
			apiKey: "el-key",
			text: "Hi",
			voiceId: "v1",
			modelId: "eleven_multilingual_v2",
		});
		expect(tts.audioBuffer.toString()).toBe("mp3-tts");

		const isolated = await isolateAudioWithElevenLabs({
			apiKey: "el-key",
			audioBuffer: Buffer.from("noisy"),
		});
		expect(isolated.audioBuffer.toString()).toBe("mp3-clean");
		expect((fetchSpy.mock.calls[2][1]?.headers as Record<string, string>)["xi-api-key"]).toBe(
			"el-key",
		);
		expect(fetchSpy.mock.calls[2][0]).toBe("https://api.elevenlabs.io/v1/audio-isolation");
	});

	it("lists HeyGen avatars/voices and creates + polls v3 videos", async () => {
		vi.spyOn(globalThis, "fetch")
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({
						data: {
							avatars: [{ avatar_id: "av_1", avatar_name: "Anna", default_voice_id: "hv_1" }],
						},
					}),
					{ status: 200 },
				),
			)
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({
						data: { voices: [{ voice_id: "hv_1", name: "Jane", language: "English" }] },
					}),
					{ status: 200 },
				),
			)
			.mockResolvedValueOnce(
				new Response(JSON.stringify({ data: { video_id: "vid_123" } }), { status: 200 }),
			)
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({
						data: {
							video_id: "vid_123",
							status: "completed",
							video_url: "https://cdn.heygen.com/vid_123.mp4",
							duration: 4.2,
						},
					}),
					{ status: 200 },
				),
			);

		const avatars = await listHeyGenAvatars("hg-key");
		expect(avatars).toEqual([
			{
				avatarId: "av_1",
				name: "Anna",
				gender: undefined,
				previewImageUrl: undefined,
				previewVideoUrl: undefined,
				defaultVoiceId: "hv_1",
			},
		]);

		const voices = await listHeyGenVoices("hg-key");
		expect(voices[0]).toMatchObject({ id: "hv_1", name: "Jane" });

		const created = await createHeyGenAvatarVideo({
			apiKey: "hg-key",
			avatarId: "av_1",
			voiceId: "hv_1",
			script: "Welcome!",
			aspectRatio: "16:9",
		});
		expect(created.videoId).toBe("vid_123");

		const status = await pollHeyGenVideo({
			apiKey: "hg-key",
			videoId: "vid_123",
			intervalMs: 1,
		});
		expect(status).toMatchObject({
			videoId: "vid_123",
			status: "completed",
			videoUrl: "https://cdn.heygen.com/vid_123.mp4",
			durationSec: 4.2,
		});
	});

	it("reports HeyGen connection and status failures cleanly", async () => {
		vi.spyOn(globalThis, "fetch")
			.mockResolvedValueOnce(new Response("unauthorized", { status: 401 }))
			.mockResolvedValueOnce(
				new Response(
					JSON.stringify({ data: { status: "failed", error: { message: "bad avatar" } } }),
					{ status: 200 },
				),
			);

		const conn = await testHeyGenConnection("hg-bad");
		expect(conn.ok).toBe(false);

		const st = await getHeyGenVideoStatus({ apiKey: "hg-key", videoId: "vid_1" });
		expect(st.status).toBe("failed");
		expect(st.error).toBe("bad avatar");
	});
});

describe("local sherpa-onnx TTS status & voices", () => {
	it("detects missing vs installed .onnx models on disk and lists voices", async () => {
		const dir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-local-tts-"));
		try {
			const before = getLocalTtsModelStatus(dir, "kokoro", "kokoro-multi-lang-v1_0");
			expect(before.installed).toBe(false);

			await fs.mkdir(before.modelDir, { recursive: true });
			await fs.writeFile(path.join(before.modelDir, "model.onnx"), "stub");

			const after = getLocalTtsModelStatus(dir, "kokoro", "kokoro-multi-lang-v1_0");
			expect(after.installed).toBe(true);
			expect(listLocalTtsVoices("piper").length).toBeGreaterThan(0);
			expect(listElevenLabsVoices).toBeTypeOf("function");
		} finally {
			await fs.rm(dir, { recursive: true, force: true });
		}
	});
});
