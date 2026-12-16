export const RECORDING_SHORTCUT_ACTIONS = [
	"startRecording",
	"pauseRecording",
	"resumeRecording",
	"stopRecording",
] as const;

export type RecordingShortcutAction = (typeof RECORDING_SHORTCUT_ACTIONS)[number];

export const GLOBAL_SHORTCUT_ACTIONS = [...RECORDING_SHORTCUT_ACTIONS, "openApp"] as const;

export type GlobalShortcutAction = (typeof GLOBAL_SHORTCUT_ACTIONS)[number];

export const EDITOR_SHORTCUT_ACTIONS = [
	"addZoom",
	"addTrim",
	"addSpeed",
	"addCameraFullscreen",
	"addAnnotation",
	"addAudio",
	"addVoiceover",
	"deleteSelected",
	"playPause",
	"copySelected",
	"paste",
] as const;

export type EditorShortcutAction = (typeof EDITOR_SHORTCUT_ACTIONS)[number];

export const SHORTCUT_ACTIONS = [...GLOBAL_SHORTCUT_ACTIONS, ...EDITOR_SHORTCUT_ACTIONS] as const;

export type ShortcutAction = (typeof SHORTCUT_ACTIONS)[number];

export type RecordingHotkeyAction = "start" | "pause" | "resume" | "stop";

export const RECORDING_HOTKEY_TO_ACTION: Record<RecordingHotkeyAction, RecordingShortcutAction> = {
	start: "startRecording",
	pause: "pauseRecording",
	resume: "resumeRecording",
	stop: "stopRecording",
};

export type RecordingHotkeyNoticeState =
	| "started"
	| "paused"
	| "resumed"
	| "stopped"
	| "selectSource";

export interface HotkeyNotificationPayload {
	state: RecordingHotkeyNoticeState;
	/** Formatted shortcut chip shown beside the status label, when available. */
	shortcut?: string;
	/** Monotonic counter so repeated notifications of the same state still animate cleanly. */
	id?: number;
}

export interface ShortcutBinding {
	key: string;
	/** Maps to Cmd on macOS, Ctrl on Windows/Linux */
	ctrl?: boolean;
	shift?: boolean;
	alt?: boolean;
}

export type ShortcutsConfig = Record<ShortcutAction, ShortcutBinding>;
export type GlobalShortcutBindings = Record<GlobalShortcutAction, ShortcutBinding>;

export interface FixedShortcut {
	i18nKey: string;
	label: string;
	display: string;
	bindings: ShortcutBinding[];
}

export const FIXED_SHORTCUTS: FixedShortcut[] = [
	{ i18nKey: "undo", label: "Undo", display: "Ctrl + Z", bindings: [{ key: "z", ctrl: true }] },
	{
		i18nKey: "redo",
		label: "Redo",
		display: "Ctrl + Shift + Z / Ctrl + Y",
		bindings: [
			{ key: "z", ctrl: true, shift: true },
			{ key: "y", ctrl: true },
		],
	},
	{
		i18nKey: "cycleAnnotationsForward",
		label: "Cycle Annotations Forward",
		display: "Tab",
		bindings: [{ key: "tab" }],
	},
	{
		i18nKey: "cycleAnnotationsBackward",
		label: "Cycle Annotations Backward",
		display: "Shift + Tab",
		bindings: [{ key: "tab", shift: true }],
	},
	{
		i18nKey: "deleteSelectedAlt",
		label: "Delete Selected (alt)",
		display: "Del / ⌫",
		bindings: [{ key: "delete" }, { key: "backspace" }],
	},
	{
		i18nKey: "panTimeline",
		label: "Pan Timeline",
		display: "Scroll",
		bindings: [],
	},
	{ i18nKey: "zoomTimeline", label: "Zoom Timeline", display: "Ctrl + Scroll", bindings: [] },
	{ i18nKey: "frameBack", label: "Frame Back", display: "←", bindings: [{ key: "arrowleft" }] },
	{
		i18nKey: "frameForward",
		label: "Frame Forward",
		display: "→",
		bindings: [{ key: "arrowright" }],
	},
];

export type ShortcutConflict =
	| { type: "configurable"; action: ShortcutAction }
	| { type: "fixed"; label: string };

const SHIFTED_KEY_TO_BASE: Record<string, string> = {
	"!": "1",
	"@": "2",
	"#": "3",
	$: "4",
	"%": "5",
	"^": "6",
	"&": "7",
	"*": "8",
	"(": "9",
	")": "0",
	_: "-",
	"+": "=",
	"{": "[",
	"}": "]",
	"|": "\\",
	":": ";",
	'"': "'",
	"<": ",",
	">": ".",
	"?": "/",
	"~": "`",
};

