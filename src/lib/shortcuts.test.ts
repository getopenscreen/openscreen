import { describe, expect, it } from "vitest";
import {
	bindingFromKeyboardEvent,
	canSwapBindings,
	DEFAULT_GLOBAL_SHORTCUTS,
	DEFAULT_SHORTCUTS,
	FIXED_SHORTCUTS,
	type FixedShortcut,
	findConflict,
	formatBinding,
	formatFirstFixedBinding,
	formatFixedShortcut,
	GLOBAL_SHORTCUT_ACTIONS,
	isValidGlobalShortcutBinding,
	matchesShortcut,
	mergeWithDefaults,
	RECORDING_SHORTCUT_ACTIONS,
	SHORTCUT_ACTIONS,
	SHORTCUT_LABELS,
	type ShortcutsConfig,
} from "./shortcuts";

describe("shortcut registry", () => {
	// Every action in the list is offered by ShortcutsConfigDialog and matched by
	// findConflict. An action that has no default binding, or a default binding
	// nothing dispatches, becomes a phantom the user can collide with — which is
	// exactly what "addBlur" was before it was removed.
	it("gives every action a default binding and a label", () => {
		for (const action of SHORTCUT_ACTIONS) {
			expect(DEFAULT_SHORTCUTS[action], `${action} has no default binding`).toBeDefined();
			expect(SHORTCUT_LABELS[action], `${action} has no label`).toBeTruthy();
		}
		expect(Object.keys(DEFAULT_SHORTCUTS).sort()).toEqual([...SHORTCUT_ACTIONS].sort());
	});

	it("gives every recording and global action a valid, non-conflicting default binding", () => {
		expect(RECORDING_SHORTCUT_ACTIONS).toEqual([
			"startRecording",
			"pauseRecording",
			"resumeRecording",
			"stopRecording",
		]);
		for (const action of GLOBAL_SHORTCUT_ACTIONS) {
			const binding = DEFAULT_GLOBAL_SHORTCUTS[action];
			expect(isValidGlobalShortcutBinding(binding), `${action} default must be valid`).toBe(true);
			expect(
				findConflict(binding, action, DEFAULT_SHORTCUTS),
				`${action} default conflicts`,
			).toBeNull();
		}
	});

	it("leaves a plain 'b' free to bind", () => {
		// The blur *region* was never implemented — blur ships as an annotation
		// type. While `addBlur: {key: "b"}` was still in the registry, binding B to
		// any real action reported "Already used by Add Blur" and offered a Swap
		// that handed the old binding to a hidden, undispatched action.
		expect(findConflict({ key: "b" }, "addZoom", DEFAULT_SHORTCUTS)).toBeNull();
	});

	it("still reports a real collision", () => {
		expect(findConflict({ key: "z" }, "addTrim", DEFAULT_SHORTCUTS)).toEqual({
			type: "configurable",
			action: "addZoom",
		});
	});

	it("ignores stored bindings for actions that no longer exist", () => {
		// mergeWithDefaults iterates SHORTCUT_ACTIONS, so a config saved before an
		// action was dropped loads without a migration.
		const stored = { addZoom: { key: "q" }, addBlur: { key: "b" } };
		const merged = mergeWithDefaults(stored as Partial<ShortcutsConfig>);
		expect(merged.addZoom).toEqual({ key: "q" });
		expect(merged).not.toHaveProperty("addBlur");
	});

	it("fills missing recording shortcuts and drops invalid bare global bindings on merge", () => {
		const legacy = {
			openApp: { key: "o", ctrl: true, shift: true },
			startRecording: { key: "r" }, // invalid bare key for a global shortcut
			stopRecording: { key: "f10" }, // valid standalone function key
		};
		const merged = mergeWithDefaults(legacy as Partial<ShortcutsConfig>);
		expect(merged.startRecording).toEqual(DEFAULT_SHORTCUTS.startRecording);
		expect(merged.pauseRecording).toEqual(DEFAULT_SHORTCUTS.pauseRecording);
		expect(merged.resumeRecording).toEqual(DEFAULT_SHORTCUTS.resumeRecording);
		expect(merged.stopRecording).toEqual({ key: "f10" });
	});

	it("avoids default collisions with legacy saved global shortcuts by reassigning the new default", () => {
		// User previously bound Open App to Shift+Alt+R (which is now Start Recording's default).
		const legacy = {
			openApp: { key: "r", alt: true, shift: true },
		};
		const merged = mergeWithDefaults(legacy as Partial<ShortcutsConfig>);
		expect(merged.openApp).toEqual({ key: "r", alt: true, shift: true });
		expect(isValidGlobalShortcutBinding(merged.startRecording)).toBe(true);
		expect(findConflict(merged.startRecording, "startRecording", merged)).toBeNull();
		expect(findConflict(merged.openApp, "openApp", merged)).toBeNull();
	});

	it("matches shifted digit and macOS Option+letter KeyboardEvents via normalized code fallback", () => {
		const shiftedDigit = { key: "1", ctrl: true, shift: true };
		expect(
			matchesShortcut(
				{
					key: "!",
					code: "Digit1",
					ctrlKey: true,
					metaKey: false,
					shiftKey: true,
					altKey: false,
				} as KeyboardEvent,
				shiftedDigit,
				false,
			),
		).toBe(true);

		const optionR = { key: "r", alt: true };
		expect(
			matchesShortcut(
				{
					key: "®",
					code: "KeyR",
					ctrlKey: false,
					metaKey: false,
					shiftKey: false,
					altKey: true,
				} as KeyboardEvent,
				optionR,
				true,
			),
		).toBe(true);

		// Legacy stored symbol bindings still match raw e.key directly.
		expect(
			matchesShortcut(
				{
					key: "!",
					code: "Digit1",
					ctrlKey: true,
					metaKey: false,
					shiftKey: true,
					altKey: false,
				} as KeyboardEvent,
				{ key: "!", ctrl: true, shift: true },
				false,
			),
		).toBe(true);
	});

	it("treats shifted symbol aliases like Ctrl+Shift+! and Ctrl+Shift+1 as equivalent in findConflict", () => {
		const legacyConfig: ShortcutsConfig = {
			...DEFAULT_SHORTCUTS,
			addTrim: { key: "!", ctrl: true, shift: true },
		};
		// Capturing Ctrl+Shift+1 for addZoom must conflict with legacy Ctrl+Shift+! on addTrim.
		expect(findConflict({ key: "1", ctrl: true, shift: true }, "addZoom", legacyConfig)).toEqual({
			type: "configurable",
			action: "addTrim",
		});

		// Without Shift, bare '!' and '1' remain distinct.
		const unshiftedConfig: ShortcutsConfig = {
			...DEFAULT_SHORTCUTS,
			addTrim: { key: "!" },
		};
		expect(findConflict({ key: "1" }, "addZoom", unshiftedConfig)).toBeNull();
	});
});

