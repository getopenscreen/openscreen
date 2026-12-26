// The transcription section of AI settings: whether media is transcribed in the
// background as soon as it lands in a project, and inspection/removal of the
// downloaded speech models. The first run downloads the Whisper and Silero VAD
// models from huggingface.co, so automatic transcription defaults to off and
// enabling it or starting a run asks first (issues #1419, #1733).

import { useEffect, useRef, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { useTranscriptionStore } from "@/lib/ai-edition/store/transcriptionStore";
import { confirmSttModelDownload } from "@/lib/ai-edition/transcription/models";
import { formatBytes } from "@/utils/formatBytes";
import type { SttModelsInfo } from "../../../electron/stt/transcriptionContract";
import { ToggleField } from "./McpServerSettings";
import styles from "./NewEditorShell.module.css";

export function TranscriptionSettings() {
	const te = useScopedT("editor");
	const autoTranscribe = useTranscriptionStore((s) => s.autoTranscribe);
	const setAutoTranscribe = useTranscriptionStore((s) => s.setAutoTranscribe);

	const hasModelsApi =
		typeof window !== "undefined" && typeof window.electronAPI?.stt?.getModelsInfo === "function";
	const hasRemoveApi =
		typeof window !== "undefined" && typeof window.electronAPI?.stt?.removeModels === "function";

	const [modelsInfo, setModelsInfo] = useState<SttModelsInfo | null>(null);
	const [removing, setRemoving] = useState(false);
	const [removeError, setRemoveError] = useState<string | null>(null);
	const removingRef = useRef(false);
	const refreshIdRef = useRef(0);

	useEffect(() => {
		const getModelsInfo = window.electronAPI?.stt?.getModelsInfo;
		if (typeof getModelsInfo !== "function") return;
		let cancelled = false;
		const refreshModelsInfo = () => {
			const requestId = ++refreshIdRef.current;
			void getModelsInfo()
				.then((info) => {
					if (!cancelled && requestId === refreshIdRef.current) setModelsInfo(info);
				})
				.catch(() => {
					if (!cancelled && requestId === refreshIdRef.current) setModelsInfo(null);
				});
		};
		refreshModelsInfo();
		let sawModelPhase = false;
		const unsubscribe = window.electronAPI?.stt?.onStatus?.((event) => {
			if (event.phase === "model") {
				sawModelPhase = true;
			} else if (event.phase === "transcribe" && sawModelPhase) {
				sawModelPhase = false;
				refreshModelsInfo();
			}
		});
		return () => {
			cancelled = true;
			unsubscribe?.();
		};
	}, []);

	const handleToggleAutoTranscribe = async () => {
		if (removingRef.current) return;
		if (!useTranscriptionStore.getState().autoTranscribe) {
			const approved = await confirmSttModelDownload((size) =>
				te("transcriptionSettings.confirmDownload", { size }),
			);
			if (!approved || removingRef.current) return;
		}
		setAutoTranscribe(!useTranscriptionStore.getState().autoTranscribe);
	};

	const handleRemoveModels = async () => {
		if (removingRef.current) return;
		const removeModels = window.electronAPI?.stt?.removeModels;
		if (!modelsInfo || modelsInfo.diskBytes <= 0 || typeof removeModels !== "function") return;
		const size = formatBytes(modelsInfo.diskBytes);
		if (!window.confirm(te("transcriptionSettings.confirmRemoveModels", { size }))) return;
		removingRef.current = true;
		setRemoving(true);
		setRemoveError(null);
		try {
			const updated = await removeModels();
			refreshIdRef.current++;
			setModelsInfo(updated);
			if (useTranscriptionStore.getState().autoTranscribe) setAutoTranscribe(false);
		} catch {
			setRemoveError(te("transcriptionSettings.removeModelsFailed"));
		} finally {
			removingRef.current = false;
			setRemoving(false);
		}
	};

	return (
		<section
			data-testid="transcription-settings"
			style={{
				marginTop: 20,
				paddingTop: 16,
				borderTop: "1px solid var(--line, rgba(127,127,127,0.2))",
			}}
		>
			<div className={styles.providerForm} style={{ padding: 0 }}>
				<div className={styles.title}>
					<h3>{te("transcriptionSettings.title")}</h3>
				</div>
				<ToggleField
					label={te("transcriptionSettings.autoLabel")}
					text={te("transcriptionSettings.auto")}
					testId="auto-transcribe-toggle"
					on={autoTranscribe}
					disabled={removing}
					onToggle={() => void handleToggleAutoTranscribe()}
				/>
				{hasModelsApi && modelsInfo ? (
					<div className={styles.field} data-testid="stt-models-row">
						<label>{te("transcriptionSettings.modelsLabel")}</label>
						<div style={{ display: "flex", alignItems: "center", gap: 10 }}>
							<span
								data-testid="stt-models-status"
								style={{ font: "500 13px var(--font-body)", color: "var(--fg-2)" }}
							>
								{modelsInfo.diskBytes > 0
									? te("transcriptionSettings.modelsDownloaded", {
											size: formatBytes(modelsInfo.diskBytes),
										})
									: te("transcriptionSettings.modelsNotDownloaded", {
											size: formatBytes(modelsInfo.downloadBytes),
										})}
							</span>
							{modelsInfo.diskBytes > 0 && hasRemoveApi ? (
								<button
									type="button"
									data-testid="remove-stt-models-button"
									className={`${styles.btn} ${styles.btnSecondary}`}
									disabled={removing}
									onClick={() => void handleRemoveModels()}
								>
									{removing
										? te("transcriptionSettings.removingModels")
										: te("transcriptionSettings.removeModels")}
								</button>
							) : null}
						</div>
						{removeError ? (
							<p className={styles.hint} role="alert" style={{ color: "var(--danger, #e5484d)" }}>
								{removeError}
							</p>
						) : null}
					</div>
				) : null}
			</div>
		</section>
	);
}