/**
 * Canonicalizes shifted symbol aliases (e.g. `Shift + !` -> `Shift + 1`) so
 * conflict detection, legacy migration, and runtime matching agree on
 * equivalent bindings while preserving stored legacy symbol strings.
 */
function canonicalShortcutKey(binding: ShortcutBinding): string {
	const lower = binding.key.toLowerCase();
	if (binding.shift && lower in SHIFTED_KEY_TO_BASE) {
		return SHIFTED_KEY_TO_BASE[lower];
	}
	return lower;
}

export function bindingsEqual(a: ShortcutBinding, b: ShortcutBinding): boolean {
	return (
		canonicalShortcutKey(a) === canonicalShortcutKey(b) &&
		!!a.ctrl === !!b.ctrl &&
		!!a.shift === !!b.shift &&
		!!a.alt === !!b.alt
	);
}

export function findConflict(
	binding: ShortcutBinding,
	forAction: ShortcutAction,
	config: ShortcutsConfig,
): ShortcutConflict | null {
	for (const fixed of FIXED_SHORTCUTS) {
		if (fixed.bindings.some((b) => bindingsEqual(b, binding))) {
			return { type: "fixed", label: fixed.label };
		}
	}
	for (const action of SHORTCUT_ACTIONS) {
		if (action !== forAction && bindingsEqual(config[action], binding)) {
			return { type: "configurable", action };
		}
	}
	return null;
}

export const DEFAULT_SHORTCUTS: ShortcutsConfig = {
	startRecording: { key: "r", alt: true, shift: true },
	pauseRecording: { key: "p", alt: true, shift: true },
	resumeRecording: { key: "u", alt: true, shift: true },
	stopRecording: { key: "s", alt: true, shift: true },
	openApp: { key: "o", ctrl: true, shift: true },
	addZoom: { key: "z" },
	addTrim: { key: "t" },
	addSpeed: { key: "s" },
	addCameraFullscreen: { key: "c" },
	addAnnotation: { key: "a" },
	addAudio: { key: "m" },
	// Record a voiceover over the timeline from the playhead.
	addVoiceover: { key: "v" },
	deleteSelected: { key: "d", ctrl: true },
	playPause: { key: " " },
	copySelected: { key: "c", ctrl: true },
	paste: { key: "v", ctrl: true },
};

export const DEFAULT_GLOBAL_SHORTCUTS: GlobalShortcutBindings = {
	startRecording: DEFAULT_SHORTCUTS.startRecording,
	pauseRecording: DEFAULT_SHORTCUTS.pauseRecording,
	resumeRecording: DEFAULT_SHORTCUTS.resumeRecording,
	stopRecording: DEFAULT_SHORTCUTS.stopRecording,
	openApp: DEFAULT_SHORTCUTS.openApp,
};

export const SHORTCUT_LABELS: Record<ShortcutAction, string> = {
	startRecording: "Start Recording",
	pauseRecording: "Pause Recording",
	resumeRecording: "Resume Recording",
	stopRecording: "Stop Recording",
	openApp: "Open App",
	addZoom: "Add Zoom",
	addTrim: "Add Trim",
	addSpeed: "Add Speed",
	addCameraFullscreen: "Change layout here",
	addAnnotation: "Add Annotation",
	addAudio: "Add Audio",
	addVoiceover: "Record Voiceover",
	deleteSelected: "Delete Selected",
	playPause: "Play / Pause",
	copySelected: "Copy Selected",
	paste: "Paste",
};

const GLOBAL_ACTION_SET = new Set<ShortcutAction>(GLOBAL_SHORTCUT_ACTIONS);

export function isGlobalShortcutAction(action: ShortcutAction): action is GlobalShortcutAction {
	return GLOBAL_ACTION_SET.has(action);
}

export function isFunctionKey(key: string): boolean {
	return /^f([1-9]|1[0-9]|2[0-4])$/i.test(key);
}

export function hasShortcutModifier(binding: ShortcutBinding): boolean {
	return Boolean(binding.ctrl || binding.alt || binding.shift);
}

/**
 * Global shortcuts intercept keystrokes across every application, so a bare
 * typing key (like `r` or `Space`) is never allowed — require Ctrl, Alt, or
 * Shift, or a function key (`F1`–`F24`).
 */
export function isValidGlobalShortcutBinding(binding: ShortcutBinding): boolean {
	const key = binding.key.trim();
	if (binding.key.length === 0) return false;
	if (key.length === 0 && binding.key !== " ") return false;
	if (isFunctionKey(binding.key)) return true;
	return hasShortcutModifier(binding);
}

