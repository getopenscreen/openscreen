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
import styles from "./EditorShell.module.css";

interface MenuEntry {
	label: string;
	run: () => void;
	disabled: boolean;
	binding?: ShortcutBinding;
	/** Draws a rule above the entry, which starts a group of its own. */
	separated?: boolean;
}

export function MenuBar({ onSave }: { onSave?: () => Promise<boolean> }) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const canUndo = useEditor((snapshot) => snapshot.history.past.length > 0);
	const canRedo = useEditor((snapshot) => snapshot.history.future.length > 0);
	const hasPick = useEditor((snapshot) => snapshot.selectedObjectId !== null);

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
					run: () => session.deleteSelected(),
					disabled: !hasPick,
					binding: { key: "delete" },
				},
				{
					label: t("edit.rotate"),
					run: () => session.rotate(90),
					disabled: false,
					separated: true,
				},
			],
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
