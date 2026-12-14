import { Pause, Play } from "lucide-react";
import { memo, useId, useMemo, useState } from "react";
import { Tooltip } from "@/components/ui/tooltip";
import { useScopedT } from "@/contexts/I18nContext";
import { useShortcuts } from "@/contexts/ShortcutsContext";
import {
	type PlaybackSpeedRegion,
	programmeDurationSec,
	projectRawTimelineSecToPlayback,
} from "@/lib/ai-edition/document/timeline";
import type { AxcutClip, AxcutTrimRange } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { formatSec } from "@/lib/ai-edition/timeline/format";
import { formatBinding } from "@/lib/shortcuts";
import { loadUserPreferences, saveUserPreferences } from "@/lib/userPreferences";
import styles from "./NewEditorShell.module.css";

interface TransportBarProps {
	playing: boolean;
	/** Live scrub position while a timeline drag is in flight; null = follow the store. */
	overrideTimeSec: number | null;
	clips: AxcutClip[];
	/** The cuts and speed regions, which decide how long the exported video runs. */
	trimRanges: AxcutTrimRange[];
	speedRegions: PlaybackSpeedRegion[];
	onTogglePlay: () => void;
}

// ponytail: lives in the timeline header now (not under the preview canvas)
// so the header row covers both timeline tools and playback in one line.
// No seek bar of its own: the ruler right below seeks, and ←/→ step a frame.
export const TransportBar = memo(function TransportBar({
	playing,
	overrideTimeSec,
	clips,
	trimRanges,
	speedRegions,
	onTogglePlay,
}: TransportBarProps) {
	const te = useScopedT("editor");
	const { shortcuts, isMac } = useShortcuts();
	const readoutId = useId();
	// Same reason as PlayheadOverlay (see V4Timeline.tsx): the timecode is animated
	// during playback, so it subscribes to the playhead directly instead of forcing
	// V4Timeline — and the whole editor shell above it — to re-render once per frame
	// to hand it down as a prop.
	const storeTimeSec = useProjectStore((s) => s.currentTimeSec);
	const currentTimeSec = overrideTimeSec ?? storeTimeSec;
	const virtualDurationSec = clips.reduce(
		(acc, c) => acc + (c.timelineEndSec - c.timelineStartSec),
		0,
	);

	// Two clocks, one readout. The timeline's runs on the raw ruler, like the ruler under it: a
	// cut still takes up its span and a sped-up stretch its full length. The exported video's is
	// the one the export plays on. Clicking the timecode switches between them, and the choice is
	// remembered; on the timeline's clock the tooltip still gives the exported video's figures.
	const [clock, setClock] = useState(() => loadUserPreferences().transportClock);
	const showOutput = clock === "output";
	const switchClock = () => {
		const next = showOutput ? "timeline" : "output";
		setClock(next);
		saveUserPreferences({ transportClock: next });
	};
	const outputDurationSec = useMemo(
		() => programmeDurationSec(clips, trimRanges, speedRegions),
		[clips, trimRanges, speedRegions],
	);
	const outputTimeSec = Math.min(
		outputDurationSec,
		projectRawTimelineSecToPlayback(clips, trimRanges, currentTimeSec, speedRegions),
	);
	const clockHint = showOutput
		? te("transport.timelineClockHint")
		: te("transport.outputClockHint", {
				position: formatSec(outputTimeSec),
				length: formatSec(outputDurationSec),
			});

	// The icon swaps, so the name swaps with it: an action button, not a toggle (no aria-pressed).
	const playLabel = playing ? te("transport.pause") : te("transport.play");

	return (
		<div className={styles.transport} role="toolbar" aria-label={te("transport.playbackControls")}>
			<Tooltip content={playLabel} shortcut={formatBinding(shortcuts.playPause, isMac)}>
				<button
					type="button"
					className={`${styles.tbtn} ${styles.play}`}
					aria-label={playLabel}
					data-playing={playing}
					onClick={onTogglePlay}
				>
					{playing ? (
						<Pause size={16} fill="currentColor" />
					) : (
						<Play size={16} fill="currentColor" />
					)}
				</button>
			</Tooltip>
			{/* A toggle, unlike Play: its name stays put and aria-pressed says which clock is on.
			    The figures it shows are its description, so they are still read out. */}
			<Tooltip content={clockHint}>
				<button
					type="button"
					className={`${styles.time} ${styles.clock}`}
					data-clock={clock}
					aria-label={te("transport.outputClock")}
					aria-pressed={showOutput}
					aria-describedby={readoutId}
					onClick={switchClock}
				>
					{showOutput ? <span className={styles.clockLabel}>{te("transport.output")}</span> : null}
					<span id={readoutId}>
						<span>{formatSec(showOutput ? outputTimeSec : currentTimeSec)}</span>
						<span className={styles.sep}>/</span>
						<span className={styles.total}>
							{formatSec(showOutput ? outputDurationSec : virtualDurationSec)}
						</span>
					</span>
				</button>
			</Tooltip>
		</div>
	);
});