/** True when swapping two actions leaves both with valid bindings for their scope. */
export function canSwapBindings(
	forAction: ShortcutAction,
	pending: ShortcutBinding,
	otherAction: ShortcutAction,
	currentForAction: ShortcutBinding,
): boolean {
	if (isGlobalShortcutAction(forAction) && !isValidGlobalShortcutBinding(pending)) {
		return false;
	}
	if (isGlobalShortcutAction(otherAction) && !isValidGlobalShortcutBinding(currentForAction)) {
		return false;
	}
	return true;
}

export function extractGlobalShortcuts(config: ShortcutsConfig): GlobalShortcutBindings {
	return {
		startRecording: config.startRecording,
		pauseRecording: config.pauseRecording,
		resumeRecording: config.resumeRecording,
		stopRecording: config.stopRecording,
		openApp: config.openApp,
	};
}

const IGNORED_CAPTURE_KEYS = new Set([
	"Control",
	"Shift",
	"Alt",
	"Meta",
	"AltGraph",
	"CapsLock",
	"NumLock",
	"ScrollLock",
	"OS",
	"Fn",
	"Dead",
	"Unidentified",
	"Process",
]);

const CODE_TO_PUNCTUATION_KEY: Record<string, string> = {
	Minus: "-",
	Equal: "=",
	BracketLeft: "[",
	BracketRight: "]",
	Backslash: "\\",
	Semicolon: ";",
	Quote: "'",
	Comma: ",",
	Period: ".",
	Slash: "/",
	Backquote: "`",
};

/**
 * Normalizes a DOM keydown event into a `ShortcutBinding`.
 *
 * Uses `event.code` as a fallback when Option/Alt (macOS) or Shift mutates
 * `event.key` into a composed symbol (e.g. Option+R -> "®", Shift+1 -> "!")
 * or on non-Latin keyboard layouts so Electron accelerators stay registerable.
 */
export function bindingFromKeyboardEvent(
	e: Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">,
): ShortcutBinding | null {
	if (!e.key || IGNORED_CAPTURE_KEYS.has(e.key)) {
		return null;
	}

	let key: string;
	if (e.key === " " || e.code === "Space") {
		key = " ";
	} else if (isFunctionKey(e.key)) {
		key = e.key.toLowerCase();
	} else if ((e.shiftKey || e.altKey) && /^Digit([0-9])$/.test(e.code)) {
		key = e.code.slice("Digit".length);
	} else if (/^[a-z0-9]$/i.test(e.key)) {
		key = e.key.toLowerCase();
	} else if (/^Key([A-Z])$/.test(e.code)) {
		key = e.code.slice("Key".length).toLowerCase();
	} else if (/^Digit([0-9])$/.test(e.code)) {
		key = e.code.slice("Digit".length);
	} else if ((e.shiftKey || e.altKey) && e.code in CODE_TO_PUNCTUATION_KEY) {
		key = CODE_TO_PUNCTUATION_KEY[e.code];
	} else {
		key = e.key.toLowerCase();
	}

	return {
		key,
		...(e.ctrlKey || e.metaKey ? { ctrl: true } : {}),
		...(e.shiftKey ? { shift: true } : {}),
		...(e.altKey ? { alt: true } : {}),
	};
}

export function matchesShortcut(
	e: KeyboardEvent,
	binding: ShortcutBinding | undefined,
	isMacPlatform: boolean,
): boolean {
	if (!binding) return false;

	const primaryMod = isMacPlatform ? e.metaKey : e.ctrlKey;
	if (primaryMod !== !!binding.ctrl) return false;
	if (e.shiftKey !== !!binding.shift) return false;
	if (e.altKey !== !!binding.alt) return false;

	const targetKey = binding.key.toLowerCase();
	if (e.key.toLowerCase() === targetKey) return true;

	const canonicalTarget = canonicalShortcutKey(binding);
	if (e.code) {
		const normalized = bindingFromKeyboardEvent(e);
		if (
			normalized &&
			(normalized.key.toLowerCase() === targetKey ||
				canonicalShortcutKey(normalized) === canonicalTarget)
		) {
			return true;
		}
	}

	return false;
}

/** True when the event target is a text-editing surface where shortcuts should not fire. */
export function isTextEditingTarget(target: EventTarget | null): boolean {
	return (
		target instanceof HTMLInputElement ||
		target instanceof HTMLTextAreaElement ||
		(target instanceof HTMLElement && target.isContentEditable)
	);
}

const KEY_LABELS: Record<string, string> = {
	" ": "Space",
	delete: "Del",
	backspace: "⌫",
	escape: "Esc",
	enter: "Enter",
	tab: "Tab",
	home: "Home",
	end: "End",
	pageup: "PgUp",
	pagedown: "PgDn",
	insert: "Ins",
	arrowup: "↑",
	arrowdown: "↓",
	arrowleft: "←",
	arrowright: "→",
};

