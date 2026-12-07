import type { ReactNode } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { useEditorSession } from "../session/sessionStore";
import { useEditorShortcuts } from "../shortcuts/useEditorShortcuts";
import styles from "./EditorShell.module.css";
import { MenuBar } from "./MenuBar";
import { OptionBar } from "./OptionBar";
import { StatusBar } from "./StatusBar";
import { Toolbar } from "./Toolbar";

export interface EditorShellProps {
	/** The image itself, which the shell leaves to the stage. */
	children: ReactNode;
	/** Writes the image to a file and tells whether it was written. Absent when saving is not possible. */
	onSave?: () => Promise<boolean>;
	/** Controls the host window adds at the left of the toolbar: back, OCR, copy. */
	actions?: ReactNode;
}

/** The frame around the image: menus, toolbar, tool options, status bar, and the keys. */
export function EditorShell({ children, onSave, actions }: EditorShellProps) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();

	useEditorShortcuts({
		undo: () => session.undo(),
		redo: () => session.redo(),
		save: () => void onSave?.(),
		"zoom.fit": () => session.fitTo(),
		"zoom.actual": () => session.setZoom(1),
		"zoom.preset": (command) => {
			if (command.id === "zoom.preset") session.setZoom(command.zoom);
		},
		"zoom.in": () => session.zoomIn(),
		"zoom.out": () => session.zoomOut(),
		"zoom.selection": () => {
			const bounds = session.selectionBounds();
			if (bounds) session.zoomTo(bounds);
		},
		delete: () => session.deleteSelected(),
		escape: () => session.escape(),
		nudge: (command) => {
			if (command.id !== "nudge") return;
			const { selectedObjectId } = session.snapshot;
			if (selectedObjectId) {
				// Shift carries a picked object further.
				const step = command.shift ? 10 : 1;
				session.nudgeObject(selectedObjectId, command.dx * step, command.dy * step);
				return;
			}
			if (command.shift) {
				// Shift grows a chosen region out of the pressed direction, one pixel.
				const edge =
					command.dx < 0 ? "left" : command.dx > 0 ? "right" : command.dy < 0 ? "top" : "bottom";
				session.resizeSelections(edge, 1);
			} else {
				session.moveSelections(command.dx, command.dy);
			}
		},
		crop: () => {
			// Enter closes a polygon being clicked out before it ever means "crop".
			if (session.snapshot.polygonDraft) session.commitPolygonDraft(false);
			else session.cropToSelection();
		},
		deselect: () => session.setSelections([]),
	});

	return (
		<section className={styles.shell} aria-label={t("name")}>
			<MenuBar onSave={onSave} />
			<Toolbar onSave={onSave} actions={actions} />
			<OptionBar />
			<div className={styles.stage}>{children}</div>
			<StatusBar />
		</section>
	);
}
