import { Download, Pencil, Plus, RotateCw, X } from "lucide-react";
import { type MutableRefObject, useMemo, useRef, useState } from "react";
import { Tooltip } from "@/components/ui/tooltip";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import { VOCABULARY_MAX_CHARS, withVocabulary } from "@/lib/ai-edition/document/transcript";
import type { TranscriptLanguageCode } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import {
	useAssetTranscriptions,
	useTranscriptionStore,
} from "@/lib/ai-edition/store/transcriptionStore";
import {
	languageLabel,
	sortedLanguageOptions,
} from "@/lib/ai-edition/transcription/languageLabels";
import {
	type AssetTranscriptionView,
	isSilentFailure,
	transcriptionFailureHintKey,
} from "@/lib/ai-edition/transcription/status";
import {
	TranscriptionProgressBar,
	TranscriptionStatusDot,
	useTranscriptionLabel,
} from "../TranscriptionStatus";
import { detectedLanguageForTranscript } from "../v4/MediaStage";
import styles from "./MediaWorkspace.module.css";
import type { MediaWorkspaceCopy } from "./mediaWorkspaceCopy";
import type { MediaWorkspaceItem } from "./mediaWorkspaceTypes";

export interface PendingVocabularySave {
	projectId: string;
	promise: Promise<boolean>;
}

