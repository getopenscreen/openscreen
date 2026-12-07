import { useEffect, useRef } from "react";
import { isMac } from "@/utils/platformUtils";
import { commandFor, contextFor, type EditorCommand, type EditorCommandId } from "./shortcutMap";

/** What the shell does with each command. A command without a handler is left alone. */
export type EditorCommandHandlers = Partial<
	Record<EditorCommandId, (command: EditorCommand) => void>
>;

/** Runs the handler of whatever a key press asks for, wherever the press lands in the window. */
export function useEditorShortcuts(handlers: EditorCommandHandlers): void {
	const current = useRef(handlers);
	useEffect(() => {
		current.current = handlers;
	});

	useEffect(() => {
		const onKeyDown = (event: KeyboardEvent) => {
			if (event.defaultPrevented) return;
			const command = commandFor(event, contextFor(event.target, isMac()));
			const handler = command && current.current[command.id];
			if (!command || !handler) return;
			event.preventDefault();
			handler(command);
		};
		window.addEventListener("keydown", onKeyDown);
		return () => window.removeEventListener("keydown", onKeyDown);
	}, []);
}