describe("global shortcut validation and key capture", () => {
	it("requires a modifier or function key for global shortcuts", () => {
		expect(isValidGlobalShortcutBinding({ key: "r" })).toBe(false);
		expect(isValidGlobalShortcutBinding({ key: " " })).toBe(false);
		expect(isValidGlobalShortcutBinding({ key: "" })).toBe(false);
		expect(isValidGlobalShortcutBinding({ key: "r", ctrl: true })).toBe(true);
		expect(isValidGlobalShortcutBinding({ key: "r", alt: true })).toBe(true);
		expect(isValidGlobalShortcutBinding({ key: "r", shift: true })).toBe(true);
		expect(isValidGlobalShortcutBinding({ key: "r", ctrl: true, shift: true })).toBe(true);
		expect(isValidGlobalShortcutBinding({ key: "f9" })).toBe(true);
		expect(isValidGlobalShortcutBinding({ key: "f12", ctrl: true })).toBe(true);
	});

	it("prevents swapping an editor bare key onto a global shortcut", () => {
		expect(
			canSwapBindings("addZoom", { key: "r", alt: true, shift: true }, "startRecording", {
				key: "z",
			}),
		).toBe(false);
		expect(
			canSwapBindings("startRecording", { key: "s", alt: true, shift: true }, "stopRecording", {
				key: "r",
				alt: true,
				shift: true,
			}),
		).toBe(true);
		expect(
			canSwapBindings("deleteSelected", { key: "r", alt: true, shift: true }, "startRecording", {
				key: "d",
				ctrl: true,
			}),
		).toBe(true);
	});

	it("normalizes KeyboardEvents including macOS Option+letter, Shift+digit, and function keys", () => {
		expect(
			bindingFromKeyboardEvent({
				key: "Shift",
				code: "ShiftLeft",
				ctrlKey: false,
				metaKey: false,
				shiftKey: true,
				altKey: false,
			}),
		).toBeNull();

		// macOS Option+R produces "®" in event.key; code recovers "r"
		expect(
			bindingFromKeyboardEvent({
				key: "®",
				code: "KeyR",
				ctrlKey: false,
				metaKey: false,
				shiftKey: false,
				altKey: true,
			}),
		).toEqual({ key: "r", alt: true });

		// Shift+1 produces "!" in event.key; code recovers "1"
		expect(
			bindingFromKeyboardEvent({
				key: "!",
				code: "Digit1",
				ctrlKey: true,
				metaKey: false,
				shiftKey: true,
				altKey: false,
			}),
		).toEqual({ key: "1", ctrl: true, shift: true });

		expect(
			bindingFromKeyboardEvent({
				key: "F9",
				code: "F9",
				ctrlKey: false,
				metaKey: false,
				shiftKey: false,
				altKey: false,
			}),
		).toEqual({ key: "f9" });
	});

	it("formats global shortcuts cleanly across macOS and Windows/Linux", () => {
		expect(formatBinding({ key: "r", alt: true, shift: true }, false)).toBe("Shift + Alt + R");
		expect(formatBinding({ key: "r", alt: true, shift: true }, true)).toBe("⇧ + ⌥ + R");
		expect(formatBinding({ key: "f9", ctrl: true }, false)).toBe("Ctrl + F9");
	});
});

