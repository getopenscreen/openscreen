// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "@/contexts/I18nContext";
import type { AiEditionAudioSnapshot } from "@/native/contracts";

const mockAudio = vi.hoisted(() => ({
	snapshot: {
		config: {
			ttsProvider: "kokoro",
			ttsModel: "kokoro-multi-lang-v1_0",
			ttsVoiceId: "af_heart",
			localKokoroModelId: "kokoro-multi-lang-v1_0",
			localPiperModelId: "vits-piper-en_US-lessac-medium",
			voiceEnhancementBackend: "local",
			heygen: { avatarId: "", voiceId: "", aspectRatio: "16:9" },
		},
		connectedProviders: [],
		providerSummary: [
			{ providerId: "google", connected: false, sharedWithLlm: true },
			{ providerId: "elevenlabs", connected: false, sharedWithLlm: false },
			{ providerId: "heygen", connected: false, sharedWithLlm: false },
		],
		localModels: [
			{
				providerId: "kokoro",
				modelId: "kokoro-multi-lang-v1_0",
				installed: false,
				modelDir: "",
				sizeMb: 330,
			},
			{
				providerId: "piper",
				modelId: "vits-piper-en_US-lessac-medium",
				installed: false,
				modelDir: "",
				sizeMb: 64,
			},
		],
	} as AiEditionAudioSnapshot,
	audioGetSnapshot: vi.fn(),
	audioSetConfig: vi.fn(),
	audioSetApiKey: vi.fn(),
	audioRemoveApiKey: vi.fn(),
	audioTestConnection: vi.fn(),
	audioListVoices: vi.fn(),
	audioListHeygenAvatars: vi.fn(),
	audioDownloadLocalTtsModel: vi.fn(),
	audioRemoveLocalTtsModel: vi.fn(),
}));

vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: {
			audioGetSnapshot: mockAudio.audioGetSnapshot,
			audioSetConfig: mockAudio.audioSetConfig,
			audioSetApiKey: mockAudio.audioSetApiKey,
			audioRemoveApiKey: mockAudio.audioRemoveApiKey,
			audioTestConnection: mockAudio.audioTestConnection,
			audioListVoices: mockAudio.audioListVoices,
			audioListHeygenAvatars: mockAudio.audioListHeygenAvatars,
			audioDownloadLocalTtsModel: mockAudio.audioDownloadLocalTtsModel,
			audioRemoveLocalTtsModel: mockAudio.audioRemoveLocalTtsModel,
		},
	},
}));

vi.mock("sonner", () => ({
	toast: {
		success: vi.fn(),
		error: vi.fn(),
	},
}));

import { VoiceProviderSettings } from "./VoiceProviderSettings";

beforeEach(() => {
	mockAudio.snapshot = {
		config: {
			ttsProvider: "kokoro",
			ttsModel: "kokoro-multi-lang-v1_0",
			ttsVoiceId: "af_heart",
			localKokoroModelId: "kokoro-multi-lang-v1_0",
			localPiperModelId: "vits-piper-en_US-lessac-medium",
			voiceEnhancementBackend: "local",
			heygen: { avatarId: "", voiceId: "", aspectRatio: "16:9" },
		},
		connectedProviders: [],
		providerSummary: [
			{ providerId: "google", connected: false, sharedWithLlm: true },
			{ providerId: "elevenlabs", connected: false, sharedWithLlm: false },
			{ providerId: "heygen", connected: false, sharedWithLlm: false },
		],
		localModels: [
			{
				providerId: "kokoro",
				modelId: "kokoro-multi-lang-v1_0",
				installed: false,
				modelDir: "",
				sizeMb: 330,
			},
			{
				providerId: "piper",
				modelId: "vits-piper-en_US-lessac-medium",
				installed: false,
				modelDir: "",
				sizeMb: 64,
			},
		],
	};
	mockAudio.audioGetSnapshot.mockImplementation(() => Promise.resolve(mockAudio.snapshot));
	mockAudio.audioListVoices.mockResolvedValue({
		voices: [{ id: "af_heart", name: "Heart (EN-US)", language: "en-US", source: "local" }],
	});
	mockAudio.audioListHeygenAvatars.mockResolvedValue({
		avatars: [{ avatarId: "av_anna", name: "Anna", defaultVoiceId: "hv_1" }],
	});
	mockAudio.audioSetConfig.mockImplementation((patch) => {
		mockAudio.snapshot = {
			...mockAudio.snapshot,
			config: {
				...mockAudio.snapshot.config,
				...patch,
				heygen: { ...mockAudio.snapshot.config.heygen, ...patch.heygen },
			},
		};
		return Promise.resolve({ success: true, snapshot: mockAudio.snapshot });
	});
	mockAudio.audioSetApiKey.mockImplementation((providerId) => {
		const connectedProviders = Array.from(
			new Set([...mockAudio.snapshot.connectedProviders, providerId]),
		);
		mockAudio.snapshot = { ...mockAudio.snapshot, connectedProviders };
		return Promise.resolve({ success: true, snapshot: mockAudio.snapshot });
	});
	mockAudio.audioTestConnection.mockResolvedValue({
		ok: true,
		providerId: "google",
		detail: "Gemini Voices API reachable",
	});
	mockAudio.audioDownloadLocalTtsModel.mockImplementation((providerId, modelId) => {
		mockAudio.snapshot = {
			...mockAudio.snapshot,
			localModels: mockAudio.snapshot.localModels.map((model) =>
				model.providerId === providerId && (!modelId || model.modelId === modelId)
					? { ...model, installed: true, modelDir: `/models/tts/${providerId}/${model.modelId}` }
					: model,
			),
		};
		return Promise.resolve({ success: true, snapshot: mockAudio.snapshot });
	});
	mockAudio.audioRemoveLocalTtsModel.mockImplementation((providerId, modelId) => {
		mockAudio.snapshot = {
			...mockAudio.snapshot,
			localModels: mockAudio.snapshot.localModels.map((model) =>
				model.providerId === providerId && (!modelId || model.modelId === modelId)
					? { ...model, installed: false }
					: model,
			),
		};
		return Promise.resolve({ success: true, snapshot: mockAudio.snapshot });
	});
});

