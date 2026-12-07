import { useEffect, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { useEditor, useEditorSession } from "../session/sessionStore";

export type ColorDialog = "adjust" | "count" | "posterize" | "spotlight" | "transparent" | null;

const field = "h-7 w-20 rounded-md border border-input bg-background px-2 text-sm text-foreground";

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
						: "color.transparentTitle",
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
