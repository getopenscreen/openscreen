import { useEffect, useRef, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import type { AxcutAsset } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import type {
	CommitVoiceTreatment,
	VoiceTreatmentMode,
	VoiceTreatmentResult,
} from "@/lib/ai-edition/voiceTreatment";

type Action = "preview" | "apply";
type PreviewSide = "original" | "treated";
type Preview = Record<PreviewSide, string>;

export function useVoiceTreatment(asset: AxcutAsset, commit: CommitVoiceTreatment) {
	const t = useScopedT("settings");
	const [modes, setModes] = useState<VoiceTreatmentMode[] | null>(null);
	const [choice, setChoice] = useState<VoiceTreatmentMode | null>(null);
	const [noiseChoice, setNoiseChoice] = useState<"fast" | "quality" | null>(null);
	const [confirmed, setConfirmed] = useState(false);
	const [confirmation, setConfirmation] = useState<Action | null>(null);
	const [working, setWorking] = useState<Action | "save" | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [preview, setPreview] = useState<Preview | null>(null);
	const [side, setSide] = useState<PreviewSide>("treated");
	const job = useRef<string | null>(null);
	const player = useRef<HTMLAudioElement | null>(null);
	const resume = useRef<{ time: number; playing: boolean } | null>(null);
	const api = window.electronAPI;
	const video = asset.kind === "video";
	const enabled = Boolean(asset.voiceTreatment);
	const defaultNoiseMode = modes?.includes("quality") ? "quality" : "fast";
	const mode = asset.voiceTreatment?.mode ?? choice ?? defaultNoiseMode;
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
		return () => {
			mounted = false;
			if (job.current) void api.cancelVoiceTreatment(job.current);
			job.current = null;
			void api.discardVoicePreview();
		};
	}, []);

	function discardPreview() {
		player.current?.pause();
		resume.current = null;
		setPreview(null);
		void api.discardVoicePreview();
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
		job.current = id;
		discardPreview();
		setError(null);
		setWorking(action);
		try {
			const result = await api.runVoiceTreatment({
				id,
				sourcePath: asset.originalPath,
				mode: selectedMode,
				preview: action === "preview",
				video,
			});
			if (job.current !== id) return;
			if (!result.success) {
				failure(result);
				return;
			}
			if (action === "preview") {
				if (!result.originalPreviewPath) {
					setError(t("voiceTreatment.failed"));
					return;
				}
				setSide("treated");
				setPreview({ original: result.originalPreviewPath, treated: result.path });
				return;
			}
			setWorking("save");
			if (!(await commit(projectId, asset, { mode: selectedMode, path: result.path }))) {
				setError(t("voiceTreatment.changed"));
				return;
			}
			setChoice(selectedMode);
			if (selectedMode !== "enhance") setNoiseChoice(selectedMode);
		} catch {
			if (job.current === id) setError(t("voiceTreatment.failed"));
		} finally {
			if (job.current === id) {
				job.current = null;
				setWorking(null);
			}
		}
	}

	function request(action: Action) {
		if (video && !confirmed && !enabled) {
			setConfirmation(action);
			return;
		}
		void process(action);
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
			void api.cancelVoiceTreatment(job.current);
		}
	}

	async function restore() {
		discardPreview();
		setWorking("save");
		setError(null);
		try {
			if (!(await commit(useProjectStore.getState().projectId, asset))) {
				setError(t("voiceTreatment.changed"));
				return;
			}
			setChoice(mode);
		} catch {
			setError(t("voiceTreatment.failed"));
		} finally {
			setWorking(null);
		}
	}

	function toggle(next: boolean) {
		if (working || confirmation) return;
		if (next) request("apply");
		else void restore();
	}

	function selectMode(next: VoiceTreatmentMode) {
		if (!enabled || next === mode) return;
		if (mode !== "enhance" && next === "enhance") setNoiseChoice(mode);
		void process("apply", next);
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

	function restorePosition() {
		const previous = resume.current;
		resume.current = null;
		if (player.current && previous) {
			player.current.currentTime = Math.min(previous.time, player.current.duration);
			if (previous.playing) void player.current.play().catch(() => undefined);
		}
	}

	return {
		apiAvailable: Boolean(api?.runVoiceTreatment),
		modes,
		mode,
		noiseMode,
		enabled,
		confirmation,
		working,
		error,
		preview,
		side,
		player,
		toggle,
		request,
		confirm,
		cancel,
		selectMode,
		switchSide,
		restorePosition,
	};
}
