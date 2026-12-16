import fs from "node:fs/promises";
import { globalShortcut } from "electron";
import {
	DEFAULT_GLOBAL_SHORTCUTS,
	extractGlobalShortcuts,
	GLOBAL_SHORTCUT_ACTIONS,
	type GlobalShortcutAction,
	type GlobalShortcutBindings,
	isValidGlobalShortcutBinding,
	mergeWithDefaults,
	type ShortcutBinding,
	type ShortcutsConfig,
} from "../src/lib/shortcuts";
import { SHORTCUTS_FILE } from "./ipc/handlers";

export type GlobalShortcutHandlers = Record<GlobalShortcutAction, () => void>;

export interface GlobalShortcutRegistrationResult {
	success: boolean;
	failedActions: GlobalShortcutAction[];
}

// Maps KeyboardEvent.key values to Electron accelerator key names
const KEY_TO_ACCELERATOR: Record<string, string> = {
	" ": "Space",
	"+": "Plus",
	"-": "-",
	"*": "*",
	"/": "/",
	arrowup: "Up",
	arrowdown: "Down",
	arrowleft: "Left",
	arrowright: "Right",
	escape: "Escape",
	enter: "Return",
	backspace: "Backspace",
	delete: "Delete",
	tab: "Tab",
	home: "Home",
	end: "End",
	pageup: "PageUp",
	pagedown: "PageDown",
	insert: "Insert",
};

export function bindingToAccelerator(binding: ShortcutBinding): string {
	const parts: string[] = [];
	if (binding.ctrl) parts.push("CommandOrControl");
	if (binding.shift) parts.push("Shift");
	if (binding.alt) parts.push("Alt");

	const keyLower = binding.key.toLowerCase();
	const acceleratorKey = KEY_TO_ACCELERATOR[keyLower] ?? binding.key.toUpperCase();
	parts.push(acceleratorKey);

	return parts.join("+");
}

interface ActiveGlobalShortcutEntry {
	binding: ShortcutBinding;
	accelerator: string;
}

const activeEntries = new Map<GlobalShortcutAction, ActiveGlobalShortcutEntry>();
let desiredBindings: GlobalShortcutBindings = { ...DEFAULT_GLOBAL_SHORTCUTS };
let registeredHandlers: GlobalShortcutHandlers | null = null;
const suspendTokens = new Set<number>();

/**
 * False once a failed registration showed that this session grants no global shortcut
 * at all, as on GNOME Wayland: there `Ctrl+Shift+O` failed at every launch and every
 * Save of the shortcuts dialog with it, so no binding could ever be changed.
 */
let globalShortcutsGranted = true;

/**
 * Whether the session grants global shortcuts at all, asked only once a registration
 * failed: a key nothing uses, so a refusal of it means "none", not "this one is taken".
 */
function sessionGrantsGlobalShortcuts(): boolean {
	const probe = "CommandOrControl+Alt+Shift+F24";
	if (!globalShortcut.register(probe, () => undefined)) {
		return false;
	}
	globalShortcut.unregister(probe);
	return true;
}

/** Whether global shortcuts can be registered in this desktop session. */
export function isGlobalShortcutAvailable(): boolean {
	return globalShortcutsGranted;
}

/** Current binding configured for a global shortcut action (for formatting notices/UI). */
export function getGlobalShortcutBinding(action: GlobalShortcutAction): ShortcutBinding {
	return activeEntries.get(action)?.binding ?? desiredBindings[action];
}

function validateGlobalBindings(bindings: GlobalShortcutBindings): {
	accelerators: Record<GlobalShortcutAction, string>;
	invalidActions: GlobalShortcutAction[];
} {
	const accelerators = {} as Record<GlobalShortcutAction, string>;
	const invalidSet = new Set<GlobalShortcutAction>();
	const seenAccelerators = new Map<string, GlobalShortcutAction>();

	for (const action of GLOBAL_SHORTCUT_ACTIONS) {
		const binding = bindings[action];
		if (!binding || !isValidGlobalShortcutBinding(binding)) {
			invalidSet.add(action);
			continue;
		}
		const accelerator = bindingToAccelerator(binding);
		accelerators[action] = accelerator;

		const existing = seenAccelerators.get(accelerator);
		if (existing) {
			invalidSet.add(existing);
			invalidSet.add(action);
		} else {
			seenAccelerators.set(accelerator, action);
		}
	}

	return {
		accelerators,
		invalidActions: GLOBAL_SHORTCUT_ACTIONS.filter((action) => invalidSet.has(action)),
	};
}