afterEach(() => {
	cleanup();
	vi.clearAllMocks();
});

describe("VoiceProviderSettings", () => {
	it("loads snapshot, saves a shared google API key, and notifies parent", async () => {
		const onSharedCredentialChanged = vi.fn();
		render(
			<I18nProvider>
				<VoiceProviderSettings open onSharedCredentialChanged={onSharedCredentialChanged} />
			</I18nProvider>,
		);

		await waitFor(() => {
			expect(screen.getByTestId("voice-provider-settings")).toBeInTheDocument();
		});
		expect(screen.getByTestId("local-tts-model-status")).toBeInTheDocument();

		fireEvent.click(screen.getByTestId("voice-provider-card-google"));
		fireEvent.change(screen.getByTestId("voice-api-key-input-google"), {
			target: { value: "AIza-test-key" },
		});
		fireEvent.click(screen.getByTestId("voice-save-key-google"));

		await waitFor(() => {
			expect(mockAudio.audioSetApiKey).toHaveBeenCalledWith("google", "AIza-test-key");
			expect(onSharedCredentialChanged).toHaveBeenCalledTimes(1);
		});

		fireEvent.click(screen.getByTestId("voice-test-btn-google"));
		await waitFor(() => {
			expect(screen.getByTestId("voice-test-result-google")).toHaveTextContent(
				/Gemini Voices API reachable/,
			);
		});
	});

	it("shows HeyGen defaults section when heygen is connected and updates TTS provider", async () => {
		mockAudio.snapshot.connectedProviders = ["heygen"];
		render(
			<I18nProvider>
				<VoiceProviderSettings open />
			</I18nProvider>,
		);

		await waitFor(() => {
			expect(screen.getByTestId("heygen-defaults-section")).toBeInTheDocument();
		});

		fireEvent.change(screen.getByTestId("tts-provider-select"), {
			target: { value: "piper" },
		});
		await waitFor(() => {
			expect(mockAudio.audioSetConfig).toHaveBeenCalledWith({
				ttsProvider: "piper",
				ttsModel: "vits-piper-en_US-lessac-medium",
			});
		});
	});

	it("downloads and removes the active local sherpa-onnx TTS model", async () => {
		render(
			<I18nProvider>
				<VoiceProviderSettings open />
			</I18nProvider>,
		);

		const downloadBtn = await screen.findByTestId("download-local-tts-model-btn");
		fireEvent.click(downloadBtn);

		await waitFor(() => {
			expect(mockAudio.audioDownloadLocalTtsModel).toHaveBeenCalledWith(
				"kokoro",
				"kokoro-multi-lang-v1_0",
			);
			expect(screen.getByTestId("remove-local-tts-model-btn")).toBeInTheDocument();
		});

		fireEvent.click(screen.getByTestId("remove-local-tts-model-btn"));
		await waitFor(() => {
			expect(mockAudio.audioRemoveLocalTtsModel).toHaveBeenCalledWith(
				"kokoro",
				"kokoro-multi-lang-v1_0",
			);
			expect(screen.getByTestId("download-local-tts-model-btn")).toBeInTheDocument();
		});
	});
});
