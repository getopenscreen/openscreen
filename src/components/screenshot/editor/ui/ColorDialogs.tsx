import { useEffect, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { TEXT_FONT_FAMILIES } from "@/lib/textFonts";
import { useEditor, useEditorSession } from "../session/sessionStore";

export type ColorDialog =
	| "adjust"
	| "count"
	| "posterize"
	| "spotlight"
	| "transparent"
	| "caption"
	| "edges"
	| null;

const field = "h-7 w-20 rounded-md border border-input bg-background px-2 text-sm text-foreground";

const ANCHOR_GLYPHS: Record<string, string> = {
	"top-left": "\u2196",
	"top-center": "\u2191",
	"top-right": "\u2197",
	"middle-left": "\u2190",
	"middle-center": "\u2022",
	"middle-right": "\u2192",
	"bottom-left": "\u2199",
	"bottom-center": "\u2193",
	"bottom-right": "\u2198",
};

/** The three dialogs the colour menu opens, each over the whole image or the chosen pixels. */
export function ColorDialogs({
	open,
	onClose,
}: {
	open: Exclude<ColorDialog, null>;
	onClose: () => void;
}) {
	const t = useScopedT("imageEditor");
	const session = useEditorSession();
	const hasSelection = useEditor((snapshot) => snapshot.selections.length > 0);
	const [scope, setScope] = useState<"image" | "selection">("image");
	const [adjust, setAdjust] = useState({ brightness: 0, contrast: 0, exposure: 0, saturation: 0 });
	const [levels, setLevels] = useState("8");
	const [count, setCount] = useState<number | null>(null);
	const [spotLevel, setSpotLevel] = useState("60");
	const [base, setBase] = useState("#ffffff");
	const [tolerance, setTolerance] = useState("40");
	const [antiAlias, setAntiAlias] = useState(true);
	const [edge, setEdge] = useState({
		kind: "frame" as "frame" | "shadow" | "torn" | "fade",
		width: 12,
		color: "#111315",
		fadeToClear: false,
	});
	const [caption, setCaption] = useState({
		text: "",
		anchor: { horizontal: "center", vertical: "bottom" } as {
			horizontal: "left" | "center" | "right";
			vertical: "top" | "center" | "bottom";
		},
		border: "#111315" as string | null,
		fontFamily: TEXT_FONT_FAMILIES[0] as string,
		fontSize: 28,
		align: "center" as "left" | "center" | "right",
	});

	useEffect(() => {
		if (open === "count") setCount(session.countColors(scope));
	}, [open, scope, session]);

	/** One title across the frame's five dialogs. */
	const title = t(
		open === "adjust"
			? "color.adjustTitle"
			: open === "count"
				? "color.countTitle"
				: open === "posterize"
					? "color.reduceTitle"
					: open === "spotlight"
						? "color.spotlightTitle"
						: open === "transparent"
							? "color.transparentTitle"
							: open === "caption"
								? "color.captionTitle"
								: "edge.title",
	);

	const apply = () => {
		if (open === "adjust") session.adjustColors(adjust, scope);
		else if (open === "posterize") {
			const value = Number(levels);
			if (Number.isFinite(value)) session.reduceColors(value, scope);
		} else if (open === "spotlight") {
			const level = Number(spotLevel);
			if (Number.isFinite(level)) session.spotlightSelection(Math.max(0, Math.min(1, level / 100)));
		} else if (open === "transparent") {
			const match = /^#([0-9a-f]{6})$/i.exec(base);
			if (!match) return;
			const value = Number(tolerance);
			if (!Number.isFinite(value)) return;
			session.makeBackgroundTransparent(
				{
					red: Number.parseInt(match[1].slice(0, 2), 16),
					green: Number.parseInt(match[1].slice(2, 4), 16),
					blue: Number.parseInt(match[1].slice(4, 6), 16),
				},
				value,
				antiAlias,
			);
		} else if (open === "edges") {
			const match = /^#([0-9a-f]{6})$/i.exec(edge.color);
			if (!match) return;
			const colour = {
				red: Number.parseInt(match[1].slice(0, 2), 16),
				green: Number.parseInt(match[1].slice(2, 4), 16),
				blue: Number.parseInt(match[1].slice(4, 6), 16),
			};
			const band = Math.max(2, edge.width);
			if (edge.kind === "frame") session.frameImage(band, colour);
			else if (edge.kind === "shadow") session.shadowImage(band, colour);
			else if (edge.kind === "torn") session.tornEdges(band);
			else session.fadeEdges(band, edge.fadeToClear ? null : colour);
		} else if (open === "caption") {
			session.addCaption({
				text: caption.text,
				anchor: caption.anchor,
				border: caption.border,
				fontFamily: caption.fontFamily,
				fontSize: caption.fontSize,
				align: caption.align,
			});
		}
		onClose();
	};

	const numberField = (label: string, key: keyof typeof adjust, testId: string) => (
		<label className="flex items-center justify-between gap-4 text-sm">
			{label}
			<input
				type="number"
				data-testid={testId}
				className={field}
				min={-100}
				max={100}
				value={adjust[key]}
				onChange={(event) => setAdjust({ ...adjust, [key]: Number(event.target.value) })}
			/>
		</label>
	);

	return (
		<div
			role="dialog"
			aria-modal="true"
			aria-label={title}
			className="fixed inset-0 z-50 flex items-center justify-center bg-black/60"
			onKeyDown={(event) => {
				if (event.key === "Escape") onClose();
			}}
		>
			<div className="flex min-w-72 flex-col gap-3 rounded-lg border border-white/10 bg-[#141619] p-4 text-zinc-100">
				<p className="text-sm font-semibold">{title}</p>
				{open === "edges" && (
					<>
						<label className="flex items-center gap-3 text-sm">
							<span>{t("edge.kind")}</span>
							<span className="flex flex-wrap gap-2" role="group" aria-label={t("edge.kind")}>
								{(
									[
										["frame", "edge.frame"],
										["shadow", "edge.shadow"],
										["torn", "edge.torn"],
										["fade", "edge.fade"],
									] as const
								).map(([value, key]) => (
									<button
										key={value}
										type="button"
										data-testid={"editor-edge-" + value}
										aria-pressed={edge.kind === value}
										className={
											"h-7 rounded border px-2 text-xs " +
											(edge.kind === value
												? "border-emerald-400 bg-emerald-400/10"
												: "border-white/15")
										}
										onClick={() => setEdge({ ...edge, kind: value })}
									>
										{t(key)}
									</button>
								))}
							</span>
						</label>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("edge.width")}
							<input
								type="number"
								data-testid="editor-edge-width"
								className={field}
								min={2}
								value={edge.width}
								onChange={(event) => setEdge({ ...edge, width: Number(event.target.value) })}
							/>
						</label>
						{edge.kind !== "torn" && (
							<label className="flex items-center justify-between gap-4 text-sm">
								{t("edge.colour")}
								<span className="flex items-center gap-2">
									{edge.kind === "fade" && (
										<label className="flex items-center gap-1 text-xs">
											<input
												type="checkbox"
												data-testid="editor-edge-clear"
												checked={edge.fadeToClear}
												onChange={(event) =>
													setEdge({ ...edge, fadeToClear: event.target.checked })
												}
											/>
											{t("edge.toClear")}
										</label>
									)}
									<input
										type="color"
										data-testid="editor-edge-colour"
										className="h-7 w-7 cursor-pointer rounded-md border border-input bg-transparent p-0"
										value={edge.color}
										onChange={(event) => setEdge({ ...edge, color: event.target.value })}
									/>
								</span>
							</label>
						)}
					</>
				)}
				{open === "caption" && (
					<>
						<textarea
							data-testid="editor-caption-text"
							className="h-16 w-full resize-none rounded-md border border-input bg-background p-2 text-sm text-foreground"
							aria-label={t("optionBar.text")}
							value={caption.text}
							onChange={(event) => setCaption({ ...caption, text: event.target.value })}
						/>
						<label className="flex items-center gap-3 text-sm">
							<span>{t("dialog.anchor")}</span>
							<span className="flex gap-1" role="group" aria-label={t("dialog.anchor")}>
								{(["top", "center", "bottom"] as const).map((vertical) =>
									(["left", "center", "right"] as const).map((horizontal) => {
										const key = vertical + "-" + horizontal;
										const active =
											caption.anchor.vertical === vertical &&
											caption.anchor.horizontal === horizontal;
										return (
											<button
												key={key}
												type="button"
												data-testid={"editor-caption-anchor-" + key}
												aria-pressed={active}
												className={
													"h-7 w-8 rounded border text-xs " +
													(active ? "border-emerald-400 bg-emerald-400/10" : "border-white/15")
												}
												onClick={() => setCaption({ ...caption, anchor: { horizontal, vertical } })}
											>
												{ANCHOR_GLYPHS[key]}
											</button>
										);
									}),
								)}
							</span>
						</label>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("color.border")}
							<span className="flex items-center gap-2">
								<input
									type="checkbox"
									data-testid="editor-caption-border"
									checked={caption.border !== null}
									onChange={(event) =>
										setCaption({ ...caption, border: event.target.checked ? "#111315" : null })
									}
								/>
								{caption.border !== null && (
									<input
										type="color"
										data-testid="editor-caption-border-color"
										className="h-7 w-7 cursor-pointer rounded-md border border-input bg-transparent p-0"
										value={caption.border}
										onChange={(event) => setCaption({ ...caption, border: event.target.value })}
									/>
								)}
							</span>
						</label>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("optionBar.font")}
							<select
								data-testid="editor-caption-font"
								className={field}
								value={caption.fontFamily}
								onChange={(event) => setCaption({ ...caption, fontFamily: event.target.value })}
							>
								{TEXT_FONT_FAMILIES.map((family) => (
									<option key={family} value={family}>
										{family}
									</option>
								))}
							</select>
						</label>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("optionBar.fontSize")}
							<input
								type="number"
								data-testid="editor-caption-font-size"
								className={field}
								min={8}
								value={caption.fontSize}
								onChange={(event) =>
									setCaption({ ...caption, fontSize: Number(event.target.value) })
								}
							/>
						</label>
						<label className="flex items-center gap-3 text-sm">
							<span>{t("optionBar.align")}</span>
							<span className="flex gap-2" role="group" aria-label={t("optionBar.align")}>
								{(["left", "center", "right"] as const).map((value) => (
									<button
										key={value}
										type="button"
										data-testid={"editor-caption-align-" + value}
										aria-pressed={caption.align === value}
										className={
											"h-7 rounded border px-2 text-xs " +
											(caption.align === value
												? "border-emerald-400 bg-emerald-400/10"
												: "border-white/15")
										}
										onClick={() => setCaption({ ...caption, align: value })}
									>
										{t("optionBar.align" + value[0].toUpperCase() + value.slice(1))}
									</button>
								))}
							</span>
						</label>
					</>
				)}
				<label className="flex items-center gap-3 text-sm">
					<span>{t("color.scope")}</span>
					<span className="flex gap-2" role="group" aria-label={t("color.scope")}>
						{(["image", "selection"] as const).map((value) => (
							<button
								key={value}
								type="button"
								data-testid={`editor-color-scope-${value}`}
								aria-pressed={scope === value}
								disabled={value === "selection" && !hasSelection}
								className={`h-7 rounded border px-2 text-xs ${scope === value ? "border-emerald-400 bg-emerald-400/10" : "border-white/15"} disabled:opacity-40`}
								onClick={() => setScope(value)}
							>
								{t(`color.scope${value === "image" ? "Image" : "Selection"}`)}
							</button>
						))}
					</span>
				</label>
				{open === "adjust" && (
					<>
						{numberField(t("color.brightness"), "brightness", "editor-color-brightness")}
						{numberField(t("color.contrast"), "contrast", "editor-color-contrast")}
						{numberField(t("color.exposure"), "exposure", "editor-color-exposure")}
						{numberField(t("color.saturation"), "saturation", "editor-color-saturation")}
					</>
				)}
				{open === "count" && (
					<p data-testid="editor-color-count" className="text-sm">
						{t("color.countValue", { count: count ?? 0 })}
					</p>
				)}
				{open === "posterize" && (
					<label className="flex items-center justify-between gap-4 text-sm">
						{t("color.levels")}
						<input
							type="number"
							data-testid="editor-color-levels"
							className={field}
							min={2}
							max={256}
							value={levels}
							onChange={(event) => setLevels(event.target.value)}
						/>
					</label>
				)}
				{open === "spotlight" && (
					<label className="flex items-center justify-between gap-4 text-sm">
						{t("color.spotlightLevel")}
						<input
							type="number"
							data-testid="editor-spotlight-level"
							className={field}
							min={0}
							max={100}
							value={spotLevel}
							onChange={(event) => setSpotLevel(event.target.value)}
						/>
					</label>
				)}
				{open === "transparent" && (
					<>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("color.baseColour")}
							<input
								type="color"
								data-testid="editor-transparent-base"
								className="h-7 w-7 cursor-pointer rounded-md border border-input bg-transparent p-0"
								value={base}
								onChange={(event) => setBase(event.target.value)}
							/>
						</label>
						<label className="flex items-center justify-between gap-4 text-sm">
							{t("color.tolerance")}
							<input
								type="number"
								data-testid="editor-transparent-tolerance"
								className={field}
								min={0}
								max={255}
								value={tolerance}
								onChange={(event) => setTolerance(event.target.value)}
							/>
						</label>
						<label className="flex items-center gap-2 text-sm">
							<input
								type="checkbox"
								data-testid="editor-transparent-aa"
								checked={antiAlias}
								onChange={(event) => setAntiAlias(event.target.checked)}
							/>
							{t("color.antiAlias")}
						</label>
					</>
				)}
				<div className="flex justify-end gap-2">
					<button
						type="button"
						data-testid="editor-color-cancel"
						className="rounded border border-white/15 px-3 py-1 text-sm"
						onClick={onClose}
					>
						{t("dialog.cancel")}
					</button>
					{open !== "count" && (
						<button
							type="button"
							data-testid="editor-color-apply"
							className="rounded bg-emerald-500 px-3 py-1 text-sm font-medium text-zinc-950"
							onClick={apply}
						>
							{t("dialog.apply")}
						</button>
					)}
				</div>
			</div>
		</div>
	);
}
