import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
	DialogTrigger,
} from "@/components/ui/dialog";
import { toFileUrl } from "@/components/video-editor/projectPersistence";
import { useScopedT } from "@/contexts/I18nContext";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import {
	type CommitVoiceTreatment,
	type VoiceTreatmentMode,
	voiceTreatmentModes,
} from "@/lib/ai-edition/voiceTreatment";
import styles from "./NewEditorShell.module.css";

const modeLabels = {
	fast: "voiceTreatment.fast",
	quality: "voiceTreatment.quality",
	enhance: "voiceTreatment.enhance",
} as const;

type Preview = { original: string; treated: string };
type PreviewSide = keyof Preview;

export function VoiceTreatmentButton({
	asset,
	commit,
}: {
	asset: AxcutAsset;
	commit: CommitVoiceTreatment;
}) {
	const t = useScopedT("settings");
	const [open, setOpen] = useState(false);
	const [modes, setModes] = useState<VoiceTreatmentMode[]>([]);
	const [mode, setMode] = useState<VoiceTreatmentMode>("quality");
	const [confirmed, setConfirmed] = useState(false);
	const [working, setWorking] = useState<"preview" | "apply" | "restore" | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [preview, setPreview] = useState<Preview | null>(null);
	const [side, setSide] = useState<PreviewSide>("treated");
	const job = useRef<string | null>(null);
	const player = useRef<HTMLAudioElement | null>(null);
	const resume = useRef<{ time: number; playing: boolean } | null>(null);
	const video = asset.kind === "video";

	useEffect(() => {
		return () => {
			if (job.current) void window.electronAPI?.cancelVoiceTreatment?.(job.current);
			job.current = null;
			void window.electronAPI?.discardVoicePreview?.();
		};
	}, []);

	function discardPreview() {
		player.current?.pause();
		resume.current = null;
		setPreview(null);
		void window.electronAPI.discardVoicePreview();
	}

	function changeOpen(next: boolean) {
		setOpen(next);
		if (!next) {
			if (job.current) void window.electronAPI.cancelVoiceTreatment(job.current);
			job.current = null;
			setWorking(null);
			discardPreview();
			return;
		}
		useProjectStore.getState().setPlaying(false);
		setConfirmed(!video || Boolean(asset.voiceTreatment));
		setError(null);
		setModes([]);
		void window.electronAPI
			.availableVoiceTreatments()
			.then((available) => {
				setModes(available);
				setMode(asset.voiceTreatment?.mode ?? (available.includes("quality") ? "quality" : "fast"));
				if (available.length === 0) setError(t("voiceTreatment.unavailable"));
			})
			.catch(() => setError(t("voiceTreatment.unavailable")));
	}

	async function process(isPreview: boolean) {
		if (job.current || working || !confirmed || !modes.includes(mode)) return;
		const key = crypto.randomUUID();
		const projectId = useProjectStore.getState().projectId;
		const sourcePath = asset.originalPath;
		job.current = key;
		discardPreview();
		setError(null);
		setWorking(isPreview ? "preview" : "apply");
		try {
			const result = await window.electronAPI.runVoiceTreatment({
				id: key,
				sourcePath,
				mode,
				preview: isPreview,
				video,
			});
			if (job.current !== key) return;
			if (!result.success) {
				if (!result.cancelled) {
					setError(
						result.code === "unavailable"
							? t("voiceTreatment.unavailable")
							: result.code === "busy"
								? t("voiceTreatment.busy")
								: result.code === "unsupported"
									? t("voiceTreatment.unsupported")
									: t("voiceTreatment.failed"),
					);
				}
				return;
			}
			if (isPreview && result.originalPreviewPath) {
				setSide("treated");
				setPreview({ original: result.originalPreviewPath, treated: result.path });
				return;
			}
			const saved = await commit(projectId, asset, { mode, path: result.path });
			if (job.current !== key) return;
			if (saved) changeOpen(false);
			else setError(t("voiceTreatment.changed"));
		} catch {
			if (job.current === key) setError(t("voiceTreatment.failed"));
		} finally {
			if (job.current === key) {
				job.current = null;
				setWorking(null);
			}
		}
	}

	async function restore() {
		if (!asset.voiceTreatment) return;
		setWorking("restore");
		try {
			const saved = await commit(useProjectStore.getState().projectId, asset);
			if (saved) changeOpen(false);
			else setError(t("voiceTreatment.changed"));
		} catch {
			setError(t("voiceTreatment.failed"));
		} finally {
			setWorking(null);
		}
	}

	function switchSide(next: PreviewSide) {
		if (side === next) return;
		const audio = player.current;
		if (audio) {
			resume.current = { time: audio.currentTime, playing: !audio.paused };
			audio.pause();
		}
		setSide(next);
	}

	if (!window.electronAPI?.runVoiceTreatment) return null;
	return (
		<Dialog open={open} onOpenChange={changeOpen}>
			<DialogTrigger asChild>
				<button type="button" className={styles.secondaryBtn}>
					{t("voiceTreatment.title")}
				</button>
			</DialogTrigger>
			<DialogContent>
				<DialogHeader>
					<DialogTitle>{t("voiceTreatment.title")}</DialogTitle>
					<DialogDescription>{asset.label}</DialogDescription>
				</DialogHeader>
				{video && (
					<label className="flex items-start gap-2 text-sm">
						<input
							type="checkbox"
							checked={confirmed}
							disabled={Boolean(working)}
							onChange={(event) => setConfirmed(event.target.checked)}
						/>
						{t("voiceTreatment.voiceOnly")}
					</label>
				)}
				<fieldset className="grid gap-2" disabled={Boolean(working)}>
					{voiceTreatmentModes.map((option) => (
						<label key={option} className="flex items-center gap-2 text-sm">
							<input
								type="radio"
								name="voice-treatment-mode"
								value={option}
								disabled={!modes.includes(option)}
								checked={mode === option}
								onChange={() => {
									discardPreview();
									setMode(option);
									setError(null);
								}}
							/>
							{t(modeLabels[option])}
						</label>
					))}
				</fieldset>
				{preview && (
					<div className="grid gap-2">
						<div className="flex gap-2">
							<Button
								size="sm"
								variant="outline"
								aria-pressed={side === "original"}
								onClick={() => switchSide("original")}
							>
								{t("voiceTreatment.original")}
							</Button>
							<Button
								size="sm"
								variant="outline"
								aria-pressed={side === "treated"}
								onClick={() => switchSide("treated")}
							>
								{t("voiceTreatment.treated")}
							</Button>
						</div>
						<audio
							ref={player}
							className="w-full"
							controls
							src={toFileUrl(preview[side])}
							aria-label={t("voiceTreatment.preview")}
							onLoadedMetadata={() => {
								const audio = player.current;
								const previous = resume.current;
								resume.current = null;
								if (audio && previous) {
									audio.currentTime = Math.min(previous.time, audio.duration);
									if (previous.playing) void audio.play().catch(() => undefined);
								}
							}}
						/>
					</div>
				)}
				{working && (
					<p role="status" className="text-sm">
						{t("voiceTreatment.processing")}
					</p>
				)}
				{error && (
					<p role="alert" className="text-sm text-[var(--danger)]">
						{error}
					</p>
				)}
				<DialogFooter>
					{asset.voiceTreatment && (
						<Button variant="ghost" disabled={Boolean(working)} onClick={() => void restore()}>
							{t("voiceTreatment.restore")}
						</Button>
					)}
					{working && working !== "restore" ? (
						<Button variant="outline" onClick={() => changeOpen(false)}>
							{t("voiceTreatment.cancel")}
						</Button>
					) : (
						<Button
							variant="outline"
							disabled={Boolean(working) || !confirmed || !modes.includes(mode)}
							onClick={() => void process(true)}
						>
							{t("voiceTreatment.preview")}
						</Button>
					)}
					<Button
						disabled={Boolean(working) || !preview || !confirmed}
						onClick={() => void process(false)}
					>
						{t("voiceTreatment.apply")}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}
