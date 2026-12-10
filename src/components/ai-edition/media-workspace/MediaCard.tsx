import { Film, Image as ImageIcon, Pencil, Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { formatSeconds } from "@/lib/ai-edition/timeline/format";
import type { AssetTranscriptionView } from "@/lib/ai-edition/transcription/status";
import { formatBytes } from "@/utils/formatBytes";
import { TranscriptionStatusDot } from "../TranscriptionStatus";
import styles from "./MediaWorkspace.module.css";
import { useMediaPreview } from "./mediaThumbnailLoader";
import type { MediaWorkspaceCopy } from "./mediaWorkspaceCopy";
import {
	ASSET_MIME,
	formatClockTime,
	type MediaScope,
	type MediaWorkspaceItem,
	RECORDING_PATH_MIME,
} from "./mediaWorkspaceTypes";

const THUMB_GRADIENTS = [
	"linear-gradient(135deg, #254166, #142238)",
	"linear-gradient(135deg, #6b86cf, #3a4f83)",
	"linear-gradient(135deg, #5d7854, #24403a)",
	"linear-gradient(135deg, #8b9bdb, #5467dc)",
	"linear-gradient(135deg, #c68696, #744460)",
	"linear-gradient(135deg, #689b8d, #365d63)",
];

function hashIndex(input: string): number {
	let hash = 0;
	for (let i = 0; i < input.length; i += 1) {
		hash = (hash * 31 + input.charCodeAt(i)) | 0;
	}
	return Math.abs(hash) % THUMB_GRADIENTS.length;
}

export function MediaCard({
	item,
	scope,
	selected,
	expanded,
	busy,
	transcription,
	copy,
	onOpenDetail,
	onAddToTimeline,
	onImportOnly,
	onRename,
	onRemoveFromProject,
}: {
	item: MediaWorkspaceItem;
	scope: MediaScope;
	selected: boolean;
	expanded: boolean;
	busy: boolean;
	transcription: AssetTranscriptionView | null;
	copy: MediaWorkspaceCopy;
	onOpenDetail: (item: MediaWorkspaceItem) => void;
	onAddToTimeline: (item: MediaWorkspaceItem) => void;
	onImportOnly: (item: MediaWorkspaceItem) => void;
	onRename: (item: MediaWorkspaceItem) => void;
	onRemoveFromProject: (item: MediaWorkspaceItem) => void;
}) {
	const cardRef = useRef<HTMLElement | null>(null);
	const [visible, setVisible] = useState(typeof IntersectionObserver === "undefined");

	useEffect(() => {
		if (visible || typeof IntersectionObserver === "undefined") return;
		const node = cardRef.current;
		if (!node) return;
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) {
					setVisible(true);
					observer.disconnect();
				}
			},
			{ rootMargin: "200px" },
		);
		observer.observe(node);
		return () => observer.disconnect();
	}, [visible]);

	const preview = useMediaPreview(item.path, item.mtimeMs, item.sizeBytes, visible);
	const effectiveDurationSec =
		item.durationSec && item.durationSec > 0
			? item.durationSec
			: preview?.durationSec && preview.durationSec > 0
				? preview.durationSec
				: undefined;
	const gradient = THUMB_GRADIENTS[hashIndex(item.key)];

	const isProjectScope = scope === "project";
	const primaryTitle = isProjectScope ? item.displayName : item.readableTitle;
	const subFileLine = isProjectScope
		? item.fileName !== primaryTitle
			? item.fileName
			: null
		: item.customLabel
			? `${copy.projectRemarkPrefix(item.customLabel)} · ${item.fileName}`
			: item.fileName !== primaryTitle
				? item.fileName
				: null;

	const cardClassName = [
		styles.card,
		item.inTimeline ? styles.cardInTimeline : "",
		selected ? styles.cardSelected : "",
	]
		.filter(Boolean)
		.join(" ");

	return (
		<article
			ref={cardRef}
			draggable
			data-media-key={item.key}
			data-media-state={item.inTimeline ? "timeline" : item.asset ? "imported" : "library"}
			aria-current={selected ? "true" : undefined}
			className={cardClassName}
			title={item.path}
			onDragStart={(event) => {
				if (item.asset) {
					event.dataTransfer.setData(ASSET_MIME, item.asset.id);
				} else {
					event.dataTransfer.setData(RECORDING_PATH_MIME, item.path);
				}
				event.dataTransfer.effectAllowed = "copy";
			}}
		>
			<button
				type="button"
				className={styles.thumbButton}
				aria-label={`${copy.openDetailPrefix} ${primaryTitle}`}
				aria-expanded={expanded}
				onClick={() => onOpenDetail(item)}
			>
				{preview?.thumbnailUrl ? (
					<img src={preview.thumbnailUrl} alt="" className={styles.thumbImage} draggable={false} />
				) : (
					<div className={styles.thumbPlaceholder} style={{ background: gradient }}>
						{item.isStill ? (
							<ImageIcon size={28} strokeWidth={1.8} aria-hidden="true" />
						) : (
							<Film size={28} strokeWidth={1.8} aria-hidden="true" />
						)}
					</div>
				)}
				{item.timelineIndices.length > 0 ? (
					<span className={styles.orderBadge}>{copy.orderBadge(item.timelineIndices)}</span>
				) : null}
				{effectiveDurationSec !== undefined ? (
					<span className={styles.durationBadge}>{formatSeconds(effectiveDurationSec)}</span>
				) : null}
			</button>

			<div className={styles.cardBody}>
				<div className={styles.cardText}>
					<h3
						className={styles.cardName}
						title={primaryTitle}
						onClick={() => onOpenDetail(item)}
						onDoubleClick={() => {
							if (isProjectScope && item.asset) onRename(item);
						}}
					>
						{primaryTitle}
					</h3>
					{subFileLine ? (
						<div className={styles.cardSubFile} title={item.fileName}>
							{subFileLine}
						</div>
					) : null}
					<div className={styles.cardMeta}>
						{item.recordedAtMs !== null ? <time>{formatClockTime(item.recordedAtMs)}</time> : null}
						{item.sizeBytes !== undefined ? <span>{formatBytes(item.sizeBytes)}</span> : null}
						{item.isStill ? <span>{copy.stillBadge}</span> : null}
						{item.inTimeline ? (
							<span className={styles.inTimeline}>
								<span className={styles.inTimelineDot} aria-hidden="true" />
								{copy.inTimelineOrder(item.timelineIndices)}
							</span>
						) : item.asset ? (
							<span className={styles.inProject}>
								<span className={styles.inProjectDot} aria-hidden="true" />
								{copy.inProject}
							</span>
						) : null}
						{!item.isStill && transcription ? (
							<TranscriptionStatusDot view={transcription} />
						) : null}
					</div>
				</div>

				<div className={styles.cardActions}>
					{isProjectScope ? (
						<>
							{item.asset ? (
								<button
									type="button"
									className={styles.iconBtn}
									title={`${copy.renameAction} ${primaryTitle}`}
									aria-label={`${copy.renameAction} ${primaryTitle}`}
									onClick={(event) => {
										event.stopPropagation();
										onRename(item);
									}}
								>
									<Pencil size={13} aria-hidden="true" />
								</button>
							) : null}
							<button
								type="button"
								className={styles.iconBtn}
								title={`${copy.addToTimelineAction} ${primaryTitle}`}
								aria-label={`${copy.addToTimelineAction} ${primaryTitle}`}
								disabled={busy}
								onClick={(event) => {
									event.stopPropagation();
									onAddToTimeline(item);
								}}
							>
								<Plus size={14} aria-hidden="true" />
							</button>
							{item.asset && !item.inTimeline ? (
								<button
									type="button"
									className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
									title={`${copy.removeFromProjectAction} ${primaryTitle}`}
									aria-label={`${copy.removeFromProjectAction} ${primaryTitle}`}
									disabled={busy}
									onClick={(event) => {
										event.stopPropagation();
										onRemoveFromProject(item);
									}}
								>
									<X size={13} aria-hidden="true" />
								</button>
							) : null}
						</>
					) : (
						<>
							{!item.asset ? (
								<button
									type="button"
									className={styles.cardPillBtn}
									title={`${copy.importToProjectAction} ${primaryTitle}`}
									aria-label={`${copy.importToProjectAction} ${primaryTitle}`}
									disabled={busy}
									onClick={(event) => {
										event.stopPropagation();
										onImportOnly(item);
									}}
								>
									{copy.importShortAction}
								</button>
							) : null}
							<button
								type="button"
								className={styles.iconBtn}
								title={`${copy.addToTimelineAction} ${primaryTitle}`}
								aria-label={`${copy.addToTimelineAction} ${primaryTitle}`}
								disabled={busy}
								onClick={(event) => {
									event.stopPropagation();
									onAddToTimeline(item);
								}}
							>
								<Plus size={14} aria-hidden="true" />
							</button>
						</>
					)}
				</div>
			</div>
		</article>
	);
}
