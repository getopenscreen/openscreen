import { MousePointer2, Save, ZoomIn, ZoomOut } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip } from "@/components/ui/tooltip";
import { useScopedT } from "@/contexts/I18nContext";
import { formatBinding } from "@/lib/shortcuts";
import { isMac } from "@/utils/platformUtils";
import { useEditor, useEditorSession } from "../session/sessionStore";
import { DRAW_TOOLS } from "../tools/drawTools";
import styles from "./EditorShell.module.css";

const ZOOM_PRESETS = [200, 300, 400, 500, 600, 700, 800, 900];

export function Toolbar({
	onSave,
	actions,
}: {
	onSave?: () => Promise<boolean>;
	actions?: ReactNode;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const tool = useEditor((snapshot) => snapshot.tool);
	const zoom = useEditor((snapshot) => snapshot.zoom);
	const selectionShape = useEditor((snapshot) => snapshot.selectionShape);
	const current = DRAW_TOOLS.find((entry) => entry.id === tool) ?? DRAW_TOOLS[0];
	const saveLabel = t("toolbar.save");
	const zoomOutLabel = t("toolbar.zoomOut");
	const zoomInLabel = t("toolbar.zoomIn");
	const SELECTION_MODES = ["rectangle", "ellipse", "polygon", "freehand"] as const;

	return (
		<div className={styles.bar} role="toolbar" aria-label={t("toolbar.label")}>
			{actions}
			{actions && <span className={styles.divider} />}
			<Tooltip content={saveLabel} shortcut={formatBinding({ key: "s", ctrl: true }, isMac())}>
				<Button
					variant="ghost"
					size="icon"
					aria-label={saveLabel}
					disabled={!onSave}
					onClick={() => void onSave?.()}
				>
					<Save />
				</Button>
			</Tooltip>
			<span className={styles.divider} />
			<DropdownMenu>
				<DropdownMenuTrigger asChild>
					<Button variant="ghost" size="sm" aria-label={t("toolbar.select")}>
						<MousePointer2 />
						{t(`selectionMode.${selectionShape}`)}
					</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="start">
					{SELECTION_MODES.map((mode) => (
						<DropdownMenuItem key={mode} onSelect={() => session.setSelectionShape(mode)}>
							{t(`selectionMode.${mode}`)}
						</DropdownMenuItem>
					))}
				</DropdownMenuContent>
			</DropdownMenu>
			<Tooltip content={zoomOutLabel}>
				<Button
					variant="ghost"
					size="icon"
					aria-label={zoomOutLabel}
					onClick={() => session.zoomOut()}
				>
					<ZoomOut />
				</Button>
			</Tooltip>
			<DropdownMenu>
				<DropdownMenuTrigger asChild>
					<Button variant="ghost" size="sm" aria-label={t("toolbar.zoomLevel")}>
						{t("zoom.percent", { percent: Math.round(zoom * 100) })}
					</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="start">
					<DropdownMenuItem onSelect={() => session.fitTo()}>{t("zoom.fit")}</DropdownMenuItem>
					<DropdownMenuItem onSelect={() => session.setZoom(1)}>
						{t("zoom.actual")}
					</DropdownMenuItem>
					{ZOOM_PRESETS.map((percent) => (
						<DropdownMenuItem key={percent} onSelect={() => session.setZoom(percent / 100)}>
							{t("zoom.percent", { percent })}
						</DropdownMenuItem>
					))}
				</DropdownMenuContent>
			</DropdownMenu>
			<Tooltip content={zoomInLabel}>
				<Button
					variant="ghost"
					size="icon"
					aria-label={zoomInLabel}
					onClick={() => session.zoomIn()}
				>
					<ZoomIn />
				</Button>
			</Tooltip>
			<span className={styles.divider} />
			<DropdownMenu>
				<DropdownMenuTrigger asChild>
					<Button variant="ghost" size="sm" aria-label={t("toolbar.draw")}>
						<current.icon />
						{t(current.labelKey)}
					</Button>
				</DropdownMenuTrigger>
				<DropdownMenuContent align="start">
					{DRAW_TOOLS.map((entry) => (
						<DropdownMenuItem key={entry.id} onSelect={() => session.setTool(entry.id)}>
							<entry.icon />
							{t(entry.labelKey)}
						</DropdownMenuItem>
					))}
				</DropdownMenuContent>
			</DropdownMenu>
		</div>
	);
}
