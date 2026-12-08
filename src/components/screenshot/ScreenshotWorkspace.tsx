import {
	AppWindow,
	Camera,
	FolderOpen,
	Monitor,
	RefreshCw,
	ScanLine,
	Settings2,
} from "lucide-react";
import { PDFDocument } from "pdf-lib";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import { useScopedT } from "@/contexts/I18nContext";
import { nativeBridgeClient } from "@/native";
import type { ScreenshotImage } from "@/native/contracts";
import { EditorSession } from "./editor/session/EditorSession";
import ScreenshotEditor from "./ScreenshotEditor";

/** One open image and the session it keeps, as a tab holds them. */
interface EditorTab {
	image: ScreenshotImage;
	session: EditorSession;
}

/** A named group of tabs; the bar lists these and the tabs of the one in hand. */
interface EditorWorkspace {
	name: string;
	tabs: EditorTab[];
	/** Which of this workspace's tabs shows. Kept here so one pure update moves both. */
	active: number;
	starred: boolean;
}

/** The dirty mark of one tab, read through its session's own store. */
function TabMark({ session }: { session: EditorSession }) {
	const dirty = useCallback(() => session.dirty, [session]);
	const subscribe = useCallback((onChange: () => void) => session.subscribe(onChange), [session]);
	const changed = useSyncExternalStore(subscribe, dirty);
	if (!changed) return null;
	return <span aria-hidden className="ml-auto h-1.5 w-1.5 rounded-full bg-amber-400" />;
}

