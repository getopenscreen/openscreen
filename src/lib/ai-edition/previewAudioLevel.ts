/** Soft knee shared by timeline playback and the offline voice A/B player. */
export const PREVIEW_AUDIO_CEILING = 0.841_395_1;

export function shapePreviewPeak(level: number): number {
	const knee = PREVIEW_AUDIO_CEILING;
	const magnitude = Math.abs(level);
	if (magnitude <= knee) return level;
	return Math.sign(level) * (knee + (1 - knee) * Math.tanh((magnitude - knee) / (1 - knee)));
}
