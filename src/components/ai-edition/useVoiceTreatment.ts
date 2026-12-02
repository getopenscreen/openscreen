import { useEffect, useMemo, useRef, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import type {
	CommitVoiceTreatment,
	VoiceTreatmentMode,
	VoiceTreatmentProgress,
	VoiceTreatmentResult,
} from "@/lib/ai-edition/voiceTreatment";

type Action = "preview" | "apply";
type PreviewSide = "original" | "treated";
type Preview = Record<PreviewSide, string>;

export function useVoiceTreatment(
	asset: AxcutAsset,
	commit: CommitVoiceTreatment,
	timelineKey = "",
) {
	const t = useScopedT("settings");
	const [modes, setModes] = useState<VoiceTreatmentMode[] | null>(null);
	const [panelOpen, setPanelOpen] = useState<boolean | null>(null);
	const [choice, setChoice] = useState<VoiceTreatmentMode | null>(null);
	const [noiseChoice, setNoiseChoice] = useState<"fast" | "quality" | null>(null);
	const [confirmed, setConfirmed] = useState(false);
	const [confirmation, setConfirmation] = useState<Action | null>(null);
	const [working, setWorking] = useState<Action | "save" | null>(null);
	const [progress, setProgress] = useState<VoiceTreatmentProgress | null>(null);
	const [error, setError] = useState<string | null>(null);
	const scope = useMemo(() => ({ timelineKey, id: crypto.randomUUID() }), [timelineKey]);
	const previewScope = scope.id;
	const [cache, setCache] = useState<{
		scope: string;
		entries: Partial<Record<VoiceTreatmentMode, Preview>>;
	} | null>(null);
	const job = useRef<{ id: string; previewScope?: string } | null>(null);
	const api = window.electronAPI;
	const video = asset.kind === "video";
	const appliedMode = asset.voiceTreatment?.mode;
	const enabled = panelOpen ?? Boolean(appliedMode);
	const defaultNoiseMode = modes?.includes("quality") ? "quality" : "fast";
	const mode = choice ?? appliedMode ?? defaultNoiseMode;
	const previews = cache?.scope === previewScope ? cache.entries : undefined;
	const preview = previews?.[mode] ?? null;
	const noiseMode =
		mode !== "enhance" && modes?.includes(mode)
			? mode
			: noiseChoice && modes?.includes(noiseChoice)
				? noiseChoice
				: defaultNoiseMode;

	useEffect(() => {
		const api = window.electronAPI;
		if (!api?.availableVoiceTreatments) return;
		let mounted = true;
		void api.availableVoiceTreatments().then(
			(available) => {
				if (mounted) setModes(available);
			},
			() => {
				if (mounted) setModes([]);
			},
		);
		const unsubscribe = api.onVoiceTreatmentProgress?.((update) => {
			if (job.current?.id === update.id) setProgress(update);
		});
		return () => {
			unsubscribe?.();
			mounted = false;
			if (job.current) void api.cancelVoiceTreatment(job.current.id);
			job.current = null;
		};
	}, []);

	useEffect(() => {
		const api = window.electronAPI;
		return () => {
			if (job.current?.previewScope === previewScope) {
				void api?.cancelVoiceTreatment(job.current.id);
			}
			void api?.discardVoicePreview?.(previewScope);
		};
	}, [previewScope]);

	function discardPreview() {
		setCache(null);
		void api?.discardVoicePreview?.(previewScope);
	}

	function failure(result: Extract<VoiceTreatmentResult, { success: false }>) {
		if (result.cancelled) return;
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

	async function process(action: Action, selectedMode = mode) {
		if (job.current || working || !modes?.includes(selectedMode)) return;
		const id = crypto.randomUUID();
		const { projectId } = useProjectStore.getState();
		job.current = { id, previewScope: action === "preview" ? previewScope : undefined };
		setError(null);
		setWorking(action);
		setProgress({ id, phase: "preparing" });
		try {
			const result = await api.runVoiceTreatment({
				id,
				sourcePath: asset.originalPath,
				mode: selectedMode,
				preview: action === "preview",
				previewScope,
				video,
			});
			if (job.current?.id !== id) return;
			if (!result.success) {
				failure(result);
				return;
			}
			if (action === "preview") {
				const original = result.originalPreviewPath;
				if (!original) {
					setError(t("voiceTreatment.failed"));
					return;
				}
				setCache((previous) => ({
					scope: previewScope,
					entries: {
						...(previous?.scope === previewScope ? previous.entries : {}),
						[selectedMode]: { original, treated: result.path },
					},
				}));
				return;
			}
			setWorking("save");
			if (!(await commit(projectId, asset, { mode: selectedMode, path: result.path }))) {
				setError(t("voiceTreatment.changed"));
				return;
			}
			setChoice(null);
			if (selectedMode !== "enhance") setNoiseChoice(selectedMode);
		} catch {
			if (job.current?.id === id) setError(t("voiceTreatment.failed"));
		} finally {
			if (job.current?.id === id) {
				job.current = null;
				setProgress(null);
				setWorking(null);
			}
		}
	}

	function request(action: Action, selectedMode = mode) {
		if (
			job.current ||
			working ||
			confirmation ||
			(action === "apply" && selectedMode === appliedMode)
		)
			return;
		if (action === "preview" && previews?.[selectedMode]) {
			setError(null);
			return;
		}
		if (video && !confirmed && !appliedMode) {
			setConfirmation(action);
			return;
		}
		void process(action, selectedMode);
	}

	function confirm() {
		if (!confirmation) return;
		setConfirmed(true);
		setConfirmation(null);
		void process(confirmation);
	}

	function cancel() {
		setConfirmation(null);
		if (job.current && working !== "save") {
			void api.cancelVoiceTreatment(job.current.id);
		}
	}

	async function restore(resetAudio = false) {
		discardPreview();
		setError(null);
		if (appliedMode || resetAudio) {
			setWorking("save");
			try {
				const { projectId } = useProjectStore.getState();
				const saved = resetAudio
					? await commit(projectId, asset, undefined, true)
					: await commit(projectId, asset);
				if (!saved) {
					setError(t("voiceTreatment.changed"));
					return;
				}
			} catch {
				setError(t("voiceTreatment.failed"));
				return;
			} finally {
				setWorking(null);
			}
		}
		setPanelOpen(null);
		setChoice(null);
		setNoiseChoice(null);
	}

	function toggle(next: boolean) {
		if (job.current || working || confirmation) return;
		if (next) {
			setPanelOpen(true);
			request("preview");
		} else void restore();
	}

	function selectMode(next: VoiceTreatmentMode) {
		if (!enabled || job.current || working || confirmation || (next === mode && preview)) return;
		if (mode !== "enhance") setNoiseChoice(mode);
		setChoice(next);
		request("preview", next);
	}

	return {
		apiAvailable: Boolean(api?.runVoiceTreatment),
		modes,
		mode,
		appliedMode,
		noiseMode,
		enabled,
		confirmation,
		working,
		progress,
		error,
		preview,
		toggle,
		restore,
		request,
		confirm,
		cancel,
		selectMode,
	};
}
