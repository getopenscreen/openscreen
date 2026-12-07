import type { ShortcutBinding } from "@/lib/shortcuts";

/** Everything a key press can ask of the editor. */
export type EditorCommand =
	| {
			id:
				| "undo"
				| "redo"
				| "save"
				| "saveAll"
				| "saveSelection"
				| "zoom.fit"
				| "zoom.actual"
				| "zoom.in"
				| "zoom.out"
				| "delete"
				| "escape"
				| "crop"
				| "deselect"
				| "zoom.selection"
				| "cut"
				| "copy"
				| "paste"
				| "selectAll"
				| "resize"
				| "blurSelection"
				| "spotlight"
				| "caption"
				| "edges"
				| "transparentBg"
				| "print";
	  }
	| { id: "zoom.preset"; zoom: number }
	| { id: "nudge"; dx: number; dy: number; shift: boolean };

export type EditorCommandId = EditorCommand["id"];

/** The fields of a keyboard event that the table reads. */
export interface KeyInput {
	key: string;
	code?: string;
	ctrlKey: boolean;
	metaKey: boolean;
	altKey: boolean;
	shiftKey: boolean;
}

/** Where a key press landed, which decides what it is allowed to do. */
export interface ShortcutContext {
	/** macOS, where Cmd takes the place of Ctrl. */
	mac: boolean;
	/** The caret is in a text field, so letters and digits belong to the text. */
	typing: boolean;
	/** Focus is on a button or a menu entry, which Space and Enter activate. */
	activating: boolean;
	/** A menu, a list or a dialog is open and listens for keys of its own. */
	overlay: boolean;
}

type Entry = readonly [binding: ShortcutBinding, command: EditorCommandId];

const ZOOM_PRESETS: Entry[] = ["2", "3", "4", "5", "6", "7", "8", "9"].map(
	(key): Entry => [{ key }, "zoom.preset"],
);

/** How far one press of an arrow key moves the picked object, in image pixels. */
const NUDGE_VECTORS: Record<string, { dx: number; dy: number }> = {
	arrowleft: { dx: -1, dy: 0 },
	arrowright: { dx: 1, dy: 0 },
	arrowup: { dx: 0, dy: -1 },
	arrowdown: { dx: 0, dy: 1 },
};

/**
 * The editor's keys, in FastStone Capture's scheme wherever the two products
 * differ. "ctrl" is Cmd on macOS. Keys are named the way `ShortcutBinding`
 * names them: " " is Space.
 */
const SHORTCUTS: readonly Entry[] = [
	[{ key: "z", ctrl: true }, "undo"],
	[{ key: "z", ctrl: true, shift: true }, "redo"],
	[{ key: "y", ctrl: true }, "redo"],
	[{ key: "s", ctrl: true }, "save"],
	[{ key: "s", ctrl: true, shift: true }, "saveAll"],
	// Shift+S saves only the chosen area, FastStone's way.
	[{ key: "s", shift: true }, "saveSelection"],
	// The clipboard of the working image: X and C give the chosen pixels to the
	// clipboard, V pastes what it holds as a new chosen region.
	[{ key: "x", ctrl: true }, "cut"],
	[{ key: "c", ctrl: true }, "copy"],
	[{ key: "v", ctrl: true }, "paste"],
	[{ key: "a", ctrl: true }, "selectAll"],
	// Ctrl+R opens Resize, FastStone's way.
	[{ key: "r", ctrl: true }, "resize"],
	// B softens the chosen pixels; T opens the caption dialog; O spots the light
	// on them; Ctrl+T clears the background.
	[{ key: "b" }, "blurSelection"],
	[{ key: "t" }, "caption"],
	[{ key: "g" }, "edges"],
	// Ctrl+P prints the picture through the system dialog.
	[{ key: "p", ctrl: true }, "print"],
	[{ key: "o" }, "spotlight"],
	[{ key: "t", ctrl: true }, "transparentBg"],
	[{ key: "0" }, "zoom.fit"],
	[{ key: "1" }, "zoom.actual"],
	[{ key: " " }, "zoom.actual"],
	[{ key: "/" }, "zoom.actual"],
	...ZOOM_PRESETS,
	[{ key: "+" }, "zoom.in"],
	[{ key: "=" }, "zoom.in"],
	[{ key: "-" }, "zoom.out"],
	// With a rectangle chosen, Z fills the window with it.
	[{ key: "z" }, "zoom.selection"],
	[{ key: "delete" }, "delete"],
	[{ key: "backspace" }, "delete"],
	[{ key: "escape" }, "escape"],
	// X and Enter cut the image down to the rectangle chosen on it; Ctrl+D gives the rectangle up.
	[{ key: "x" }, "crop"],
	[{ key: "enter" }, "crop"],
	[{ key: "d", ctrl: true }, "deselect"],
	[{ key: "arrowleft" }, "nudge"],
	[{ key: "arrowright" }, "nudge"],
	[{ key: "arrowup" }, "nudge"],
	[{ key: "arrowdown" }, "nudge"],
];

