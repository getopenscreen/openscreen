import { ArrowDown, ArrowUpRight, Folder, FolderOpen, Plus, RefreshCw, Search } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { useAssetTranscriptions } from "@/lib/ai-edition/store/transcriptionStore";
import { isStillAsset } from "@/lib/ai-edition/timeline/clip-parts";
import { MediaCard } from "./MediaCard";
import { MediaDetailPanel, type PendingVocabularySave } from "./MediaDetailPanel";
import styles from "./MediaWorkspace.module.css";
import { getMediaWorkspaceCopy } from "./mediaWorkspaceCopy";
import {
	ASSET_LABEL_MAX_CHARS,
	basename,
	buildTimelineIndicesMap,
	type DirectoryRecordingEntry,
	findAssetByPath,
	formatReadableRecordingTitle,
	groupItemsByDate,
	type MediaScope,
	type MediaSortOrder,
	type MediaWorkspaceItem,
	normalizePathKey,
	withAssetLabel,
} from "./mediaWorkspaceTypes";
import type { AddRecordingResult, EnsureAssetResult } from "./recordingIngest";

type FolderLoadError = "not_allowed" | "not_found" | "not_directory" | "unreadable";

export interface MediaWorkspaceProps {
	onAddToTimeline: (assetId: string) => Promise<boolean | undefined> | Promise<void>;
	onAddRecordingPath: (
		filePath: string,
		options?: { normalizedPath?: string; label?: string },
	) => Promise<AddRecordingResult>;
	onImportRecordingPath: (
		filePath: string,
		options?: { normalizedPath?: string; label?: string },
	) => Promise<EnsureAssetResult>;
}