/**
 * Atomically updates all configured global shortcuts.
 *
 * - Non-swapped updates register the new accelerator before releasing the old one,
 *   so a conflict leaves the previous working binding uninterrupted.
 * - Swapped/chained bindings (where one action takes another's previous key) roll
 *   back to the full previous set if any registration fails.
 * - A session that grants no global shortcuts at all (GNOME Wayland) returns success,
 *   since no key choice could ever register there.
 */
export function registerGlobalShortcuts(
	bindings: GlobalShortcutBindings,
	handlers?: GlobalShortcutHandlers,
): GlobalShortcutRegistrationResult {
	if (handlers) {
		registeredHandlers = handlers;
	}

	const { accelerators, invalidActions } = validateGlobalBindings(bindings);
	if (invalidActions.length > 0) {
		console.warn(`Invalid or duplicate global shortcuts: ${invalidActions.join(", ")}`);
		return { success: false, failedActions: invalidActions };
	}

	const activeHandlers = registeredHandlers;
	if (!activeHandlers) {
		desiredBindings = { ...bindings };
		return { success: true, failedActions: [] };
	}

	if (!globalShortcutsGranted) {
		desiredBindings = { ...bindings };
		return { success: true, failedActions: [] };
	}

	if (suspendTokens.size > 0) {
		console.warn(
			"Refusing to commit global shortcuts while key capture is still suspending shortcuts.",
		);
		return { success: false, failedActions: [] };
	}

	const previousEntries = new Map(activeEntries);
	const previousByAccelerator = new Map<string, GlobalShortcutAction>();
	for (const [action, entry] of previousEntries) {
		previousByAccelerator.set(entry.accelerator, action);
	}

	const changedActions = GLOBAL_SHORTCUT_ACTIONS.filter((action) => {
		const prev = previousEntries.get(action);
		return !prev || prev.accelerator !== accelerators[action];
	});

	if (changedActions.length === 0) {
		desiredBindings = { ...bindings };
		return { success: true, failedActions: [] };
	}

	const directActions: GlobalShortcutAction[] = [];
	const swappedActions: GlobalShortcutAction[] = [];
	for (const action of changedActions) {
		const holder = previousByAccelerator.get(accelerators[action]);
		if (holder && holder !== action) {
			swappedActions.push(action);
		} else {
			directActions.push(action);
		}
	}

	const newlyRegistered: string[] = [];
	const unregisteredFromPrevious: Array<{
		action: GlobalShortcutAction;
		entry: ActiveGlobalShortcutEntry;
	}> = [];
	const unregisteredAccelerators = new Set<string>();

	const releasePrevious = (action: GlobalShortcutAction) => {
		const prev = previousEntries.get(action);
		if (!prev || unregisteredAccelerators.has(prev.accelerator)) return;
		globalShortcut.unregister(prev.accelerator);
		unregisteredAccelerators.add(prev.accelerator);
		unregisteredFromPrevious.push({ action, entry: prev });
	};

	const rollback = (): GlobalShortcutAction[] => {
		for (const acc of newlyRegistered) {
			globalShortcut.unregister(acc);
		}
		const failedRollback = new Set<GlobalShortcutAction>();
		for (const { action, entry } of unregisteredFromPrevious) {
			if (!globalShortcut.register(entry.accelerator, activeHandlers[action])) {
				failedRollback.add(action);
				console.warn(
					`Failed to restore global shortcut during rollback (${action}): ${entry.accelerator}`,
				);
			}
		}
		activeEntries.clear();
		for (const [action, entry] of previousEntries) {
			if (!failedRollback.has(action)) {
				activeEntries.set(action, entry);
			}
		}
		return GLOBAL_SHORTCUT_ACTIONS.filter((action) => failedRollback.has(action));
	};

	// Phase 1: register keys that aren't currently held by another of our own actions.
	const phase1Failed: GlobalShortcutAction[] = [];
	for (const action of directActions) {
		const acc = accelerators[action];
		if (globalShortcut.register(acc, activeHandlers[action])) {
			newlyRegistered.push(acc);
		} else {
			phase1Failed.push(action);
		}
	}

	if (phase1Failed.length > 0) {
		if (
			previousEntries.size === 0 &&
			newlyRegistered.length === 0 &&
			!sessionGrantsGlobalShortcuts()
		) {
			globalShortcutsGranted = false;
			desiredBindings = { ...bindings };
			console.warn(
				`This session grants no global shortcut; global shortcuts are unavailable (${phase1Failed.join(", ")}).`,
			);
			return { success: true, failedActions: [] };
		}
		rollback();
		console.warn(
			`Failed to register global shortcut(s): ${phase1Failed.map((a) => `${a}=${accelerators[a]}`).join(", ")}`,
		);
		return { success: false, failedActions: phase1Failed };
	}

	// Phase 2: release previous accelerators that block swaps/chains, then register swapped actions.
	if (swappedActions.length > 0) {
		for (const action of swappedActions) {
			releasePrevious(action);
			const holder = previousByAccelerator.get(accelerators[action]);
			if (holder) {
				releasePrevious(holder);
			}
		}

		const phase2Failed: GlobalShortcutAction[] = [];
		for (const action of swappedActions) {
			const acc = accelerators[action];
			if (globalShortcut.register(acc, activeHandlers[action])) {
				newlyRegistered.push(acc);
			} else {
				phase2Failed.push(action);
			}
		}

		if (phase2Failed.length > 0) {
			const rollbackFailed = rollback();
			const combinedFailed = GLOBAL_SHORTCUT_ACTIONS.filter(
				(action) => phase2Failed.includes(action) || rollbackFailed.includes(action),
			);
			console.warn(
				`Failed to swap global shortcut(s): ${phase2Failed.map((a) => `${a}=${accelerators[a]}`).join(", ")}`,
			);
			return { success: false, failedActions: combinedFailed };
		}
	}

	// Phase 3: release old accelerators for direct actions that were replaced.
	for (const action of directActions) {
		const prev = previousEntries.get(action);
		if (prev && !unregisteredAccelerators.has(prev.accelerator)) {
			globalShortcut.unregister(prev.accelerator);
		}
	}

	activeEntries.clear();
	for (const action of GLOBAL_SHORTCUT_ACTIONS) {
		activeEntries.set(action, {
			binding: bindings[action],
			accelerator: accelerators[action],
		});
		if (changedActions.includes(action)) {
			console.log(`Global shortcut registered (${action}): ${accelerators[action]}`);
		}
	}
	desiredBindings = { ...bindings };

	return { success: true, failedActions: [] };
}

