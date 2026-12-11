// Voice, Text-to-Speech (TTS) & HeyGen Avatar configuration section inside AI Settings.
//
// Reads and writes `audioConfig` + encrypted cloud credentials (`google`,
// `elevenlabs`, `heygen`) through `nativeBridgeClient.aiEdition`. Raw API keys
// are never returned by snapshots.

import { AlertCircle, Check, Download, Loader2, RefreshCw, Trash2, Unplug } from "lucide-react";
import { useCallback, useEffect, useId, useState } from "react";
import { toast } from "sonner";
import { useScopedT } from "@/contexts/I18nContext";
import { nativeBridgeClient } from "@/native/client";
import type {
	AiEditionAudioConfig,
	AiEditionAudioConfigPatch,
	AiEditionAudioConnectionTestResult,
	AiEditionAudioSnapshot,
	AiEditionHeygenAvatarOption,
	AiEditionVoiceOption,
} from "@/native/contracts";
import {
	type AudioProviderDefinition,
	type AudioProviderId,
	type CloudAudioProviderId,
	getAudioProviderDefinition,
	HEYGEN_ASPECT_RATIOS,
	type HeygenAspectRatio,
	isCloudAudioProviderId,
	isLocalTtsProviderId,
	TTS_PROVIDER_IDS,
	type TtsProviderId,
	VOICE_ENHANCEMENT_BACKENDS,
	type VoiceEnhancementBackend,
} from "../../../electron/ai-edition/audio-provider-registry";
import styles from "./NewEditorShell.module.css";

interface VoiceProviderSettingsProps {
	open: boolean;
	onSharedCredentialChanged?: () => void;
}

const CLOUD_DEFS: AudioProviderDefinition[] = (["google", "elevenlabs", "heygen"] as const)
	.map((id) => getAudioProviderDefinition(id))
	.filter((def): def is AudioProviderDefinition => Boolean(def));

const TTS_DEFS: AudioProviderDefinition[] = TTS_PROVIDER_IDS.map((id) =>
	getAudioProviderDefinition(id),
).filter((def): def is AudioProviderDefinition => Boolean(def));

