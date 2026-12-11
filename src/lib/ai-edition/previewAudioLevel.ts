/** Soft knee shared by timeline playback and the offline voice A/B player. */
export const PREVIEW_AUDIO_CEILING = 0.841_395_1;

export function shapePreviewPeak(level: number): number {
	const knee = PREVIEW_AUDIO_CEILING;
	const magnitude = Math.abs(level);
	if (magnitude <= knee) return level;
	return Math.sign(level) * (knee + (1 - knee) * Math.tanh((magnitude - knee) / (1 - knee)));
}

/** Loudest mix the ceiling stage reads, as a multiple of full scale: +24 dB, a full-scale file
 *  before the optional monitoring gain. Louder lands on the curve's
 *  flat end, which the curve has reached long before. */
export const PREVIEW_AUDIO_HEADROOM = 16;

/**
 * The curve of the WaveShaperNode in front of the preview's speakers. Without it, the loudness
 * boost (up to +12 dB) and the output trim push a loud take's peaks past full scale, and the
 * audio device clips them: the preview saturates where the export, whose limiter holds them
 * at −1.5 dBFS, does not (measured on a real take: a −7.1 dBFS peak raised 8.9 dB, 92 samples
 * over).
 *
 * It is the identity up to the export's ceiling, then a tanh knee that leaves the identity
 * with the same slope and rises towards full scale without reaching it. A curve, not a
 * limiter, because a curve has no state (see `applyPreviewAudioSettings`): everything under
 * the ceiling plays exactly as the export writes it, and only the peaks the export limits
 * are shaped, here by their own level rather than by a gain riding over 5 ms. A WaveShaper
 * reads its input on [−1, 1], so `headroom` divides the mix by `PREVIEW_AUDIO_HEADROOM` on
 * the way in and the curve's values are real levels. The point count is odd so that silence
 * is a point of its own.
 */
export function previewCeilingCurve(points = 8193): Float32Array<ArrayBuffer> {
	const curve = new Float32Array(points);
	for (let index = 0; index < points; index += 1) {
		const level = ((index / (points - 1)) * 2 - 1) * PREVIEW_AUDIO_HEADROOM;
		curve[index] = shapePreviewPeak(level);
	}
	return curve;
}
