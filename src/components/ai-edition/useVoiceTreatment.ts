import { useEffect, useMemo, useRef, useState } from "react";
import { create } from "zustand";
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

type Application = {
	id: string;
	assetId: string;
	projectId: string | null;
	mode: VoiceTreatmentMode;
	phase: "apply" | "save";
	progress: VoiceTreatmentProgress;
};

const useVoiceApplication = create<{
	active: Application | null;
	error: { assetId: string; projectId: string | null; message: string } | null;
}>(() => ({ active: null, error: null }));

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
	const [cloudConfirmed, setCloudConfirmed] = useState(false);
	const [confirmation, setConfirmation] = useState<Action | null>(null);
	const [pendingMode, setPendingMode] = useState<VoiceTreatmentMode | null>(null);
	const [localWorking, setWorking] = useState<"preview" | "save" | null>(null);
	const [localProgress, setProgress] = useState<VoiceTreatmentProgress | null>(null);
	const [localError, setError] = useState<string | null>(null);
	const projectId = useProjectStore.getState().projectId;
	const application = useVoiceApplication((state) => state.active);
	const applicationError = useVoiceApplication((state) => state.error);
	const ownApplication =
		application?.assetId === asset.id && application.projectId === projectId ? application : null;
	const working = localWorking ?? ownApplication?.phase ?? null;
	const progress = localProgress ?? ownApplication?.progress ?? null;
	const error =
		localError ??
		(applicationError?.assetId === asset.id && applicationError.projectId === projectId
			? applicationError.message
			: null);
	const scope = useMemo(() => ({ timelineKey, id: crypto.randomUUID() }), [timelineKey]);
	const previewScope = scope.id;
	const [cache, setCache] = useState<{
		scope: string;
		entries: Partial<Record<VoiceTreatmentMode, Preview>>;
	} | null>(null);
	const job = useRef<{ id: string; previewScope?: string } | null>(null);
	const api = window.electronAPI;
	const video = asset.kind === "video";
	const includesSystemAudio = video && asset.hasSystemAudio === true;
	const appliedMode = asset.voiceTreatment?.mode;
	const enabled = Boolean(ownApplication) || (panelOpen ?? Boolean(appliedMode));
	const defaultNoiseMode = modes?.includes("quality") ? "quality" : "fast";
	const mode = ownApplication?.mode ?? choice ?? appliedMode ?? defaultNoiseMode;
	const previews = cache?.scope === previewScope ? cache.entries : undefined;
	const preview = previews?.[mode] ?? null;
	const noiseMode =
		mode !== "enhance" && mode !== "elevenlabs-isolation" && modes?.includes(mode)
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

	function failureMessage(result: Extract<VoiceTreatmentResult, { success: false }>) {
		if (result.cancelled) return null;
		return result.code === "unavailable"
			? t("voiceTreatment.unavailable")
			: result.code === "busy"
				? t("voiceTreatment.busy")
				: result.code === "unsupported"
					? t("voiceTreatment.unsupported")
					: t("voiceTreatment.failed");
	}

	async function apply(selectedMode: VoiceTreatmentMode) {
		const id = crypto.randomUUID();
		const assetId = asset.id;
		const state = useVoiceApplication;
		state.setState({
			active: {
				id,
				assetId,
				projectId,
				mode: selectedMode,
				phase: "apply",
				progress: { id, phase: "preparing" },
			},
			error: null,
		});
		const unsubscribe = api.onVoiceTreatmentProgress?.((progress) => {
			const { active } = state.getState();
			if (active?.id === id && progress.id === id)
				state.setState({ active: { ...active, progress } });
		});
		let keepOutput = false;
		let hasOutput = false;
		let message: string | null = null;
		try {
			const result = await api.runVoiceTreatment({
				id,
				sourcePath: asset.originalPath,
				mode: selectedMode,
				preview: false,
				projectId: projectId ?? undefined,
				video,
			});
			if (!result.success) {
				message = failureMessage(result);
				return;
			}
			hasOutput = true;
			const { active } = state.getState();
			if (active?.id === id) state.setState({ active: { ...active, phase: "save" } });
			keepOutput = true;
			const saved = await commit(projectId, asset, { mode: selectedMode, path: result.path });
			keepOutput = saved !== false;
			if (saved === true) {
				setChoice(null);
				if (selectedMode !== "enhance" && selectedMode !== "elevenlabs-isolation") {
					setNoiseChoice(selectedMode);
				}
			} else message = t("voiceTreatment.changed");
		} catch {
			message = t("voiceTreatment.failed");
		} finally {
			unsubscribe?.();
			try {
				if (hasOutput) await api.releaseVoiceTreatment?.(id, keepOutput).catch(() => undefined);
			} finally {
				state.setState({ active: null, error: message ? { assetId, projectId, message } : null });
			}
		}
	}

	async function process(action: Action, selectedMode = mode) {
		if (
			includesSystemAudio ||
			job.current ||
			working ||
			useVoiceApplication.getState().active ||
			!modes?.includes(selectedMode)
		)
			return;
		setError(null);
		useVoiceApplication.setState({ error: null });
		if (action === "apply") {
			await apply(selectedMode);
			return;
		}
		const id = crypto.randomUUID();
		job.current = { id, previewScope };
		setWorking("preview");
		setProgress({ id, phase: "preparing" });
		try {
			const result = await api.runVoiceTreatment({
				id,
				sourcePath: asset.originalPath,
				mode: selectedMode,
				preview: true,
				previewScope,
				video,
			});
			if (job.current?.id !== id) return;
			if (!result.success) {
				setError(failureMessage(result));
				return;
			}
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
			includesSystemAudio ||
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
		if (selectedMode === "elevenlabs-isolation" && !cloudConfirmed) {
			setPendingMode(selectedMode);
			setConfirmation(action);
			return;
		}
		if (video && !confirmed && !appliedMode) {
			setPendingMode(selectedMode);
			setConfirmation(action);
			return;
		}
		void process(action, selectedMode);
	}

	function confirm() {
		if (!confirmation) return;
		const nextMode = pendingMode ?? mode;
		if (nextMode === "elevenlabs-isolation") setCloudConfirmed(true);
		if (video) setConfirmed(true);
		setConfirmation(null);
		setPendingMode(null);
		void process(confirmation, nextMode);
	}

	function cancel() {
		setConfirmation(null);
		setPendingMode(null);
		const id = job.current?.id ?? (application?.phase === "apply" ? application.id : undefined);
		if (id && working !== "save") void api.cancelVoiceTreatment(id);
	}

	async function restore(resetAudio = false) {
		discardPreview();
		setError(null);
		useVoiceApplication.setState({ error: null });
		if (appliedMode || resetAudio) {
			setWorking("save");
			try {
				const { projectId } = useProjectStore.getState();
				const saved = resetAudio
					? await commit(projectId, asset, undefined, true)
					: await commit(projectId, asset);
				if (saved !== true) {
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
		if (mode !== "enhance" && mode !== "elevenlabs-isolation") setNoiseChoice(mode);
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
		confirmationKind: confirmation
			? pendingMode === "elevenlabs-isolation"
				? ("cloud" as const)
				: ("voiceOnly" as const)
			: null,
		working,
		includesSystemAudio,
		busyElsewhere: Boolean(application && !ownApplication),
		canCancelElsewhere: Boolean(application?.phase === "apply" && !ownApplication),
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
