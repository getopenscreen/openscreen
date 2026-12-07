import {
	ArrowUpRight,
	Image as ImageIcon,
	type LucideIcon,
	MousePointer2,
	Pencil,
	ScanLine,
	Shield,
	Square,
	Type,
} from "lucide-react";
import type { EditorTool } from "../model/types";

export interface ToolDefinition {
	id: EditorTool;
	/** Key of the tool's name in the `imageEditor` translations. */
	labelKey: string;
	icon: LucideIcon;
}

/** The tools of the Draw menu, in menu order. */
export const DRAW_TOOLS: readonly ToolDefinition[] = [
	{ id: "select", labelKey: "tool.select", icon: MousePointer2 },
	{ id: "pen", labelKey: "tool.pen", icon: Pencil },
	{ id: "rectangle", labelKey: "tool.rectangle", icon: Square },
	{ id: "arrow", labelKey: "tool.arrow", icon: ArrowUpRight },
	{ id: "text", labelKey: "tool.text", icon: Type },
	{ id: "image", labelKey: "tool.image", icon: ImageIcon },
	{ id: "blur", labelKey: "tool.blur", icon: ScanLine },
	{ id: "redact", labelKey: "tool.redact", icon: Shield },
];