/**
 * Registers Open App on its own. Preserved for backwards compatibility with callers/tests
 * that only register the single `openApp` global shortcut.
 */
export function registerOpenAppShortcut(binding: ShortcutBinding, onTrigger: () => void): boolean {
	const accelerator = bindingToAccelerator(binding);
	const current = activeEntries.get("openApp");

	if (!globalShortcutsGranted || accelerator === current?.accelerator) {
		desiredBindings = { ...desiredBindings, openApp: binding };
		return true;
	}

	// Register the new shortcut before unregistering the old, so a failure leaves the old binding intact
	const success = globalShortcut.register(accelerator, onTrigger);

	if (success) {
		if (current) {
			globalShortcut.unregister(current.accelerator);
		}
		activeEntries.set("openApp", { binding, accelerator });
		desiredBindings = { ...desiredBindings, openApp: binding };
		console.log(`Global shortcut registered: ${accelerator}`);
		return true;
	}
	if (activeEntries.size === 0 && !sessionGrantsGlobalShortcuts()) {
		globalShortcutsGranted = false;
		desiredBindings = { ...desiredBindings, openApp: binding };
		console.warn(
			`This session grants no global shortcut; Open App (${accelerator}) is unavailable.`,
		);
		return true;
	}
	console.warn(`Failed to register global shortcut: ${accelerator}`);
	return false;
}

/**
 * Loads saved shortcuts from disk and registers all global shortcuts best-effort:
 * if another app holds one default key at startup, the remaining shortcuts still register.
 */
export async function loadAndRegisterGlobalShortcuts(
	handlers: GlobalShortcutHandlers,
): Promise<void> {
	registeredHandlers = handlers;

	let bindings: GlobalShortcutBindings = { ...DEFAULT_GLOBAL_SHORTCUTS };
	try {
		const data = await fs.readFile(SHORTCUTS_FILE, "utf-8");
		const parsed = JSON.parse(data) as Partial<ShortcutsConfig>;
		bindings = extractGlobalShortcuts(mergeWithDefaults(parsed));
	} catch {
		// Fall back to default global shortcuts when no config file exists yet.
	}

	desiredBindings = { ...bindings };

	const usedAccelerators = new Set<string>();
	const failed: Array<{ action: GlobalShortcutAction; accelerator: string }> = [];

	for (const action of GLOBAL_SHORTCUT_ACTIONS) {
		const binding = bindings[action];
		if (!isValidGlobalShortcutBinding(binding)) continue;
		const accelerator = bindingToAccelerator(binding);
		if (usedAccelerators.has(accelerator)) {
			console.warn(
				`Skipping duplicate global shortcut (${action}): ${accelerator} is already assigned.`,
			);
			continue;
		}
		if (globalShortcut.register(accelerator, handlers[action])) {
			activeEntries.set(action, { binding, accelerator });
			usedAccelerators.add(accelerator);
			console.log(`Global shortcut registered (${action}): ${accelerator}`);
		} else {
			failed.push({ action, accelerator });
		}
	}

	if (failed.length > 0) {
		if (activeEntries.size === 0 && !sessionGrantsGlobalShortcuts()) {
			globalShortcutsGranted = false;
			console.warn(
				`This session grants no global shortcut; global shortcuts are unavailable (${failed
					.map((f) => `${f.action}=${f.accelerator}`)
					.join(", ")}).`,
			);
			return;
		}
		for (const item of failed) {
			console.warn(`Failed to register global shortcut (${item.action}): ${item.accelerator}`);
		}
	}
}