export function formatBinding(binding: ShortcutBinding, isMac: boolean): string {
	const parts: string[] = [];
	if (binding.ctrl) parts.push(isMac ? "⌘" : "Ctrl");
	if (binding.shift) parts.push(isMac ? "⇧" : "Shift");
	if (binding.alt) parts.push(isMac ? "⌥" : "Alt");
	parts.push(KEY_LABELS[binding.key.toLowerCase()] ?? binding.key.toUpperCase());
	return parts.join(" + ");
}

/**
 * The label a fixed row shows. Rows bound to the primary modifier are built from their bindings,
 * so macOS gets ⌘ like the configurable rows; the rest keep their hand-written `display`.
 */
export function formatFixedShortcut(shortcut: FixedShortcut, isMac: boolean): string {
	if (!shortcut.bindings.some((binding) => binding.ctrl)) return shortcut.display;
	return shortcut.bindings.map((binding) => formatBinding(binding, isMac)).join(" / ");
}

/**
 * The chip a tooltip shows for a fixed shortcut: its first binding only. Redo has two
 * (Ctrl + Shift + Z, Ctrl + Y), and a tooltip names one, so the label a dialog row shows
 * (`formatFixedShortcut`) would be too long for it. `undefined` when the row has no binding.
 */
export function formatFirstFixedBinding(i18nKey: string, isMac: boolean): string | undefined {
	const first = FIXED_SHORTCUTS.find((shortcut) => shortcut.i18nKey === i18nKey)?.bindings[0];
	return first ? formatBinding(first, isMac) : undefined;
}

const GLOBAL_FALLBACK_CANDIDATES: Record<GlobalShortcutAction, ShortcutBinding[]> = {
	startRecording: [
		{ key: "r", ctrl: true, alt: true, shift: true },
		{ key: "f9", ctrl: true, shift: true },
		{ key: "f9", alt: true, shift: true },
		{ key: "f9" },
	],
	pauseRecording: [
		{ key: "p", ctrl: true, alt: true, shift: true },
		{ key: "f10", ctrl: true, shift: true },
		{ key: "f10", alt: true, shift: true },
		{ key: "f10" },
	],
	resumeRecording: [
		{ key: "u", ctrl: true, alt: true, shift: true },
		{ key: "f11", ctrl: true, shift: true },
		{ key: "f11", alt: true, shift: true },
		{ key: "f11" },
	],
	stopRecording: [
		{ key: "s", ctrl: true, alt: true, shift: true },
		{ key: "f12", ctrl: true, shift: true },
		{ key: "f12", alt: true, shift: true },
		{ key: "f12" },
	],
	openApp: [
		{ key: "o", ctrl: true, alt: true, shift: true },
		{ key: "f8", ctrl: true, shift: true },
		{ key: "f8", alt: true, shift: true },
		{ key: "f8" },
	],
};

function isValidStoredBinding(value: unknown): value is ShortcutBinding {
	if (!value || typeof value !== "object") return false;
	const candidate = value as Partial<ShortcutBinding>;
	return typeof candidate.key === "string" && candidate.key.length > 0;
}

export function mergeWithDefaults(partial: Partial<ShortcutsConfig>): ShortcutsConfig {
	const merged = { ...DEFAULT_SHORTCUTS };
	const savedActions = new Set<ShortcutAction>();

	for (const action of SHORTCUT_ACTIONS) {
		const candidate = partial[action];
		if (!isValidStoredBinding(candidate)) continue;
		if (isGlobalShortcutAction(action) && !isValidGlobalShortcutBinding(candidate)) continue;
		merged[action] = {
			key: candidate.key,
			...(candidate.ctrl ? { ctrl: true } : {}),
			...(candidate.shift ? { shift: true } : {}),
			...(candidate.alt ? { alt: true } : {}),
		};
		savedActions.add(action);
	}

	// Preserve every user-saved binding: if a newly introduced global default
	// collides with an already saved action (e.g. saved openApp = Shift+Alt+R),
	// move the new default to a non-conflicting fallback instead of letting it
	// steal the saved key at startup.
	for (const action of GLOBAL_SHORTCUT_ACTIONS) {
		if (savedActions.has(action)) continue;
		const collides = SHORTCUT_ACTIONS.some(
			(other) => other !== action && bindingsEqual(merged[other], merged[action]),
		);
		if (!collides) continue;
		const fallback = GLOBAL_FALLBACK_CANDIDATES[action].find(
			(candidate) =>
				!FIXED_SHORTCUTS.some((f) => f.bindings.some((b) => bindingsEqual(b, candidate))) &&
				!SHORTCUT_ACTIONS.some(
					(other) => other !== action && bindingsEqual(merged[other], candidate),
				),
		);
		if (fallback) {
			merged[action] = fallback;
		}
	}

	return merged;
}
