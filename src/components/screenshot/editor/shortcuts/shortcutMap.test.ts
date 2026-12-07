import { describe, expect, it } from "vitest";
import { bindingOf, commandFor, type KeyInput, type ShortcutContext } from "./shortcutMap";

/** A key press with no modifier unless given. */
function press(key: string, modifiers: Partial<KeyInput> = {}): KeyInput {
	return { key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...modifiers };
}

const FREE: ShortcutContext = { mac: false, typing: false, activating: false, overlay: false };
const onMac = (context: ShortcutContext): ShortcutContext => ({ ...context, mac: true });

describe("editor key bindings", () => {
	it("undoes and redoes with the primary modifier, which is Cmd on macOS", () => {
		expect(commandFor(press("z", { ctrlKey: true }), FREE)).toEqual({ id: "undo" });
		expect(commandFor(press("Z", { ctrlKey: true, shiftKey: true }), FREE)).toEqual({ id: "redo" });
		expect(commandFor(press("y", { ctrlKey: true }), FREE)).toEqual({ id: "redo" });
		expect(commandFor(press("z", { metaKey: true }), onMac(FREE))).toEqual({ id: "undo" });
	});

	it("does not read the other platform's modifier as a bare key", () => {
		// Ctrl+Z on a Mac must not fall through to a bare "z".
		expect(commandFor(press("z", { ctrlKey: true }), onMac(FREE))).toBeNull();
		expect(commandFor(press("z", { metaKey: true }), FREE)).toBeNull();
		expect(commandFor(press("s", { ctrlKey: true, altKey: true }), FREE)).toBeNull();
	});

	it("fits, shows the actual size, and steps the zoom from single keys", () => {
		expect(commandFor(press("0"), FREE)).toEqual({ id: "zoom.fit" });
		for (const key of ["1", " ", "/"]) {
			expect(commandFor(press(key), FREE)).toEqual({ id: "zoom.actual" });
		}
		expect(commandFor(press("+"), FREE)).toEqual({ id: "zoom.in" });
		expect(commandFor(press("="), FREE)).toEqual({ id: "zoom.in" });
		expect(commandFor(press("-"), FREE)).toEqual({ id: "zoom.out" });
	});

	it("reads zoom presets off digits by physical key, so the layout does not matter", () => {
		expect(commandFor(press("3"), FREE)).toEqual({ id: "zoom.preset", zoom: 3 });
		const numpad = press("PageDown", { code: "Numpad3" });
		expect(commandFor(numpad, FREE)).toEqual({ id: "zoom.preset", zoom: 3 });
		// Shift+2 is "@" on a US keyboard; with Shift held it is no preset.
		expect(commandFor(press("@", { code: "Digit2", shiftKey: true }), FREE)).toBeNull();
	});

	it("keeps a shifted letter apart from the bare one", () => {
		expect(bindingOf(press("S", { shiftKey: true }), false)).toEqual({
			key: "s",
			ctrl: false,
			alt: false,
			shift: true,
		});
		// "+" already carries its Shift, on the layouts where it needs one.
		expect(bindingOf(press("+", { shiftKey: true }), false)).toEqual({
			key: "+",
			ctrl: false,
			alt: false,
			shift: false,
		});
	});

	it("saves, saves the chosen area, deletes and escapes", () => {
		expect(commandFor(press("s", { ctrlKey: true }), FREE)).toEqual({ id: "save" });
		const all = press("S", { ctrlKey: true, shiftKey: true });
		expect(commandFor(all, FREE)).toEqual({ id: "saveAll" });
		// Shift+S alone saves only the chosen area.
		expect(commandFor(press("S", { shiftKey: true }), FREE)).toEqual({ id: "saveSelection" });
		expect(commandFor(press("Delete"), FREE)).toEqual({ id: "delete" });
		expect(commandFor(press("Backspace"), FREE)).toEqual({ id: "delete" });
		expect(commandFor(press("Escape"), FREE)).toEqual({ id: "escape" });
	});

	it("cuts, copies, pastes and selects all with the primary modifier", () => {
		expect(commandFor(press("x", { ctrlKey: true }), FREE)).toEqual({ id: "cut" });
		expect(commandFor(press("c", { ctrlKey: true }), FREE)).toEqual({ id: "copy" });
		expect(commandFor(press("v", { ctrlKey: true }), FREE)).toEqual({ id: "paste" });
		expect(commandFor(press("a", { ctrlKey: true }), FREE)).toEqual({ id: "selectAll" });
		expect(commandFor(press("r", { ctrlKey: true }), FREE)).toEqual({ id: "resize" });
		expect(commandFor(press("t", { ctrlKey: true }), FREE)).toEqual({ id: "transparentBg" });
		// On a Mac the same keys answer to Cmd, and the other modifier stays idle.
		expect(commandFor(press("x", { metaKey: true }), onMac(FREE))).toEqual({ id: "cut" });
		expect(commandFor(press("x", { ctrlKey: true }), onMac(FREE))).toBeNull();
		// A bare C is not the clipboard's.
		expect(commandFor(press("c"), FREE)).toBeNull();
	});

	it("crops to the chosen rectangle, which Ctrl+D gives up", () => {
		expect(commandFor(press("x"), FREE)).toEqual({ id: "crop" });
		expect(commandFor(press("Enter"), FREE)).toEqual({ id: "crop" });
		expect(commandFor(press("d", { ctrlKey: true }), FREE)).toEqual({ id: "deselect" });
		// A shifted letter is not the bare key.
		expect(commandFor(press("X", { shiftKey: true }), FREE)).toBeNull();
	});

	it("fills the window with the chosen rectangle on Z, which Shift+Z is not", () => {
		expect(commandFor(press("z"), FREE)).toEqual({ id: "zoom.selection" });
		expect(commandFor(press("Z", { shiftKey: true }), FREE)).toBeNull();
		// Ctrl+Z stays the undo it has always been.
		expect(commandFor(press("z", { ctrlKey: true }), FREE)).toEqual({ id: "undo" });
		expect(commandFor(press("z"), { ...FREE, typing: true })).toBeNull();
	});

	it("nudges the picked object by one image pixel, or resizes a chosen region with Shift", () => {
		expect(commandFor(press("ArrowLeft"), FREE)).toEqual({
			id: "nudge",
			dx: -1,
			dy: 0,
			shift: false,
		});
		expect(commandFor(press("ArrowDown", { shiftKey: true }), FREE)).toEqual({
			id: "nudge",
			dx: 0,
			dy: 1,
			shift: true,
		});
		// The arrow keys of a menu or a field are not the object's.
		expect(commandFor(press("ArrowLeft"), { ...FREE, overlay: true })).toBeNull();
		expect(commandFor(press("ArrowLeft"), { ...FREE, typing: true })).toBeNull();
	});
});

