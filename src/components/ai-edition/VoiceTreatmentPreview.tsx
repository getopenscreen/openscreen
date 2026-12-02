import { Pause, Play } from "lucide-react";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { toFileUrl } from "@/components/video-editor/projectPersistence";
import { useScopedT } from "@/contexts/I18nContext";
import { PREVIEW_AUDIO_HEADROOM, previewCeilingCurve } from "@/lib/ai-edition/previewAudioLevel";
import { audioGainScalar } from "@/lib/ai-edition/store/editorSettings";
import { usePlaybackVolume } from "@/lib/ai-edition/store/playbackVolume";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { formatTimePadded } from "@/utils/timeUtils";
import styles from "./NewEditorShell.module.css";

type Side = "original" | "treated";

export function VoiceTreatmentPreview({ preview }: { preview: Record<Side, string> }) {
	const t = useScopedT("settings");
	const editor = useScopedT("editor");
	const playbackDb = usePlaybackVolume((s) => s.gainDb);
	const timelinePlaying = useProjectStore((s) => s.playing);
	const [side, setSide] = useState<Side>("treated");
	const [time, setTime] = useState(0);
	const [duration, setDuration] = useState(0);
	const [playing, setPlaying] = useState(false);
	const audio = useRef<HTMLAudioElement | null>(null);
	const resume = useRef<{ time: number; playing: boolean } | null>(null);
	const route = useRef<{ context: AudioContext; gain: GainNode } | null>(null);
	const gainScalar = audioGainScalar(playbackDb);

	useEffect(() => {
		const player = audio.current;
		return () => {
			player?.pause();
			if (route.current) void route.current.context.close();
			route.current = null;
		};
	}, []);

	useEffect(() => {
		if (timelinePlaying) {
			if (resume.current) resume.current.playing = false;
			audio.current?.pause();
		}
	}, [timelinePlaying]);

	useEffect(() => {
		if (route.current) {
			route.current.gain.gain.value = gainScalar / PREVIEW_AUDIO_HEADROOM;
		} else if (audio.current) {
			audio.current.volume = Math.min(1, gainScalar);
		}
	}, [gainScalar]);

	function play(player: HTMLAudioElement) {
		if (!route.current && typeof AudioContext !== "undefined") {
			let context: AudioContext | undefined;
			try {
				context = new AudioContext();
				const gain = context.createGain();
				const ceiling = context.createWaveShaper();
				ceiling.curve = previewCeilingCurve();
				gain.gain.value = gainScalar / PREVIEW_AUDIO_HEADROOM;
				gain.connect(ceiling).connect(context.destination);
				context.createMediaElementSource(player).connect(gain);
				player.volume = 1;
				route.current = { context, gain };
			} catch {
				void context?.close();
			}
		}
		if (route.current) void route.current.context.resume().catch(() => undefined);
		void player.play().catch(() => undefined);
	}

	function switchSide(next: Side) {
		if (side === next) return;
		const player = audio.current;
		if (player) {
			resume.current ??= { time: player.currentTime, playing: !player.paused };
			player.pause();
		}
		setSide(next);
	}

	return (
		<div
			className={styles.voiceTreatmentPlayer}
			role="group"
			aria-label={t("voiceTreatment.preview")}
		>
			<span className={styles.voicePreviewLabel}>{t("voiceTreatment.preview")}</span>
			<div className={styles.voicePreviewSides} role="group" aria-label={t("voiceTreatment.mode")}>
				{(["original", "treated"] as const).map((item) => (
					<button
						key={item}
						type="button"
						aria-pressed={side === item}
						onClick={() => switchSide(item)}
					>
						{item === "original" ? t("voiceTreatment.original") : t("voiceTreatment.treated")}
					</button>
				))}
			</div>
			<div className={styles.voicePreviewTransport}>
				<button
					type="button"
					className={styles.voicePreviewPlay}
					aria-label={playing ? editor("transport.pause") : editor("transport.play")}
					disabled={!duration}
					onClick={() => {
						const player = audio.current;
						if (!player) return;
						if (player.paused) play(player);
						else player.pause();
					}}
				>
					{playing ? <Pause size={16} /> : <Play size={16} />}
				</button>
				<input
					className={styles.voicePreviewSeek}
					type="range"
					aria-label={t("voiceTreatment.seekPreview")}
					aria-valuetext={formatTimePadded(Math.floor(time))}
					min={0}
					max={duration || 1}
					step={0.01}
					value={Math.min(time, duration)}
					disabled={!duration}
					style={
						{
							"--voice-seek": (duration ? Math.min(time / duration, 1) * 100 : 0) + "%",
						} as CSSProperties
					}
					onKeyDown={(event) => event.nativeEvent.stopPropagation()}
					onChange={(event) => {
						const next = event.currentTarget.valueAsNumber;
						if (resume.current) resume.current.time = next;
						else if (audio.current) audio.current.currentTime = next;
						setTime(next);
					}}
				/>
				<span className={styles.voicePreviewTime}>
					{formatTimePadded(Math.floor(time))} / {formatTimePadded(Math.floor(duration))}
				</span>
			</div>
			<audio
				ref={audio}
				src={toFileUrl(preview[side])}
				preload="auto"
				onPlay={() => {
					useProjectStore.getState().setPlaying(false);
					setPlaying(true);
				}}
				onPause={() => setPlaying(false)}
				onEnded={() => setPlaying(false)}
				onTimeUpdate={(event) => {
					if (!resume.current) setTime(event.currentTarget.currentTime);
				}}
				onLoadedMetadata={(event) => {
					const player = event.currentTarget;
					const length = Number.isFinite(player.duration) ? player.duration : 0;
					const previous = resume.current;
					resume.current = null;
					setDuration(length);
					if (previous && length) {
						player.currentTime = Math.min(previous.time, length);
						setTime(player.currentTime);
						if (previous.playing) play(player);
					}
				}}
			/>
		</div>
	);
}
