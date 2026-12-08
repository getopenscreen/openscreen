import { useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { useEditor, useEditorSession } from "../session/sessionStore";
import styles from "./EditorShell.module.css";

export type TransformDialog = "resize" | "canvas" | "angle" | null;

interface Anchor {
	horizontal: "left" | "center" | "right";
	vertical: "top" | "center" | "bottom";
}

const ANCHOR_LABEL: Record<string, string> = {
	"top-left": "↖",
	"top-center": "↑",
	"top-right": "↗",
	"middle-left": "←",
	"middle-center": "•",
	"middle-right": "→",
	"bottom-left": "↙",
	"bottom-center": "↓",
	"bottom-right": "↘",
};

function Row({ label, children }: { label: string; children: React.ReactNode }) {
	return (
		<label className={styles.field}>
			<span className={styles.fieldLabel}>{label}</span>
			{children}
		</label>
	);
}

/** The three dialogs the Edit menu's whole-image commands open. */
export function TransformDialogs({
	open,
	onClose,
}: {
	open: Exclude<TransformDialog, null>;
	onClose: () => void;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const { width, height } = useEditor((snapshot) => snapshot.history.present);

	const [size, setSize] = useState({ width: String(width), height: String(height) });
	const [percent, setPercent] = useState(false);
	const [keepRatio, setKeepRatio] = useState(true);
	const [canvas, setCanvas] = useState({ width: String(width), height: String(height) });
	const [anchor, setAnchor] = useState<Anchor>({ horizontal: "center", vertical: "center" });
	const [fill, setFill] = useState("#ffffff");
	const [transparent, setTransparent] = useState(true);
	const [angle, setAngle] = useState("15");

	const applyResize = () => {
		const w = Number(size.width);
		const h = Number(size.height);
		if (!Number.isFinite(w) || !Number.isFinite(h)) return;
		if (percent) session.resizeDocument((width * w) / 100, (height * h) / 100);
		else session.resizeDocument(w, h);
		onClose();
	};

	const applyCanvas = () => {
		const w = Number(canvas.width);
		const h = Number(canvas.height);
		if (!Number.isFinite(w) || !Number.isFinite(h)) return;
		session.setCanvasSize(w, h, anchor, transparent ? null : fill);
		onClose();
	};

	const applyAngle = () => {
		const value = Number(angle);
		if (!Number.isFinite(value) || value === 0) return;
		session.rotateDocument(value);
		onClose();
	};

	const setWidth = (value: string) => {
		const next = { ...size, width: value };
		if (keepRatio && Number.isFinite(Number(value)) && Number(value) > 0) {
			next.height = String(Math.round((height * Number(value)) / width));
		}
		setSize(next);
	};
	const setHeight = (value: string) => {
		const next = { ...size, height: value };
		if (keepRatio && Number.isFinite(Number(value)) && Number(value) > 0) {
			next.width = String(Math.round((width * Number(value)) / height));
		}
		setSize(next);
	};

	const field =
		"h-7 w-20 rounded-md border border-input bg-background px-2 text-sm text-foreground";

	return (
		<div
			role="dialog"
			aria-modal="true"
			aria-label={t(
				open === "resize"
					? "dialog.resizeTitle"
					: open === "canvas"
						? "dialog.canvasTitle"
						: "dialog.angleTitle",
			)}
			className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
			onKeyDown={(event) => {
				if (event.key === "Escape") onClose();
			}}
		>
			<div className="flex min-w-72 flex-col gap-3 rounded-lg border border-white/10 bg-[#141619] p-4 text-zinc-100">
				{open === "resize" && (
					<>
						<p className="text-sm font-semibold">{t("dialog.resizeTitle")}</p>
						<Row label={t("dialog.width")}>
							<input
								data-testid="editor-resize-width"
								className={field}
								value={size.width}
								onChange={(event) => setWidth(event.target.value)}
							/>
						</Row>
						<Row label={t("dialog.height")}>
							<input
								data-testid="editor-resize-height"
								className={field}
								value={size.height}
								onChange={(event) => setHeight(event.target.value)}
							/>
						</Row>
						<label className="flex items-center gap-2 text-sm">
							<input
								type="checkbox"
								data-testid="editor-resize-percent"
								checked={percent}
								onChange={(event) => setPercent(event.target.checked)}
							/>
							{t("dialog.percent")}
						</label>
						<label className="flex items-center gap-2 text-sm">
							<input
								type="checkbox"
								data-testid="editor-resize-keep-ratio"
								checked={keepRatio}
								onChange={(event) => setKeepRatio(event.target.checked)}
							/>
							{t("dialog.keepRatio")}
						</label>
					</>
				)}
				{open === "canvas" && (
					<>
						<p className="text-sm font-semibold">{t("dialog.canvasTitle")}</p>
						<div className="flex gap-3">
							<Row label={t("dialog.width")}>
								<input
									data-testid="editor-canvas-width"
									className={field}
									value={canvas.width}
									onChange={(event) => setCanvas({ ...canvas, width: event.target.value })}
								/>
							</Row>
							<Row label={t("dialog.height")}>
								<input
									data-testid="editor-canvas-height"
									className={field}
									value={canvas.height}
									onChange={(event) => setCanvas({ ...canvas, height: event.target.value })}
								/>
							</Row>
						</div>
						<Row label={t("dialog.anchor")}>
							<span className={styles.controlGroup} role="group" aria-label={t("dialog.anchor")}>
								{(["top", "center", "bottom"] as const).map((vertical) =>
									(["left", "center", "right"] as const).map((horizontal) => {
										const key = `${vertical}-${horizontal}`;
										const active = anchor.vertical === vertical && anchor.horizontal === horizontal;
										return (
											<button
												key={key}
												type="button"
												data-testid={`editor-anchor-${key}`}
												aria-pressed={active}
												className={`h-7 w-8 rounded border text-xs ${active ? "border-emerald-400 bg-emerald-400/10" : "border-white/15"}`}
												onClick={() => setAnchor({ horizontal, vertical })}
											>
												{ANCHOR_LABEL[key]}
											</button>
										);
									}),
								)}
							</span>
						</Row>
						<label className="flex items-center gap-2 text-sm">
							<input
								type="checkbox"
								data-testid="editor-canvas-transparent"
								checked={transparent}
								onChange={(event) => setTransparent(event.target.checked)}
							/>
							{t("dialog.transparent")}
						</label>
						{!transparent && (
							<Row label={t("dialog.fill")}>
								<input
									type="color"
									data-testid="editor-canvas-fill"
									className={styles.swatch ?? "h-7 w-7"}
									value={fill}
									onChange={(event) => setFill(event.target.value)}
								/>
							</Row>
						)}
					</>
				)}
				{open === "angle" && (
					<>
						<p className="text-sm font-semibold">{t("dialog.angleTitle")}</p>
						<Row label={t("dialog.angle")}>
							<input
								data-testid="editor-angle-value"
								className={field}
								value={angle}
								onChange={(event) => setAngle(event.target.value)}
							/>
						</Row>
					</>
				)}
				<div className="flex justify-end gap-2">
					<button
						type="button"
						data-testid="editor-transform-cancel"
						className="rounded border border-white/15 px-3 py-1 text-sm"
						onClick={onClose}
					>
						{t("dialog.cancel")}
					</button>
					<button
						type="button"
						data-testid="editor-transform-apply"
						className="rounded bg-emerald-500 px-3 py-1 text-sm font-medium text-zinc-950"
						onClick={() => {
							if (open === "resize") applyResize();
							else if (open === "canvas") applyCanvas();
							else applyAngle();
						}}
					>
						{t("dialog.apply")}
					</button>
				</div>
			</div>
		</div>
	);
}
