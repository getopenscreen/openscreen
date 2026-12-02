import { useEffect, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import { formatTimePadded } from "@/utils/timeUtils";
import styles from "./NewEditorShell.module.css";

export function VoiceTreatmentProgressBar({
	label,
	processing,
	estimate,
	fraction,
	onCancel,
}: {
	label: string;
	processing: boolean;
	estimate: number | null;
	fraction?: number;
	onCancel?: () => void;
}) {
	const t = useScopedT("settings");
	const [elapsed, setElapsed] = useState(0);
	const timing = processing && fraction === undefined;
	useEffect(() => {
		if (!timing) return;
		const start = performance.now();
		const timer = window.setInterval(() => setElapsed((performance.now() - start) / 1000), 150);
		return () => window.clearInterval(timer);
	}, [timing]);

	const guess = Math.min(
		90,
		Math.max(1, Math.floor(90 * (1 - Math.exp(-elapsed / (estimate ?? 20))))),
	);
	const measured = Math.floor((fraction ?? 0) * 100);
	const estimated = measured < guess;
	const percent = processing ? Math.max(measured, guess) : undefined;
	const valueText =
		percent === undefined
			? undefined
			: estimated
				? t("voiceTreatment.estimatedProgress", { percent })
				: percent + "%";
	return (
		<div className={styles.voiceTreatmentOptions}>
			<div className={styles.voiceTreatmentStatus}>
				<p role="status" className={styles.hint}>
					{label}
				</p>
				{percent !== undefined && (
					<span aria-hidden="true" title={valueText}>
						{estimated ? "≈" : ""}
						{percent}%{timing && " · " + formatTimePadded(Math.floor(elapsed))}
					</span>
				)}
			</div>
			<div
				className={styles.voiceTreatmentProgress}
				role="progressbar"
				aria-label={label}
				aria-valuenow={percent}
				aria-valuetext={valueText}
				data-indeterminate={percent === undefined || undefined}
			>
				<div style={percent === undefined ? undefined : { width: percent + "%" }} />
			</div>
			{onCancel && (
				<div className={styles.voiceTreatmentActions}>
					<button type="button" className={styles.secondaryBtn} onClick={onCancel}>
						{t("voiceTreatment.cancel")}
					</button>
				</div>
			)}
		</div>
	);
}