export function MediaWorkspace({
	onAddToTimeline,
	onAddRecordingPath,
	onImportRecordingPath,
}: MediaWorkspaceProps) {
	const t = useScopedT("editor");
	const { locale } = useI18n();
	const copy = getMediaWorkspaceCopy(locale);

	const projectId = useProjectStore((state) => state.projectId);
	const document = useProjectStore((state) => state.document);
	const addAsset = useProjectStore((state) => state.addAsset);
	const saveDocument = useProjectStore((state) => state.saveDocument);
	const removeUnreferencedAsset = useProjectStore((state) => state.removeUnreferencedAsset);
	const transcriptions = useAssetTranscriptions();

	const [scope, setScope] = useState<MediaScope>(() => (projectId ? "project" : "folder"));
	const userPickedScopeRef = useRef(false);
	const prevProjectIdRef = useRef<string | null>(projectId);

	const [query, setQuery] = useState("");
	const [sortOrder, setSortOrder] = useState<MediaSortOrder>("newest");
	const [activeDir, setActiveDir] = useState<string>("");
	const [dirItems, setDirItems] = useState<DirectoryRecordingEntry[]>([]);
	const [loadingDir, setLoadingDir] = useState<boolean>(true);
	const [dirError, setDirError] = useState<FolderLoadError | null>(null);

	const [selectedKey, setSelectedKey] = useState<string | null>(null);
	const [detailOpen, setDetailOpen] = useState(false);
	const [busyKeys, setBusyKeys] = useState<Record<string, boolean>>({});
	const [importingExternal, setImportingExternal] = useState(false);

	const [renameTarget, setRenameTarget] = useState<AxcutAsset | null>(null);
	const [renameDraft, setRenameDraft] = useState("");
	const [renameError, setRenameError] = useState(false);
	const [renaming, setRenaming] = useState(false);

	const loadSeqRef = useRef(0);
	const vocabularySaveRef = useRef<PendingVocabularySave | undefined>(undefined);

	// Sync default scope when a project opens/closes unless the user already chose a tab manually.
	useEffect(() => {
		const prev = prevProjectIdRef.current;
		prevProjectIdRef.current = projectId;
		if (!projectId) {
			setScope("folder");
			return;
		}
		if (prev === null && !userPickedScopeRef.current) {
			setScope("project");
		}
	}, [projectId]);

	const loadDirectory = useCallback(async (targetDir?: string) => {
		const seq = ++loadSeqRef.current;
		setLoadingDir(true);
		setDirError(null);
		try {
			const listApi = window.electronAPI?.listMediaWorkspaceDir;
			if (!listApi) {
				const fallbackInfo = await window.electronAPI?.getRecordingsDir?.();
				if (loadSeqRef.current !== seq) return;
				setActiveDir(targetDir || fallbackInfo?.path || "");
				setDirItems([]);
				return;
			}
			const resolvedTarget =
				targetDir || (await window.electronAPI?.getRecordingsDir?.())?.path || undefined;
			const result = await listApi(resolvedTarget);
			if (loadSeqRef.current !== seq) return;
			setActiveDir(result.directory);
			if (result.success) {
				setDirItems(result.items);
				setDirError(null);
			} else {
				setDirItems([]);
				setDirError(result.reason);
			}
		} catch {
			if (loadSeqRef.current !== seq) return;
			setDirItems([]);
			setDirError("unreadable");
		} finally {
			if (loadSeqRef.current === seq) {
				setLoadingDir(false);
			}
		}
	}, []);

	useEffect(() => {
		void loadDirectory();
	}, [loadDirectory]);

	const timelineIndicesByAssetId = useMemo(
		() => buildTimelineIndicesMap(document?.timeline.clips ?? []),
		[document?.timeline.clips],
	);

	const dirEntryByPathKey = useMemo(() => {
		const map = new Map<string, DirectoryRecordingEntry>();
		for (const entry of dirItems) {
			map.set(normalizePathKey(entry.path), entry);
			map.set(normalizePathKey(entry.normalizedPath), entry);
		}
		return map;
	}, [dirItems]);

	const folderWorkspaceItems = useMemo<MediaWorkspaceItem[]>(() => {
		return dirItems.map((entry) => {
			const matchedAsset = findAssetByPath(document, entry.path, entry.normalizedPath);
			const pathKey = normalizePathKey(entry.normalizedPath || entry.path);
			const readableTitle = formatReadableRecordingTitle(
				entry.fileName,
				entry.recordedAtMs,
				copy.recordingNoun,
			);
			const rawLabel = matchedAsset?.label?.trim() || "";
			const customLabel =
				rawLabel && rawLabel !== entry.fileName && rawLabel !== readableTitle ? rawLabel : null;
			const timelineIndices = matchedAsset
				? (timelineIndicesByAssetId.get(matchedAsset.id) ?? [])
				: [];
			return {
				key: `dir:${pathKey}`,
				path: entry.path,
				pathKey,
				fileName: entry.fileName,
				displayName: customLabel || readableTitle,
				readableTitle,
				customLabel,
				recordedAtMs: entry.recordedAtMs,
				mtimeMs: entry.mtimeMs,
				sizeBytes: entry.sizeBytes,
				durationSec: matchedAsset?.durationSec,
				asset: matchedAsset,
				inTimeline: timelineIndices.length > 0,
				timelineIndices,
				isStill: matchedAsset ? isStillAsset(matchedAsset) : false,
				hasCameraCompanion: entry.hasCameraCompanion,
			};
		});
	}, [dirItems, document, timelineIndicesByAssetId, copy.recordingNoun]);

	const projectWorkspaceItems = useMemo<MediaWorkspaceItem[]>(() => {
		const assets = (document?.assets ?? []).filter((asset) => asset.kind !== "audio");
		return assets.map((asset) => {
			const pathKey = normalizePathKey(asset.originalPath);
			const matchedDir = dirEntryByPathKey.get(pathKey);
			const fileName = basename(asset.originalPath);
			const recordedAtMs = matchedDir?.recordedAtMs ?? null;
			const readableTitle = formatReadableRecordingTitle(
				fileName,
				recordedAtMs,
				copy.recordingNoun,
			);
			const rawLabel = asset.label?.trim() || "";
			const customLabel =
				rawLabel && rawLabel !== fileName && rawLabel !== readableTitle ? rawLabel : null;
			const timelineIndices = timelineIndicesByAssetId.get(asset.id) ?? [];
			return {
				key: `asset:${asset.id}`,
				path: asset.originalPath,
				pathKey,
				fileName,
				displayName: customLabel || readableTitle,
				readableTitle,
				customLabel,
				recordedAtMs,
				mtimeMs: matchedDir?.mtimeMs ?? null,
				sizeBytes: asset.sizeBytes ?? matchedDir?.sizeBytes,
				durationSec: asset.durationSec,
				asset,
				inTimeline: timelineIndices.length > 0,
				timelineIndices,
				isStill: isStillAsset(asset),
				hasCameraCompanion: Boolean(asset.cameraTrack || matchedDir?.hasCameraCompanion),
			};
		});
	}, [document?.assets, dirEntryByPathKey, timelineIndicesByAssetId, copy.recordingNoun]);

	const visibleItems = useMemo(() => {
		const source = scope === "folder" ? folderWorkspaceItems : projectWorkspaceItems;
		const needle = query.trim().toLowerCase();
		const filtered = needle
			? source.filter((item) =>
					`${item.displayName} ${item.readableTitle} ${item.customLabel ?? ""} ${item.fileName} ${item.path}`
						.toLowerCase()
						.includes(needle),
				)
			: source;

		const direction = sortOrder === "newest" ? -1 : 1;
		return [...filtered].sort((a, b) => {
			if (a.recordedAtMs !== null && b.recordedAtMs !== null && a.recordedAtMs !== b.recordedAtMs) {
				return direction * (a.recordedAtMs - b.recordedAtMs);
			}
			if (a.recordedAtMs !== null && b.recordedAtMs === null) return -1;
			if (a.recordedAtMs === null && b.recordedAtMs !== null) return 1;
			return direction * a.displayName.localeCompare(b.displayName);
		});
	}, [scope, folderWorkspaceItems, projectWorkspaceItems, query, sortOrder]);

	const dateGroups = useMemo(
		() =>
			groupItemsByDate(visibleItems, {
				today: copy.today,
				yesterday: copy.yesterday,
				undated: copy.undated,
			}),
		[visibleItems, copy.today, copy.yesterday, copy.undated],
	);

	const selectedItem = useMemo(() => {
		if (!selectedKey) return null;
		const activeList = scope === "folder" ? folderWorkspaceItems : projectWorkspaceItems;
		const direct = activeList.find((item) => item.key === selectedKey);
		if (direct) return direct;
		const all = [...folderWorkspaceItems, ...projectWorkspaceItems];
		return all.find((item) => item.key === selectedKey) ?? null;
	}, [selectedKey, scope, folderWorkspaceItems, projectWorkspaceItems]);

	const inTimelineUniqueCount = useMemo(
		() => projectWorkspaceItems.filter((item) => item.inTimeline).length,
		[projectWorkspaceItems],
	);

	const selectScope = (nextScope: MediaScope) => {
		userPickedScopeRef.current = true;
		setScope(nextScope);
		setDetailOpen(false);
	};

	const setKeyBusy = (key: string, value: boolean) => {
		setBusyKeys((previous) => {
			if (value) return { ...previous, [key]: true };
			const next = { ...previous };
			delete next[key];
			return next;
		});
	};

	const handleSwitchFolder = async () => {
		const choose = window.electronAPI?.chooseMediaWorkspaceDir;
		if (!choose) return;
		try {
			const chosen = await choose(activeDir || undefined);
			if (!chosen) return;
			userPickedScopeRef.current = true;
			setQuery("");
			setScope("folder");
			setDetailOpen(false);
			setSelectedKey(null);
			await loadDirectory(chosen);
		} catch (error) {
			toast.error(copy.couldNotChooseFolder, {
				description: error instanceof Error ? error.message : String(error),
			});
		}
	};

	const handleImportExternal = async () => {
		if (!projectId) {
			toast.error(copy.openProjectFirst);
			return;
		}
		const picker = await window.electronAPI?.openVideoFilePicker();
		if (picker && !picker.success && picker.message) {
			toast.error(t("mediaStage.couldNotAddAsset"), { description: picker.message });
			return;
		}
		if (!picker?.success || !picker.path) return;
		setImportingExternal(true);
		try {
			const label = picker.name || basename(picker.path);
			await addAsset(picker.path, label);
			toast.success(copy.imported(label));
		} catch (error) {
			toast.error(copy.couldNotImport, {
				description: error instanceof Error ? error.message : String(error),
			});
		} finally {
			setImportingExternal(false);
		}
	};

	const handleAddItemToTimeline = async (item: MediaWorkspaceItem) => {
		if (!projectId) {
			toast.error(copy.openProjectFirst);
			return;
		}
		if (busyKeys[item.key]) return;
		setKeyBusy(item.key, true);
		try {
			if (item.asset) {
				const inserted = await onAddToTimeline(item.asset.id);
				if (inserted !== false) {
					toast.success(copy.addedToTimeline(item.displayName));
				}
				return;
			}
			const result = await onAddRecordingPath(item.path, {
				normalizedPath: item.pathKey,
				label: item.fileName,
			});
			if (result.status === "no_project") {
				toast.error(copy.openProjectFirst);
			} else if (result.status === "added") {
				toast.success(copy.addedToTimeline(item.displayName));
			}
		} catch (error) {
			// `onAddToTimeline` (shell's handleDropAsset) owns timeline insertion error
			// toasts; only surface import-stage errors that occur before insertion.
			if (!(error && typeof error === "object" && "timelineErrorToasted" in error)) {
				toast.error(copy.couldNotAdd, {
					description: error instanceof Error ? error.message : String(error),
				});
			}
		} finally {
			setKeyBusy(item.key, false);
		}
	};

	const handleImportItemOnly = async (item: MediaWorkspaceItem) => {
		if (!projectId) {
			toast.error(copy.openProjectFirst);
			return;
		}
		if (busyKeys[item.key]) return;
		setKeyBusy(item.key, true);
		try {
			const result = await onImportRecordingPath(item.path, {
				normalizedPath: item.pathKey,
				label: item.fileName,
			});
			if (result.status === "no_project") {
				toast.error(copy.openProjectFirst);
			} else if (result.status === "ready") {
				toast.success(copy.imported(item.readableTitle));
			}
		} catch (error) {
			toast.error(copy.couldNotImport, {
				description: error instanceof Error ? error.message : String(error),
			});
		} finally {
			setKeyBusy(item.key, false);
		}
	};

	const handleRemoveFromProject = async (item: MediaWorkspaceItem) => {
		if (!item.asset) return;
		if (item.inTimeline) {
			toast.error(copy.removeInTimelineBlocked);
			return;
		}
		setKeyBusy(item.key, true);
		try {
			const outcome = await removeUnreferencedAsset(item.asset.id);
			if (outcome === "referenced") {
				toast.error(copy.removeInTimelineBlocked);
				return;
			}
			if (outcome !== "removed") {
				toast.error(copy.removeFailed);
				return;
			}
			if (selectedKey === item.key) {
				setDetailOpen(false);
				setSelectedKey(null);
			}
			toast.success(copy.removedFromProject);
		} finally {
			setKeyBusy(item.key, false);
		}
	};

	const openRenameDialog = (item: MediaWorkspaceItem) => {
		if (!item.asset) return;
		setRenameTarget(item.asset);
		setRenameDraft(item.customLabel ?? item.displayName);
		setRenameError(false);
	};

	async function saveAssetDisplayName(targetAsset: AxcutAsset, nextLabel: string) {
		const originatingProjectId = useProjectStore.getState().projectId;
		const latest = useProjectStore.getState().document;
		if (!originatingProjectId || !latest || latest.project.id !== originatingProjectId) {
			return false;
		}
		const trimmed = nextLabel.trim();
		if (!trimmed) {
			setRenameError(true);
			return false;
		}
		const next = withAssetLabel(latest, targetAsset.id, trimmed);
		if (!next) {
			setRenameTarget(null);
			return true;
		}
		setRenaming(true);
		try {
			const ok = await saveDocument(next, { history: true });
			if (!ok) {
				toast.error(copy.renameFailed);
				return false;
			}
			setRenameTarget(null);
			toast.success(copy.renamed);
			return true;
		} finally {
			setRenaming(false);
		}
	}

	const folderErrorText =
		dirError === "not_found"
			? copy.folderNotFound
			: dirError === "not_allowed"
				? copy.folderNotAllowed
				: copy.folderUnreadable;

	const showDetail = detailOpen && selectedItem !== null;
	const projectTitle = document?.project.title || copy.projectScope;
	const clipCount = document?.timeline.clips.length ?? 0;

	return (
		<div className={styles.workspace}>
			<div className={styles.inner}>
				<header className={styles.header}>
					<div className={styles.headerText}>
						<h1 className={styles.title}>{scope === "project" ? copy.title : copy.libraryTitle}</h1>
						{scope === "project" ? (
							<div className={styles.folderLine}>
								<FolderOpen size={14} aria-hidden="true" />
								<span>
									{copy.projectScopeHint(
										projectTitle,
										projectWorkspaceItems.length,
										inTimelineUniqueCount,
										clipCount,
									)}
								</span>
							</div>
						) : activeDir ? (
							<div className={styles.folderLine} title={activeDir}>
								<Folder size={14} aria-hidden="true" />
								<code>{activeDir}</code>
							</div>
						) : (
							<div className={styles.folderLine}>
								<span>{copy.libraryScopeNote}</span>
							</div>
						)}
					</div>
					<div className={styles.headerActions}>
						{scope === "project" ? (
							<>
								<button
									type="button"
									className={`${styles.actionBtn} ${styles.actionBtnPrimary}`}
									onClick={() => selectScope("folder")}
								>
									<Folder size={14} aria-hidden="true" />
									{copy.pickFromLibrary}
								</button>
								<button
									type="button"
									className={styles.actionBtn}
									disabled={!projectId || importingExternal}
									onClick={() => void handleImportExternal()}
								>
									<Plus size={14} aria-hidden="true" />
									{copy.importMediaAction}
								</button>
							</>
						) : (
							<button
								type="button"
								className={styles.actionBtn}
								onClick={() => void handleSwitchFolder()}
							>
								<ArrowUpRight size={14} aria-hidden="true" />
								{copy.switchFolder}
							</button>
						)}
					</div>
				</header>

				<div className={styles.controls}>
					<div className={styles.segmented} role="group" aria-label={copy.title}>
						<button
							type="button"
							aria-pressed={scope === "project"}
							onClick={() => selectScope("project")}
						>
							{copy.projectScope}
							<span className={styles.tabCount}>{projectWorkspaceItems.length}</span>
						</button>
						<button
							type="button"
							aria-pressed={scope === "folder"}
							onClick={() => selectScope("folder")}
						>
							{copy.folderScope}
							<span className={styles.tabCount}>{folderWorkspaceItems.length}</span>
						</button>
					</div>

					<div className={styles.filters}>
						<label className={styles.searchBox}>
							<Search size={14} aria-hidden="true" />
							<input
								type="search"
								value={query}
								onChange={(event) => setQuery(event.target.value)}
								placeholder={copy.searchPlaceholder}
								aria-label={copy.searchPlaceholder}
							/>
						</label>
						<select
							className={styles.sortSelect}
							value={sortOrder}
							aria-label={copy.sortLabel}
							onChange={(event) => setSortOrder(event.target.value as MediaSortOrder)}
						>
							<option value="newest">{copy.sortNewest}</option>
							<option value="oldest">{copy.sortOldest}</option>
						</select>
					</div>
				</div>

				<div className={styles.content}>
					<div className={styles.galleryCol}>
						{scope === "folder" && loadingDir ? (
							<div className={styles.stateBox}>{copy.loadingFolder}</div>
						) : scope === "folder" && dirError ? (
							<div className={styles.stateBox} role="alert">
								<span>{folderErrorText}</span>
								<div className={styles.stateActions}>
									<button
										type="button"
										className={styles.actionBtn}
										onClick={() => void loadDirectory(activeDir || undefined)}
									>
										<RefreshCw size={13} aria-hidden="true" />
										{copy.retry}
									</button>
									<button
										type="button"
										className={styles.actionBtn}
										onClick={() => void handleSwitchFolder()}
									>
										<ArrowUpRight size={13} aria-hidden="true" />
										{copy.switchFolder}
									</button>
								</div>
							</div>
						) : visibleItems.length === 0 ? (
							<div className={styles.stateBox}>
								<span>
									{query.trim()
										? copy.emptySearch
										: scope === "folder"
											? copy.emptyFolder
											: copy.emptyProject}
								</span>
								{scope === "project" && !query.trim() ? (
									<div className={styles.stateActions}>
										<button
											type="button"
											className={`${styles.actionBtn} ${styles.actionBtnPrimary}`}
											onClick={() => selectScope("folder")}
										>
											<Folder size={14} aria-hidden="true" />
											{copy.pickFromLibrary}
										</button>
										<button
											type="button"
											className={styles.actionBtn}
											disabled={!projectId || importingExternal}
											onClick={() => void handleImportExternal()}
										>
											<Plus size={14} aria-hidden="true" />
											{copy.importMediaAction}
										</button>
									</div>
								) : null}
							</div>
						) : (
							<>
								{dateGroups.map((group) => (
									<section key={group.dateKey} className={styles.dayGroup}>
										<div className={styles.dayHeading}>
											<h2>{group.title}</h2>
											{group.subtitle ? <small>{group.subtitle}</small> : null}
										</div>
										<div
											className={`${styles.grid}${showDetail ? ` ${styles.gridWithDetail}` : ""}`}
										>
											{group.items.map((item) => (
												<MediaCard
													key={item.key}
													item={item}
													scope={scope}
													selected={selectedKey === item.key}
													expanded={showDetail && selectedKey === item.key}
													busy={Boolean(busyKeys[item.key])}
													transcription={
														item.asset ? (transcriptions[item.asset.id] ?? null) : null
													}
													copy={copy}
													onOpenDetail={(clicked) => {
														setSelectedKey(clicked.key);
														setDetailOpen(true);
													}}
													onAddToTimeline={(clicked) => void handleAddItemToTimeline(clicked)}
													onImportOnly={(clicked) => void handleImportItemOnly(clicked)}
													onRename={openRenameDialog}
													onRemoveFromProject={(clicked) => void handleRemoveFromProject(clicked)}
												/>
											))}
										</div>
									</section>
								))}
								<div className={styles.footerBar}>
									<span className={styles.dragHint}>
										<ArrowDown size={12} aria-hidden="true" />
										{copy.dragHint}
									</span>
								</div>
							</>
						)}
					</div>

					{showDetail && selectedItem ? (
						<MediaDetailPanel
							item={selectedItem}
							copy={copy}
							busy={Boolean(busyKeys[selectedItem.key])}
							hasProject={Boolean(projectId)}
							vocabularySaveRef={vocabularySaveRef}
							onClose={() => setDetailOpen(false)}
							onAddToTimeline={(clicked) => void handleAddItemToTimeline(clicked)}
							onImportOnly={(clicked) => void handleImportItemOnly(clicked)}
							onRename={openRenameDialog}
						/>
					) : null}
				</div>
			</div>

			<Dialog
				open={renameTarget !== null}
				onOpenChange={(open) => {
					if (!open && !renaming) {
						setRenameTarget(null);
						setRenameError(false);
					}
				}}
			>
				<DialogContent>
					<form
						onSubmit={(event) => {
							event.preventDefault();
							if (renameTarget) void saveAssetDisplayName(renameTarget, renameDraft);
						}}
					>
						<DialogHeader>
							<DialogTitle>{copy.renameDialogTitle}</DialogTitle>
							<DialogDescription>
								{renameTarget
									? copy.renameFieldHint(projectTitle, basename(renameTarget.originalPath))
									: null}
							</DialogDescription>
						</DialogHeader>
						<div style={{ margin: "14px 0" }}>
							<label className={styles.fieldLabel} htmlFor="media-workspace-rename-input">
								{copy.renameFieldLabel}
							</label>
							<input
								id="media-workspace-rename-input"
								type="text"
								className={styles.renameInput}
								value={renameDraft}
								maxLength={ASSET_LABEL_MAX_CHARS}
								autoFocus
								onChange={(event) => {
									setRenameDraft(event.target.value);
									if (renameError) setRenameError(false);
								}}
							/>
							{renameError ? (
								<p className={styles.renameError} role="alert">
									{copy.renameEmptyError}
								</p>
							) : null}
						</div>
						<DialogFooter>
							<Button
								type="button"
								variant="outline"
								disabled={renaming}
								onClick={() => setRenameTarget(null)}
							>
								{copy.cancel}
							</Button>
							<Button type="submit" disabled={renaming}>
								{copy.saveName}
							</Button>
						</DialogFooter>
					</form>
				</DialogContent>
			</Dialog>
		</div>
	);
}