describe("formatFixedShortcut", () => {
	const fixed = (i18nKey: string): FixedShortcut => {
		const shortcut = FIXED_SHORTCUTS.find((s) => s.i18nKey === i18nKey);
		if (!shortcut) throw new Error(`no fixed shortcut ${i18nKey}`);
		return shortcut;
	};

	// The platform is an argument, not read from the host, so both branches run on every OS.
	it("shows ⌘ for undo/redo on macOS, like the configurable rows (#747)", () => {
		expect(formatFixedShortcut(fixed("undo"), true)).toBe("⌘ + Z");
		expect(formatFixedShortcut(fixed("redo"), true)).toBe("⌘ + ⇧ + Z / ⌘ + Y");
	});

	it("keeps Ctrl for undo/redo on Windows and Linux", () => {
		expect(formatFixedShortcut(fixed("undo"), false)).toBe("Ctrl + Z");
		expect(formatFixedShortcut(fixed("redo"), false)).toBe("Ctrl + Shift + Z / Ctrl + Y");
	});

	it("leaves rows without a primary modifier on their hand-written label", () => {
		expect(formatFixedShortcut(fixed("deleteSelectedAlt"), true)).toBe("Del / ⌫");
		expect(formatFixedShortcut(fixed("cycleAnnotationsBackward"), true)).toBe("Shift + Tab");
	});
});

describe("formatFirstFixedBinding", () => {
	// A tooltip shows one chip. Redo is bound twice, and the dialog row that lists both is too long.
	it("names the first binding of undo and redo, with ⌘ on macOS", () => {
		expect(formatFirstFixedBinding("undo", false)).toBe("Ctrl + Z");
		expect(formatFirstFixedBinding("redo", false)).toBe("Ctrl + Shift + Z");
		expect(formatFirstFixedBinding("redo", true)).toBe("⌘ + ⇧ + Z");
	});

	it("has nothing to show for a row without a binding, or an unknown row", () => {
		expect(formatFirstFixedBinding("panTimeline", false)).toBeUndefined();
		expect(formatFirstFixedBinding("nope", false)).toBeUndefined();
	});
});