/**
 * Temporarily suspends OS-level global shortcut grabs (e.g. while the shortcuts
 * settings UI is capturing a new key combination) so pressing an existing global
 * shortcut reaches the renderer instead of firing the action.
 */
export function suspendGlobalShortcuts(token: number): void {
	const wasSuspended = suspendTokens.size > 0;
	suspendTokens.add(token);
	if (wasSuspended || !globalShortcutsGranted) return;

	for (const entry of activeEntries.values()) {
		globalShortcut.unregister(entry.accelerator);
	}
}

/**
 * Resumes OS-level global shortcut grabs once no window is capturing keys.
 * Returns any actions that could not be re-registered (e.g. claimed by another
 * app while capture suspended grabs) so the UI can warn the user.
 */
export function resumeGlobalShortcuts(token: number): GlobalShortcutAction[] {
	if (!suspendTokens.delete(token)) return [];
	if (suspendTokens.size > 0 || !globalShortcutsGranted || !registeredHandlers) return [];

	const failedActions: GlobalShortcutAction[] = [];
	for (const [action, entry] of activeEntries) {
		if (!globalShortcut.register(entry.accelerator, registeredHandlers[action])) {
			failedActions.push(action);
			console.warn(
				`Failed to re-register global shortcut after capture (${action}): ${entry.accelerator}`,
			);
		}
	}
	for (const action of failedActions) {
		activeEntries.delete(action);
	}
	return failedActions;
}

export function unregisterAllGlobalShortcuts(): void {
	globalShortcut.unregisterAll();
	activeEntries.clear();
	suspendTokens.clear();
}

export interface CommitShortcutsResult {
	success: boolean;
	failedActions: GlobalShortcutAction[];
	saveFailed?: boolean;
	error?: string;
}

let commitQueue: Promise<unknown> = Promise.resolve();

/**
 * Serializes OS global-shortcut registration, disk persistence, and window
 * broadcast into a single ordered transaction on the main process.
 *
 * Concurrent Saves from separate windows (editor dialog vs standalone window)
 * execute strictly in sequence, and a disk-write failure always rolls back to
 * the immediate pre-transaction global bindings rather than a stale renderer
 * snapshot.
 */
export function commitShortcuts(
	config: ShortcutsConfig,
	options: {
		writeConfig?: (shortcuts: ShortcutsConfig) => Promise<void>;
		broadcastConfig?: (shortcuts: ShortcutsConfig) => void;
	} = {},
): Promise<CommitShortcutsResult> {
	const writeConfig =
		options.writeConfig ??
		((shortcuts) => fs.writeFile(SHORTCUTS_FILE, JSON.stringify(shortcuts, null, 2), "utf-8"));

	const run = async (): Promise<CommitShortcutsResult> => {
		const previousGlobal: GlobalShortcutBindings = {
			startRecording: getGlobalShortcutBinding("startRecording"),
			pauseRecording: getGlobalShortcutBinding("pauseRecording"),
			resumeRecording: getGlobalShortcutBinding("resumeRecording"),
			stopRecording: getGlobalShortcutBinding("stopRecording"),
			openApp: getGlobalShortcutBinding("openApp"),
		};

		const registration = registerGlobalShortcuts(extractGlobalShortcuts(config));
		if (!registration.success) {
			return { success: false, failedActions: registration.failedActions };
		}

		try {
			await writeConfig(config);
		} catch (error) {
			console.error("Failed to save shortcuts:", error);
			const rollbackResult = registerGlobalShortcuts(previousGlobal);
			return {
				success: false,
				failedActions: rollbackResult.failedActions,
				saveFailed: true,
				error: String(error),
			};
		}

		options.broadcastConfig?.(config);
		return { success: true, failedActions: [] };
	};

	const next = commitQueue.then(run, run);
	commitQueue = next.then(
		() => undefined,
		() => undefined,
	);
	return next;
}
