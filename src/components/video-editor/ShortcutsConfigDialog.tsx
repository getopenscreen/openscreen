import { Globe, Keyboard, RotateCcw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import { useScopedT } from "@/contexts/I18nContext";
import { useShortcuts } from "@/contexts/ShortcutsContext";
import {
	bindingFromKeyboardEvent,
	bindingsEqual,
	canSwapBindings,
	DEFAULT_SHORTCUTS,
	EDITOR_SHORTCUT_ACTIONS,
	FIXED_SHORTCUTS,
	findConflict,
	formatBinding,
	formatFixedShortcut,
	GLOBAL_SHORTCUT_ACTIONS,
	isGlobalShortcutAction,
	isValidGlobalShortcutBinding,
	type ShortcutAction,
	type ShortcutBinding,
	type ShortcutConflict,
	type ShortcutsConfig,
} from "@/lib/shortcuts";

export interface ShortcutsConfigPanelProps {
	open: boolean;
	onClose: () => void;
	standalone?: boolean;
}

export function ShortcutsConfigPanel({
	open,
	onClose,
	standalone = false,
}: ShortcutsConfigPanelProps) {
	const {
		shortcuts,
		isMac,
		setShortcuts,
		persistShortcuts,
		persistShortcutsWithResult,
		openAppAvailable,
		globalShortcutsAvailable,
	} = useShortcuts();
	const t = useScopedT("shortcuts");
	const tc = useScopedT("common");
	const tRef = useRef(t);
	tRef.current = t;
	const isSuspendedRef = useRef(false);

	const globalAvailable = globalShortcutsAvailable ?? openAppAvailable;

	const [draft, setDraft] = useState<ShortcutsConfig>(shortcuts);
	const [dirty, setDirty] = useState(false);
	const [captureFor, setCaptureFor] = useState<ShortcutAction | null>(null);
	const [conflict, setConflict] = useState<{
		forAction: ShortcutAction;
		pending: ShortcutBinding;
		conflictWith: ShortcutConflict;
	} | null>(null);

	// Reset draft when opened; also pick up asynchronously loaded shortcuts while untouched.
	useEffect(() => {
		if (!open) {
			setDirty(false);
			setCaptureFor(null);
			setConflict(null);
			return;
		}
		if (!dirty) {
			setDraft(shortcuts);
		}
	}, [open, shortcuts, dirty]);

	const releaseShortcutSuspension = useCallback(async (notifyFailures: boolean) => {
		if (!isSuspendedRef.current) return;
		isSuspendedRef.current = false;
		try {
			const result = await window.electronAPI?.setGlobalShortcutsSuspended?.(false);
			if (notifyFailures && result?.failedActions && result.failedActions.length > 0) {
				const actionNames = result.failedActions
					.map((a) => tRef.current(`actions.${a}`))
					.join(", ");
				toast.error(tRef.current("registrationFailedFor", { actions: actionNames }));
			}
		} catch {
			// Best-effort resume when leaving capture mode.
		}
	}, []);

	// Suspend OS-level global shortcuts while capturing so pressing an existing
	// global hotkey reaches this keydown listener instead of firing the action.
	const isCapturingAny = open && captureFor !== null;
	useEffect(() => {
		if (!isCapturingAny) return;
		isSuspendedRef.current = true;
		void window.electronAPI?.setGlobalShortcutsSuspended?.(true);
		return () => {
			void releaseShortcutSuspension(true);
		};
	}, [isCapturingAny, releaseShortcutSuspension]);

	useEffect(() => {
		if (!open || !captureFor) return;

		const handleCapture = (e: KeyboardEvent) => {
			e.preventDefault();
			e.stopPropagation();

			if (e.key === "Escape") {
				setCaptureFor(null);
				return;
			}

			const binding = bindingFromKeyboardEvent(e);
			if (!binding) return;

			if (isGlobalShortcutAction(captureFor) && !isValidGlobalShortcutBinding(binding)) {
				setCaptureFor(null);
				toast.error(t("globalModifierRequired"));
				return;
			}

			const found = findConflict(binding, captureFor, draft);
			setCaptureFor(null);

			if (found?.type === "fixed") {
				toast.error(t("reservedShortcut", { label: found.label }));
				return;
			}

			if (found?.type === "configurable") {
				setConflict({ forAction: captureFor, pending: binding, conflictWith: found });
				return;
			}

			setDraft((prev: ShortcutsConfig) => ({ ...prev, [captureFor]: binding }));
			setDirty(true);
		};

		window.addEventListener("keydown", handleCapture, { capture: true });
		return () => window.removeEventListener("keydown", handleCapture, { capture: true });
	}, [open, captureFor, draft, t]);

	const handleSwap = useCallback(() => {
		if (!conflict || conflict.conflictWith.type !== "configurable") return;
		const { forAction, pending, conflictWith } = conflict;
		if (!canSwapBindings(forAction, pending, conflictWith.action, draft[forAction])) {
			toast.error(t("globalModifierRequired"));
			setConflict(null);
			return;
		}
		setDraft((prev: ShortcutsConfig) => ({
			...prev,
			[forAction]: pending,
			[conflictWith.action]: prev[forAction],
		}));
		setDirty(true);
		setConflict(null);
	}, [conflict, draft, t]);

	const handleCancelConflict = useCallback(() => setConflict(null), []);

	const handleResetAction = useCallback(
		(action: ShortcutAction) => {
			setCaptureFor(null);
			setConflict(null);
			const defaultBinding = DEFAULT_SHORTCUTS[action];
			const existing = findConflict(defaultBinding, action, draft);
			if (existing?.type === "configurable") {
				if (!canSwapBindings(action, defaultBinding, existing.action, draft[action])) {
					setConflict({ forAction: action, pending: defaultBinding, conflictWith: existing });
					toast.error(t("globalModifierRequired"));
					return;
				}
				setDraft((prev: ShortcutsConfig) => ({
					...prev,
					[action]: defaultBinding,
					[existing.action]: prev[action],
				}));
				setDirty(true);
				return;
			}
			setDraft((prev: ShortcutsConfig) => ({ ...prev, [action]: defaultBinding }));
			setDirty(true);
		},
		[draft, t],
	);

	const handleSave = useCallback(async () => {
		setCaptureFor(null);
		setConflict(null);
		// Release any active key-capture suspension before committing so the main
		// process registers the updated global shortcuts instead of refusing them.
		await releaseShortcutSuspension(false);
		const result = persistShortcutsWithResult
			? await persistShortcutsWithResult(draft)
			: { success: await persistShortcuts(draft), failedActions: [] };

		if (result.success) {
			setShortcuts(draft);
			setDirty(false);
			toast.success(t("savedToast"));
			onClose();
		} else if (result.saveFailed) {
			toast.error(t("saveFailed"));
		} else if (result.failedActions.length > 0) {
			const actionNames = result.failedActions.map((a) => t(`actions.${a}`)).join(", ");
			toast.error(t("registrationFailedFor", { actions: actionNames }));
		} else {
			toast.error(t("registrationFailed"));
		}
	}, [
		draft,
		setShortcuts,
		persistShortcuts,
		persistShortcutsWithResult,
		onClose,
		releaseShortcutSuspension,
		t,
	]);

	const handleResetAll = useCallback(() => {
		setCaptureFor(null);
		setConflict(null);
		setDraft({ ...DEFAULT_SHORTCUTS });
		setDirty(true);
		toast.info(t("resetToast"));
	}, [t]);

	const handleClose = useCallback(() => {
		setCaptureFor(null);
		setConflict(null);
		setDirty(false);
		onClose();
	}, [onClose]);

	const renderActionRow = (action: ShortcutAction) => {
		const isCapturing = captureFor === action;
		const hasConflict = conflict?.forAction === action;
		const isModified = !bindingsEqual(draft[action], DEFAULT_SHORTCUTS[action]);
		const canSwap =
			hasConflict &&
			conflict?.conflictWith.type === "configurable" &&
			canSwapBindings(
				conflict.forAction,
				conflict.pending,
				conflict.conflictWith.action,
				draft[conflict.forAction],
			);

		return (
			<div key={action} data-testid={`shortcut-row-${action}`}>
				<div className="flex items-center justify-between gap-2 py-1.5 px-1 border-b border-[var(--border-soft)]">
					<span className="text-sm text-[var(--fg-2)] truncate">{t(`actions.${action}`)}</span>
					<div className="flex items-center gap-1.5 shrink-0">
						{isModified && !isCapturing && (
							<button
								type="button"
								data-testid={`shortcut-reset-${action}`}
								onClick={() => handleResetAction(action)}
								title={t("resetShortcut")}
								aria-label={t("resetShortcut")}
								className="p-1.5 rounded-[8px] text-[var(--muted)] hover:text-[var(--fg)] hover:bg-[var(--surface-2)] transition-colors cursor-pointer"
							>
								<RotateCcw className="w-3 h-3" />
							</button>
						)}
						<button
							type="button"
							data-testid={`shortcut-button-${action}`}
							onClick={() => {
								setConflict(null);
								setCaptureFor(isCapturing ? null : action);
							}}
							title={isCapturing ? t("pressEscToCancel") : t("clickToChange")}
							className={[
								"px-2.5 py-1.5 rounded-[8px] text-xs font-mono border transition-all min-w-[110px] text-center select-none",
								isCapturing
									? "bg-[var(--brand-soft)] border-[var(--brand)] text-[var(--brand)] animate-pulse"
									: hasConflict
										? "bg-[var(--warn-soft)] border-[var(--warn)] text-[var(--warn)]"
										: "bg-[var(--surface-2)] border-[var(--border)] text-[var(--fg-2)] hover:border-[var(--brand)] hover:text-[var(--brand)] cursor-pointer",
							].join(" ")}
						>
							{isCapturing ? t("pressKey") : formatBinding(draft[action], isMac)}
						</button>
					</div>
				</div>
				{hasConflict && conflict?.conflictWith.type === "configurable" && (
					<div className="flex items-center justify-between gap-2 px-2 py-1.5 mb-1 mt-0.5 bg-[var(--warn-soft)] border border-[var(--warn)] rounded text-xs">
						<span className="text-[var(--warn)]">
							⚠{" "}
							{t("alreadyUsedBy", {
								action: t(`actions.${conflict.conflictWith.action}`),
							})}
						</span>
						<div className="flex gap-1.5 shrink-0">
							{canSwap && (
								<button
									type="button"
									onClick={handleSwap}
									className="px-2 py-0.5 bg-[var(--warn-soft)] hover:bg-[color-mix(in_srgb,var(--warn)_28%,transparent)] border border-[var(--warn)] rounded text-[var(--warn)] font-medium transition-colors"
								>
									{t("swap")}
								</button>
							)}
							<button
								type="button"
								onClick={handleCancelConflict}
								className="px-2 py-0.5 bg-[var(--surface-2)] hover:bg-[var(--surface-3)] border border-[var(--border)] rounded text-[var(--muted)] transition-colors"
							>
								{tc("actions.cancel")}
							</button>
						</div>
					</div>
				)}
			</div>
		);
	};

	const body = (
		<div className="flex-1 min-h-0 overflow-y-auto pr-1 -mr-1 space-y-4">
			<div className="space-y-0.5" data-testid="shortcuts-global-section">
				<div className="flex items-center justify-between gap-2 mb-1">
					<p className="flex items-center gap-1.5 text-[13px] font-semibold leading-[1.3] text-[var(--fg-2)]">
						<Globe className="w-3.5 h-3.5 text-[var(--brand)]" />
						{t("globalSection")}
					</p>
				</div>
				<p className="mb-2 text-xs leading-normal text-[var(--muted)]">{t("globalHelpText")}</p>
				{globalAvailable ? (
					GLOBAL_SHORTCUT_ACTIONS.map(renderActionRow)
				) : (
					<div
						data-testid="shortcuts-global-unavailable"
						className="rounded-[8px] border border-[var(--border)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--muted)]"
					>
						{t("globalUnavailable")}
					</div>
				)}
			</div>

			<div className="space-y-0.5" data-testid="shortcuts-editor-section">
				<p className="mb-2 text-[13px] font-semibold leading-[1.3] text-[var(--fg-2)]">
					{t("editorSection")}
				</p>
				{EDITOR_SHORTCUT_ACTIONS.map(renderActionRow)}
			</div>

			<div className="space-y-0.5">
				<p className="mb-2 text-[13px] font-semibold leading-[1.3] text-[var(--fg-2)]">
					{t("fixed")}
				</p>
				{FIXED_SHORTCUTS.map((shortcut) => (
					<div
						key={shortcut.i18nKey}
						className="flex items-center justify-between py-1.5 px-1 border-b border-[var(--border-soft)] last:border-0"
					>
						<span className="text-sm text-[var(--muted)]">
							{t(`fixedActions.${shortcut.i18nKey}`, { defaultValue: shortcut.label })}
						</span>
						<kbd className="px-2.5 py-1.5 bg-[var(--surface-2)] border border-[var(--border)] rounded-[8px] text-xs font-mono text-[var(--muted)] min-w-[110px] text-center">
							{formatFixedShortcut(shortcut, isMac)}
						</kbd>
					</div>
				))}
			</div>

			<p className="text-xs leading-normal text-[var(--muted)]">{t("helpText")}</p>
		</div>
	);

	const footerButtons = (
		<>
			<Button
				variant="ghost"
				size="sm"
				className="text-[var(--muted)] gap-1.5"
				onClick={handleResetAll}
			>
				<RotateCcw className="w-3 h-3" />
				{t("resetToDefaults")}
			</Button>
			<div className="flex gap-2">
				<Button variant="ghost" size="sm" onClick={handleClose}>
					{tc("actions.cancel")}
				</Button>
				<Button
					size="sm"
					className="bg-[var(--brand)] hover:bg-[var(--brand-lo)] text-[var(--accent-on)]"
					onClick={() => void handleSave()}
				>
					{tc("actions.save")}
				</Button>
			</div>
		</>
	);

	if (standalone) {
		return (
			<div className="flex h-screen flex-col bg-[var(--surface-1)] text-[var(--fg)] p-5 gap-3">
				<div className="shrink-0 flex items-center gap-2 text-sm font-semibold">
					<Keyboard className="w-4 h-4 text-[var(--brand)]" />
					<h1>{t("title")}</h1>
				</div>
				{body}
				<div className="shrink-0 flex items-center justify-between gap-2 pt-3 border-t border-[var(--border-soft)]">
					{footerButtons}
				</div>
			</div>
		);
	}

	return (
		<>
			<DialogHeader className="shrink-0">
				<DialogTitle className="flex items-center gap-2 text-sm">
					<Keyboard className="w-4 h-4 text-[var(--brand)]" />
					{t("title")}
				</DialogTitle>
			</DialogHeader>
			{body}
			<DialogFooter className="shrink-0 flex gap-2 sm:justify-between mt-2">
				{footerButtons}
			</DialogFooter>
		</>
	);
}

export function ShortcutsConfigDialog() {
	const { isConfigOpen, closeConfig } = useShortcuts();

	return (
		<Dialog
			open={isConfigOpen}
			onOpenChange={(open: boolean) => {
				if (!open) closeConfig();
			}}
		>
			<DialogContent className="bg-[var(--surface-1)] border-[var(--border)] text-[var(--fg)] max-w-[460px] max-h-[85vh] flex flex-col">
				<ShortcutsConfigPanel open={isConfigOpen} onClose={closeConfig} />
			</DialogContent>
		</Dialog>
	);
}