/** Commands that still run while the user is typing in a field. */
const WHILE_TYPING = new Set<EditorCommandId>(["save", "saveAll"]);

const signature = (binding: ShortcutBinding): string =>
	`${binding.ctrl ? "ctrl+" : ""}${binding.alt ? "alt+" : ""}${binding.shift ? "shift+" : ""}${binding.key}`;

const COMMAND_BY_KEY = new Map(
	SHORTCUTS.map(([binding, command]) => [signature(binding), command]),
);

/** Shift plus an arrow key is that arrow's command with a larger step; no other bare key has a shifted form. */
function withShiftDropped(binding: ShortcutBinding): EditorCommandId | undefined {
	if (!binding.shift || binding.ctrl || binding.alt) return undefined;
	const id = COMMAND_BY_KEY.get(signature({ ...binding, shift: false }));
	return id === "nudge" ? id : undefined;
}

/**
 * The binding a key press makes. A digit is read from the physical key, so
 * that Shift+2 is "2" on every layout, and a character that already carries
 * its Shift, such as "+", is not marked as shifted a second time.
 */
export function bindingOf(input: KeyInput, mac: boolean): ShortcutBinding {
	const digit = /^(?:Digit|Numpad)\d$/.exec(input.code ?? "");
	const key = digit
		? (input.code ?? input.key).slice(-1)
		: input.key === " "
			? " "
			: input.key.toLowerCase();
	const marked = key === " " || key.length !== 1 || /^[a-z0-9]$/.test(key);
	return {
		key,
		ctrl: mac ? input.metaKey : input.ctrlKey,
		alt: input.altKey,
		shift: input.shiftKey && marked,
	};
}

/**
 * The command a key press asks for, or null when it is none of the editor's
 * business: the other platform's modifier is held, the user is typing, or the
 * key belongs to a focused control or an open menu.
 */
export function commandFor(input: KeyInput, context: ShortcutContext): EditorCommand | null {
	// Ctrl on a Mac and Cmd elsewhere never stand in for the primary modifier.
	if (context.mac ? input.ctrlKey : input.metaKey) return null;
	const binding = bindingOf(input, context.mac);
	const id = COMMAND_BY_KEY.get(signature(binding)) ?? withShiftDropped(binding);
	if (!id) return null;

	const alone = !binding.ctrl && !binding.alt;
	if (context.typing && !WHILE_TYPING.has(id)) return null;
	if (alone && context.overlay) return null;
	if (alone && context.activating && (binding.key === " " || binding.key === "enter")) return null;
	if (id === "zoom.preset") return { id, zoom: Number(binding.key) };
	if (id === "nudge") {
		// One image pixel per press, whichever direction; what Shift means is up
		// to the target — a picked object moves further, a chosen region resizes.
		const vector = NUDGE_VECTORS[binding.key];
		return { id, dx: vector.dx, dy: vector.dy, shift: binding.shift === true };
	}
	return { id };
}

/** What a key press may do, judged from the element it was dispatched on. */
export function contextFor(target: EventTarget | null | undefined, mac: boolean): ShortcutContext {
	const element = typeof Element !== "undefined" && target instanceof Element ? target : null;
	const closest = (selector: string) => Boolean(element?.closest(selector));
	return {
		mac,
		typing: closest("input, textarea, select, [contenteditable='true'], [contenteditable='']"),
		activating: closest(
			"button, a[href], [role='menuitem'], [role='menuitemcheckbox'], [role='menuitemradio'], [role='option'], [role='tab'], [role='radio'], [role='checkbox'], [role='combobox']",
		),
		overlay: closest("[role='menu'], [role='listbox'], [role='dialog'], [role='tree']"),
	};
}
