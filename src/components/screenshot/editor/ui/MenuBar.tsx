import { Button } from "@/components/ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuSeparator,
	DropdownMenuShortcut,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useScopedT } from "@/contexts/I18nContext";
import { formatBinding, type ShortcutBinding } from "@/lib/shortcuts";
import { isMac } from "@/utils/platformUtils";
import { useEditor, useEditorSession } from "../session/sessionStore";
import type { ColorOpener, EditorClipboard, TransformOpener } from "./EditorShell";
import styles from "./EditorShell.module.css";

interface MenuEntry {
	label: string;
	run: () => void;
	disabled: boolean;
	binding?: ShortcutBinding;
	/** Draws a rule above the entry, which starts a group of its own. */
	separated?: boolean;
}

export function MenuBar({
	onSave,
	onSaveSelection,
	clipboard,
	onTransform,
	onColor,
	onPrint,
}: {
	onSave?: () => Promise<boolean>;
	onSaveSelection?: () => Promise<boolean>;
	clipboard?: EditorClipboard;
	onTransform?: TransformOpener;
	onColor?: ColorOpener;
	onPrint?: () => void;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const canUndo = useEditor((snapshot) => snapshot.history.past.length > 0);
	const canRedo = useEditor((snapshot) => snapshot.history.future.length > 0);
	const hasPick = useEditor((snapshot) => snapshot.selectedObjectId !== null);
	const hasSelection = useEditor((snapshot) => snapshot.selections.length > 0);

	const menus: { label: string; entries: MenuEntry[] }[] = [
		{
			label: t("menu.file"),
			entries: [
				{
					label: t("file.save"),
					run: () => void onSave?.(),
					disabled: !onSave,
					binding: { key: "s", ctrl: true },
				},
				{
					label: t("file.saveSelection"),
					run: () => void onSaveSelection?.(),
					disabled: !onSaveSelection || !hasSelection,
					binding: { key: "s", shift: true },
				},
				{
					label: t("file.print"),
					run: () => onPrint?.(),
					disabled: !onPrint,
					binding: { key: "p", ctrl: true },
				},
			],
		},
		{
			label: t("menu.edit"),
			entries: [
				{
					label: t("edit.undo"),
					run: () => session.undo(),
					disabled: !canUndo,
					binding: { key: "z", ctrl: true },
				},
				{
					label: t("edit.redo"),
					run: () => session.redo(),
					disabled: !canRedo,
					binding: { key: "z", ctrl: true, shift: true },
				},
				{
					label: t("edit.cut"),
					run: () => clipboard?.cut(),
					disabled: !clipboard || !hasSelection,
					binding: { key: "x", ctrl: true },
					separated: true,
				},
				{
					label: t("edit.copy"),
					run: () => clipboard?.copy(),
					disabled: !clipboard,
					binding: { key: "c", ctrl: true },
				},
				{
					label: t("edit.paste"),
					run: () => clipboard?.paste(),
					disabled: !clipboard,
					binding: { key: "v", ctrl: true },
				},
				{
					label: t("edit.selectAll"),
					run: () => session.selectAll(),
					disabled: false,
					binding: { key: "a", ctrl: true },
				},
				{
					label: t("edit.duplicate"),
					run: () => {
						const { selectedObjectId } = session.snapshot;
						if (selectedObjectId) session.duplicateObject(selectedObjectId);
					},
					disabled: !hasPick,
					separated: true,
				},
				{
					label: t("edit.delete"),
					run: () => {
						const { selectedObjectId } = session.snapshot;
						if (selectedObjectId) session.deleteSelected();
						else session.deleteSelection();
					},
					disabled: !hasPick && !hasSelection,
					binding: { key: "delete" },
				},
				{
					label: t("edit.fillSelection"),
					run: () => session.fillSelection(session.snapshot.settings.color),
					disabled: !hasSelection,
				},
				{
					label: t("edit.rotate"),
					run: () => session.rotate(90),
					disabled: false,
					separated: true,
				},
				{
					label: t("edit.rotateCCW"),
					run: () => session.rotate(-90),
					disabled: false,
				},
				{
					label: t("edit.rotate180"),
					run: () => session.rotate(180),
					disabled: false,
				},
				{
					label: t("edit.rotateAngle"),
					run: () => onTransform?.("angle"),
					disabled: !onTransform,
				},
				{
					label: t("edit.flipH"),
					run: () => session.flipDocument("horizontal"),
					disabled: false,
				},
				{
					label: t("edit.flipV"),
					run: () => session.flipDocument("vertical"),
					disabled: false,
				},
				{
					label: t("edit.resize"),
					run: () => onTransform?.("resize"),
					disabled: !onTransform,
					binding: { key: "r", ctrl: true },
					separated: true,
				},
				{
					label: t("edit.canvasSize"),
					run: () => onTransform?.("canvas"),
					disabled: !onTransform,
				},
			],
		},
		{
			label: t("menu.color"),
			entries: [
				{
					label: t("color.adjustTitle"),
					run: () => onColor?.("adjust"),
					disabled: !onColor,
				},
				{
					label: t("color.countTitle"),
					run: () => onColor?.("count"),
					disabled: !onColor,
				},
				{
					label: t("color.reduceTitle"),
					run: () => onColor?.("posterize"),
					disabled: !onColor,
				},
			],
		},
		{
			label: t("menu.effect"),
			entries: (
				[
					["sharpen", "effect.sharpen"],
					["blur", "effect.blur"],
					["invert", "effect.invert"],
					["grayscale", "effect.grayscale"],
					["sepia", "effect.sepia"],
				] as const
			).map(([name, key]) => ({
				label: t(key),
				run: () =>
					session.applyEffect(name, session.snapshot.selections.length > 0 ? "selection" : "image"),
				disabled: false,
			})),
		},
	];

	return (
		<nav className={styles.bar} aria-label={t("menu.bar")}>
			{menus.map((menu) => (
				<DropdownMenu key={menu.label}>
					<DropdownMenuTrigger asChild>
						<Button variant="ghost" size="sm">
							{menu.label}
						</Button>
					</DropdownMenuTrigger>
					<DropdownMenuContent align="start">
						{menu.entries.map((entry) => (
							<div key={entry.label}>
								{entry.separated && <DropdownMenuSeparator />}
								<DropdownMenuItem onSelect={entry.run} disabled={entry.disabled}>
									{entry.label}
									{entry.binding && (
										<DropdownMenuShortcut>
											{formatBinding(entry.binding, isMac())}
										</DropdownMenuShortcut>
									)}
								</DropdownMenuItem>
							</div>
						))}
					</DropdownMenuContent>
				</DropdownMenu>
			))}
		</nav>
	);
}