export default function ScreenshotWorkspace() {
	const t = useScopedT("screenshot");
	const [sources, setSources] = useState<ProcessedDesktopSource[]>([]);
	const [selectedId, setSelectedId] = useState("");
	const [kind, setKind] = useState<"screen" | "window">("screen");
	const [loading, setLoading] = useState(true);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const [workspaces, setWorkspaces] = useState<EditorWorkspace[]>([
		{ name: "Workspace", tabs: [], active: 0, starred: false },
	]);
	const [activeWorkspace, setActiveWorkspace] = useState(0);
	const activeTab = workspaces[activeWorkspace]?.active ?? 0;
	/** Moves the active tab of the workspace in hand; clamped by the tabs there. */
	const setActiveTab = useCallback(
		(value: number | ((previous: number) => number)) => {
			setWorkspaces((previous) => {
				const next = [...previous];
				const at = Math.min(activeWorkspace, next.length - 1);
				const resolved = typeof value === "function" ? value(next[at].active) : value;
				next[at] = {
					...next[at],
					active: Math.max(0, Math.min(resolved, Math.max(0, next[at].tabs.length - 1))),
				};
				return next;
			});
		},
		[activeWorkspace],
	);
	const tabs = workspaces[activeWorkspace]?.tabs ?? [];
	const [saveAllSignal, setSaveAllSignal] = useState(0);
	const [combine, setCombine] = useState<{
		open: boolean;
		layout: "horizontal" | "vertical";
		picks: Set<number>;
	}>({ open: false, layout: "horizontal", picks: new Set() });
	const [mergePdf, setMergePdf] = useState<{
		open: boolean;
		picks: Set<number>;
		busy: boolean;
	}>({ open: false, picks: new Set(), busy: false });
	const [settings, setSettings] = useState<{
		open: boolean;
		enabled: boolean;
		name: string;
		dir: string | null;
	} | null>(null);
	const [prefs, setPrefs] = useState<{ enabled: boolean; name: string }>({
		enabled: false,
		name: "Workspace",
	});
	const draggedTab = useRef<{ workspace: number; tab: number } | null>(null);
	const [wsMenu, setWsMenu] = useState<{ at: number; x: number; y: number } | null>(null);
	const exporters = useRef(new Map<number, () => string>());
	const registerExport = useCallback(
		(index: number) => (exporter: (() => string) | null) => {
			if (exporter) exporters.current.set(index, exporter);
			else exporters.current.delete(index);
		},
		[],
	);
	const inFlight = useRef(false);
	const refreshId = useRef(0);

	const refreshSources = useCallback(async () => {
		const requestId = ++refreshId.current;
		setLoading(true);
		setError("");
		try {
			const items = await window.electronAPI.getSources({
				types: ["screen", "window"],
				thumbnailSize: { width: 360, height: 220 },
				fetchWindowIcons: false,
			});
			if (requestId !== refreshId.current) return;
			setSources(items);
			setSelectedId((previous) => (items.some((item) => item.id === previous) ? previous : ""));
		} catch (cause) {
			if (requestId === refreshId.current) {
				setError(cause instanceof Error ? cause.message : t("sourcesError"));
			}
		} finally {
			if (requestId === refreshId.current) setLoading(false);
		}
	}, [t]);

	useEffect(() => {
		const isPrewarmed = new URLSearchParams(window.location.search).get("prewarm") === "1";
		let initialRefreshRequested = false;
		const refreshWhenShown = () => {
			if (initialRefreshRequested) return;
			initialRefreshRequested = true;
			void refreshSources();
		};
		if (!isPrewarmed) refreshWhenShown();
		const refreshWhenVisible = () => {
			if (document.visibilityState === "visible") refreshWhenShown();
		};
		window.addEventListener("focus", refreshWhenShown);
		document.addEventListener("visibilitychange", refreshWhenVisible);
		return () => {
			window.removeEventListener("focus", refreshWhenShown);
			document.removeEventListener("visibilitychange", refreshWhenVisible);
			refreshId.current++;
		};
	}, [refreshSources]);

	/** Opens the picked pictures as tabs, each with its own session, and lands on the last. */
	const openImages = useCallback(
		async (picked: ScreenshotImage[] | null) => {
			if (!picked || picked.length === 0) return;
			const opened: EditorTab[] = [];
			for (const image of picked) {
				try {
					// Captures all carry the source's name ("Entire screen"), so a second
					// one would be indistinguishable in the tab bar. Stamp the duplicates
					// with their capture time instead of counting invisible tabs.
					const clashes = workspaces
						.flatMap((group) => group.tabs)
						.filter((tab) => tab.image.name === image.name).length;
					const name =
						clashes > 0
							? `${image.name} ${new Date().toLocaleTimeString([], {
									hour: "2-digit",
									minute: "2-digit",
								})}`
							: image.name;
					const session = await EditorSession.open(image.dataUrl, name);
					opened.push({ image: { ...image, name }, session });
				} catch {
					// A picture that will not decode is skipped, like the single-tab flow did.
				}
			}
			if (opened.length === 0) return;
			setWorkspaces((previous) => {
				const next = [...previous];
				const at = Math.min(activeWorkspace, next.length - 1);
				const base = next[at].tabs.length;
				next[at] = {
					...next[at],
					tabs: [...next[at].tabs, ...opened],
					active: base + opened.length - 1,
				};
				return next;
			});
		},
		[activeWorkspace, workspaces],
	);

	/** Closes one tab; the last one leaving returns to the picker. */
	const closeTab = useCallback(
		(index: number) => {
			setWorkspaces((previous) => {
				const next = [...previous];
				const at = Math.min(activeWorkspace, next.length - 1);
				const rest = next[at].tabs.filter((_, tabAt) => tabAt !== index);
				next[at] = {
					...next[at],
					tabs: rest,
					active: Math.max(
						0,
						Math.min(
							next[at].active > index ? next[at].active - 1 : next[at].active,
							rest.length - 1,
						),
					),
				};
				return next;
			});
		},
		[activeWorkspace],
	);

	// The tab keys live at the workspace level, above every editor: Alt walks the
	// tabs, Tab and Q cycle them when no field has the caret, and Alt+A returns
	// to the tab before the one in hand.
	/** Opens the settings dialog with what the store now holds. */
	const openSettings = useCallback(() => {
		nativeBridgeClient.editorPreferences
			.get()
			.then((preferences) => {
				setSettings({
					open: true,
					enabled: preferences.workspaceEnabled,
					name: preferences.workspaceName,
					dir: preferences.defaultDir,
				});
			})
			.catch(() => {
				setSettings({ open: true, enabled: false, name: "Workspace", dir: null });
			});
	}, []);

	const applySettings = useCallback(() => {
		if (!settings) return;
		void nativeBridgeClient.editorPreferences
			.set({
				workspaceEnabled: settings.enabled,
				workspaceName: settings.name || "Workspace",
				defaultDir: settings.dir,
			})
			.then(() => setSettings(null));
	}, [settings]);

	const openSettingsRef = useRef<() => void>(() => undefined);

	useEffect(() => {
		openSettingsRef.current = openSettings;
	}, [openSettings]);

	// The bar follows the stored workspace name and enabled flag.
	useEffect(() => {
		nativeBridgeClient.editorPreferences
			.get()
			.then((preferences) => {
				setPrefs({ enabled: preferences.workspaceEnabled, name: preferences.workspaceName });
				setWorkspaces((previous) => {
					const next = [...previous];
					if (next[0] && next[0].name === "Workspace" && preferences.workspaceName) {
						next[0] = { ...next[0], name: preferences.workspaceName };
					}
					return next;
				});
			})
			.catch(() => undefined);
	}, []);

	useEffect(() => {
		const onKeyDown = (event: KeyboardEvent) => {
			// Workspace switching answers even with one tab, whenever workspaces exist.
			if (workspaces.length > 0 && event.ctrlKey && !event.altKey) {
				const target = event.target as Element | null;
				if (
					!target?.matches(
						"input, textarea, select, [contenteditable='true'], [contenteditable='']",
					)
				) {
					const jumpWorkspace = (to: number) => {
						event.preventDefault();
						setActiveWorkspace((to + workspaces.length) % workspaces.length);
						setActiveTab(0);
					};
					if (/^[1-9]$/.test(event.key)) {
						const to = Number(event.key) - 1;
						if (to < workspaces.length) return jumpWorkspace(to);
						return;
					}
					if (event.key === "ArrowLeft") return jumpWorkspace(activeWorkspace - 1);
					if (event.key === "ArrowRight") return jumpWorkspace(activeWorkspace + 1);
					if (event.key === "Tab") return jumpWorkspace(activeWorkspace + 1);
				}
			}
			if (event.ctrlKey && event.key === "F12") {
				event.preventDefault();
				openSettingsRef.current();
				return;
			}
			if (tabs.length < 2) return;
			const target = event.target as Element | null;
			if (
				target?.matches("input, textarea, select, [contenteditable='true'], [contenteditable='']")
			)
				return;
			const jump = (to: number) => {
				event.preventDefault();
				setActiveTab((to + tabs.length) % tabs.length);
			};
			if (event.altKey && event.key === "ArrowLeft") return jump(activeTab - 1);
			if (event.altKey && event.key === "ArrowRight") return jump(activeTab + 1);
			if (event.altKey && event.key === "Home") return jump(0);
			if (event.altKey && event.key === "End") return jump(tabs.length - 1);
			if (event.altKey && /^[1-9]$/.test(event.key)) {
				const to = Number(event.key) - 1;
				if (to < tabs.length) return jump(to);
				return;
			}
			if (event.altKey && (event.key === "a" || event.key === "A")) return jump(activeTab - 1);

			// Ctrl+H opens the combine dialog over the open tabs.
			if (event.ctrlKey && (event.key === "h" || event.key === "H")) {
				if (tabs.length < 2) return;
				event.preventDefault();
				setCombine({ open: true, layout: "horizontal", picks: new Set(tabs.keys()) });
				return;
			}
			// Ctrl+G opens the PDF merge over the open tabs.
			if (event.ctrlKey && (event.key === "g" || event.key === "G")) {
				if (tabs.length < 2) return;
				event.preventDefault();
				setMergePdf({ open: true, picks: new Set(tabs.keys()), busy: false });
				return;
			}
			if (event.altKey || event.ctrlKey || event.metaKey) return;
			if (event.key === "Tab" || event.key === "q" || event.key === "Q") return jump(activeTab + 1);
		};
		window.addEventListener("keydown", onKeyDown);
		return () => window.removeEventListener("keydown", onKeyDown);
	}, [tabs, activeTab, workspaces, activeWorkspace, setActiveTab]);

	const acquireImage = useCallback(
		async (operation: () => Promise<ScreenshotImage | null>) => {
			if (inFlight.current) return;
			inFlight.current = true;
			setBusy(true);
			setError("");
			try {
				const result = await operation();
				if (result) void openImages([result]);
			} catch (cause) {
				setError(cause instanceof Error ? cause.message : t("captureError"));
			} finally {
				inFlight.current = false;
				setBusy(false);
			}
		},
		[openImages, t],
	);

	useEffect(() => {
		if (tabs.length > 0) return;
		return window.electronAPI?.onMenuLoadProject?.(() => {
			void acquireImage(() =>
				nativeBridgeClient.screenshot.pickImages().then((picked) => picked?.[0] ?? null),
			);
		});
	}, [tabs.length, acquireImage]);

	const captureFromRegion = useCallback(async () => {
		await acquireImage(async () => {
			try {
				const result = await nativeBridgeClient.screenshot.captureRegion();
				if (result) await nativeBridgeClient.screenshot.openWindow();
				return result;
			} catch (cause) {
				await nativeBridgeClient.screenshot.openWindow();
				throw cause;
			}
		});
	}, [acquireImage]);

	useEffect(() => {
		const removeCapture = window.electronAPI?.onScreenshotRegionShortcut?.(() => {
			void captureFromRegion();
		});
		const removeDiscard = window.electronAPI?.onScreenshotRegionShortcutDiscard?.(() => {
			// Ctrl+R on an unsaved snapshot: discard it and start a fresh capture.
			setWorkspaces([{ name: "Workspace", tabs: [], active: 0, starred: false }]);
			setActiveWorkspace(0);
			void captureFromRegion();
		});
		const removeBlocked = window.electronAPI?.onScreenshotRegionShortcutBlocked?.(() => {
			toast.warning(t("shortcutUnsaved"));
		});
		return () => {
			removeCapture?.();
			removeDiscard?.();
			removeBlocked?.();
		};
	}, [captureFromRegion, t]);

	if (tabs.length > 0) {
		return (
			<main className="flex h-screen flex-col bg-[#101214] text-zinc-100" data-theme="dark">
				{prefs.enabled && workspaces.length > 0 && (
					<div
						role="toolbar"
						aria-label={t("workspaceBar")}
						className="flex items-center gap-1 overflow-x-auto border-b border-white/10 px-3 py-1"
						onDragOver={(event) => event.preventDefault()}
					>
						{workspaces.map((workspace, index) => (
							<button
								key={workspace.name + index}
								type="button"
								data-testid={"workspace-chip-" + index}
								aria-pressed={index === activeWorkspace}
								draggable
								onDragOver={(event) => event.preventDefault()}
								onDrop={(event) => {
									event.preventDefault();
									const drag = draggedTab.current;
									draggedTab.current = null;
									if (!drag || drag.workspace === index) return;
									const move = !event.ctrlKey;
									setWorkspaces((previous) => {
										const next = [...previous];
										const tab = next[drag.workspace].tabs[drag.tab];
										if (!tab) return previous;
										next[drag.workspace] = {
											...next[drag.workspace],
											tabs: next[drag.workspace].tabs.filter((_, at) => at !== drag.tab),
										};
										next[index] = { ...next[index], tabs: [...next[index].tabs, tab] };
										if (move && drag.workspace === activeWorkspace) {
											setActiveWorkspace(index);
											setActiveTab(next[index].tabs.length - 1);
										}
										return next;
									});
								}}
								onClick={() => {
									setActiveWorkspace(index);
									setActiveTab(0);
								}}
								onContextMenu={(event) => {
									event.preventDefault();
									setWsMenu({ at: index, x: event.clientX, y: event.clientY });
								}}
								className={
									"flex items-center gap-1 rounded-md border px-2 py-0.5 text-xs " +
									(index === activeWorkspace
										? "border-emerald-400/50 bg-emerald-400/10 text-emerald-100"
										: "border-white/10 text-zinc-300 hover:bg-white/5")
								}
							>
								<span
									role="button"
									tabIndex={-1}
									aria-label={t("workspaceStar")}
									className={workspace.starred ? "text-amber-400" : "text-zinc-600"}
									onClick={(event) => {
										event.stopPropagation();
										setWorkspaces((previous) => {
											const next = [...previous];
											next[index] = { ...next[index], starred: !next[index].starred };
											for (let other = 0; other < next.length; other++) {
												if (other !== index) next[other] = { ...next[other], starred: false };
											}
											return next;
										});
									}}
								>
									★
								</span>
								{workspace.name}
							</button>
						))}
						<button
							type="button"
							data-testid="workspace-add"
							aria-label={t("workspaceAdd")}
							className="shrink-0 rounded-md border border-white/15 px-2 py-0.5 text-xs text-zinc-300 hover:bg-white/5"
							onClick={() => {
								setWorkspaces((previous) => [
									...previous,
									{
										name: (t("workspaceName") || "Workspace") + " " + (previous.length + 1),
										tabs: [],
										active: 0,
										starred: false,
									},
								]);
								setActiveWorkspace(workspaces.length);
								setActiveTab(0);
							}}
						>
							+
						</button>
						<button
							type="button"
							data-testid="workspace-open-folder"
							aria-label={t("openFolder")}
							className="ml-auto shrink-0 rounded-md border border-white/15 px-2 py-0.5 text-xs text-zinc-300 hover:bg-white/5"
							onClick={() => void nativeBridgeClient.screenshot.openFolder()}
						>
							{t("openFolder")}
						</button>
					</div>
				)}
				{wsMenu && (
					<div
						role="menu"
						className="fixed z-50 flex flex-col rounded-md border border-white/10 bg-[#141619] p-1 text-sm text-zinc-100"
						style={{ left: wsMenu.x, top: wsMenu.y }}
						onMouseLeave={() => setWsMenu(null)}
					>
						{workspaces.map((workspace, index) =>
							index === wsMenu.at ? null : (
								<button
									key={workspace.name + index}
									type="button"
									role="menuitem"
									className="rounded px-2 py-1 text-left text-xs hover:bg-white/10"
									onClick={() => {
										const drag = draggedTab.current ?? {
											workspace: activeWorkspace,
											tab: activeTab,
										};
										setWorkspaces((previous) => {
											const next = [...previous];
											const tab = next[drag.workspace].tabs[drag.tab];
											if (!tab) return previous;
											next[drag.workspace] = {
												...next[drag.workspace],
												tabs: next[drag.workspace].tabs.filter((_, at) => at !== drag.tab),
											};
											next[index] = { ...next[index], tabs: [...next[index].tabs, tab] };
											setActiveWorkspace(index);
											setActiveTab(next[index].tabs.length - 1);
											return next;
										});
										setWsMenu(null);
									}}
								>
									{t("sendTo")} {workspace.name}
								</button>
							),
						)}
					</div>
				)}
				{tabs.length > 1 && (
					<div
						role="tablist"
						aria-label={t("title")}
						className="flex items-center gap-1 overflow-x-auto border-b border-white/10 px-3 py-2"
					>
						{tabs.map((tab, index) => (
							<button
								key={tab.image.dataUrl}
								type="button"
								role="tab"
								aria-selected={index === activeTab}
								data-testid="editor-tab"
								draggable
								onDragStart={() => {
									draggedTab.current = { workspace: activeWorkspace, tab: index };
								}}
								className={`flex items-center gap-2 rounded-md border px-3 py-1 text-sm ${index === activeTab ? "border-emerald-400/50 bg-emerald-400/10 text-emerald-100" : "border-white/10 text-zinc-300 hover:bg-white/5"}`}
								onClick={() => setActiveTab(index)}
							>
								<span className="max-w-40 truncate">{tab.image.name}</span>
								<TabMark session={tab.session} />
							</button>
						))}
						<button
							type="button"
							aria-label={t("settingsTitle")}
							data-testid="editor-settings"
							className="shrink-0 rounded-md border border-white/15 p-1 text-zinc-300 hover:bg-white/5"
							onClick={openSettings}
						>
							<Settings2 size={15} />
						</button>
						<button
							type="button"
							data-testid="editor-save-all"
							className="ml-auto shrink-0 rounded-md border border-white/15 px-2 py-1 text-xs text-zinc-300 hover:bg-white/5"
							onClick={() => setSaveAllSignal((signal) => signal + 1)}
						>
							{t("saveAll")}
						</button>
					</div>
				)}
				{tabs.map((tab, index) => (
					<ScreenshotEditor
						key={tab.image.dataUrl + index}
						image={tab.image}
						session={tab.session}
						active={index === activeTab}
						saveAllSignal={saveAllSignal}
						registerExport={registerExport(index)}
						onBack={() => {
							closeTab(index);
							if (tabs.length === 1) void refreshSources();
						}}
						onSave={async (dataUrl, format, quality) => {
							const result = await nativeBridgeClient.screenshot.saveImage(
								dataUrl,
								format,
								quality,
							);
							if (result.canceled) return false;
							toast.success(t("saved"), { description: result.path });
							return true;
						}}
						onSaveBytes={async (base64, format) => {
							const result = await nativeBridgeClient.screenshot.saveImageBytes(base64, format);
							if (result.canceled) return false;
							toast.success(t("saved"), { description: result.path });
							return true;
						}}
						onCopy={async (dataUrl) => {
							await nativeBridgeClient.screenshot.copyImage(dataUrl);
							toast.success(t("copied"));
						}}
						onRecognize={(dataUrl) => nativeBridgeClient.screenshot.recognizeText(dataUrl)}
					/>
				))}
				{settings?.open && (
					<div
						role="dialog"
						aria-modal="true"
						aria-label={t("settingsTitle")}
						className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
					>
						<div className="flex min-w-72 flex-col gap-3 rounded-lg border border-white/10 bg-[#141619] p-4 text-zinc-100">
							<p className="text-sm font-semibold">{t("settingsTitle")}</p>
							<label className="flex items-center gap-2 text-sm">
								<input
									type="checkbox"
									data-testid="editor-settings-enabled"
									checked={settings.enabled}
									onChange={(event) => setSettings({ ...settings, enabled: event.target.checked })}
								/>
								{t("workspaceEnabled")}
							</label>
							<label className="flex items-center justify-between gap-4 text-sm">
								{t("workspaceName")}
								<input
									data-testid="editor-settings-name"
									className="h-7 w-40 rounded-md border border-input bg-background px-2 text-sm text-foreground"
									value={settings.name}
									onChange={(event) => setSettings({ ...settings, name: event.target.value })}
								/>
							</label>
							<label className="flex items-center justify-between gap-4 text-sm">
								{t("defaultDir")}
								<span className="flex items-center gap-2">
									<span className="max-w-44 truncate text-xs text-zinc-400">
										{settings.dir ?? t("dirSystem")}
									</span>
									<button
										type="button"
										data-testid="editor-settings-dir"
										className="rounded border border-white/15 px-2 py-1 text-xs"
										onClick={() => {
											void nativeBridgeClient.screenshot.pickDirectory().then((dir) => {
												if (dir) setSettings((state) => (state ? { ...state, dir } : state));
											});
										}}
									>
										{t("dirChoose")}
									</button>
								</span>
							</label>
							<div className="flex justify-end gap-2">
								<button
									type="button"
									className="rounded border border-white/15 px-3 py-1 text-sm"
									onClick={() => setSettings(null)}
								>
									{t("dialogCancel")}
								</button>
								<button
									type="button"
									data-testid="editor-settings-apply"
									className="rounded bg-emerald-500 px-3 py-1 text-sm font-medium text-zinc-950"
									onClick={applySettings}
								>
									{t("dialogApplySettings")}
								</button>
							</div>
						</div>
					</div>
				)}
				{combine.open && (
					<div
						role="dialog"
						aria-modal="true"
						aria-label={t("combineTitle")}
						className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
					>
						<div className="flex min-w-72 flex-col gap-3 rounded-lg border border-white/10 bg-[#141619] p-4 text-zinc-100">
							<p className="text-sm font-semibold">{t("combineTitle")}</p>
							<div className="flex flex-col gap-1" role="group" aria-label={t("combineTitle")}>
								{tabs.map((tab, index) => (
									<label key={tab.image.dataUrl} className="flex items-center gap-2 text-sm">
										<input
											type="checkbox"
											data-testid={"editor-combine-pick-" + index}
											checked={combine.picks.has(index)}
											onChange={(event) => {
												const picks = new Set(combine.picks);
												if (event.target.checked) picks.add(index);
												else picks.delete(index);
												setCombine({ ...combine, picks });
											}}
										/>
										{tab.image.name}
									</label>
								))}
							</div>
							<div className="flex gap-2" role="group" aria-label={t("combineLayout")}>
								{(["horizontal", "vertical"] as const).map((layout) => (
									<button
										key={layout}
										type="button"
										data-testid={"editor-combine-" + layout}
										aria-pressed={combine.layout === layout}
										className={
											"h-7 rounded border px-2 text-xs " +
											(combine.layout === layout
												? "border-emerald-400 bg-emerald-400/10"
												: "border-white/15")
										}
										onClick={() => setCombine({ ...combine, layout })}
									>
										{t(layout === "horizontal" ? "combineHorizontal" : "combineVertical")}
									</button>
								))}
							</div>
							<div className="flex justify-end gap-2">
								<button
									type="button"
									className="rounded border border-white/15 px-3 py-1 text-sm"
									onClick={() => setCombine({ ...combine, open: false })}
								>
									{t("dialogCancel")}
								</button>
								<button
									type="button"
									data-testid="editor-combine-apply"
									className="rounded bg-emerald-500 px-3 py-1 text-sm font-medium text-zinc-950 disabled:opacity-40"
									disabled={combine.picks.size < 2}
									onClick={() => {
										const sessions = tabs
											.filter((_, index) => combine.picks.has(index))
											.map((tab) => tab.session);
										const combined = EditorSession.combine(sessions, combine.layout);
										setCombine({ ...combine, open: false });
										if (combined) {
											const added = {
												image: {
													dataUrl: "",
													width: combined.document.width,
													height: combined.document.height,
													name: t("combinedName"),
												},
												session: combined,
											};
											setWorkspaces((previous) => {
												const next = [...previous];
												const at = Math.min(activeWorkspace, next.length - 1);
												next[at] = { ...next[at], tabs: [...next[at].tabs, added] };
												return next;
											});
											setActiveTab(tabs.length);
										}
									}}
								>
									{t("dialogApply")}
								</button>
							</div>
						</div>
					</div>
				)}
				{mergePdf.open && (
					<div
						role="dialog"
						aria-modal="true"
						aria-label={t("mergePdfTitle")}
						className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
					>
						<div className="flex min-w-72 flex-col gap-3 rounded-lg border border-white/10 bg-[#141619] p-4 text-zinc-100">
							<p className="text-sm font-semibold">{t("mergePdfTitle")}</p>
							<div className="flex flex-col gap-1" role="group" aria-label={t("mergePdfTitle")}>
								{tabs.map((tab, index) => (
									<label key={tab.image.dataUrl} className="flex items-center gap-2 text-sm">
										<input
											type="checkbox"
											data-testid={"editor-pdf-pick-" + index}
											checked={mergePdf.picks.has(index)}
											onChange={(event) => {
												const picks = new Set(mergePdf.picks);
												if (event.target.checked) picks.add(index);
												else picks.delete(index);
												setMergePdf({ ...mergePdf, picks });
											}}
										/>
										{tab.image.name}
									</label>
								))}
							</div>
							<div className="flex justify-end gap-2">
								<button
									type="button"
									className="rounded border border-white/15 px-3 py-1 text-sm"
									onClick={() => setMergePdf({ ...mergePdf, open: false })}
								>
									{t("dialogCancel")}
								</button>
								<button
									type="button"
									data-testid="editor-pdf-apply"
									className="rounded bg-emerald-500 px-3 py-1 text-sm font-medium text-zinc-950 disabled:opacity-40"
									disabled={mergePdf.picks.size < 1 || mergePdf.busy}
									onClick={() => {
										const order = tabs
											.map((_, index) => index)
											.filter((index) => mergePdf.picks.has(index));
										const pageUrls = order
											.map((index) => exporters.current.get(index)?.())
											.filter((url): url is string => Boolean(url));
										if (pageUrls.length === 0) return;
										setMergePdf((state) => ({ ...state, busy: true }));
										void (async () => {
											try {
												const pdf = await PDFDocument.create();
												for (const url of pageUrls) {
													const page = await pdf.embedPng(url);
													const sheet = pdf.addPage([page.width, page.height]);
													sheet.drawImage(page, {
														x: 0,
														y: 0,
														width: page.width,
														height: page.height,
													});
												}
												const bytes = await pdf.save();
												let binary = "";
												const chunk = 0x8000;
												for (let start = 0; start < bytes.length; start += chunk) {
													binary += String.fromCharCode(...bytes.subarray(start, start + chunk));
												}
												const result = await nativeBridgeClient.screenshot.saveImageBytes(
													btoa(binary),
													"pdf",
												);
												if (!result.canceled)
													toast.success(t("saved"), { description: result.path });
											} finally {
												setMergePdf((state) => ({ ...state, open: false, busy: false }));
											}
										})();
									}}
								>
									{t("dialogMerge")}
								</button>
							</div>
						</div>
					</div>
				)}
			</main>
		);
	}

	const visibleSources = sources.filter((source) => source.id.startsWith(`${kind}:`));
	const selectedSource = visibleSources.find((source) => source.id === selectedId);
	const buttonClass =
		"inline-flex h-10 items-center justify-center gap-2 rounded-lg border border-white/15 px-4 text-sm font-medium transition-colors hover:bg-white/10 focus-visible:outline focus-visible:outline-2 focus-visible:outline-emerald-400 disabled:cursor-not-allowed disabled:opacity-40";

	return (
		<main
			className="flex h-screen flex-col bg-[#101214] text-zinc-100"
			data-theme="dark"
			data-testid="screenshot-workspace"
		>
			<header className="flex flex-wrap items-center justify-between gap-4 border-b border-white/10 px-7 py-5">
				<div>
					<h1 className="flex items-center gap-2 text-xl font-semibold">
						<Camera className="text-emerald-400" size={22} />
						{t("title")}
					</h1>
					<p className="mt-1 text-sm text-zinc-400">{t("subtitle")}</p>
				</div>
				<button
					type="button"
					className={buttonClass}
					disabled={busy}
					onClick={() => void acquireImage(() => nativeBridgeClient.screenshot.openImage())}
				>
					<FolderOpen size={17} />
					{t("openImage")}
				</button>
			</header>
			<div className="mx-7 mt-5 flex items-center gap-5 rounded-xl border border-emerald-400/25 bg-emerald-400/[0.06] p-4">
				<button
					type="button"
					data-testid="screenshot-capture-region"
					className={`${buttonClass} shrink-0 border-emerald-400 bg-emerald-500 text-zinc-950 hover:bg-emerald-400`}
					disabled={busy}
					onClick={() =>
						void acquireImage(() =>
							nativeBridgeClient.screenshot.captureRegion(
								kind === "screen" ? selectedSource?.id : undefined,
							),
						)
					}
				>
					<ScanLine size={19} />
					{busy ? t("capturing") : t("captureRegion")}
				</button>
				<p className="text-sm leading-6 text-zinc-300">{t("regionHint")}</p>
			</div>
			<div className="flex items-center justify-between gap-3 px-7 pt-5">
				<div className="flex gap-2" role="group" aria-label={t("sourceType")}>
					{(["screen", "window"] as const).map((value) => (
						<button
							key={value}
							type="button"
							aria-pressed={kind === value}
							className={`${buttonClass} ${kind === value ? "border-emerald-400/50 bg-emerald-400/10 text-emerald-200" : "text-zinc-400"}`}
							disabled={busy}
							onClick={() => setKind(value)}
						>
							{value === "screen" ? <Monitor size={17} /> : <AppWindow size={17} />}
							{t(value === "screen" ? "screens" : "windows")}
						</button>
					))}
				</div>
				<button
					type="button"
					className={buttonClass}
					disabled={loading || busy}
					onClick={() => void refreshSources()}
				>
					<RefreshCw size={16} />
					{t("refresh")}
				</button>
			</div>
			{error && (
				<p
					role="alert"
					className="mx-7 mt-4 rounded-lg border border-red-400/30 bg-red-400/10 p-3 text-sm text-red-200"
				>
					{error}
				</p>
			)}
			<section
				className="min-h-0 flex-1 overflow-auto p-7"
				aria-label={t("sourceType")}
				aria-busy={loading || busy}
			>
				{loading ? (
					<p role="status" className="py-16 text-center text-zinc-400">
						{t("loading")}
					</p>
				) : visibleSources.length === 0 ? (
					<p className="py-16 text-center text-zinc-400">{t("noSources")}</p>
				) : (
					<div className="grid grid-cols-2 gap-4 xl:grid-cols-3">
						{visibleSources.map((source) => (
							<button
								type="button"
								key={source.id}
								data-testid="screenshot-source"
								data-source-kind={kind}
								aria-pressed={selectedId === source.id}
								disabled={busy}
								onClick={() => setSelectedId(source.id)}
								className={`overflow-hidden rounded-xl border p-2 text-left transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-emerald-400 ${selectedId === source.id ? "border-emerald-400 bg-emerald-400/10" : "border-white/10 bg-white/[0.025] hover:border-white/30"}`}
							>
								<div className="flex aspect-video items-center justify-center overflow-hidden rounded-lg bg-black/40">
									{source.thumbnail ? (
										<img src={source.thumbnail} alt="" className="h-full w-full object-contain" />
									) : (
										<Monitor className="text-zinc-600" size={40} />
									)}
								</div>
								<p className="truncate px-1 pb-1 pt-3 text-sm" title={source.name}>
									{source.name}
								</p>
							</button>
						))}
					</div>
				)}
			</section>
			<footer className="flex items-center justify-between gap-6 border-t border-white/10 px-7 py-4">
				<p className="max-w-xl text-sm text-zinc-400">{t("captureHint")}</p>
				<button
					type="button"
					data-testid="screenshot-capture"
					className={`${buttonClass} shrink-0`}
					disabled={!selectedSource || loading || busy}
					onClick={() => void acquireImage(() => nativeBridgeClient.screenshot.capture(selectedId))}
				>
					<Camera size={17} />
					{busy ? t("capturing") : t("capture")}
				</button>
			</footer>
		</main>
	);
}
