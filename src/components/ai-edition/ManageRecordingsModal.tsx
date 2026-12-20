import { Check, FolderSearch, Loader2, Square, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { ContextMenu, useContextMenu } from "@/components/ui/context-menu";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import { menuIcon, sourceFileEntries } from "@/lib/contextMenuActions";
import type {
	AiEditionRecording,
	AiEditionRecordingsDeleteResult,
	AiEditionRecordingsListResult,
} from "@/native/contracts";
import { formatBytes } from "@/utils/formatBytes";
import { getPlatform } from "@/utils/platformUtils";
import { ModalShell } from "./Modals";
import styles from "./NewEditorShell.module.css";

interface ManageRecordingsModalProps {
	open: boolean;
	onClose: () => void;
	loadRecordings: () => Promise<AiEditionRecordingsListResult>;
	deleteRecordings: (
		ids: string[],
		disposal: "trash" | "permanent",
	) => Promise<AiEditionRecordingsDeleteResult>;
	onReveal?: (filePath: string) => void | Promise<unknown>;
}

const VIDEO_EXTENSIONS = [".mp4", ".webm", ".mov"];

/** The screen video itself, when the take still has one (as opposed to only a sidecar). */
function findScreenVideo(recording: AiEditionRecording): string | undefined {
	const lowerStem = recording.stem.toLowerCase();
	return recording.files.find((file) => {
		const lower = file.toLowerCase();
		return VIDEO_EXTENSIONS.some((ext) => lower.endsWith(`${lowerStem}${ext}`));
	});
}

/** The screen video, which is what "Show in folder" points at. */
function screenVideo(recording: AiEditionRecording): string {
	return findScreenVideo(recording) ?? recording.files[0];
}

/** The camera track recorded beside the screen video, when the take has one. */
function webcamTrack(recording: AiEditionRecording): string | undefined {
	return recording.files.find((file) => {
		const lower = file.toLowerCase();
		return VIDEO_EXTENSIONS.some((ext) => lower.endsWith(`-webcam${ext}`));
	});
}

const mutedLine = {
	font: "400 12px/1.4 var(--font-body)",
	color: "var(--muted)",
} as const;

export function ManageRecordingsModal({
	open,
	onClose,
	loadRecordings,
	deleteRecordings,
	onReveal,
}: ManageRecordingsModalProps) {
	const { locale } = useI18n();
	const t = useScopedT("editor");
	const tc = useScopedT("common");
	const [listing, setListing] = useState<AiEditionRecordingsListResult | null>(null);
	const [selected, setSelected] = useState<Set<string>>(() => new Set());
	const [confirming, setConfirming] = useState(false);
	const [trashFailed, setTrashFailed] = useState(false);
	const [deleting, setDeleting] = useState(false);
	const recycleBin = getPlatform() === "win32";
	// Bumped on every reload: only the latest listing may land.
	const loadSeq = useRef(0);
	// Bumped whenever the selection or the confirmation changes: a delete result only applies to
	// the confirmation it was started from.
	const confirmSeq = useRef(0);

	const resetConfirm = useCallback(() => {
		confirmSeq.current++;
		setConfirming(false);
		setTrashFailed(false);
	}, []);

	const reload = useCallback(async () => {
		const seq = ++loadSeq.current;
		let result: AiEditionRecordingsListResult;
		try {
			result = await loadRecordings();
		} catch (error) {
			result = { success: false, recordings: [], unreadable: 0, error: String(error) };
		}
		if (seq !== loadSeq.current) return;
		setListing(result);
		// A take deleted elsewhere, or now used by the open project, drops out of the selection.
		const ids = new Set(result.recordings.filter((r) => !r.inOpenProject).map((r) => r.id));
		setSelected((prev) => new Set([...prev].filter((id) => ids.has(id))));
	}, [loadRecordings]);

	useEffect(() => {
		if (!open) return;
		setListing(null);
		setSelected(new Set());
		resetConfirm();
		void reload();
	}, [open, reload, resetConfirm]);

	const recordings = listing?.recordings ?? [];
	const rowMenu = useContextMenu<AiEditionRecording>();
	const activeRowMenuTarget = rowMenu.state
		? (recordings.find((r) => r.id === rowMenu.state?.data.id) ?? null)
		: null;
	useEffect(() => {
		if (!open) {
			rowMenu.close();
			return;
		}
		if (rowMenu.state && !activeRowMenuTarget) rowMenu.close();
	}, [open, rowMenu.state, activeRowMenuTarget, rowMenu.close]);
	// The open project's takes are held by its preview: they are listed but never deletable.
	const selectable = recordings.filter((r) => !r.inOpenProject);
	const chosen = selectable.filter((r) => selected.has(r.id));
	const chosenSize = chosen.reduce((sum, r) => sum + r.sizeBytes, 0);
	const totalSize = recordings.reduce((sum, r) => sum + r.sizeBytes, 0);
	const inUseBy = [...new Set(chosen.flatMap((r) => r.usedBy))];
	const unreadable = listing?.unreadable ?? 0;

	const toggle = (id: string) => {
		resetConfirm();
		setSelected((prev) => {
			const next = new Set(prev);
			if (next.has(id)) next.delete(id);
			else next.add(id);
			return next;
		});
	};
	const select = (ids: string[]) => {
		resetConfirm();
		setSelected(new Set(ids));
	};

	const revealWithFeedback = onReveal
		? (target: string) => {
				let outcome: unknown;
				try {
					outcome = onReveal(target);
				} catch {
					toast.error(t("contextMenu.revealFailed"));
					return;
				}
				if (
					outcome &&
					typeof outcome === "object" &&
					"success" in outcome &&
					(outcome as { success?: unknown }).success === false
				) {
					toast.error(t("contextMenu.revealFailed"));
					return;
				}
				if (outcome instanceof Promise) {
					void outcome.then(
						(result) => {
							if (
								result &&
								typeof result === "object" &&
								"success" in result &&
								(result as { success?: unknown }).success === false
							) {
								toast.error(t("contextMenu.revealFailed"));
							}
						},
						() => {
							toast.error(t("contextMenu.revealFailed"));
						},
					);
				}
			}
		: undefined;

	/** The right-click menu of one take: its files, and whether it is chosen for deletion. */
	const rowMenuEntries = (recording: AiEditionRecording) => {
		const video = findScreenVideo(recording);
		return [
			...sourceFileEntries({
				filePath: video ?? recording.files[0],
				webcamPath: webcamTrack(recording),
				allowRawCopy: Boolean(video),
				onReveal: revealWithFeedback,
				t,
			}),
			{ type: "separator" as const, id: "separator-selection" },
			!recording.inOpenProject && {
				id: "toggle-selection",
				label: selected.has(recording.id) ? t("contextMenu.deselect") : t("contextMenu.select"),
				icon: menuIcon(selected.has(recording.id) ? Square : Check),
				onSelect: () => toggle(recording.id),
			},
		];
	};

	const runDelete = async () => {
		const seq = confirmSeq.current;
		setDeleting(true);
		try {
			const result = await deleteRecordings(
				chosen.map((r) => r.id),
				trashFailed ? "permanent" : "trash",
			);
			// A result applies only if the user has not changed the selection or cancelled meanwhile.
			if (seq === confirmSeq.current) {
				if (!result.success && result.trashFailed) setTrashFailed(true);
				else resetConfirm();
			}
			await reload();
		} finally {
			setDeleting(false);
		}
	};

	const footer = confirming ? (
		<div style={{ display: "flex", alignItems: "center", gap: 8, width: "100%" }}>
			<div style={{ flex: 1, minWidth: 0 }}>
				<div style={{ font: "500 13px/1.3 var(--font-body)" }}>
					{trashFailed
						? t(recycleBin ? "openProjectDialog.recycleFailed" : "openProjectDialog.trashFailed")
						: t(recycleBin ? "recordingsDialog.confirmRecycle" : "recordingsDialog.confirmTrash", {
								size: formatBytes(chosenSize),
							})}
				</div>
				{inUseBy.length > 0 ? (
					<div style={{ ...mutedLine, color: "var(--danger)", marginTop: 4 }}>
						{t("recordingsDialog.inUseWarning", { projects: inUseBy.join(", ") })}
					</div>
				) : null}
				{unreadable > 0 ? (
					<div style={{ ...mutedLine, marginTop: 4 }}>{t("recordingsDialog.unreadable")}</div>
				) : null}
			</div>
			<button
				type="button"
				className={`${styles.btn} ${styles.btnSecondary}`}
				onClick={resetConfirm}
			>
				{tc("actions.cancel")}
			</button>
			<button
				type="button"
				className={`${styles.btn} ${styles.dangerBtn}`}
				disabled={deleting}
				onClick={() => void runDelete()}
			>
				<Trash2 size={14} />
				{trashFailed
					? t("openProjectDialog.deletePermanently")
					: t(recycleBin ? "recordingsDialog.moveToRecycle" : "recordingsDialog.moveToTrash")}
			</button>
		</div>
	) : (
		<div style={{ display: "flex", alignItems: "center", gap: 8, width: "100%" }}>
			<span style={{ ...mutedLine, flex: 1 }}>
				{chosen.length > 0
					? t("recordingsDialog.selected", {
							count: chosen.length,
							size: formatBytes(chosenSize),
						})
					: t("recordingsDialog.total", { size: formatBytes(totalSize) })}
			</span>
			<button
				type="button"
				className={`${styles.btn} ${styles.btnSecondary}`}
				disabled={selectable.length === 0}
				onClick={() => select(selectable.filter((r) => r.usedBy.length === 0).map((r) => r.id))}
			>
				{t("recordingsDialog.selectUnused")}
			</button>
			<button
				type="button"
				className={`${styles.btn} ${styles.btnSecondary}`}
				disabled={selectable.length === 0}
				onClick={() =>
					select(chosen.length === selectable.length ? [] : selectable.map((r) => r.id))
				}
			>
				{chosen.length === selectable.length && selectable.length > 0
					? t("recordingsDialog.clearSelection")
					: t("recordingsDialog.selectAll")}
			</button>
			<button
				type="button"
				className={`${styles.btn} ${styles.dangerBtn}`}
				disabled={chosen.length === 0}
				onClick={() => setConfirming(true)}
			>
				<Trash2 size={14} />
				{t("recordingsDialog.deleteSelected")}
			</button>
		</div>
	);

	return (
		<ModalShell
			open={open}
			onClose={onClose}
			title={t("recordingsDialog.title")}
			wide
			footer={footer}
		>
			{unreadable > 0 ? (
				<p
					style={{
						...mutedLine,
						margin: "0 0 12px",
						padding: "8px 12px",
						borderRadius: "var(--r-md)",
						background: "var(--surface-2)",
					}}
				>
					{t("recordingsDialog.unreadable")}
				</p>
			) : null}
			{listing === null ? (
				<p style={{ ...mutedLine, display: "flex", alignItems: "center", gap: 8, padding: 16 }}>
					<Loader2 size={14} className="animate-spin" />
					{t("recordingsDialog.loading")}
				</p>
			) : !listing.success ? (
				<p style={{ ...mutedLine, padding: 16, textAlign: "center" }}>
					{t("recordingsDialog.loadFailed")}
				</p>
			) : recordings.length === 0 ? (
				<p style={{ ...mutedLine, padding: 16, textAlign: "center" }}>
					{t("recordingsDialog.empty")}
				</p>
			) : (
				<ul
					style={{
						listStyle: "none",
						margin: 0,
						padding: 0,
						display: "flex",
						flexDirection: "column",
						gap: 2,
						maxHeight: "48vh",
						overflowY: "auto",
						scrollbarWidth: "thin",
						scrollbarColor: "var(--border-hi) transparent",
					}}
				>
					{recordings.map((recording) => {
						const label = new Date(recording.recordedAt).toLocaleString(locale);
						const locked = recording.inOpenProject;
						const checked = !locked && selected.has(recording.id);
						const menuOpen = rowMenu.state?.data.id === recording.id;
						return (
							<li
								key={recording.id}
								onContextMenu={(event) => rowMenu.openAt(event, recording)}
								style={{
									display: "flex",
									alignItems: "center",
									gap: 12,
									padding: "8px 12px",
									borderRadius: "var(--r-md)",
									background: checked
										? "var(--accent-soft)"
										: menuOpen
											? "var(--surface-1)"
											: "transparent",
									boxShadow: menuOpen ? "inset 0 0 0 1px var(--accent-border)" : "none",
								}}
							>
								<label
									style={{
										flex: 1,
										minWidth: 0,
										display: "flex",
										alignItems: "center",
										gap: 12,
										cursor: locked ? "default" : "pointer",
										opacity: locked ? 0.6 : 1,
									}}
								>
									<input
										type="checkbox"
										checked={checked}
										disabled={locked}
										onChange={() => toggle(recording.id)}
										style={{ accentColor: "var(--accent)" }}
									/>
									<span style={{ minWidth: 0, flex: 1 }}>
										<span style={{ display: "block", font: "500 13px/1.3 var(--font-body)" }}>
											{label}
										</span>
										<span
											style={{
												...mutedLine,
												display: "block",
												overflow: "hidden",
												textOverflow: "ellipsis",
												whiteSpace: "nowrap",
											}}
										>
											{locked
												? t("recordingsDialog.inOpenProject")
												: recording.usedBy.length > 0
													? t("recordingsDialog.usedBy", { projects: recording.usedBy.join(", ") })
													: t("recordingsDialog.unused")}
										</span>
									</span>
									<span
										style={{
											...mutedLine,
											fontVariantNumeric: "tabular-nums",
											whiteSpace: "nowrap",
										}}
									>
										{formatBytes(recording.sizeBytes)}
									</span>
								</label>
								{onReveal ? (
									<button
										type="button"
										className={styles.iconBtn}
										onClick={() => onReveal(screenVideo(recording))}
										title={t("recordingsDialog.showInFolder")}
										aria-label={t("recordingsDialog.showInFolder")}
									>
										<FolderSearch size={14} />
									</button>
								) : null}
							</li>
						);
					})}
				</ul>
			)}
			{rowMenu.state && activeRowMenuTarget ? (
				<ContextMenu
					x={rowMenu.state.x}
					y={rowMenu.state.y}
					entries={rowMenuEntries(activeRowMenuTarget)}
					onClose={rowMenu.close}
				/>
			) : null}
		</ModalShell>
	);
}
