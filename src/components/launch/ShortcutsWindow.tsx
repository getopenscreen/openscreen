import { useCallback, useEffect } from "react";
import { ShortcutsConfigPanel } from "@/components/video-editor/ShortcutsConfigDialog";
import { ShortcutsProvider } from "@/contexts/ShortcutsContext";

/**
 * Standalone window hosting the keyboard shortcuts panel, opened from the HUD
 * device settings panel or system tray without requiring the editor window.
 */
export function ShortcutsWindow() {
	const handleClose = useCallback(() => {
		window.close();
	}, []);

	useEffect(() => {
		const onKeyDown = (e: KeyboardEvent) => {
			if (e.key === "Escape" && !e.defaultPrevented) {
				window.close();
			}
		};
		window.addEventListener("keydown", onKeyDown);
		return () => window.removeEventListener("keydown", onKeyDown);
	}, []);

	return (
		<ShortcutsProvider>
			<ShortcutsConfigPanel open onClose={handleClose} standalone />
		</ShortcutsProvider>
	);
}
