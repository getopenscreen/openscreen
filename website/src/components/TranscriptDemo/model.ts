export type Edit = "original" | "mute" | "cut";

// Each block represents one second of the same take. The hesitation is in the middle.
export function demoTimeline(edit: Edit) {
	return [0, 1, 2, 3, 4].map((second) => ({
		second,
		visible: second !== 2 || edit !== "cut",
		audible: second !== 2 || edit === "original",
	}));
}

export function demoShortcut(
	event: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "metaKey" | "shiftKey">,
): Edit | null {
	if (event.altKey || event.metaKey || event.shiftKey) return null;
	if (event.key === "Escape") return "original";
	if (event.key === "Backspace") return event.ctrlKey ? "cut" : "mute";
	return null;
}
