import { type ReactNode, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { useEditorSession } from "../session/sessionStore";
import { useEditorShortcuts } from "../shortcuts/useEditorShortcuts";
import { type ColorDialog, ColorDialogs } from "./ColorDialogs";
import styles from "./EditorShell.module.css";
import { MenuBar } from "./MenuBar";
import { OptionBar } from "./OptionBar";
import { StatusBar } from "./StatusBar";
import { Toolbar } from "./Toolbar";
import { type TransformDialog, TransformDialogs } from "./TransformDialogs";

export interface EditorClipboard {
	/** Takes the chosen pixels out of the image and onto the clipboard. */
	cut: () => void;
	/** Puts the chosen pixels, or the whole image without any, on the clipboard. */
	copy: () => void;
	/** Pastes what the clipboard holds as a new picture and a new chosen region. */
	paste: () => void;
}

export interface EditorShellProps {
	/** The image itself, which the shell leaves to the stage. */
	children: ReactNode;
	/** Writes the image to a file and tells whether it was written. Absent when saving is not possible. */
	onSave?: () => Promise<boolean>;
	/** Writes only the pixels of the chosen regions to a file. Absent when saving is not possible. */
	onSaveSelection?: () => Promise<boolean>;
	/** The clipboard of the working image. Absent when the host cannot reach the system clipboard. */
	clipboard?: EditorClipboard;
	/** Controls the host window adds at the left of the toolbar: back, OCR, copy. */
	actions?: ReactNode;
	/** Whether this shell answers the keyboard; hidden tabs stay quiet. */
	active?: boolean;
	/** Saves every tab that has changed; the workspace knows them all. */
	onSaveAll?: () => void;
	/** Prints the picture — whole, or the chosen regions only. */
	onPrint?: () => void;
}

/** What a press on Ctrl+R or an Edit-menu entry opens for the whole image. */
export type TransformOpener = (dialog: Exclude<TransformDialog, null>) => void;

/** What a colour-menu entry opens. */
export type ColorOpener = (dialog: Exclude<ColorDialog, null>) => void;

/** The frame around the image: menus, toolbar, tool options, status bar, and the keys. */
export function EditorShell({
	children,
	onSave,
	onSaveSelection,
	clipboard,
	actions,
	active = true,
	onSaveAll,
	onPrint,
}: EditorShellProps) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const [transform, setTransform] = useState<TransformDialog>(null);
	const [color, setColor] = useState<ColorDialog>(null);

	// A hidden tab keeps its handlers but never runs them: the same key press
	// reaches every mounted shell, and only the visible one may act.
	const whenActive = (run: () => void) => () => {
		if (active) run();
	};
	useEditorShortcuts({
		undo: whenActive(() => session.undo()),
		redo: whenActive(() => session.redo()),
		save: whenActive(() => void onSave?.()),
		saveAll: whenActive(() => onSaveAll?.()),
		saveSelection: whenActive(() => void onSaveSelection?.()),
		"zoom.fit": whenActive(() => session.fitTo()),
		"zoom.actual": whenActive(() => session.setZoom(1)),
		"zoom.preset": (command) => {
			if (active && command.id === "zoom.preset") session.setZoom(command.zoom);
		},
		"zoom.in": whenActive(() => session.zoomIn()),
		"zoom.out": whenActive(() => session.zoomOut()),
		"zoom.selection": whenActive(() => {
			const bounds = session.selectionBounds();
			if (bounds) session.zoomTo(bounds);
		}),
		delete: whenActive(() => {
			// Delete takes the picked object first; with no pick, it clears the
			// pixels the chosen regions cover.
			const { selectedObjectId } = session.snapshot;
			if (selectedObjectId) session.deleteSelected();
			else session.deleteSelection();
		}),
		escape: whenActive(() => session.escape()),
		selectAll: whenActive(() => session.selectAll()),
		cut: whenActive(() => clipboard?.cut()),
		copy: whenActive(() => clipboard?.copy()),
		paste: whenActive(() => clipboard?.paste()),
		nudge: (command) => {
			if (!active || command.id !== "nudge") return;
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
		deselect: whenActive(() => session.setSelections([])),
		resize: whenActive(() => setTransform("resize")),
		blurSelection: whenActive(() => {
			const { blurMode, blurStrength } = session.snapshot.settings;
			session.softenSelection(blurMode, blurStrength);
		}),
		caption: whenActive(() => setColor("caption")),
		edges: whenActive(() => setColor("edges")),
		spotlight: whenActive(() => setColor("spotlight")),
		transparentBg: whenActive(() => setColor("transparent")),
		print: whenActive(() => onPrint?.()),
	});

	return (
		<section className={styles.shell} aria-label={t("name")}>
			<MenuBar
				onSave={onSave}
				onSaveSelection={onSaveSelection}
				onPrint={onPrint}
				clipboard={clipboard}
				onTransform={setTransform}
				onColor={setColor}
			/>
			<Toolbar onSave={onSave} actions={actions} />
			<OptionBar />
			<div className={styles.stage}>{children}</div>
			<StatusBar />
			{transform !== null && (
				<TransformDialogs open={transform} onClose={() => setTransform(null)} />
			)}
			{color !== null && <ColorDialogs open={color} onClose={() => setColor(null)} />}
		</section>
	);
}
