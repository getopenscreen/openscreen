import type { AxcutAudioTrack } from "./schema";

export type AudioNormalizationPreset = NonNullable<AxcutAudioTrack["normalization"]>;
export const AUDIO_NORMALIZATION_OPTIONS = [
	["-23", "Broadcast (−23 LUFS)"],
	["-16", "Podcast (−16 LUFS)"],
	["-14", "YouTube / Web (−14 LUFS)"],
	["-12", "Shorts / Reels (−12 LUFS)"],
] as const;

export function readNormalizationPreset(value: unknown): AudioNormalizationPreset {
	return value === "off" ||
		value === "default" ||
		AUDIO_NORMALIZATION_OPTIONS.some(([preset]) => preset === value)
		? (value as AudioNormalizationPreset)
		: "default";
}

export function recordingNormalizationTarget(preset: AudioNormalizationPreset): number | null {
	return audioNormalizationTarget({ kind: "voiceover", normalization: preset });
}

/** Missing settings keep the historical voiceover/music behavior. */
export function audioNormalizationTarget(
	track: Pick<AxcutAudioTrack, "kind" | "normalization">,
): number | null {
	if (track.normalization === "off") return null;
	if (track.normalization === undefined || track.normalization === "default")
		return track.kind === "voiceover" ? -16 : null;
	return Number(track.normalization);
}

/** The default voice gain is shared with the recording preview. */
export function normalizationCacheKey(path: string, target: number): string {
	return target === -16 ? path : JSON.stringify([path, target]);
}
