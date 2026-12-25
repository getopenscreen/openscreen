import {
	createContext,
	type ReactNode,
	useCallback,
	useContext,
	useEffect,
	useMemo,
	useState,
} from "react";
import {
	DEFAULT_SHORTCUTS,
	extractGlobalShortcuts,
	type GlobalShortcutAction,
	mergeWithDefaults,
	type ShortcutsConfig,
} from "@/lib/shortcuts";
import { isMac as getIsMac } from "@/utils/platformUtils";

export interface PersistShortcutsResult {
	success: boolean;
	failedActions: GlobalShortcutAction[];
	saveFailed?: boolean;
}

interface ShortcutsContextValue {
	shortcuts: ShortcutsConfig;
	isMac: boolean;
	setShortcuts: (config: ShortcutsConfig) => void;
	persistShortcuts: (config?: ShortcutsConfig) => Promise<boolean>;
	persistShortcutsWithResult?: (config?: ShortcutsConfig) => Promise<PersistShortcutsResult>;
	/** False where the session grants no global shortcut, so global hotkeys cannot work. */
	openAppAvailable: boolean;
	/** Alias for `openAppAvailable`, reflecting all global shortcuts (recording + Open App). */
	globalShortcutsAvailable?: boolean;
	isConfigOpen: boolean;
	openConfig: () => void;
	closeConfig: () => void;
}

const ShortcutsContext = createContext<ShortcutsContextValue | null>(null);

export function useShortcuts(): ShortcutsContextValue {
	const ctx = useContext(ShortcutsContext);
	if (!ctx) throw new Error("useShortcuts must be used within <ShortcutsProvider>");
	return ctx;
}

export function ShortcutsProvider({ children }: { children: ReactNode }) {
	const [shortcuts, setShortcuts] = useState<ShortcutsConfig>(DEFAULT_SHORTCUTS);
	// `getIsMac()` is synchronous, but it reads `window.electronAPI`, so keep it
	// in an effect rather than in the initial state — that keeps the first render
	// free of any dependency on preload having been installed.
	const [isMac, setIsMac] = useState(false);
	const [isConfigOpen, setIsConfigOpen] = useState(false);
	const [openAppAvailable, setOpenAppAvailable] = useState(true);

	useEffect(() => {
		setIsMac(getIsMac());

		// Guard `electronAPI` itself, not just the method on it — that is what the
		// note above is after. Without preload (browser mode, and any test that
		// renders a consumer) the bare property read threw and took the whole
		// subtree with it, rather than falling back to the defaults already in
		// state.
		window.electronAPI
			?.getShortcuts?.()
			?.then((saved) => {
				if (saved) {
					setShortcuts(mergeWithDefaults(saved as Partial<ShortcutsConfig>));
				}
			})
			.catch(() => {
				// Keep default shortcuts if persisted settings can't be loaded.
			});
		window.electronAPI
			?.isGlobalShortcutAvailable?.()
			?.then(setOpenAppAvailable)
			.catch(() => {
				// Keep showing global shortcuts if the main process can't say.
			});

		return window.electronAPI?.onShortcutsChanged?.((updated) => {
			if (updated) {
				setShortcuts(mergeWithDefaults(updated as Partial<ShortcutsConfig>));
			}
		});
	}, []);

	const persistShortcutsWithResult = useCallback(
		async (config?: ShortcutsConfig): Promise<PersistShortcutsResult> => {
			const configToSave = config ?? shortcuts;

			// Prefer the main-process serialized transaction so concurrent saves from
			// separate windows cannot interleave OS registration, disk writes, or rollbacks.
			if (window.electronAPI?.commitShortcuts) {
				try {
					const result = await window.electronAPI.commitShortcuts(configToSave);
					return {
						success: result.success,
						failedActions: result.failedActions ?? [],
						...(result.saveFailed ? { saveFailed: true } : {}),
					};
				} catch {
					return { success: false, failedActions: [], saveFailed: true };
				}
			}

			const previousGlobal = extractGlobalShortcuts(shortcuts);
			let updatedGlobalMode: "all" | "openApp" | null = null;

			// Register global shortcuts BEFORE persisting to disk so a failed OS
			// registration never writes an unregistered binding to shortcuts.json.
			if (window.electronAPI?.updateGlobalShortcuts) {
				const result = await window.electronAPI.updateGlobalShortcuts(
					extractGlobalShortcuts(configToSave),
				);
				if (!result.success) {
					return { success: false, failedActions: result.failedActions ?? [] };
				}
				updatedGlobalMode = "all";
			} else if (window.electronAPI?.updateGlobalShortcut) {
				const result = await window.electronAPI.updateGlobalShortcut(configToSave.openApp);
				if (result && !result.success) {
					return { success: false, failedActions: ["openApp"] };
				}
				updatedGlobalMode = "openApp";
			}

			let saveFailed = false;
			try {
				const saveResult = await window.electronAPI?.saveShortcuts?.(configToSave);
				if (saveResult && !saveResult.success) {
					saveFailed = true;
				}
			} catch {
				saveFailed = true;
			}

			if (saveFailed) {
				try {
					if (updatedGlobalMode === "all") {
						await window.electronAPI?.updateGlobalShortcuts?.(previousGlobal);
					} else if (updatedGlobalMode === "openApp") {
						await window.electronAPI?.updateGlobalShortcut?.(previousGlobal.openApp);
					}
				} catch {
					// Best-effort rollback when disk persistence fails.
				}
				return { success: false, failedActions: [], saveFailed: true };
			}

			return { success: true, failedActions: [] };
		},
		[shortcuts],
	);

	const persistShortcuts = useCallback(
		async (config?: ShortcutsConfig): Promise<boolean> => {
			const result = await persistShortcutsWithResult(config);
			return result.success;
		},
		[persistShortcutsWithResult],
	);

	const openConfig = useCallback(() => setIsConfigOpen(true), []);
	const closeConfig = useCallback(() => setIsConfigOpen(false), []);

	const value = useMemo<ShortcutsContextValue>(
		() => ({
			shortcuts,
			isMac,
			setShortcuts,
			persistShortcuts,
			persistShortcutsWithResult,
			openAppAvailable,
			globalShortcutsAvailable: openAppAvailable,
			isConfigOpen,
			openConfig,
			closeConfig,
		}),
		[
			shortcuts,
			isMac,
			persistShortcuts,
			persistShortcutsWithResult,
			openAppAvailable,
			isConfigOpen,
			openConfig,
			closeConfig,
		],
	);

	return <ShortcutsContext.Provider value={value}>{children}</ShortcutsContext.Provider>;
}
