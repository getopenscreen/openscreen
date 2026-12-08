import {
	ArrowUpRight,
	Brackets,
	Brush,
	Circle,
	CircleDot,
	CornerRightDown,
	Droplet,
	Eraser,
	Hexagon,
	Highlighter,
	Image as ImageIcon,
	ImagePlus,
	type LucideIcon,
	MousePointer2,
	PaintBucket,
	Pencil,
	PencilLine,
	ScanLine,
	Search,
	Shield,
	Smile,
	Spline,
	Square,
	Stamp,
	Type,
	Waypoints,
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
	{ id: "ellipse", labelKey: "tool.ellipse", icon: Circle },
	{ id: "polygon", labelKey: "tool.polygon", icon: Hexagon },
	{ id: "polyline", labelKey: "tool.polyline", icon: Waypoints },
	{ id: "curve", labelKey: "tool.curve", icon: Spline },
	{ id: "highlightBox", labelKey: "tool.highlightBox", icon: Highlighter },
	{ id: "highlightLine", labelKey: "tool.highlightLine", icon: PencilLine },
	{ id: "number", labelKey: "tool.number", icon: CircleDot },
	{ id: "stamp", labelKey: "tool.stamp", icon: Stamp },
	{ id: "emoji", labelKey: "tool.emoji", icon: Smile },
	{ id: "watermarkText", labelKey: "tool.watermarkText", icon: Droplet },
	{ id: "watermarkImage", labelKey: "tool.watermarkImage", icon: ImagePlus },
	{ id: "magnifier", labelKey: "tool.magnifier", icon: Search },
	{ id: "brush", labelKey: "tool.brush", icon: Brush },
	{ id: "pixelEraser", labelKey: "tool.pixelEraser", icon: Eraser },
	{ id: "fill", labelKey: "tool.fill", icon: PaintBucket },
	{ id: "elbow", labelKey: "tool.elbow", icon: CornerRightDown },
	{ id: "bracket", labelKey: "tool.bracket", icon: Brackets },
	{ id: "eraser", labelKey: "tool.eraser", icon: Eraser },
	{ id: "text", labelKey: "tool.text", icon: Type },
	{ id: "image", labelKey: "tool.image", icon: ImageIcon },
	{ id: "blur", labelKey: "tool.blur", icon: ScanLine },
	{ id: "redact", labelKey: "tool.redact", icon: Shield },
];