export function VoiceProviderSettings({
	open,
	onSharedCredentialChanged,
}: VoiceProviderSettingsProps) {
	const te = useScopedT("editor");
	const ttsProviderSelectId = useId();
	const ttsModelSelectId = useId();
	const ttsVoiceSelectId = useId();
	const enhancementSelectId = useId();
	const heygenAvatarSelectId = useId();
	const heygenVoiceSelectId = useId();
	const heygenAspectSelectId = useId();

	const [snapshot, setSnapshot] = useState<AiEditionAudioSnapshot | null>(null);
	const [busy, setBusy] = useState(false);
	const [expandedProvider, setExpandedProvider] = useState<CloudAudioProviderId | null>(null);
	const [apiKeyDrafts, setApiKeyDrafts] = useState<Record<string, string>>({});
	const [testingProvider, setTestingProvider] = useState<AudioProviderId | null>(null);
	const [testResult, setTestResult] = useState<AiEditionAudioConnectionTestResult | null>(null);
	const [localModelBusy, setLocalModelBusy] = useState(false);

	const [voices, setVoices] = useState<AiEditionVoiceOption[]>([]);
	const [voicesLoading, setVoicesLoading] = useState(false);
	const [voicesError, setVoicesError] = useState<string | null>(null);

	const [heygenAvatars, setHeygenAvatars] = useState<AiEditionHeygenAvatarOption[]>([]);
	const [heygenVoices, setHeygenVoices] = useState<AiEditionVoiceOption[]>([]);
	const [heygenLoading, setHeygenLoading] = useState(false);

	const loadSnapshot = useCallback(async () => {
		try {
			const getter = nativeBridgeClient.aiEdition.audioGetSnapshot;
			if (!getter) {
				setSnapshot(null);
				return;
			}
			const next = await getter();
			setSnapshot(next);
		} catch {
			setSnapshot(null);
		}
	}, []);

	useEffect(() => {
		if (!open) {
			setExpandedProvider(null);
			setApiKeyDrafts({});
			setTestResult(null);
			return;
		}
		void loadSnapshot();
	}, [open, loadSnapshot]);

	const activeConfig: AiEditionAudioConfig | null = snapshot?.config ?? null;
	const connectedSet = new Set(snapshot?.connectedProviders ?? []);

	const refreshVoices = useCallback(async (providerId: TtsProviderId, modelId?: string) => {
		const lister = nativeBridgeClient.aiEdition.audioListVoices;
		if (!lister) return;
		setVoicesLoading(true);
		setVoicesError(null);
		try {
			const result = await lister(providerId, modelId);
			setVoices(result.voices);
			setVoicesError(result.error ?? null);
		} catch (err) {
			setVoices([]);
			setVoicesError(err instanceof Error ? err.message : String(err));
		} finally {
			setVoicesLoading(false);
		}
	}, []);

	const refreshHeygenLists = useCallback(async () => {
		const listAvatars = nativeBridgeClient.aiEdition.audioListHeygenAvatars;
		const listVoices = nativeBridgeClient.aiEdition.audioListVoices;
		if (!listAvatars || !listVoices) return;
		setHeygenLoading(true);
		try {
			const [avatarRes, voiceRes] = await Promise.all([listAvatars(), listVoices("heygen")]);
			setHeygenAvatars(avatarRes.avatars);
			setHeygenVoices(voiceRes.voices);
		} catch {
			setHeygenAvatars([]);
			setHeygenVoices([]);
		} finally {
			setHeygenLoading(false);
		}
	}, []);

	const activeTtsProvider = activeConfig?.ttsProvider;
	const activeTtsModel = activeConfig?.ttsModel;
	const isActiveCloudTtsConnected =
		activeTtsProvider && isCloudAudioProviderId(activeTtsProvider)
			? connectedSet.has(activeTtsProvider)
			: false;

	useEffect(() => {
		if (!open || !activeTtsProvider) return;
		if (!isLocalTtsProviderId(activeTtsProvider) && !isActiveCloudTtsConnected) {
			setVoices([]);
			setVoicesError(null);
			return;
		}
		void refreshVoices(activeTtsProvider, activeTtsModel);
	}, [open, activeTtsProvider, activeTtsModel, isActiveCloudTtsConnected, refreshVoices]);

	const heygenConnected = connectedSet.has("heygen");
	useEffect(() => {
		if (!open || !heygenConnected) {
			setHeygenAvatars([]);
			setHeygenVoices([]);
			return;
		}
		void refreshHeygenLists();
	}, [open, heygenConnected, refreshHeygenLists]);

	if (!snapshot || !activeConfig) return null;

	const updateConfig = async (patch: AiEditionAudioConfigPatch) => {
		setBusy(true);
		try {
			const result = await nativeBridgeClient.aiEdition.audioSetConfig(patch);
			if (!result.success || !result.snapshot) {
				toast.error(te("voiceSettings.saveFailed"), { description: result.error });
				return;
			}
			setSnapshot(result.snapshot);
			window.dispatchEvent(new Event("openscreen:audio-config-updated"));
		} catch (err) {
			toast.error(te("voiceSettings.saveFailed"), {
				description: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setBusy(false);
		}
	};

	const handleSaveKey = async (provider: AudioProviderDefinition) => {
		const providerId = provider.id as CloudAudioProviderId;
		const key = (apiKeyDrafts[providerId] ?? "").trim();
		if (!key) return;
		setBusy(true);
		try {
			const result = await nativeBridgeClient.aiEdition.audioSetApiKey(providerId, key);
			if (!result.success || !result.snapshot) {
				toast.error(te("voiceSettings.saveFailed"), { description: result.error });
				return;
			}
			setSnapshot(result.snapshot);
			window.dispatchEvent(new Event("openscreen:audio-config-updated"));
			setApiKeyDrafts((prev) => ({ ...prev, [providerId]: "" }));
			toast.success(te("voiceSettings.keySaved", { provider: provider.label }));
			if (provider.sharedLlmProviderId) {
				onSharedCredentialChanged?.();
			}
		} catch (err) {
			toast.error(te("voiceSettings.saveFailed"), {
				description: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setBusy(false);
		}
	};

	const handleRemoveKey = async (provider: AudioProviderDefinition) => {
		const providerId = provider.id as CloudAudioProviderId;
		setBusy(true);
		try {
			const result = await nativeBridgeClient.aiEdition.audioRemoveApiKey(providerId);
			if (!result.success || !result.snapshot) {
				toast.error(te("voiceSettings.saveFailed"), { description: result.error });
				return;
			}
			setSnapshot(result.snapshot);
			window.dispatchEvent(new Event("openscreen:audio-config-updated"));
			setTestResult((prev) => (prev?.providerId === providerId ? null : prev));
			toast.success(te("voiceSettings.keyRemoved", { provider: provider.label }));
			if (provider.sharedLlmProviderId) {
				onSharedCredentialChanged?.();
			}
		} catch (err) {
			toast.error(te("voiceSettings.saveFailed"), {
				description: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setBusy(false);
		}
	};

	const handleTestConnection = async (providerId: AudioProviderId) => {
		setTestingProvider(providerId);
		setTestResult(null);
		try {
			const res = await nativeBridgeClient.aiEdition.audioTestConnection(providerId);
			setTestResult(res);
		} catch (err) {
			setTestResult({
				ok: false,
				providerId,
				error: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setTestingProvider(null);
		}
	};

	const handleDownloadLocalModel = async () => {
		if (!isLocalTtsProviderId(activeConfig.ttsProvider)) return;
		const downloader = nativeBridgeClient.aiEdition.audioDownloadLocalTtsModel;
		if (!downloader) return;
		setLocalModelBusy(true);
		try {
			const res = await downloader(activeConfig.ttsProvider, activeConfig.ttsModel);
			if (!res.success || !res.snapshot) {
				toast.error(te("voiceSettings.saveFailed"), { description: res.error });
				return;
			}
			setSnapshot(res.snapshot);
			window.dispatchEvent(new Event("openscreen:audio-config-updated"));
			toast.success(te("voiceSettings.modelDownloaded"));
			void refreshVoices(activeConfig.ttsProvider, activeConfig.ttsModel);
		} catch (err) {
			toast.error(te("voiceSettings.saveFailed"), {
				description: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setLocalModelBusy(false);
		}
	};

	const handleRemoveLocalModel = async () => {
		if (!isLocalTtsProviderId(activeConfig.ttsProvider)) return;
		const remover = nativeBridgeClient.aiEdition.audioRemoveLocalTtsModel;
		if (!remover) return;
		setLocalModelBusy(true);
		try {
			const res = await remover(activeConfig.ttsProvider, activeConfig.ttsModel);
			if (!res.success || !res.snapshot) {
				toast.error(te("voiceSettings.saveFailed"), { description: res.error });
				return;
			}
			setSnapshot(res.snapshot);
			window.dispatchEvent(new Event("openscreen:audio-config-updated"));
			toast.success(te("voiceSettings.modelRemoved"));
		} catch (err) {
			toast.error(te("voiceSettings.saveFailed"), {
				description: err instanceof Error ? err.message : String(err),
			});
		} finally {
			setLocalModelBusy(false);
		}
	};

	const currentTtsDef = getAudioProviderDefinition(activeConfig.ttsProvider);
	const ttsModels = currentTtsDef?.models ?? [];
	const currentLocalStatus = isLocalTtsProviderId(activeConfig.ttsProvider)
		? snapshot.localModels.find((m) => m.providerId === activeConfig.ttsProvider)
		: undefined;
	const voiceIds = new Set(voices.map((v) => v.id));
	const elevenlabsConnected = connectedSet.has("elevenlabs");

	return (
		<section
			data-testid="voice-provider-settings"
			style={{
				marginTop: 20,
				paddingTop: 16,
				borderTop: "1px solid var(--line, rgba(127,127,127,0.2))",
			}}
		>
			<div className={styles.providerForm} style={{ padding: 0 }}>
				<div className={styles.title}>
					<h3>{te("voiceSettings.title")}</h3>
				</div>
				<p className={styles.hint}>{te("voiceSettings.description")}</p>

				<div className={styles.field}>
					<label>{te("voiceSettings.providersLabel")}</label>
					<div className={styles.providerGrid}>
						{CLOUD_DEFS.map((def) => {
							const isConnected = connectedSet.has(def.id as CloudAudioProviderId);
							const isExpanded = expandedProvider === def.id;
							return (
								<button
									key={def.id}
									type="button"
									data-testid={`voice-provider-card-${def.id}`}
									className={`${styles.providerCard} ${isExpanded ? styles.active : ""}`}
									onClick={() =>
										setExpandedProvider((prev) =>
											prev === def.id ? null : (def.id as CloudAudioProviderId),
										)
									}
								>
									<div className={styles.head}>
										<span className={styles.label}>{def.label}</span>
										<span
											className={`${styles.statusPill} ${isConnected ? styles.ready : styles.idle}`}
										>
											{isConnected ? <Check size={12} /> : null}
											{isConnected
												? te("voiceSettings.statusConnected")
												: te("voiceSettings.statusNotConnected")}
										</span>
									</div>
									<span className={styles.model}>
										{def.sharedLlmProviderId
											? te("voiceSettings.sharedWithGemini")
											: def.defaultModel}
									</span>
								</button>
							);
						})}
					</div>
				</div>

				{expandedProvider ? (
					<CloudAudioKeyEditor
						def={getAudioProviderDefinition(expandedProvider)!}
						isConnected={connectedSet.has(expandedProvider)}
						draft={apiKeyDrafts[expandedProvider] ?? ""}
						setDraft={(value) =>
							setApiKeyDrafts((prev) => ({ ...prev, [expandedProvider]: value }))
						}
						busy={busy}
						testing={testingProvider === expandedProvider}
						testResult={testResult?.providerId === expandedProvider ? testResult : null}
						onSave={() => void handleSaveKey(getAudioProviderDefinition(expandedProvider)!)}
						onRemove={() => void handleRemoveKey(getAudioProviderDefinition(expandedProvider)!)}
						onTest={() => void handleTestConnection(expandedProvider)}
					/>
				) : null}

				<div className={styles.field}>
					<label htmlFor={ttsProviderSelectId}>{te("voiceSettings.ttsProviderLabel")}</label>
					<select
						id={ttsProviderSelectId}
						data-testid="tts-provider-select"
						value={activeConfig.ttsProvider}
						disabled={busy}
						onChange={(e) => {
							const nextProvider = e.target.value as TtsProviderId;
							const nextModel =
								nextProvider === "kokoro"
									? activeConfig.localKokoroModelId
									: nextProvider === "piper"
										? activeConfig.localPiperModelId
										: undefined;
							void updateConfig({
								ttsProvider: nextProvider,
								...(nextModel ? { ttsModel: nextModel } : {}),
							});
						}}
					>
						{TTS_DEFS.map((def) => (
							<option key={def.id} value={def.id}>
								{def.label}
							</option>
						))}
					</select>
				</div>

				<div className={styles.field}>
					<label htmlFor={ttsModelSelectId}>{te("voiceSettings.ttsModelLabel")}</label>
					<select
						id={ttsModelSelectId}
						data-testid="tts-model-select"
						value={activeConfig.ttsModel}
						disabled={busy}
						onChange={(e) => {
							const model = e.target.value;
							const patch: AiEditionAudioConfigPatch = { ttsModel: model };
							if (activeConfig.ttsProvider === "kokoro") {
								patch.localKokoroModelId = model;
							} else if (activeConfig.ttsProvider === "piper") {
								patch.localPiperModelId = model;
							}
							void updateConfig(patch);
						}}
					>
						{ttsModels.map((model) => (
							<option key={model.id} value={model.id}>
								{model.label}
							</option>
						))}
					</select>
					{currentLocalStatus ? (
						<div
							style={{
								display: "flex",
								alignItems: "center",
								justifyContent: "space-between",
								gap: 8,
								marginTop: 4,
							}}
						>
							<p className={styles.hint} style={{ margin: 0 }} data-testid="local-tts-model-status">
								{currentLocalStatus.installed
									? te("voiceSettings.localModelStatusInstalled", {
											size: currentLocalStatus.sizeMb,
										})
									: te("voiceSettings.localModelStatusDownload", {
											size: currentLocalStatus.sizeMb,
										})}
							</p>
							{currentLocalStatus.installed ? (
								<button
									type="button"
									data-testid="remove-local-tts-model-btn"
									className={`${styles.btn} ${styles.btnSecondary}`}
									disabled={busy || localModelBusy}
									onClick={() => void handleRemoveLocalModel()}
								>
									<Trash2 size={12} />
									{te("voiceSettings.removeModel")}
								</button>
							) : (
								<button
									type="button"
									data-testid="download-local-tts-model-btn"
									className={`${styles.btn} ${styles.btnSecondary}`}
									disabled={busy || localModelBusy}
									onClick={() => void handleDownloadLocalModel()}
								>
									{localModelBusy ? (
										<Loader2 size={12} className="animate-spin" />
									) : (
										<Download size={12} />
									)}
									{localModelBusy
										? te("voiceSettings.downloadingModel")
										: te("voiceSettings.downloadModel")}
								</button>
							)}
						</div>
					) : null}
				</div>

				<div className={styles.field}>
					<label htmlFor={ttsVoiceSelectId}>{te("voiceSettings.ttsVoiceLabel")}</label>
					<div style={{ display: "flex", gap: 8, alignItems: "center" }}>
						{voices.length > 0 ? (
							<select
								id={ttsVoiceSelectId}
								data-testid="tts-voice-select"
								style={{ flex: 1 }}
								value={activeConfig.ttsVoiceId}
								disabled={busy}
								onChange={(e) => void updateConfig({ ttsVoiceId: e.target.value })}
							>
								{activeConfig.ttsVoiceId && !voiceIds.has(activeConfig.ttsVoiceId) ? (
									<option value={activeConfig.ttsVoiceId}>
										{te("voiceSettings.voiceCustomOption", { voice: activeConfig.ttsVoiceId })}
									</option>
								) : null}
								{voices.map((voice) => (
									<option key={voice.id} value={voice.id}>
										{voice.name}
										{voice.language ? ` · ${voice.language}` : ""}
									</option>
								))}
							</select>
						) : (
							<input
								id={ttsVoiceSelectId}
								data-testid="tts-voice-input"
								type="text"
								style={{ flex: 1 }}
								value={activeConfig.ttsVoiceId}
								placeholder={te("voiceSettings.voicePlaceholder")}
								disabled={busy}
								onChange={(e) => void updateConfig({ ttsVoiceId: e.target.value })}
							/>
						)}
						<button
							type="button"
							className={`${styles.btn} ${styles.btnSecondary}`}
							title={te("voiceSettings.refreshVoices")}
							aria-label={te("voiceSettings.refreshVoices")}
							disabled={busy || voicesLoading}
							onClick={() => void refreshVoices(activeConfig.ttsProvider, activeConfig.ttsModel)}
						>
							{voicesLoading ? (
								<Loader2 size={14} className="animate-spin" />
							) : (
								<RefreshCw size={14} />
							)}
						</button>
					</div>
					{voicesError ? <p className={styles.hint}>{voicesError}</p> : null}
				</div>

				<div className={styles.field}>
					<label htmlFor={enhancementSelectId}>{te("voiceSettings.enhancementLabel")}</label>
					<select
						id={enhancementSelectId}
						data-testid="voice-enhancement-select"
						value={activeConfig.voiceEnhancementBackend}
						disabled={busy}
						onChange={(e) =>
							void updateConfig({
								voiceEnhancementBackend: e.target.value as VoiceEnhancementBackend,
							})
						}
					>
						{VOICE_ENHANCEMENT_BACKENDS.map((backend) => {
							const disabledOption =
								backend.requiredProviderId === "elevenlabs" && !elevenlabsConnected;
							return (
								<option key={backend.id} value={backend.id} disabled={disabledOption}>
									{backend.id === "local"
										? te("voiceSettings.enhancementLocal")
										: te("voiceSettings.enhancementElevenlabs")}
								</option>
							);
						})}
					</select>
					<p className={styles.hint}>{te("voiceSettings.enhancementHint")}</p>
				</div>

				{heygenConnected ? (
					<div
						data-testid="heygen-defaults-section"
						style={{
							display: "grid",
							gap: 10,
							paddingTop: 10,
							borderTop: "1px solid var(--border-soft, rgba(127,127,127,0.16))",
						}}
					>
						<div className={styles.title} style={{ marginBottom: 0 }}>
							<h4 style={{ margin: 0, fontSize: 13, fontWeight: 600 }}>
								{te("voiceSettings.heygenSectionTitle")}
							</h4>
							<button
								type="button"
								className={`${styles.btn} ${styles.btnSecondary}`}
								title={te("voiceSettings.heygenRefreshAvatars")}
								aria-label={te("voiceSettings.heygenRefreshAvatars")}
								disabled={busy || heygenLoading}
								onClick={() => void refreshHeygenLists()}
							>
								{heygenLoading ? (
									<Loader2 size={14} className="animate-spin" />
								) : (
									<RefreshCw size={14} />
								)}
							</button>
						</div>

						<div className={styles.field}>
							<label htmlFor={heygenAvatarSelectId}>{te("voiceSettings.heygenAvatarLabel")}</label>
							{heygenAvatars.length > 0 ? (
								<select
									id={heygenAvatarSelectId}
									data-testid="heygen-avatar-select"
									value={activeConfig.heygen.avatarId}
									disabled={busy}
									onChange={(e) => {
										const avatarId = e.target.value;
										const matched = heygenAvatars.find((a) => a.avatarId === avatarId);
										void updateConfig({
											heygen: {
												avatarId,
												...(matched?.defaultVoiceId && !activeConfig.heygen.voiceId
													? { voiceId: matched.defaultVoiceId }
													: {}),
											},
										});
									}}
								>
									<option value="">{te("voiceSettings.heygenAvatarPlaceholder")}</option>
									{heygenAvatars.map((avatar) => (
										<option key={avatar.avatarId} value={avatar.avatarId}>
											{avatar.name}
										</option>
									))}
								</select>
							) : (
								<input
									id={heygenAvatarSelectId}
									data-testid="heygen-avatar-input"
									type="text"
									value={activeConfig.heygen.avatarId}
									placeholder={te("voiceSettings.heygenAvatarPlaceholder")}
									disabled={busy}
									onChange={(e) => void updateConfig({ heygen: { avatarId: e.target.value } })}
								/>
							)}
						</div>

						<div className={styles.field}>
							<label htmlFor={heygenVoiceSelectId}>{te("voiceSettings.heygenVoiceLabel")}</label>
							{heygenVoices.length > 0 ? (
								<select
									id={heygenVoiceSelectId}
									data-testid="heygen-voice-select"
									value={activeConfig.heygen.voiceId}
									disabled={busy}
									onChange={(e) => void updateConfig({ heygen: { voiceId: e.target.value } })}
								>
									<option value="">{te("voiceSettings.voicePlaceholder")}</option>
									{heygenVoices.map((voice) => (
										<option key={voice.id} value={voice.id}>
											{voice.name}
											{voice.language ? ` · ${voice.language}` : ""}
										</option>
									))}
								</select>
							) : (
								<input
									id={heygenVoiceSelectId}
									data-testid="heygen-voice-input"
									type="text"
									value={activeConfig.heygen.voiceId}
									placeholder={te("voiceSettings.voicePlaceholder")}
									disabled={busy}
									onChange={(e) => void updateConfig({ heygen: { voiceId: e.target.value } })}
								/>
							)}
						</div>

						<div className={styles.field}>
							<label htmlFor={heygenAspectSelectId}>
								{te("voiceSettings.heygenAspectRatioLabel")}
							</label>
							<select
								id={heygenAspectSelectId}
								data-testid="heygen-aspect-select"
								value={activeConfig.heygen.aspectRatio}
								disabled={busy}
								onChange={(e) =>
									void updateConfig({
										heygen: { aspectRatio: e.target.value as HeygenAspectRatio },
									})
								}
							>
								{HEYGEN_ASPECT_RATIOS.map((ratio) => (
									<option key={ratio} value={ratio}>
										{ratio}
									</option>
								))}
							</select>
						</div>
					</div>
				) : null}
			</div>
		</section>
	);
}

function CloudAudioKeyEditor({
	def,
	isConnected,
	draft,
	setDraft,
	busy,
	testing,
	testResult,
	onSave,
	onRemove,
	onTest,
}: {
	def: AudioProviderDefinition;
	isConnected: boolean;
	draft: string;
	setDraft: (value: string) => void;
	busy: boolean;
	testing: boolean;
	testResult: AiEditionAudioConnectionTestResult | null;
	onSave: () => void;
	onRemove: () => void;
	onTest: () => void;
}) {
	const te = useScopedT("editor");
	const inputId = useId();

	return (
		<div
			data-testid={`voice-provider-editor-${def.id}`}
			style={{
				display: "grid",
				gap: 10,
				padding: 12,
				borderRadius: 10,
				border: "1px solid var(--border-soft, rgba(127,127,127,0.2))",
				background: "var(--surface)",
			}}
		>
			<div className={styles.field}>
				<label htmlFor={inputId}>{def.label}</label>
				<input
					id={inputId}
					data-testid={`voice-api-key-input-${def.id}`}
					type="password"
					value={draft}
					placeholder={
						isConnected
							? te("voiceSettings.apiKeyStoredPlaceholder")
							: te("voiceSettings.apiKeyPlaceholder")
					}
					disabled={busy}
					onChange={(e) => setDraft(e.target.value)}
				/>
				<p className={styles.hint}>{def.setupHint}</p>
			</div>

			{testResult ? (
				<p
					data-testid={`voice-test-result-${def.id}`}
					className={testResult.ok ? styles.hint : styles.errorRow}
				>
					{testResult.ok ? (
						<>
							<Check size={14} style={{ verticalAlign: "middle", marginRight: 6 }} />
							{testResult.detail
								? te("voiceSettings.connectionOk", { detail: testResult.detail })
								: te("voiceSettings.connectionOkSimple")}
						</>
					) : (
						<>
							<AlertCircle size={14} style={{ verticalAlign: "middle", marginRight: 6 }} />
							{te("voiceSettings.connectionFailed", {
								error: testResult.error ?? "Unknown error",
							})}
						</>
					)}
				</p>
			) : null}

			<div className={styles.actions} style={{ marginTop: 0 }}>
				<div className={styles.actionsLeft}>
					{isConnected ? (
						<button
							type="button"
							data-testid={`voice-disconnect-${def.id}`}
							className={`${styles.btn} ${styles.dangerBtn}`}
							disabled={busy}
							onClick={onRemove}
						>
							<Unplug size={14} />
							{te("voiceSettings.removeKey")}
						</button>
					) : null}
				</div>
				{isConnected ? (
					<button
						type="button"
						data-testid={`voice-test-btn-${def.id}`}
						className={`${styles.btn} ${styles.btnSecondary}`}
						disabled={busy || testing}
						onClick={onTest}
					>
						{testing ? (
							<>
								<Loader2 size={14} className="animate-spin" />
								{te("voiceSettings.testingConnection")}
							</>
						) : (
							te("voiceSettings.testConnection")
						)}
					</button>
				) : null}
				<button
					type="button"
					data-testid={`voice-save-key-${def.id}`}
					className={`${styles.btn} ${styles.btnPrimary}`}
					disabled={busy || !draft.trim()}
					onClick={onSave}
				>
					<Check size={14} />
					{te("voiceSettings.saveKey")}
				</button>
			</div>
		</div>
	);
}