describe("where a key press lands", () => {
	it("leaves letters and digits to the text field the user is typing in", () => {
		const typing = { ...FREE, typing: true };

		// Undo inside the field is the browser's, not the image's.
		expect(commandFor(press("0"), typing)).toBeNull();
		expect(commandFor(press("+"), typing)).toBeNull();
		expect(commandFor(press("Delete"), typing)).toBeNull();
		expect(commandFor(press("z", { ctrlKey: true }), typing)).toBeNull();
		// The clipboard of the image is not the text's; Shift+S is not either.
		expect(commandFor(press("x", { ctrlKey: true }), typing)).toBeNull();
		expect(commandFor(press("v", { ctrlKey: true }), typing)).toBeNull();
		expect(commandFor(press("a", { ctrlKey: true }), typing)).toBeNull();
		expect(commandFor(press("S", { shiftKey: true }), typing)).toBeNull();
		expect(commandFor(press("s", { ctrlKey: true }), typing)).toEqual({ id: "save" });
	});

	it("does not take Space or Enter away from a focused button", () => {
		const button = { ...FREE, activating: true };

		expect(commandFor(press(" "), button)).toBeNull();
		expect(commandFor(press("Enter"), button)).toBeNull();
		expect(commandFor(press("0"), button)).toEqual({ id: "zoom.fit" });
		expect(commandFor(press("z", { ctrlKey: true }), button)).toEqual({ id: "undo" });
	});

	it("leaves bare keys to an open menu but still answers modifier combos", () => {
		const menu = { ...FREE, overlay: true };

		expect(commandFor(press("0"), menu)).toBeNull();
		expect(commandFor(press(" "), menu)).toBeNull();
		expect(commandFor(press("Delete"), menu)).toBeNull();
		expect(commandFor(press("z", { ctrlKey: true }), menu)).toEqual({ id: "undo" });
	});
});