export function MediaDetailPanel({
	item,
	copy,
	busy,
	hasProject,
	vocabularySaveRef,
	onClose,
	onAddToTimeline,
	onImportOnly,
	onRename,
}: {
	item: MediaWorkspaceItem;
	copy: MediaWorkspaceCopy;
	busy: boolean;
	hasProject: boolean;
	vocabularySaveRef?: MutableRefObject<PendingVocabularySave | undefined>;
	onClose: () => void;
	onAddToTimeline: (item: MediaWorkspaceItem) => void;
	onImportOnly: (item: MediaWorkspaceItem) => void;
	onRename: (item: MediaWorkspaceItem) => void;
}) {
	const t = useScopedT("editor");
	const { locale } = useI18n();
	const document = useProjectStore((state) => state.document);
	const saveDocument = useProjectStore((state) => state.saveDocument);
	const transcriptions = useAssetTranscriptions();
	const requestTranscription = useTranscriptionStore((state) => state.request);
	const transcriptionLabel = useTranscriptionLabel();
	const fallbackVocabularySave = useRef<PendingVocabularySave | undefined>(undefined);
	const sharedVocabularySave = vocabularySaveRef ?? fallbackVocabularySave;
	const [lang, setLang] = useState<TranscriptLanguageCode>("auto");

	const regenLanguageOptions = useMemo(
		() => sortedLanguageOptions(locale, t("mediaStage.auto")),
		[locale, t],
	);

	const asset = item.asset;
	const transcript = asset
		? (document?.transcripts?.find((entry) => entry.assetId === asset.id) ?? null)
		: null;
	const detectedLanguage = detectedLanguageForTranscript(transcript);
	const selectedTranscription: AssetTranscriptionView = asset
		? (transcriptions[asset.id] ?? { assetId: asset.id, status: "idle" })
		: { assetId: "", status: "idle" };
	const selectedBusy =
		selectedTranscription.status === "running" || selectedTranscription.status === "queued";
	const failureHintKey = selectedTranscription.failure
		? transcriptionFailureHintKey(selectedTranscription.failure)
		: null;

	function saveProjectVocabulary(nextValue: string) {
		const latest = useProjectStore.getState().document;
		const next = latest && withVocabulary(latest, nextValue);
		if (next) {
			sharedVocabularySave.current = {
				projectId: next.project.id,
				promise: saveDocument(next, { history: true }),
			};
		}
	}

	const statusClass =
		selectedTranscription.status === "failed" && !isSilentFailure(selectedTranscription)
			? styles.statusDanger
			: selectedTranscription.status === "ready"
				? styles.statusReady
				: styles.statusAccent;

	const headingName = asset ? item.displayName : item.readableTitle;

	return (
		<aside className={styles.detailPanel} aria-label={copy.detailTitle}>
			<div className={styles.detailHeader}>
				<h2>{copy.detailTitle}</h2>
				<button
					type="button"
					className={styles.closeBtn}
					title={copy.detailClose}
					aria-label={copy.detailClose}
					onClick={onClose}
				>
					<X size={15} aria-hidden="true" />
				</button>
			</div>

			<div className={styles.detailNameRow}>
				<p className={styles.detailName} title={item.path}>
					{headingName}
				</p>
				{asset ? (
					<button
						type="button"
						className={styles.iconBtn}
						title={`${copy.renameAction} ${headingName}`}
						aria-label={`${copy.renameAction} ${headingName}`}
						onClick={() => onRename(item)}
					>
						<Pencil size={13} aria-hidden="true" />
					</button>
				) : null}
			</div>
			<p className={styles.detailRawFile} title={item.path}>
				{copy.rawFileLabel}: {item.fileName}
			</p>

			<div className={styles.statusRow}>
				{item.inTimeline ? (
					<span className={`${styles.statusPill} ${styles.statusAccent}`}>
						{copy.inTimelineOrder(item.timelineIndices)}
					</span>
				) : asset ? (
					<span className={`${styles.statusPill} ${styles.statusNeutral}`}>{copy.inProject}</span>
				) : (
					<span className={`${styles.statusPill} ${styles.statusNeutral}`}>
						{copy.notImportedStatus}
					</span>
				)}
				{item.hasCameraCompanion ? (
					<span className={`${styles.statusPill} ${styles.statusNeutral}`}>
						{copy.cameraLinked}
					</span>
				) : null}
			</div>

			<button
				type="button"
				className={styles.detailPrimaryBtn}
				disabled={busy}
				onClick={() => onAddToTimeline(item)}
			>
				<Plus size={14} aria-hidden="true" />
				{copy.addToTimelineAction}
			</button>

			{!asset ? (
				<>
					<button
						type="button"
						className={styles.detailSecondaryBtn}
						disabled={busy}
						onClick={() => onImportOnly(item)}
					>
						<Download size={14} aria-hidden="true" />
						{busy ? copy.importing : copy.importToProjectAction}
					</button>
					<p className={styles.mutedText}>
						{hasProject ? copy.notImportedHint : copy.openProjectFirst}
					</p>
				</>
			) : item.isStill ? null : (
				<>
					<div className={styles.statusRow}>
						<span className={`${styles.statusPill} ${statusClass}`}>
							<TranscriptionStatusDot view={selectedTranscription} size={5} />
							{transcriptionLabel(selectedTranscription)}
						</span>
						{detectedLanguage ? (
							<span className={`${styles.statusPill} ${styles.statusReady}`}>
								{t("mediaStage.detectedLanguage", {
									language: languageLabel(detectedLanguage, locale),
								})}
							</span>
						) : null}
					</div>

					<TranscriptionProgressBar view={selectedTranscription} />

					{selectedTranscription.failure ? (
						<p className={styles.mutedText}>
							{failureHintKey ? t(failureHintKey) : selectedTranscription.failure.message}
						</p>
					) : null}

					<label>
						<span className={styles.fieldLabel}>{t("mediaStage.namesAndTerms")}</span>
						<textarea
							key={`${document?.project.id}:${document?.project.vocabulary ?? ""}`}
							className={styles.termsInput}
							defaultValue={document?.project.vocabulary ?? ""}
							maxLength={VOCABULARY_MAX_CHARS}
							rows={2}
							spellCheck={false}
							onBlur={(event) => saveProjectVocabulary(event.target.value)}
						/>
					</label>

					<div>
						<label className={styles.fieldLabel} htmlFor="media-workspace-regen-lang">
							{t("mediaStage.regenerateAs")}
						</label>
						<div className={styles.regenRow}>
							<select
								id="media-workspace-regen-lang"
								className={styles.regenSelect}
								value={lang}
								onChange={(event) => setLang(event.target.value as TranscriptLanguageCode)}
							>
								{regenLanguageOptions.map(({ code, label }) => (
									<option key={code} value={code}>
										{label}
									</option>
								))}
							</select>
							<Tooltip content={t("mediaStage.regenerateTip")}>
								<button
									type="button"
									className={styles.regenBtn}
									aria-label={t("mediaStage.regenerate")}
									aria-disabled={selectedBusy || undefined}
									style={{
										cursor: selectedBusy ? "not-allowed" : "pointer",
										opacity: selectedBusy ? 0.6 : 1,
									}}
									onClick={
										selectedBusy
											? undefined
											: async () => {
													const pending = sharedVocabularySave.current;
													if (pending && pending.projectId === document?.project.id) {
														sharedVocabularySave.current = undefined;
														if ((await pending.promise) === false) return;
													}
													void requestTranscription(asset.id, lang);
												}
									}
								>
									<RotateCw
										size={14}
										className={selectedBusy ? "animate-spin" : undefined}
										aria-hidden="true"
									/>
								</button>
							</Tooltip>
						</div>
					</div>

					<div className={styles.transcriptBox}>
						{transcript ? (
							(transcript.segments ?? [])
								.map((segment) => (segment as { text?: string }).text ?? "")
								.join(" ") || t("mediaStage.transcriptEmpty")
						) : (
							<span className={styles.mutedText}>
								{selectedBusy
									? transcriptionLabel(selectedTranscription)
									: isSilentFailure(selectedTranscription)
										? t("mediaStage.noAudioTrackHint")
										: selectedTranscription.status === "failed"
											? t("mediaStage.generationFailedHint")
											: t("mediaStage.notGeneratedHint")}
							</span>
						)}
					</div>
				</>
			)}
		</aside>
	);
}
